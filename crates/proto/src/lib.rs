//! Messages shared by the Homeport PC host and the phone app.
//!
//! Every message on a control stream is a little-endian `u32` length followed by
//! a postcard-encoded value. Video travels on its own one-way stream as
//! [`FrameHeader`] + payload, so a slow frame never delays input.

use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

// ------------------------------------------------------------- shared bits --
//
// Small helpers every crate needs; keeping them here means one copy each.

/// Locks a mutex, ignoring poisoning: a panic in one holder must not wedge
/// every later reader (the state inside is usually still fine).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Seconds since the epoch (0 if the clock is before it).
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A name from another device, made safe to show and store: one line, no
/// tabs or control characters, at most 40 characters.
pub fn clean_device_name(s: &str) -> String {
    // Invisible formatting marks (text direction, zero-width) are dropped.
    let invisible = |c: char| matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}');
    let n: String = s.chars().filter(|c| !invisible(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    let n: String = n.chars().take(40).collect();
    if n.is_empty() { "Phone".into() } else { n }
}

/// QUIC protocol name for a normal remote-control session.
pub const ALPN_SESSION: &[u8] = b"homeport/session/1";
/// QUIC protocol name for first-time pairing.
pub const ALPN_PAIR: &[u8] = b"homeport/pair/1";
/// QUIC protocol name for sending files to the PC without a remote-control
/// session (the phone's Share menu).
pub const ALPN_FILES: &[u8] = b"homeport/files/1";
/// QUIC protocol name for asking a wake helper (a TV or other always-on device
/// at home) to wake a sleeping PC. See [`WakeRequest`].
pub const ALPN_WAKE: &[u8] = b"homeport/wake/1";
/// QUIC protocol name for PC actions: buttons the PC's owner set up on the PC
/// (for example "AI mode" and "Game mode"), run without a remote-control
/// session. See [`ActionRequest`].
pub const ALPN_ACTIONS: &[u8] = b"homeport/actions/1";
/// QUIC protocol name for the phone fetching files on a connection of its own,
/// apart from the remote-control session, so a file goes on when the session
/// ends. The PC opens each waiting file on a new two-way stream here. See
/// [`HostMsg::FilesWaiting`] and [`caps::FETCH`].
pub const ALPN_FETCH: &[u8] = b"homeport/fetch/1";

/// Largest control message accepted. Video does not use this path.
pub const MAX_CONTROL_MSG: u32 = 64 * 1024;
/// Largest single encoded video frame accepted.
pub const MAX_FRAME: u32 = 16 * 1024 * 1024;

/// Largest clipboard text sent either way (it travels as a control message).
pub const MAX_CLIPBOARD: usize = 60 * 1024;

/// Bytes in a one-time pairing secret.
pub const PAIR_SECRET_LEN: usize = 32;

// ---------------------------------------------------------------- pairing --

/// What the QR code on the PC (or on a wake helper) holds: who it is and a
/// one-time secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingCode {
    /// The PC's (or helper's) public key (iroh endpoint id), as text.
    pub host_id: String,
    pub secret: [u8; PAIR_SECRET_LEN],
    /// The code is from a wake helper, not a PC. Older phones don't know this
    /// prefix and say it isn't a Homeport code, rather than pairing it as a PC.
    pub helper: bool,
}

impl PairingCode {
    const PREFIX: &'static str = "homeport1:";
    const HELPER_PREFIX: &'static str = "homeportwake1:";

    pub fn encode(&self) -> String {
        format!(
            "{}{}:{}",
            if self.helper { Self::HELPER_PREFIX } else { Self::PREFIX },
            self.host_id,
            data_encoding::BASE32_NOPAD.encode(&self.secret)
        )
    }

    pub fn decode(s: &str) -> anyhow::Result<Self> {
        let s = s.trim();
        let (rest, helper) = if let Some(r) = s.strip_prefix(Self::PREFIX) {
            (r, false)
        } else if let Some(r) = s.strip_prefix(Self::HELPER_PREFIX) {
            (r, true)
        } else {
            anyhow::bail!("not a Homeport pairing code")
        };
        let (host_id, secret) = rest
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("pairing code is incomplete"))?;
        if host_id.is_empty() {
            anyhow::bail!("pairing code has no PC id");
        }
        let bytes = data_encoding::BASE32_NOPAD
            .decode(secret.to_ascii_uppercase().as_bytes())
            .map_err(|_| anyhow::anyhow!("pairing code secret is damaged"))?;
        let secret: [u8; PAIR_SECRET_LEN] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("pairing code secret has the wrong length"))?;
        Ok(Self { host_id: host_id.to_string(), secret, helper })
    }
}

/// Finding Homeport PCs on the home network (to pair a PC or handheld): a
/// device broadcasts [`DISCOVER_ASK`] to UDP [`DISCOVERY_PORT`]; each PC
/// answers with [`discover_reply`]. Only the PC's public id and name are told;
/// connecting still needs pairing.
pub const DISCOVERY_PORT: u16 = 47321;
pub const DISCOVER_ASK: &[u8] = b"HOMEPORT-FIND-1";
const DISCOVER_HERE: &str = "HOMEPORT-HERE-1";
/// A wake helper's answer (0.6). Older devices don't know it and skip it.
const DISCOVER_HELPER: &str = "HOMEPORT-HELPER-1";

pub fn discover_reply(host_id: &str, name: &str) -> Vec<u8> {
    let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    format!("{DISCOVER_HERE}\n{host_id}\n{name}").into_bytes()
}

/// A wake helper's answer to [`DISCOVER_ASK`].
pub fn discover_reply_helper(helper_id: &str, name: &str) -> Vec<u8> {
    let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    format!("{DISCOVER_HELPER}\n{helper_id}\n{name}").into_bytes()
}

/// Reads a PC's answer: (PC id, name).
pub fn parse_discover_reply(d: &[u8]) -> Option<(String, String)> {
    match parse_discover_any(d)? {
        (id, name, false) => Some((id, name)),
        _ => None,
    }
}

/// Reads any answer: (id, name, is a wake helper).
pub fn parse_discover_any(d: &[u8]) -> Option<(String, String, bool)> {
    let s = std::str::from_utf8(d).ok()?;
    let mut it = s.splitn(3, '\n');
    let helper = match it.next()? {
        DISCOVER_HERE => false,
        DISCOVER_HELPER => true,
        _ => return None,
    };
    let id = it.next()?.trim();
    let name = it.next().unwrap_or("").trim();
    let fallback = if helper { "Wake helper" } else { "PC" };
    (!id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| (id.to_string(), if name.is_empty() { fallback.into() } else { name.to_string() }, helper))
}

/// Short pairing codes, typed by hand on a device without a camera (a PC or a
/// handheld pairing with another PC): 9 letters and digits, shown as
/// `K7Q-M2X-9PD`. The pairing secret is derived from the code, so the QR code
/// for phones and the short code work for the same offer. With the PC's
/// limits (one code at a time, 10 minutes, a pause after each wrong try) 45
/// bits are far beyond guessing.
pub mod devlog;

pub mod short_code {
    /// Crockford's base 32: no I, L, O or U, so nothing is easily misread.
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    pub const LEN: usize = 9;

