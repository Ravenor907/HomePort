//! Screen sharing and remote input through KDE's official RemoteDesktop portal.
//!
//! The first time, KDE shows a permission window on the PC. Homeport asks for
//! "remember until revoked"; KDE then hands back a restore token, which is
//! saved and swapped for a fresh one on every start, so later sessions start
//! without anyone at the PC. One permission covers both the screen and input.

use crate::config::{Paths, write_private};
use anyhow::{Context, Result};
use ashpd::desktop::{
    PersistMode, Session,
    remote_desktop::{
        DeviceType, KeyState, NotifyKeyboardKeysymOptions, NotifyKeyboardKeycodeOptions,
        NotifyPointerAxisOptions, NotifyPointerButtonOptions, NotifyPointerMotionAbsoluteOptions,
        NotifyPointerMotionOptions, RemoteDesktop, SelectDevicesOptions,
    },
    screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
};
use homeport_proto::InputEvent;
use std::os::fd::OwnedFd;

/// One shared screen.
#[derive(Debug, Clone)]
pub struct Shared {
    pub node_id: u32,
    /// Size in desktop (logical) pixels.
    pub width: u32,
    pub height: u32,
    pub position: (i32, i32),
}

pub struct ScreenSession {
    rd: RemoteDesktop,
    session: Session<RemoteDesktop>,
    /// Every screen KDE shares, left to right; the picture shows `current`.
    pub screens: Vec<Shared>,
    current: std::sync::atomic::AtomicUsize,
    /// PipeWire connection that carries the screen frames.
    pub pipewire_fd: Option<OwnedFd>,
    /// The pointer travels apart from the picture (the phone draws it).
    pub cursor_apart: bool,
    /// No monitor was on, so KDE made a stand-in screen for this session.
    pub stand_in: bool,
}

/// How many screens are plugged in and on (from /sys, which the Flatpak sees).
pub fn connected_screens() -> usize {
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else { return 1 };
    dir.flatten()
        .filter(|e| e.file_name().to_string_lossy().contains('-'))
        .filter(|e| std::fs::read_to_string(e.path().join("status")).is_ok_and(|s| s.trim() == "connected"))
        .filter(|e| std::fs::read_to_string(e.path().join("enabled")).map_or(true, |s| s.trim() == "enabled"))
        .count()
        .max(1)
}

/// True when no monitor is plugged in and on: many monitors vanish from the
/// PC when switched off, leaving nothing to share. False if /sys can't tell.
pub fn no_monitor() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else { return false };
    let mut connectors = 0;
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.contains('-') || name.contains("Writeback") {
            continue;
        }
        connectors += 1;
        let on = std::fs::read_to_string(e.path().join("status")).is_ok_and(|s| s.trim() == "connected")
            && std::fs::read_to_string(e.path().join("enabled")).map_or(true, |s| s.trim() == "enabled");
        if on {
            return false;
        }
    }
    connectors > 0
}

/// The main screen's size from the last session with a monitor on.
fn remembered_size(paths: &Paths) -> Option<(u32, u32)> {
    let text = std::fs::read_to_string(paths.last_screen()).ok()?;
    let (w, h) = text.trim().split_once('x')?;
    let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
    ((640..=7680).contains(&w) && (480..=4320).contains(&h)).then_some((w, h))
}

