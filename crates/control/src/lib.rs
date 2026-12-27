//! The private channel between the Homeport background program and the
//! Homeport window/tray. A Unix socket in the user's runtime folder (only the
//! user can open it), one JSON request and one JSON reply per line.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub fn socket_path() -> PathBuf {
    // For tests that run a second copy next to the real one.
    if let Some(p) = std::env::var_os("HOMEPORT_CONTROL_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("homeport-{}", user_name())));
    match flatpak_id() {
        // Each Flatpak sandbox has its own runtime folder; this one is shared by all of the app's.
        Some(id) => base.join("app").join(id).join("control.sock"),
        None => base.join("homeport").join("control.sock"),
    }
}

/// The app id when Homeport runs as a Flatpak (it then starts at login through KDE,
/// not through a systemd service).
pub fn flatpak_id() -> Option<String> {
    std::env::var("FLATPAK_ID").ok().filter(|s| !s.is_empty())
}

/// The app id: names the window, the icons and (for KDE) the app asking to share the screen.
/// `app.homeport` for a normal install; the Flatpak's id when running as a Flatpak.
pub fn app_id() -> String {
    flatpak_id().unwrap_or_else(|| "app.homeport".into())
}

/// Where the "start at login" choice is kept when running as a Flatpak ("on" or "off").
pub fn autostart_file() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
    });
    config.join("homeport").join("autostart")
}

fn user_name() -> String {
    std::env::var("USER").unwrap_or_else(|_| "user".into())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Status,
    /// Opens a pairing offer and returns its code (for the QR).
    StartPairing,
    CancelPairing,
    Forget { id: String },
    Rename { id: String, name: String },
    SetSettings { settings: SettingsView },
    /// Ends the current session from the PC.
    Disconnect,
    /// Asks KDE for screen-sharing permission now, while someone is at the PC.
    /// `all_screens`: ask for every screen, so phones can switch between them.
    SetUpPermission {
        #[serde(default)]
        all_screens: bool,
    },
    /// Forgets the remembered permission (KDE will ask again).
    ResetPermission,
    /// Sends files to the connected phone. With no paths, KDE's file picker opens.
    SendFiles { paths: Vec<String> },
    /// Cancels a file transfer by its id. Replies ok also when it is already over.
    /// Added in 0.21.
    CancelTransfer { id: u64 },
    /// Restarts the background program (to run a newly installed version);
    /// refused while someone is connected. Added in 0.6.
    Restart,
    /// Stops the background program (the service is being stopped). Added in 0.6.
    Quit,
    /// The input method helper (`homeport-im`): a text box got (`true`) or lost (`false`)
    /// keyboard focus on this PC. Added in 0.11.
    TextFocus { active: bool },
    /// Look at KDE's virtual keyboard setting again (after `homeport textfocus on|off`). Added in 0.11.
    TextFocusRefresh,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Reply {
    Status(Box<Status>),
    Pairing {
        code: String,
        expires_in_secs: u64,
        /// The same offer as a short code to type on another PC or handheld (`K7Q-M2X-9PD`).
        #[serde(default)]
        short_code: String,
    },
    Ok,
    Error { message: String },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Status {
    pub version: String,
    pub pc_name: String,
    pub pc_id: String,
    pub settings: SettingsView,
    /// Phones allowed to connect.
    pub devices: Vec<Device>,
    pub session: Option<SessionView>,
    /// Open pairing offer, if any: seconds left.
    pub pairing_secs_left: Option<u64>,
    /// Name of the phone paired most recently, and when (unix seconds).
    pub last_paired: Option<(String, u64)>,
    /// KDE remembered the screen permission.
    pub permission_remembered: bool,
    /// Plain-words result of the last permission setup, if any.
    pub permission_message: Option<String>,
    pub network: NetworkView,
    /// Labels of video encoders that work, best first.
    pub encoders: Vec<String>,
    /// Recent events, newest last (plain words).
    pub log: Vec<LogLine>,
    /// Files being sent or received right now.
    #[serde(default)]
    pub transfers: Vec<TransferView>,
    /// Screens plugged into this PC.
    #[serde(default)]
    pub screens_connected: u32,
    /// The remembered permission covers all screens.
    #[serde(default)]
    pub all_screens: bool,
    /// Plain words about updating, e.g. "Updating…" (Flatpak only).
    #[serde(default)]
    pub update_status: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TransferView {
    pub id: u64,
    pub name: String,
    pub device_name: String,
    /// True when the phone is sending to the PC.
    pub incoming: bool,
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SettingsView {
    pub name: String,
    /// When off, phones can't connect (pairing still works).
    pub accept_connections: bool,
    pub use_relays: bool,
    pub notifications: bool,
    /// Upper limit on video bitrate, whatever the phone asks for.
    pub max_kbps: u32,
    /// Install new versions by themselves.
    #[serde(default = "yes")]
    pub auto_update: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub paired_at: u64,
    pub last_seen: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionView {
    pub device_id: String,
    pub device_name: String,
    pub since: u64,
    pub encoder: String,
    pub width: u32,
    pub height: u32,
    pub kbps: u32,
    pub fps: u32,
    /// "direct" or "relay", when known.
    pub path: String,
    pub rtt_ms: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NetworkView {
    /// The relay this PC is registered with, if any.
    pub relay: Option<String>,
    /// Addresses phones can reach directly.
    pub direct_addresses: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LogLine {
    pub at: u64,
    pub text: String,
}

/// Sends one request to the running background program.
pub fn call(req: &Request) -> anyhow::Result<Reply> {
    let mut s = UnixStream::connect(socket_path())
        .map_err(|_| anyhow::anyhow!("Homeport isn't running on this PC"))?;
    s.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    s.write_all(line.as_bytes())?;
    let mut reply = String::new();
    BufReader::new(&s).read_line(&mut reply)?;
    Ok(serde_json::from_str(&reply)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_as_json() {
        for r in [
            Request::Status,
            Request::Forget { id: "abc".into() },
            Request::SendFiles { paths: vec!["/home/deck/a b.jpg".into()] },
            Request::SetSettings { settings: SettingsView { name: "PC".into(), max_kbps: 9, ..Default::default() } },
        ] {
            let s = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<Request>(&s).unwrap(), r);
        }
        let reply = Reply::Pairing { code: "homeport1:x:y".into(), expires_in_secs: 600, short_code: "K7Q-M2X-9PD".into() };
        let s = serde_json::to_string(&reply).unwrap();
        assert!(s.contains("\"result\":\"pairing\""));
        assert_eq!(serde_json::from_str::<Reply>(&s).unwrap(), reply);
    }
}