    /// A code from random bytes (one per character).
    pub fn from_random(bytes: &[u8; LEN]) -> String {
        bytes.iter().map(|b| ALPHABET[(b & 31) as usize] as char).collect()
    }

    /// Reads what someone typed: any case, spaces or dashes, and the
    /// look-alikes O→0 and I/L→1. None if it isn't a whole code.
    pub fn normalize(s: &str) -> Option<String> {
        let mut out = String::new();
        for c in s.chars() {
            let c = match c.to_ascii_uppercase() {
                ' ' | '-' | '_' => continue,
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            if !ALPHABET.contains(&(c as u8)) || !c.is_ascii() {
                return None;
            }
            out.push(c);
        }
        (out.len() == LEN).then_some(out)
    }

    /// `K7QM2X9PD` → `K7Q-M2X-9PD`.
    pub fn display(code: &str) -> String {
        let c: Vec<char> = code.chars().collect();
        c.chunks(3).map(|g| g.iter().collect::<String>()).collect::<Vec<_>>().join("-")
    }

    /// The pairing secret for a (normalized) code.
    pub fn secret(code: &str) -> [u8; super::PAIR_SECRET_LEN] {
        *blake3::hash(format!("homeport short code 1:{code}").as_bytes()).as_bytes()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairRequest {
    pub secret: [u8; PAIR_SECRET_LEN],
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PairResponse {
    Accepted { host_name: String },
    Refused { reason: String },
}

// ---------------------------------------------------------------- session --

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
}

/// Phone → PC.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ClientMsg {
    Hello {
        device_name: String,
        /// Codecs the phone can decode in hardware, best first.
        codecs: Vec<Codec>,
        /// Upper bound the phone wants for the picture; the PC scales down to fit.
        max_width: u32,
        max_height: u32,
        bitrate_kbps: u32,
        fps: u32,
        /// The phone draws the mouse pointer itself from [`HostMsg::Cursor`] and
        /// [`HostMsg::CursorShape`], so the PC leaves it out of the picture.
        /// Added in 0.4: older phones don't send it (see [`decode_client_msg`]),
        /// and older PCs ignore it.
        draws_cursor: bool,
        /// The phone plays the PC's sound ([`HostMsg::AudioStart`], then audio
        /// datagrams, see [`audio_datagram`]). Added in 0.5.
        audio: bool,
        /// What else the phone understands, as [`caps`] bits, so later additions
        /// need no new hello. Added in 0.5.
        caps: u32,
    },
    Input(InputEvent),
    /// Ask for a new picture setting (quality slider).
    SetQuality { bitrate_kbps: u32, fps: u32 },
    /// The decoder lost track (e.g. app resumed); restart with a full picture.
    RequestKeyframe,
    Ping { client_time_us: u64 },
    /// Clipboard text copied on the phone.
    Clipboard { text: String },
    Bye,
    /// A shortcut from the menu (see [`Shortcut`]). Only sent to PCs that list
    /// it in [`HostMsg::Features`]. Added in 0.6.
    Shortcut(Shortcut),
    /// A controller's state changed (`pad`: which one, 0–3). The PC shows it to
    /// games as a controller of its own. Only sent to PCs with
    /// [`features::GAMEPADS`]. Added in 0.6.
    Gamepad { pad: u8, state: PadState },
    /// That controller was unplugged.
    GamepadGone { pad: u8 },
    /// Show another of the PC's screens (an index into [`HostMsg::Screens`]).
    /// Only sent to PCs with [`features::SCREENS`]. Added in 0.6.
    ChooseScreen { index: u32 },
    /// Start passing the phone's microphone to the PC (Opus packets follow as
    /// [`DATAGRAM_MIC`] datagrams). Only sent to PCs with [`features::MIC`]. Added in 0.16.
    MicStart { sample_rate: u32, channels: u8 },
    /// Stop passing the phone's microphone to the PC. Added in 0.16.
    MicStop,
}

/// Shortcuts the phone or another PC can ask for from a menu, for keys that are
/// hard to press there. The PC presses what its desktop (or Game Mode) uses.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Shortcut {
    /// Alt+Tab.
    SwitchWindow,
    /// Alt+F4.
    CloseWindow,
    /// The app launcher (the Super key).
    AppMenu,
    /// The desktop's task manager.
    TaskManager,
    /// Lock the screen.
    Lock,
    /// Take a screenshot.
    Screenshot,
    /// Game Mode: the Steam menu (the Steam button).
    SteamMenu,
    /// Game Mode: the quick access menu (the ··· button).
    QuickMenu,
    /// Show the desktop.
    ShowDesktop,
}

impl Shortcut {
    pub const ALL: [Shortcut; 9] = [
        Self::SwitchWindow,
        Self::CloseWindow,
        Self::AppMenu,
        Self::TaskManager,
        Self::Lock,
        Self::Screenshot,
        Self::SteamMenu,
        Self::QuickMenu,
        Self::ShowDesktop,
    ];

    /// What a menu calls it.
    pub fn label(self) -> &'static str {
        match self {
            Self::SwitchWindow => "Switch window",
            Self::CloseWindow => "Close window",
            Self::AppMenu => "App menu",
            Self::TaskManager => "Task manager",
            Self::Lock => "Lock screen",
            Self::Screenshot => "Screenshot",
            Self::SteamMenu => "Steam menu",
            Self::QuickMenu => "Quick menu",
            Self::ShowDesktop => "Show desktop",
        }
    }

    /// A stable number for the phone app (its place in [`Shortcut::ALL`]).
    pub fn number(self) -> u8 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u8
    }

    pub fn from_number(n: u8) -> Option<Self> {
        Self::ALL.get(n as usize).copied()
    }
}

/// One controller's state. Buttons are [`pad`] bits; sticks go from -32768
/// to 32767 with up and left negative; triggers from 0 to 255.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PadState {
    pub buttons: u32,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub lt: u8,
    pub rt: u8,
}

/// Bits of [`PadState::buttons`] (Xbox names; A is the bottom face button).
pub mod pad {
    pub const A: u32 = 1;
    pub const B: u32 = 1 << 1;
    pub const X: u32 = 1 << 2;
    pub const Y: u32 = 1 << 3;
    pub const LB: u32 = 1 << 4;
    pub const RB: u32 = 1 << 5;
    pub const BACK: u32 = 1 << 6;
    pub const START: u32 = 1 << 7;
    pub const GUIDE: u32 = 1 << 8;
    pub const LS: u32 = 1 << 9;
    pub const RS: u32 = 1 << 10;
    pub const UP: u32 = 1 << 11;
    pub const DOWN: u32 = 1 << 12;
    pub const LEFT: u32 = 1 << 13;
    pub const RIGHT: u32 = 1 << 14;
    /// Most controllers at once.
    pub const MAX_PADS: u8 = 4;
}

/// evdev codes for a controller's face, shoulder and stick buttons (the
/// Xbox-style layout most pads report), shared by the PC host and the viewer.
pub mod evdev {
    pub const SOUTH: u16 = 0x130; // BTN_SOUTH (A)
    pub const EAST: u16 = 0x131; // BTN_EAST (B)
    pub const X: u16 = 0x133;
    pub const Y: u16 = 0x134;
    pub const TL: u16 = 0x136;
    pub const TR: u16 = 0x137;
    pub const SELECT: u16 = 0x13a;
    pub const START: u16 = 0x13b;
    pub const MODE: u16 = 0x13c;
    pub const THUMBL: u16 = 0x13d;
    pub const THUMBR: u16 = 0x13e;
}