/// Gives KDE's stand-in screen this size (KDE keeps the setting, so later
/// stand-ins come up at it). Done with KDE's own `kscreen-doctor`, run by
/// systemd outside the sandbox: add the size as a custom mode, pick it, and
/// check that the screen really has it.
async fn resize_stand_in(w: u32, h: u32) -> Result<()> {
    anyhow::ensure!(crate::shortcuts::Desktop::current() == crate::shortcuts::Desktop::Kde, "only KDE can do this");
    let id = homeport_control::app_id();
    // KDE lists it as "Virtual-virtual-xdp-kde-<app>" (with "-1" etc. while an
    // older one still exists); the newest is last. kscreen-doctor splits its
    // arguments at dots, so the screen is named by its number, not that name.
    let script = format!(
        r#"#!/bin/sh
# Written by Homeport: gives KDE's stand-in screen for Homeport the size $1 x $2.
w=$1 h=$2
list() {{ kscreen-doctor -o 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g'; }}
out=$(list | awk '/^Output:/ && index($3, "virtual-xdp-kde-{id}") {{ n = $2 }} END {{ print n }}')
[ -n "$out" ] || {{ echo "no stand-in screen found"; exit 1; }}
size() {{ list | awk -v n="$out" '/^Output:/ {{ on = ($2 == n) }} on && /Geometry:/ {{ print $3; exit }}'; }}
[ "$(size)" = "${{w}}x${{h}}" ] && exit 0
# kscreen-doctor's exit code can't be trusted: look at the size instead.
kscreen-doctor "output.$out.mode.${{w}}x${{h}}@60" >/dev/null 2>&1
sleep 0.3
[ "$(size)" = "${{w}}x${{h}}" ] && exit 0
kscreen-doctor "output.$out.addCustomMode.$w.$h.60000.full" >/dev/null 2>&1
sleep 0.3
kscreen-doctor "output.$out.mode.${{w}}x${{h}}@60" >/dev/null 2>&1
for i in 1 2 3 4 5 6 7 8 9 10; do
  [ "$(size)" = "${{w}}x${{h}}" ] && exit 0
  sleep 0.2
done
echo "screen $out is $(size), not ${{w}}x${{h}}"
exit 1
"#
    );
    let dir = crate::autostart::unit_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{id}.StandIn.sh"));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(script.as_str()) {
        std::fs::write(&path, &script)?;
    }
    crate::hostjob::run(
        &format!("{id}.StandIn.service"),
        "Homeport stand-in screen size (the monitor is off)",
        &format!("/bin/sh {} {w} {h}", path.display()),
        &["QT_QPA_PLATFORM=wayland"],
        std::time::Duration::from_secs(15),
    )
    .await
}

impl ScreenSession {
    /// `cursor_apart`: leave the mouse pointer out of the picture and send it
    /// separately, if KDE can.
    pub async fn start(paths: &Paths, cursor_apart: bool) -> Result<Self> {
        // The remembered permission is reused as it was given: one screen,
        // unless it was given for all of them.
        let all = paths.all_screens().exists();
        Self::start_with(paths, cursor_apart, all).await
    }

    /// Asks for permission again, for every screen if `all` (someone is at the PC).
    /// If it isn't allowed, the earlier permission stays as it was.
    pub async fn ask_again(paths: &Paths, all: bool) -> Result<Self> {
        let old_token = std::fs::read(paths.restore_token()).ok();
        let old_all = paths.all_screens().exists();
        let _ = std::fs::remove_file(paths.restore_token());
        let r = Self::start_with(paths, false, all).await;
        let keep_all = match &r {
            Ok(_) => all,
            Err(_) => {
                if let Some(t) = old_token {
                    let _ = write_private(&paths.restore_token(), &t);
                }
                old_all
            }
        };
        let saved = if keep_all {
            write_private(&paths.all_screens(), b"1")
        } else {
            let _ = std::fs::remove_file(paths.all_screens());
            Ok(())
        };
        if let Err(e) = saved {
            tracing::warn!("couldn't note that all screens are shared: {e:#}");
        }
        r
    }

    async fn start_with(paths: &Paths, cursor_apart: bool, all: bool) -> Result<Self> {
        let rd = RemoteDesktop::new()
            .await
            .context("KDE's remote desktop service isn't available")?;
        let sc = Screencast::new().await.context("KDE's screen sharing service isn't available")?;
        let token = std::fs::read_to_string(paths.restore_token()).ok();
        let token = token.as_deref().map(str::trim).filter(|t| !t.is_empty());

        // With every monitor off, KDE can make a stand-in screen (1920x1080)
        // that lasts as long as the session. The remembered permission covers
        // it; without one, KDE's question would open on a screen nobody sees.
        let stand_in = no_monitor();
        if stand_in {
            anyhow::ensure!(
                token.is_some(),
                "the monitor is off, and screen sharing hasn't been allowed yet (turn the monitor on and allow it once)"
            );
            tracing::info!("no monitor is on: asking KDE for a stand-in screen");
        }

        let session = rd.create_session(Default::default()).await?;
        // Whatever fails from here on, the session must end: KDE keeps a
        // stand-in screen for as long as its session lives.
        let started = async {

            rd.select_devices(
                &session,
                SelectDevicesOptions::default()
                    .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token),
            )
            .await
            .context("couldn't ask for keyboard and mouse access")?;

            let cursor_apart =
                cursor_apart && sc.available_cursor_modes().await.is_ok_and(|m| m.contains(CursorMode::METADATA));
            sc.select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(if cursor_apart { CursorMode::METADATA } else { CursorMode::EMBEDDED })
                    .set_sources(if stand_in { SourceType::VIRTUAL } else { SourceType::MONITOR })
                    .set_multiple(all && !stand_in),
            )
            .await
            .context("couldn't ask to share the screen")?;

            tracing::info!(
                restoring = token.is_some(),
                "asking KDE for screen and input access (a window may appear on the PC)"
            );
            let request = async { rd.start(&session, None, Default::default()).await?.response() };
            let resp = if stand_in {
                // If KDE forgot the permission, its question opens on the switched-off
                // monitor, where nobody can answer it: give up instead of waiting.
                match tokio::time::timeout(std::time::Duration::from_secs(20), request).await {
                    Ok(r) => r.context("screen sharing was not allowed on the PC")?,
                    Err(_) => {
                        anyhow::bail!(
                            "the PC asked for permission again, on the switched-off monitor. Turn the monitor on, then connect and choose Allow once"
                        );
                    }
                }
            } else {
                request.await.context("screen sharing was not allowed on the PC")?
            };

            if let Some(new_token) = resp.restore_token() {
                write_private(&paths.restore_token(), new_token.as_bytes())?;
            } else {
                tracing::warn!("KDE didn't return a restore token; it will ask again next time");
            }

            let devices = resp.devices();
            anyhow::ensure!(
                devices.contains(DeviceType::POINTER) && devices.contains(DeviceType::KEYBOARD),
                "keyboard and mouse access was not given on the PC"
            );
            let mut screens: Vec<Shared> = resp
                .streams()
                .iter()
                .map(|st| {
                    let (w, h) = st.size().unwrap_or((1920, 1080));
                    Shared {
                        node_id: st.pipe_wire_node_id(),
                        width: w.max(1) as u32,
                        height: h.max(1) as u32,
                        position: st.position().unwrap_or((0, 0)),
                    }
                })
                .collect();
            anyhow::ensure!(!screens.is_empty(), "no screen was shared");
            screens.sort_by_key(|s| (s.position.0, s.position.1));
            tracing::debug!(
                "KDE gave: devices {devices:?}; screens {:?}; stand-in {stand_in}",
                screens.iter().map(|s| (s.node_id, s.width, s.height, s.position)).collect::<Vec<_>>()
            );
            // Start on the main screen: the one at the desktop's top-left corner, else the first.
            let first = screens.iter().position(|s| s.position == (0, 0)).unwrap_or(0);
            if stand_in {
                // KDE makes it 1920x1080; match the monitor from last time instead.
                if let Some((w, h)) = remembered_size(paths)
                    && (w, h) != (screens[0].width, screens[0].height)
                {
                    match resize_stand_in(w, h).await {
                        Ok(()) => {
                            tracing::info!("stand-in screen set to {w}x{h}, like the monitor last time");
                            screens[0].width = w;
                            screens[0].height = h;
                        }
                        Err(e) => tracing::warn!("couldn't make the stand-in screen {w}x{h}: {e:#}"),
                    }
                }
            } else {
                let main = &screens[first];
                let _ = write_private(&paths.last_screen(), format!("{}x{}", main.width, main.height).as_bytes());
            }
            let fd = sc
                .open_pipe_wire_remote(&session, Default::default())
                .await
                .context("couldn't open the screen video connection")?;

            anyhow::Ok((screens, first, fd, cursor_apart))
        }
        .await;
        match started {
            Ok((screens, first, fd, cursor_apart)) => {
                Ok(Self { rd, session, screens, current: first.into(), pipewire_fd: Some(fd), cursor_apart, stand_in })
            }
            Err(e) => {
                let _ = session.close().await;
                Err(e)
            }
        }
    }

    /// The screen the picture shows.
    pub fn shown(&self) -> &Shared {
        let i = self.current.load(std::sync::atomic::Ordering::Relaxed);
        &self.screens[i.min(self.screens.len() - 1)]
    }

    pub fn current_index(&self) -> usize {
        self.current.load(std::sync::atomic::Ordering::Relaxed).min(self.screens.len() - 1)
    }

    /// Shows another screen; false if there is no such screen.
    pub fn choose(&self, i: usize) -> bool {
        if i >= self.screens.len() {
            return false;
        }
        self.current.store(i, std::sync::atomic::Ordering::Relaxed);
        true
    }

    pub async fn send(&self, ev: &InputEvent) -> Result<()> {
        let s = &self.session;
        match ev {
            InputEvent::PointerMove { dx, dy } => {
                self.rd
                    .notify_pointer_motion(s, *dx as f64, *dy as f64, NotifyPointerMotionOptions::default())
                    .await?
            }
            InputEvent::PointerTo { x, y } => {
                let shown = self.shown();
                let x = (x.clamp(0.0, 1.0) as f64) * shown.width as f64;
                let y = (y.clamp(0.0, 1.0) as f64) * shown.height as f64;
                self.rd
                    .notify_pointer_motion_absolute(
                        s,
                        shown.node_id,
                        x,
                        y,
                        NotifyPointerMotionAbsoluteOptions::default(),
                    )
                    .await?
            }
            InputEvent::Button { code, pressed } => {
                let button = || self.rd.notify_pointer_button(s, *code as i32, key_state(*pressed), NotifyPointerButtonOptions::default());
                if let Err(e) = button().await {
                    // After a restart KDE can refuse a click until the cursor has moved once; nudge it and try again.
                    self.rd.notify_pointer_motion(s, 0.0, 0.0, NotifyPointerMotionOptions::default()).await?;
                    match button().await {
                        Ok(()) => tracing::warn!("KDE refused a click ({e:#}); it went through after nudging the cursor"),
                        Err(e2) => {
                            tracing::warn!("KDE refused a click twice ({e:#}; then {e2:#})");
                            return Err(e2.into());
                        }
                    }
                }
            }
            InputEvent::Scroll { dx, dy } => {
                self.rd
                    .notify_pointer_axis(s, *dx as f64, *dy as f64, NotifyPointerAxisOptions::default())
                    .await?
            }
            InputEvent::Key { code, pressed } => {
                self.rd
                    .notify_keyboard_keycode(s, *code as i32, key_state(*pressed), NotifyKeyboardKeycodeOptions::default())
                    .await?
            }
            InputEvent::Text { text } => {
                for c in text.chars() {
                    let sym = keysym_for(c);
                    for pressed in [true, false] {
                        self.rd
                            .notify_keyboard_keysym(s, sym, key_state(pressed), NotifyKeyboardKeysymOptions::default())
                            .await?;
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn close(self) {
        let _ = self.session.close().await;
    }
}

fn key_state(pressed: bool) -> KeyState {
    if pressed { KeyState::Pressed } else { KeyState::Released }
}

/// X11 keysym for a typed character.
pub fn keysym_for(c: char) -> i32 {
    match c {
        '\n' | '\r' => 0xff0d, // Return
        '\t' => 0xff09,        // Tab
        '\u{8}' => 0xff08,     // BackSpace
        '\u{7f}' => 0xffff,    // Delete
        '\u{1b}' => 0xff1b,    // Escape
        c if (' '..='~').contains(&c) || ('\u{a0}'..='\u{ff}').contains(&c) => c as i32,
        c => 0x0100_0000 + c as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::keysym_for;

    #[test]
    fn keysyms() {
        assert_eq!(keysym_for('a'), 0x61);
        assert_eq!(keysym_for('é'), 0xe9);
        assert_eq!(keysym_for('\n'), 0xff0d);
        assert_eq!(keysym_for('Ж'), 0x0100_0416);
        assert_eq!(keysym_for('😀'), 0x0101_f600);
    }
}
