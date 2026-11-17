//! Muting the PC's speakers while a phone plays its sound, so the room stays
//! quiet. The phone still hears everything: PipeWire's monitor (what Homeport
//! records) carries the sound from before the mute.
//!
//! The mute is undone when the last such session ends, and also at the next
//! start if Homeport was stopped mid-session (a note file remembers it).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

struct State {
    /// Sessions that want the speakers muted.
    users: u32,
    /// The output Homeport muted (None: it was already muted, or muting failed).
    muted: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State { users: 0, muted: None });

fn note_file(state_dir: &Path) -> PathBuf {
    state_dir.join("muted-speakers")
}

fn pactl(args: &[&str]) -> Option<String> {
    // In the Flatpak, only audio "managers" (like volume control apps) may
    // change outputs; WirePlumber's default rules allow that for this category.
    let out = match Command::new("pactl").env("PULSE_PROP", "media.category=Manager").args(args).output() {
        Ok(o) => o,
        Err(e) => {
            tracing::info!("couldn't run pactl: {e}");
            return None;
        }
    };
    if !out.status.success() {
        tracing::info!("pactl {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn set_mute(sink: &str, on: bool) -> bool {
    pactl(&["set-sink-mute", sink, if on { "1" } else { "0" }]).is_some()
}

/// Unmutes speakers left muted by a Homeport that stopped mid-session.
pub fn recover(state_dir: &Path) {
    let file = note_file(state_dir);
    if let Ok(sink) = std::fs::read_to_string(&file) {
        let sink = sink.trim();
        if !sink.is_empty() && set_mute(sink, false) {
            tracing::info!("unmuted the PC's speakers left muted by the last run");
        }
        let _ = std::fs::remove_file(&file);
    }
}

/// Keeps the speakers muted until dropped (while other sessions don't need it).
pub struct SpeakerMute {
    state_dir: PathBuf,
}

impl SpeakerMute {
    /// Mutes the current output unless it already is. Returns None if it
    /// couldn't be done (the session goes on, the PC just isn't silent).
    pub fn start(state_dir: &Path) -> Option<Self> {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if st.users == 0 {
            let sink = pactl(&["get-default-sink"])?;
            let already = pactl(&["get-sink-mute", &sink])?.contains("yes");
            if !already {
                // Written first, so a crash right after still gets undone.
                let _ = std::fs::create_dir_all(state_dir);
                let _ = std::fs::write(note_file(state_dir), &sink);
                if !set_mute(&sink, true) {
                    let _ = std::fs::remove_file(note_file(state_dir));
                    return None;
                }
                tracing::info!("muted the PC's speakers ({sink}) while the phone plays the sound");
                st.muted = Some(sink);
            }
        }
        st.users += 1;
        Some(Self { state_dir: state_dir.to_path_buf() })
    }
}

impl Drop for SpeakerMute {
    fn drop(&mut self) {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.users = st.users.saturating_sub(1);
        if st.users == 0
            && let Some(sink) = st.muted.take()
        {
            set_mute(&sink, false);
            let _ = std::fs::remove_file(note_file(&self.state_dir));
        }
    }
}