/// What a PC can do beyond 0.5, told to phones that set [`caps::HOST_FEATURES`].
pub mod features {
    /// The PC takes [`super::ClientMsg::Gamepad`].
    pub const GAMEPADS: u32 = 1;
    /// The PC takes [`super::ClientMsg::ChooseScreen`] (it has more than one screen to show).
    pub const SCREENS: u32 = 2;
    /// The PC sends [`super::HostMsg::TextFocus`] (to phones with [`super::caps::TEXT_FOCUS`]). Added in 0.11.
    pub const TEXT_FOCUS: u32 = 4;
    /// The PC takes [`super::ClientMsg::MicStart`], [`super::ClientMsg::MicStop`] and [`super::DATAGRAM_MIC`]. Added in 0.16.
    pub const MIC: u32 = 8;
}

/// One of the PC's screens.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

/// PC → phone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum HostMsg {
    Welcome { host_name: String },
    /// A video stream with this format starts on the next video stream the PC opens.
    VideoFormat { codec: Codec, width: u32, height: u32, fps: u32 },
    Pong { client_time_us: u64 },
    Clipboard { text: String },
    /// Something the user should see (plain words).
    Notice { text: String },
    Bye { reason: String },
    /// Where the mouse pointer's tip is, as a fraction of the picture (0–1).
    /// Sent only to phones that draw the pointer, whenever it moves.
    Cursor { x: f32, y: f32, visible: bool },
    /// What the mouse pointer looks like: `width`×`height` RGBA pixels (not
    /// premultiplied), tip at (`hot_x`, `hot_y`). The pointer is drawn at
    /// `width / screen_width` of the picture's width.
    CursorShape {
        width: u16,
        height: u16,
        hot_x: u16,
        hot_y: u16,
        screen_width: u32,
        screen_height: u32,
        rgba: Vec<u8>,
    },
    /// The PC's sound starts: Opus packets of [`AUDIO_FRAME_MS`] each arrive as
    /// QUIC datagrams (see [`audio_datagram`]). Sent only to phones that asked.
    AudioStart { sample_rate: u32, channels: u8 },
    /// The network cards of the PC that can wake it (Wake-on-LAN), wired ones
    /// first. Sent once per session to phones with [`caps::WAKE_INFO`].
    WakeInfo { macs: Vec<[u8; 6]> },
    /// What this PC can do (sent right after [`HostMsg::Welcome`] to phones
    /// with [`caps::HOST_FEATURES`]): [`features`] bits, the shortcuts it
    /// knows right now (by [`Shortcut::number`], so later shortcuts don't
    /// trouble older phones: unknown numbers are skipped), and whether it is
    /// in Game Mode. Added in 0.6.
    ///
    /// This message and [`HostMsg::Screens`] never change shape: more needs a
    /// new message (which older phones skip) or a new [`features`] bit.
    Features { bits: u32, shortcuts: Vec<u8>, game_mode: bool },
    /// The screens the PC can show and which one is showing (sent to phones
    /// with [`caps::HOST_FEATURES`] when there is more than one). Added in 0.6.
    Screens { screens: Vec<ScreenInfo>, current: u32 },
    /// A text box on the PC got (`active`) or lost keyboard focus, so the phone
    /// can open or close its keyboard. Sent only to phones with
    /// [`caps::TEXT_FOCUS`], when the PC lists [`features::TEXT_FOCUS`]: once
    /// right after [`HostMsg::Features`] (the current state) and then on every
    /// change. Added in 0.11.
    TextFocus { active: bool },
    /// Whether the PC's clipboard works right now (KDE's clipboard service is
    /// running and accepts text). Sent only to phones with
    /// [`caps::CLIPBOARD_STATE`]: once right after [`HostMsg::Features`] at
    /// connect and then on every change. Added in 0.21.
    ClipboardState { on: bool },
    /// How many files wait on the PC for a phone that fetches them itself
    /// ([`caps::FETCH`]), sent over the session when the count changes. The
    /// phone then opens [`ALPN_FETCH`] to collect them. Added in 0.21.
    FilesWaiting { count: u32 },
}

/// Bits of [`ClientMsg::Hello`]'s `caps`.
pub mod caps {
    /// The phone takes [`super::HostMsg::WakeInfo`].
    pub const WAKE_INFO: u32 = 1;
    /// While the PC's sound plays on the phone, mute the PC's own speakers.
    pub const MUTE_PC_SPEAKERS: u32 = 2;
    /// The phone takes [`super::HostMsg::Features`] and [`super::HostMsg::Screens`]. Added in 0.6.
    pub const HOST_FEATURES: u32 = 4;
    /// The phone takes [`super::HostMsg::TextFocus`]. Added in 0.11.
    pub const TEXT_FOCUS: u32 = 8;
    /// The phone takes [`super::HostMsg::ClipboardState`]. Added in 0.21.
    pub const CLIPBOARD_STATE: u32 = 16;
    /// The phone fetches files itself on [`super::ALPN_FETCH`], so the PC keeps
    /// them in a waiting list instead of sending them over the session. Added in 0.21.
    pub const FETCH: u32 = 32;
}

/// Length of the sound in each audio datagram.
pub const AUDIO_FRAME_MS: u32 = 10;
/// First byte of an audio datagram (PC speakers -> phone).
pub const DATAGRAM_AUDIO: u8 = 1;
/// First byte of a microphone datagram (phone mic -> PC). Added in 0.16.
pub const DATAGRAM_MIC: u8 = 2;

/// One sound datagram: a kind byte ([`DATAGRAM_AUDIO`] or [`DATAGRAM_MIC`]),
/// the capture time in us (u64, little endian, the PC's clock like video
/// frames), then one Opus packet.
pub fn datagram(kind: u8, pts_us: u64, opus: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(9 + opus.len());
    v.push(kind);
    v.extend_from_slice(&pts_us.to_le_bytes());
    v.extend_from_slice(opus);
    v
}

/// Reads a sound datagram: (capture time in us, Opus packet). `kind` must be
/// [`DATAGRAM_AUDIO`] or [`DATAGRAM_MIC`].
pub fn parse_datagram(d: &[u8], kind: u8) -> Option<(u64, &[u8])> {
    if d.len() < 9 || d[0] != kind {
        return None;
    }
    Some((u64::from_le_bytes(d[1..9].try_into().ok()?), &d[9..]))
}

/// One audio datagram: [`DATAGRAM_AUDIO`], the capture time in us, one Opus packet.
pub fn audio_datagram(pts_us: u64, opus: &[u8]) -> Vec<u8> {
    datagram(DATAGRAM_AUDIO, pts_us, opus)
}

/// Reads an audio datagram: (capture time in us, Opus packet).
pub fn parse_audio_datagram(d: &[u8]) -> Option<(u64, &[u8])> {
    parse_datagram(d, DATAGRAM_AUDIO)
}

/// One microphone datagram: [`DATAGRAM_MIC`], the capture time in us, one Opus packet.
pub fn mic_datagram(pts_us: u64, opus: &[u8]) -> Vec<u8> {
    datagram(DATAGRAM_MIC, pts_us, opus)
}

/// Reads a microphone datagram: (capture time in us, Opus packet).
pub fn parse_mic_datagram(d: &[u8]) -> Option<(u64, &[u8])> {
    parse_datagram(d, DATAGRAM_MIC)
}

/// The hello from phones before 0.4, which had no `draws_cursor`.
#[derive(Deserialize)]
enum Hello03 {
    Hello { device_name: String, codecs: Vec<Codec>, max_width: u32, max_height: u32, bitrate_kbps: u32, fps: u32 },
}

/// The hello from 0.4 phones, which had no `audio`.
#[derive(Deserialize)]
enum Hello04 {
    Hello {
        device_name: String,
        codecs: Vec<Codec>,
        max_width: u32,
        max_height: u32,
        bitrate_kbps: u32,
        fps: u32,
        draws_cursor: bool,
    },
}

/// Decodes a message from the phone, including the shorter hellos of older phones.
pub fn decode_client_msg(buf: &[u8]) -> anyhow::Result<ClientMsg> {
    let e = match postcard::from_bytes(buf) {
        Ok(m) => return Ok(m),
        Err(e) => e,
    };
    // Old phones sent shorter hellos without `draws_cursor`; fill it in as false.
    if let Ok(Hello04::Hello { device_name, codecs, max_width, max_height, bitrate_kbps, fps, draws_cursor }) =
        postcard::from_bytes(buf)
    {
        return Ok(hello(device_name, codecs, max_width, max_height, bitrate_kbps, fps, draws_cursor));
    }
    if let Ok(Hello03::Hello { device_name, codecs, max_width, max_height, bitrate_kbps, fps }) = postcard::from_bytes(buf) {
        return Ok(hello(device_name, codecs, max_width, max_height, bitrate_kbps, fps, false));
    }
    Err(e.into())
}

fn hello(
    device_name: String,
    codecs: Vec<Codec>,
    max_width: u32,
    max_height: u32,
    bitrate_kbps: u32,
    fps: u32,
    draws_cursor: bool,
) -> ClientMsg {
    ClientMsg::Hello {
        device_name,
        codecs,
        max_width,
        max_height,
        bitrate_kbps,
        fps,
        draws_cursor,
        audio: false,
        caps: 0,
    }
}

// ------------------------------------------------------------------- wake --
//
// A wake helper is an always-on device at home (a TV running the Homeport Wake
// Helper app). A paired phone opens a two-way stream on [`ALPN_WAKE`], writes
// one [`WakeRequest`] and reads one [`WakeReply`]; it may repeat that on new
// streams of the same connection.

/// Most network cards accepted in one wake request.
pub const MAX_WAKE_MACS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum WakeRequest {
    /// Send Wake-on-LAN packets for these network cards on the home network.
    Wake { pc_name: String, macs: Vec<[u8; 6]> },
    /// How the helper is doing (for the phone's settings and for diagnosis).
    Status,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum WakeReply {
    /// The packets went out (`packets` UDP packets in all).
    Sent { helper_name: String, packets: u32 },
    Status(HelperStatus),
    Refused { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HelperStatus {
    pub name: String,
    /// The helper app's version.
    pub version: String,
    /// Seconds since the helper started listening.
    pub up_secs: u64,
    pub wakes: u32,
    /// Recent events, newest last: (Unix time, plain-words text).
    pub log: Vec<(u64, String)>,
}

/// The Wake-on-LAN "magic packet" for one network card: six 0xFF bytes, then
/// the card's address sixteen times.
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for i in 0..16 {
        p[6 + i * 6..12 + i * 6].copy_from_slice(&mac);
    }
    p
}

/// A network card address that can be woken: not all zeros, not broadcast or
/// multicast (lowest bit of the first byte).
pub fn wakeable_mac(mac: &[u8; 6]) -> bool {
    *mac != [0; 6] && mac[0] & 1 == 0
}

/// "aa:bb:cc:dd:ee:ff".
pub fn mac_to_string(mac: &[u8; 6]) -> String {
    mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// Reads "aa:bb:cc:dd:ee:ff" (or with dashes).
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = s.trim().split([':', '-']).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut mac = [0u8; 6];
    for (m, p) in mac.iter_mut().zip(parts) {
        if p.len() != 2 {
            return None;
        }
        *m = u8::from_str_radix(p, 16).ok()?;
    }
    Some(mac)
}

// ---------------------------------------------------------------- actions --
//
// PC actions are set up on the PC only (a file the phone can't change), so a
// phone can run what the PC's owner listed and nothing else. A paired phone
// opens a two-way stream on [`ALPN_ACTIONS`], writes one [`ActionRequest`] and
// reads one [`ActionReply`]; it may repeat that on new streams.

/// Most actions a PC offers.
pub const MAX_ACTIONS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PcAction {
    /// Short stable name, used to ask for it ("ai-mode").
    pub id: String,
    /// What the button says ("AI mode").
    pub label: String,
    /// For one of a set of modes (AI mode / Game mode): whether the PC is in it now.
    /// `None` for a plain action.
    #[serde(default)]
    pub active: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ActionRequest {
    /// Which actions this PC offers.
    List,
    /// Run one, by its id.
    Run { id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ActionReply {
    List(Vec<PcAction>),
    /// It ran and finished; `text` says so in plain words.
    Done {
        text: String,
    },
    Refused {
        reason: String,
    },
}

// ------------------------------------------------------------------ files --
//
// Each file travels on its own two-way stream, opened by the sender:
// sender → receiver: a [`FileOffer`], then exactly `size` bytes, then the end
// of the stream; receiver → sender: one [`FileReply`] once the file is stored.

/// Why a file didn't make it, in the words both sides use: cancelled on the phone,
/// cancelled on the PC, or the connection broke. Anything else is said as it is.
pub const CANCELLED: &str = "Cancelled";
pub const CANCELLED_ON_PC: &str = "Cancelled on the PC";
pub const LOST: &str = "the connection was lost";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileOffer {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum FileReply {
    /// Stored under this name (it may differ if the name was taken).
    Saved { name: String },
    Refused { reason: String },
}

/// Makes a received file name safe to save: no folders, no hidden or empty
/// names, no control characters, at most 120 characters (keeping the extension).
pub fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut n: String = base.chars().filter(|c| !c.is_control()).collect();
    n = n.trim().trim_start_matches('.').trim().to_string();
    if n.is_empty() {
        return "file".into();
    }
    if n.chars().count() > 120 {
        let (stem, ext) = match n.rfind('.') {
            Some(i) if n.len() - i <= 16 => (n[..i].to_string(), n[i..].to_string()),
            _ => (n.clone(), String::new()),
        };
        let keep = 120 - ext.chars().count();
        n = stem.chars().take(keep).collect::<String>() + &ext;
    }
    n
}

/// Copies exactly `len` bytes, calling `progress` with the running total.
pub async fn copy_exact<R, W, F>(r: &mut R, w: &mut W, len: u64, mut progress: F) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    F: FnMut(u64),
{
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    while done < len {
        let want = (len - done).min(buf.len() as u64) as usize;
        let n = r.read(&mut buf[..want]).await?;
        anyhow::ensure!(n > 0, "the file ended early");
        w.write_all(&buf[..n]).await?;
        done += n as u64;
        progress(done);
    }
    w.flush().await?;
    Ok(())
}

/// Sends one file on a fresh stream (offer, bytes, then waits for the reply).
/// `finish` ends the sending side once all bytes are written.
/// Returns the name the other side saved it under. The error is why not, in words;
/// [`LOST`] when the other side is gone.
pub async fn send_file<S, R, D, F, E>(
    send: &mut S,
    recv: &mut R,
    finish: E,
    name: &str,
    size: u64,
    data: &mut D,
    progress: F,
) -> anyhow::Result<String>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    D: AsyncRead + Unpin,
    F: FnMut(u64),
    E: FnOnce(&mut S) -> anyhow::Result<()>,
{
    let sent = async {
        write_msg(send, &FileOffer { name: name.to_string(), size }).await?;
        copy_exact(data, send, size, progress).await?;
        finish(send)
    }
    .await;
    // The reply explains a refusal or a cancel even when sending was cut short.
    let wait = if sent.is_ok() { 600 } else { 3 };
    let reply = tokio::time::timeout(std::time::Duration::from_secs(wait), read_msg::<_, FileReply>(recv)).await;
    match (reply, sent) {
        (Ok(Ok(Some(FileReply::Refused { reason }))), _) => anyhow::bail!(reason),
        (Ok(Ok(Some(FileReply::Saved { name }))), Ok(())) => Ok(name),
        // The file itself was the trouble (it got shorter, say), not the stream.
        (_, Err(e)) if stream_error(&e).is_none() => Err(e),
        _ => anyhow::bail!(LOST),
    }
}

/// The error of a network stream, if that is what stopped a file.
fn stream_error(e: &anyhow::Error) -> Option<std::io::ErrorKind> {
    use std::io::ErrorKind::{ConnectionReset, NotConnected};
    e.downcast_ref::<std::io::Error>().map(|e| e.kind()).filter(|k| matches!(k, ConnectionReset | NotConnected))
}

/// Why storing a file stopped, in words. A sender resets its stream only to cancel:
/// `cancelled` is what to call that here ([`CANCELLED`] or [`CANCELLED_ON_PC`]).
pub fn why_stopped(e: anyhow::Error, cancelled: &str) -> String {
    match stream_error(&e) {
        Some(std::io::ErrorKind::ConnectionReset) => cancelled.into(),
        Some(_) => LOST.into(),
        None => format!("{e:#}"),
    }
}

/// What the side that stores a file tells the sender when it didn't.
pub fn refusal(here: &str, why: &str) -> String {
    if why.starts_with(CANCELLED) { why.into() } else { format!("the {here} couldn't save it: {why}") }
}

/// Ends when this file's id is called out: somebody cancelled it.
pub async fn cancelled<T: Clone + PartialEq>(mut calls: tokio::sync::broadcast::Receiver<T>, id: T) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match calls.recv().await {
            Ok(i) if i == id => return,
            Err(RecvError::Closed) => std::future::pending().await,
            _ => {}
        }
    }
}

/// Mouse buttons use Linux evdev codes so the PC can pass them straight through.
pub mod button {
    pub const LEFT: u32 = 0x110;
    pub const RIGHT: u32 = 0x111;
    pub const MIDDLE: u32 = 0x112;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum InputEvent {
    /// Trackpad-style movement in PC screen pixels.
    PointerMove { dx: f32, dy: f32 },
    /// Touch-style position, 0.0–1.0 across the shared screen.
    PointerTo { x: f32, y: f32 },
    Button { code: u32, pressed: bool },
    /// Smooth scroll in PC pixels (positive dy = content moves up = scroll down).
    Scroll { dx: f32, dy: f32 },
    /// A key by Linux evdev code (special keys bar, hardware keyboards).
    Key { code: u32, pressed: bool },
    /// Text typed on the phone keyboard; the PC types it character by character.
    Text { text: String },
}

/// Header in front of each video frame on the video stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub len: u32,
    pub pts_us: u64,
    pub keyframe: bool,
}

impl FrameHeader {
    pub const SIZE: usize = 13;

    pub fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut b = [0u8; Self::SIZE];
        b[0..4].copy_from_slice(&self.len.to_le_bytes());
        b[4..12].copy_from_slice(&self.pts_us.to_le_bytes());
        b[12] = self.keyframe as u8;
        b
    }

    pub fn from_bytes(b: &[u8; Self::SIZE]) -> Self {
        Self {
            len: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            pts_us: u64::from_le_bytes(b[4..12].try_into().unwrap()),
            keyframe: b[12] != 0,
        }
    }
}

// ---------------------------------------------------------------- framing --

pub async fn write_msg<W, T>(w: &mut W, msg: &T) -> anyhow::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = postcard::to_stdvec(msg)?;
    let len = u32::try_from(bytes.len())?;
    anyhow::ensure!(len <= MAX_CONTROL_MSG, "message too large");
    let mut buf = Vec::with_capacity(4 + bytes.len());
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&bytes);
    w.write_all(&buf).await?;
    Ok(())
}

/// Reads one message. `Ok(None)` means the other side closed the stream cleanly.
pub async fn read_msg<R, T>(r: &mut R) -> anyhow::Result<Option<T>>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    match read_raw(r).await? {
        Some(buf) => Ok(Some(postcard::from_bytes(&buf)?)),
        None => Ok(None),
    }
}

/// Reads one message from the phone (see [`decode_client_msg`]).
pub async fn read_client_msg<R: AsyncRead + Unpin>(r: &mut R) -> anyhow::Result<Option<ClientMsg>> {
    match read_raw(r).await? {
        Some(buf) => Ok(Some(decode_client_msg(&buf)?)),
        None => Ok(None),
    }
}

/// A message that arrived whole but couldn't be read: it is from a newer
/// version. The stream itself is fine, so it can be skipped.
#[derive(Debug)]
pub struct UnknownMsg;

impl std::fmt::Display for UnknownMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a message from a newer version")
    }
}

impl std::error::Error for UnknownMsg {}

/// Like [`read_msg`], but a whole message that can't be read gives
/// `Err(UnknownMsg)` (check with `e.is::<UnknownMsg>()`), so newer messages
/// can be skipped instead of ending the session.
pub async fn read_msg_lenient<R, T>(r: &mut R) -> anyhow::Result<Option<T>>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    match read_raw(r).await? {
        Some(buf) => postcard::from_bytes(&buf).map(Some).map_err(|_| UnknownMsg.into()),
        None => Ok(None),
    }
}

/// [`read_client_msg`] that skips over messages from newer phones the same way.
pub async fn read_client_msg_lenient<R: AsyncRead + Unpin>(r: &mut R) -> anyhow::Result<Option<ClientMsg>> {
    match read_raw(r).await? {
        Some(buf) => decode_client_msg(&buf).map(Some).map_err(|_| UnknownMsg.into()),
        None => Ok(None),
    }
}

/// Reads one message's bytes.
async fn read_raw<R: AsyncRead + Unpin>(r: &mut R) -> anyhow::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len);
    anyhow::ensure!(len <= MAX_CONTROL_MSG, "message too large ({len} bytes)");
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    pts_us: u64,
    keyframe: bool,
    data: &[u8],
) -> anyhow::Result<()> {
    let len = u32::try_from(data.len())?;
    anyhow::ensure!(len <= MAX_FRAME, "frame too large");
    w.write_all(&FrameHeader { len, pts_us, keyframe }.to_bytes()).await?;
    w.write_all(data).await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
) -> anyhow::Result<Option<(FrameHeader, Vec<u8>)>> {
    let mut hb = [0u8; FrameHeader::SIZE];
    match r.read_exact(&mut hb).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let h = FrameHeader::from_bytes(&hb);
    anyhow::ensure!(h.len <= MAX_FRAME, "frame too large ({} bytes)", h.len);
    let mut data = vec![0u8; h.len as usize];
    r.read_exact(&mut data).await?;
    Ok(Some((h, data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_code_round_trip() {
        let code = PairingCode { host_id: "abc123".into(), secret: [7u8; PAIR_SECRET_LEN], helper: false };
        let s = code.encode();
        assert!(s.starts_with("homeport1:abc123:"));
        assert_eq!(PairingCode::decode(&s).unwrap(), code);
        // Lowercase secrets (some QR readers) still work.
        assert_eq!(PairingCode::decode(&s.to_lowercase()).unwrap().secret, code.secret);
        let helper = PairingCode { helper: true, ..code };
        let s = helper.encode();
        assert!(s.starts_with("homeportwake1:abc123:"));
        assert_eq!(PairingCode::decode(&s).unwrap(), helper);
    }

    #[test]
    fn discovery_messages() {
        let r = discover_reply("abc123", "Desktop\n\u{7}");
        assert_eq!(parse_discover_reply(&r), Some(("abc123".into(), "Desktop".into())));
        assert_eq!(parse_discover_reply(b"HOMEPORT-HERE-1\nab c\nx"), None);
        assert_eq!(parse_discover_reply(b"nope"), None);
        assert_eq!(parse_discover_reply(b"HOMEPORT-HERE-1\nabc\n"), Some(("abc".into(), "PC".into())));
        let h = discover_reply_helper("tv1", "Living room TV");
        assert_eq!(parse_discover_reply(&h), None);
        assert_eq!(parse_discover_any(&h), Some(("tv1".into(), "Living room TV".into(), true)));
        assert_eq!(parse_discover_any(&r), Some(("abc123".into(), "Desktop".into(), false)));
    }

    #[test]
    fn short_codes() {
        let code = short_code::from_random(&[0, 1, 31, 32, 255, 10, 18, 23, 27]);
        assert_eq!(code.len(), short_code::LEN);
        assert_eq!(short_code::normalize(&short_code::display(&code)), Some(code.clone()));
        assert_eq!(short_code::normalize("k7q-m2x-9pd").as_deref(), Some("K7QM2X9PD"));
        assert_eq!(short_code::normalize("O1L I23 456").as_deref(), Some("011123456"));
        assert_eq!(short_code::normalize("K7Q-M2X-9P"), None);
        assert_eq!(short_code::normalize("K7Q-M2X-9PU"), None);
        assert_eq!(short_code::normalize("K7Q-M2X-9PÉ"), None);
        assert_eq!(short_code::display("K7QM2X9PD"), "K7Q-M2X-9PD");
        assert_eq!(short_code::secret("K7QM2X9PD"), short_code::secret("K7QM2X9PD"));
        assert_ne!(short_code::secret("K7QM2X9PD"), short_code::secret("K7QM2X9PE"));
    }

    #[test]
    fn magic_packets_and_macs() {
        let mac = [0x34, 0x5a, 0x60, 0x7c, 0xca, 0x2e];
        let p = magic_packet(mac);
        assert_eq!(p[..6], [0xFF; 6]);
        for i in 0..16 {
            assert_eq!(p[6 + i * 6..12 + i * 6], mac);
        }
        assert_eq!(mac_to_string(&mac), "34:5a:60:7c:ca:2e");
        assert_eq!(parse_mac("34:5A:60:7c:ca:2e"), Some(mac));
        assert_eq!(parse_mac("34-5a-60-7c-ca-2e"), Some(mac));
        assert_eq!(parse_mac("34:5a:60:7c:ca"), None);
        assert_eq!(parse_mac("34:5a:60:7c:ca:2e0"), None);
        assert_eq!(parse_mac("zz:5a:60:7c:ca:2e"), None);
        assert!(wakeable_mac(&mac));
        assert!(!wakeable_mac(&[0; 6]));
        assert!(!wakeable_mac(&[0xFF; 6]));
        assert!(!wakeable_mac(&[0x01, 0, 0x5e, 0, 0, 1]));
    }

    #[test]
    fn action_messages_round_trip() {
        for m in [
            ActionRequest::List,
            ActionRequest::Run {
                id: "ai-mode".into(),
            },
        ] {
            assert_eq!(
                postcard::from_bytes::<ActionRequest>(&postcard::to_stdvec(&m).unwrap()).unwrap(),
                m
            );
        }
        for m in [
            ActionReply::List(vec![PcAction {
                id: "ai-mode".into(),
                label: "AI mode".into(),
                active: Some(true),
            }]),
            ActionReply::Done {
                text: "AI mode is on".into(),
            },
            ActionReply::Refused {
                reason: "no".into(),
            },
        ] {
            assert_eq!(
                postcard::from_bytes::<ActionReply>(&postcard::to_stdvec(&m).unwrap()).unwrap(),
                m
            );
        }
    }

    #[test]
    fn wake_messages_round_trip() {
        for m in [
            WakeRequest::Wake { pc_name: "Desktop".into(), macs: vec![[1, 2, 3, 4, 5, 6]] },
            WakeRequest::Status,
        ] {
            assert_eq!(postcard::from_bytes::<WakeRequest>(&postcard::to_stdvec(&m).unwrap()).unwrap(), m);
        }
        for m in [
            WakeReply::Sent { helper_name: "TV".into(), packets: 12 },
            WakeReply::Refused { reason: "no".into() },
            WakeReply::Status(HelperStatus {
                name: "TV".into(),
                version: "0.5".into(),
                up_secs: 9,
                wakes: 1,
                log: vec![(5, "x".into())],
            }),
        ] {
            assert_eq!(postcard::from_bytes::<WakeReply>(&postcard::to_stdvec(&m).unwrap()).unwrap(), m);
        }
    }

    #[test]
    fn pairing_code_rejects_junk() {
        assert!(PairingCode::decode("hello").is_err());
        assert!(PairingCode::decode("homeport1:").is_err());
        assert!(PairingCode::decode("homeport1::AAAA").is_err());
        assert!(PairingCode::decode("homeport1:abc:AAAA").is_err());
        assert!(PairingCode::decode("homeportwake1:abc:AAAA").is_err());
        assert!(PairingCode::decode("homeportwake2:abc:AAAA").is_err());
    }

    #[test]
    fn frame_header_round_trip() {
        let h = FrameHeader { len: 1234, pts_us: 99_000_000, keyframe: true };
        assert_eq!(FrameHeader::from_bytes(&h.to_bytes()), h);
    }

    #[test]
    fn file_names_are_cleaned() {
        assert_eq!(clean_file_name("photo.jpg"), "photo.jpg");
        assert_eq!(clean_file_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_file_name("C:\\Users\\x\\a b.txt"), "a b.txt");
        assert_eq!(clean_file_name(".bashrc"), "bashrc");
        assert_eq!(clean_file_name("  \u{7}  "), "file");
        assert_eq!(clean_file_name("dir/"), "file");
        let long = format!("{}.tar.gz", "a".repeat(300));
        let c = clean_file_name(&long);
        assert_eq!(c.chars().count(), 120);
        assert!(c.ends_with(".gz"));
    }

    #[tokio::test]
    async fn file_round_trip() {
        // Two pipes stand in for the two directions of a stream.
        let (mut to_rx, mut rx_in) = tokio::io::duplex(1 << 16);
        let (mut rx_out, mut from_rx) = tokio::io::duplex(1 << 16);
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let expect = body.clone();
        let receiver = tokio::spawn(async move {
            let offer: FileOffer = read_msg(&mut rx_in).await.unwrap().unwrap();
            let mut got = Vec::new();
            copy_exact(&mut rx_in, &mut got, offer.size, |_| {}).await.unwrap();
            write_msg(&mut rx_out, &FileReply::Saved { name: format!("{} (1)", offer.name) }).await.unwrap();
            got
        });
        let mut last = 0;
        let saved = send_file(
            &mut to_rx,
            &mut from_rx,
            |_| Ok(()),
            "a.bin",
            body.len() as u64,
            &mut body.as_slice(),
            |d| last = d,
        )
        .await
        .unwrap();
        assert_eq!(saved, "a.bin (1)");
        assert_eq!(last, expect.len() as u64);
        assert_eq!(receiver.await.unwrap(), expect);
    }

    #[tokio::test]
    async fn refused_file_reports_the_reason() {
        let (mut to_rx, _rx_in) = tokio::io::duplex(1 << 16);
        let (mut rx_out, mut from_rx) = tokio::io::duplex(1 << 16);
        write_msg(&mut rx_out, &FileReply::Refused { reason: "paused".into() }).await.unwrap();
        let e = send_file(&mut to_rx, &mut from_rx, |_| Ok(()), "a", 3, &mut &b"abc"[..], |_| {}).await.unwrap_err();
        assert_eq!(e.to_string(), "paused");
    }

    #[tokio::test]
    async fn short_file_is_an_error() {
        let mut out = Vec::new();
        assert!(copy_exact(&mut &b"ab"[..], &mut out, 5, |_| {}).await.is_err());
    }

    #[test]
    fn old_and_new_hellos() {
        #[derive(Serialize)]
        enum Old {
            Hello { device_name: String, codecs: Vec<Codec>, max_width: u32, max_height: u32, bitrate_kbps: u32, fps: u32 },
        }
        let old = postcard::to_stdvec(&Old::Hello {
            device_name: "p".into(),
            codecs: vec![Codec::Hevc],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 4,
        })
        .unwrap();
        let ClientMsg::Hello { draws_cursor, fps, audio, .. } = decode_client_msg(&old).unwrap() else { panic!() };
        assert!(!draws_cursor && !audio);
        assert_eq!(fps, 4);
        #[derive(Serialize)]
        enum V04 {
            Hello {
                device_name: String,
                codecs: Vec<Codec>,
                max_width: u32,
                max_height: u32,
                bitrate_kbps: u32,
                fps: u32,
                draws_cursor: bool,
            },
        }
        let v04 = postcard::to_stdvec(&V04::Hello {
            device_name: "p".into(),
            codecs: vec![],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 5,
            draws_cursor: true,
        })
        .unwrap();
        let ClientMsg::Hello { draws_cursor, fps, audio, caps, .. } = decode_client_msg(&v04).unwrap() else { panic!() };
        assert!(draws_cursor && !audio && caps == 0);
        assert_eq!(fps, 5);
        let new = ClientMsg::Hello {
            device_name: "p".into(),
            codecs: vec![Codec::H264],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 4,
            draws_cursor: true,
            audio: true,
            caps: caps::WAKE_INFO,
        };
        let bytes = postcard::to_stdvec(&new).unwrap();
        assert_eq!(decode_client_msg(&bytes).unwrap(), new);
        // A phone that fetches files itself sets caps::FETCH; an older PC reads
        // the hello as before (the caps field is just a number it ignores).
        let fetching = ClientMsg::Hello {
            device_name: "p".into(),
            codecs: vec![Codec::H264],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 4,
            draws_cursor: true,
            audio: true,
            caps: caps::WAKE_INFO | caps::FETCH,
        };
        let fbytes = postcard::to_stdvec(&fetching).unwrap();
        let ClientMsg::Hello { caps, .. } = decode_client_msg(&fbytes).unwrap() else { panic!() };
        assert_eq!(caps, caps::WAKE_INFO | caps::FETCH);
        let OldReader::Hello { fps, .. } = postcard::from_bytes::<OldReader>(&fbytes).unwrap();
        assert_eq!(fps, 4);
        // A PC before 0.4 reads the new hello as the old one (the extra byte is ignored).
        #[derive(Deserialize)]
        #[allow(dead_code)]
        enum OldReader {
            Hello { device_name: String, codecs: Vec<Codec>, max_width: u32, max_height: u32, bitrate_kbps: u32, fps: u32 },
        }
        let OldReader::Hello { fps, .. } = postcard::from_bytes::<OldReader>(&bytes).unwrap();
        assert_eq!(fps, 4);
        // A new phone asks for clipboard state with its caps; an old PC just never sends it.
        let asked = ClientMsg::Hello {
            device_name: "p".into(),
            codecs: vec![Codec::H264],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 4,
            draws_cursor: true,
            audio: true,
            caps: caps::CLIPBOARD_STATE,
        };
        let bytes = postcard::to_stdvec(&asked).unwrap();
        let ClientMsg::Hello { caps, .. } = decode_client_msg(&bytes).unwrap() else { panic!() };
        assert_eq!(caps, caps::CLIPBOARD_STATE);
        // An old PC reads that hello as the old one and works as before.
        let OldReader::Hello { fps, .. } = postcard::from_bytes::<OldReader>(&bytes).unwrap();
        assert_eq!(fps, 4);
    }

    #[test]
    fn new_messages_round_trip() {
        for m in [
            ClientMsg::Shortcut(Shortcut::SteamMenu),
            ClientMsg::Gamepad { pad: 1, state: PadState { buttons: pad::A | pad::GUIDE, lx: -32768, ly: 32767, rx: 5, ry: -5, lt: 255, rt: 1 } },
            ClientMsg::GamepadGone { pad: 3 },
            ClientMsg::ChooseScreen { index: 2 },
            ClientMsg::MicStart { sample_rate: 48_000, channels: 1 },
            ClientMsg::MicStop,
        ] {
            assert_eq!(decode_client_msg(&postcard::to_stdvec(&m).unwrap()).unwrap(), m);
        }
        for m in [
            HostMsg::Features { bits: features::GAMEPADS, shortcuts: vec![Shortcut::Lock.number(), 250], game_mode: true },
            HostMsg::Screens { screens: vec![ScreenInfo { name: "DP-1".into(), width: 2560, height: 1440 }], current: 0 },
            HostMsg::TextFocus { active: true },
            HostMsg::TextFocus { active: false },
        ] {
            assert_eq!(postcard::from_bytes::<HostMsg>(&postcard::to_stdvec(&m).unwrap()).unwrap(), m);
        }
        for s in Shortcut::ALL {
            assert_eq!(Shortcut::from_number(s.number()), Some(s));
        }
        assert_eq!(Shortcut::from_number(200), None);
    }

    #[test]
    fn text_focus_wire_format() {
        // The newest variant: older phones don't know its number, and it is never sent to them.
        let on = postcard::to_stdvec(&HostMsg::TextFocus { active: true }).unwrap();
        let off = postcard::to_stdvec(&HostMsg::TextFocus { active: false }).unwrap();
        let screens = postcard::to_stdvec(&HostMsg::Screens { screens: vec![], current: 0 }).unwrap();
        assert_eq!(on[0], screens[0] + 1, "TextFocus must stay right after Screens");
        assert_eq!(&on[1..], [1]);
        assert_eq!(&off[1..], [0]);
        assert_eq!(features::TEXT_FOCUS & (features::GAMEPADS | features::SCREENS), 0);
        assert_eq!(caps::TEXT_FOCUS & (caps::WAKE_INFO | caps::MUTE_PC_SPEAKERS | caps::HOST_FEATURES), 0);
        // ClipboardState comes after everything older phones know, so they skip it (see unknown_messages_are_skipped).
        let state = postcard::to_stdvec(&HostMsg::ClipboardState { on: true }).unwrap();
        let state_off = postcard::to_stdvec(&HostMsg::ClipboardState { on: false }).unwrap();
        assert_eq!(state[0], on[0] + 1, "ClipboardState must stay right after TextFocus");
        assert_eq!(&state[1..], [1]);
        assert_eq!(&state_off[1..], [0]);
        assert_eq!(caps::CLIPBOARD_STATE & (caps::WAKE_INFO | caps::MUTE_PC_SPEAKERS | caps::HOST_FEATURES | caps::TEXT_FOCUS), 0);
    }

    #[test]
    fn fetch_wire_format() {
        // The new variant stays at the end of its enum, so an older phone sees
        // its number as unknown and skips it instead of misreading it.
        let clip = postcard::to_stdvec(&HostMsg::ClipboardState { on: false }).unwrap();
        let waiting = postcard::to_stdvec(&HostMsg::FilesWaiting { count: 2 }).unwrap();
        assert_eq!(waiting[0], clip[0] + 1, "FilesWaiting must stay right after ClipboardState");
        // postcard writes the count as a varint right after the variant byte.
        assert_eq!(&waiting[1..], &postcard::to_stdvec(&2u32).unwrap()[..]);
        // The new bit doesn't clash with the ones before it.
        assert_eq!(caps::FETCH & (caps::WAKE_INFO | caps::MUTE_PC_SPEAKERS | caps::HOST_FEATURES | caps::TEXT_FOCUS | caps::CLIPBOARD_STATE), 0);
    }

    #[tokio::test]
    async fn unknown_messages_are_skipped() {
        // A newer side's message with a variant this side doesn't know.
        #[derive(Serialize)]
        enum Future {
            #[allow(dead_code)]
            A,
            B(u32),
        }
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        let mut raw = postcard::to_stdvec(&Future::B(7)).unwrap();
        raw[0] = 200;
        a.write_all(&(raw.len() as u32).to_le_bytes()).await.unwrap();
        a.write_all(&raw).await.unwrap();
        write_msg(&mut a, &ClientMsg::Bye).await.unwrap();
        drop(a);
        let e = read_client_msg_lenient(&mut b).await.unwrap_err();
        assert!(e.is::<UnknownMsg>());
        assert_eq!(read_client_msg_lenient(&mut b).await.unwrap(), Some(ClientMsg::Bye));
        assert_eq!(read_client_msg_lenient(&mut b).await.unwrap(), None);
        // The same the other way: an old phone skips a new PC's ClipboardState
        // (its variant number is past the end of the old enum) and carries on.
        // Welcome is variant 0 in both enums, so the old phone can still read it.
        #[derive(Debug, Deserialize)]
        enum OldHost {
            #[allow(dead_code)]
            Welcome { host_name: String },
        }
        let state = postcard::to_stdvec(&HostMsg::ClipboardState { on: true }).unwrap();
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        a.write_all(&(state.len() as u32).to_le_bytes()).await.unwrap();
        a.write_all(&state).await.unwrap();
        write_msg(&mut a, &HostMsg::Welcome { host_name: "pc".into() }).await.unwrap();
        drop(a);
        let e = read_msg_lenient::<_, OldHost>(&mut b).await.unwrap_err();
        assert!(e.is::<UnknownMsg>());
        let OldHost::Welcome { host_name } = read_msg_lenient::<_, OldHost>(&mut b).await.unwrap().unwrap();
        assert_eq!(host_name, "pc");
        // The variant added in 0.21 is understood now and round-trips. A number
        // past the last known one is still an unknown message that is skipped, so
        // an older side never misreads a newer message as something else.
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        write_msg(&mut a, &HostMsg::FilesWaiting { count: 3 }).await.unwrap();
        let mut unknown = postcard::to_stdvec(&ClientMsg::MicStop).unwrap();
        unknown[0] = 200;
        a.write_all(&(unknown.len() as u32).to_le_bytes()).await.unwrap();
        a.write_all(&unknown).await.unwrap();
        drop(a);
        assert_eq!(read_msg_lenient::<_, HostMsg>(&mut b).await.unwrap(), Some(HostMsg::FilesWaiting { count: 3 }));
        assert!(read_client_msg_lenient(&mut b).await.unwrap_err().is::<UnknownMsg>());
    }

    #[test]
    fn audio_datagrams() {
        let d = audio_datagram(123_456, b"opus");
        assert_eq!(parse_audio_datagram(&d), Some((123_456, &b"opus"[..])));
        assert_eq!(parse_audio_datagram(&d[..5]), None);
        assert_eq!(parse_audio_datagram(&[9, 0, 0, 0, 0, 0, 0, 0, 0, 1]), None);
        assert_eq!(parse_mic_datagram(&d), None);

        let m = mic_datagram(654_321, b"voice");
        assert_eq!(parse_mic_datagram(&m), Some((654_321, &b"voice"[..])));
        // A header alone is valid: the mic can send silent 0-byte frames.
        assert_eq!(parse_mic_datagram(&m[..9]), Some((654_321, &[][..])));
        assert_eq!(parse_audio_datagram(&m), None);
    }

    #[tokio::test]
    async fn messages_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        let m = ClientMsg::Input(InputEvent::Scroll { dx: 0.0, dy: -12.5 });
        write_msg(&mut a, &m).await.unwrap();
        write_frame(&mut a, 5, false, b"abc").await.unwrap();
        drop(a);
        let got: ClientMsg = read_msg(&mut b).await.unwrap().unwrap();
        assert_eq!(got, m);
        let (h, d) = read_frame(&mut b).await.unwrap().unwrap();
        assert_eq!((h.pts_us, h.keyframe, d.as_slice()), (5, false, &b"abc"[..]));
        assert!(read_frame(&mut b).await.unwrap().is_none());
    }
}
