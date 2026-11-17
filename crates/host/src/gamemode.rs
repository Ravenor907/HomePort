//! Being controlled while the PC (or handheld) is in Game Mode.
//!
//! Game Mode's compositor, gamescope, offers no screen-sharing permission like
//! KDE does, but it publishes its picture as a PipeWire stream named
//! "gamescope" (the one Steam records from), and it reads every input device,
//! including virtual ones. So in Game Mode Homeport captures that stream and
//! types and points through virtual devices (/dev/uinput, which SteamOS lets
//! the logged-in user use, as Steam does for controllers).

use anyhow::{Context, Result};
use homeport_proto::InputEvent;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::sync::Mutex;

/// The PipeWire stream gamescope publishes.
pub const GAMESCOPE_NODE: &str = "gamescope";

/// True when this session is Game Mode (gamescope-session sets this), or when
/// HOMEPORT_GAMESCOPE=1 asks for it (tests).
pub fn active() -> bool {
    std::env::var_os("HOMEPORT_GAMESCOPE").is_some()
        || std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("gamescope")))
}

/// The size of the screen gamescope shows on: the first connected display's
/// current mode (gamescope fills it). Read from /sys, which the Flatpak sees.
pub fn screen_size() -> (u32, u32) {
    let mut best = None;
    if let Ok(dir) = std::fs::read_dir("/sys/class/drm") {
        let mut entries: Vec<_> = dir.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if std::fs::read_to_string(p.join("status")).map(|s| s.trim() == "connected").unwrap_or(false)
                && let Some(mode) = std::fs::read_to_string(p.join("modes")).ok().and_then(|m| m.lines().next().map(str::to_string))
                && let Some((w, h)) = mode.split_once('x')
                && let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<u32>())
            {
                best = Some((w, h));
                break;
            }
        }
    }
    best.unwrap_or((1920, 1080))
}

// ------------------------------------------------------------------ uinput --

const EV_SYN: u16 = 0;
pub(crate) const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
pub(crate) const EV_ABS: u16 = 3;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_HI_RES: u16 = 11;
const REL_HWHEEL_HI_RES: u16 = 12;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
pub(crate) const KEY_LEFTSHIFT: u16 = 42;
const ABS_MAX: i32 = 65535;
const BUS_VIRTUAL: u16 = 0x06;
pub(crate) const BUS_USB: u16 = 0x03;

const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_DEV_DESTROY: libc::c_ulong = 0x5502;
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
pub(crate) const UI_ABS_SETUP: libc::c_ulong = 0x401c_5504;
pub(crate) const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
pub(crate) const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_SET_RELBIT: libc::c_ulong = 0x4004_5566;
pub(crate) const UI_SET_ABSBIT: libc::c_ulong = 0x4004_5567;

#[repr(C)]
pub(crate) struct InputId {
    pub bustype: u16,
    pub vendor: u16,
    pub product: u16,
    pub version: u16,
}

#[repr(C)]
struct UinputSetup {
    id: InputId,
    name: [u8; 80],
    ff_effects_max: u32,
}

#[repr(C)]
pub(crate) struct AbsInfo {
    pub value: i32,
    pub minimum: i32,
    pub maximum: i32,
    pub fuzz: i32,
    pub flat: i32,
    pub resolution: i32,
}

#[repr(C)]
pub(crate) struct UinputAbsSetup {
    pub code: u16,
    pub absinfo: AbsInfo,
}

#[repr(C)]
struct RawEvent {
    time: libc::timeval,
    kind: u16,
    code: u16,
    value: i32,
}

/// One virtual input device.
pub(crate) struct Device {
    file: File,
}

impl Device {
    fn create(name: &str, product: u16, setup: impl FnOnce(&File) -> Result<()>) -> Result<Self> {
        Self::create_as(name, InputId { bustype: BUS_VIRTUAL, vendor: 0x1209, product, version: 1 }, setup)
    }

    /// A device that says it is `id` (a controller has to look like a known
    /// one for games and Steam to treat it as such).
    pub(crate) fn create_as(name: &str, id: InputId, setup: impl FnOnce(&File) -> Result<()>) -> Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")
            .context("can't make virtual input devices (/dev/uinput)")?;
        setup(&file)?;
        let mut s = UinputSetup {
            id,
            name: [0; 80],
            ff_effects_max: 0,
        };
        s.name[..name.len().min(79)].copy_from_slice(&name.as_bytes()[..name.len().min(79)]);
        ioctl_ptr(&file, UI_DEV_SETUP, &s)?;
        ioctl(&file, UI_DEV_CREATE, 0)?;
        Ok(Self { file })
    }

    pub(crate) fn send(&mut self, events: &[(u16, u16, i32)]) -> Result<()> {
        let mut buf = Vec::with_capacity((events.len() + 1) * std::mem::size_of::<RawEvent>());
        for &(kind, code, value) in events.iter().chain([(EV_SYN, 0, 0)].iter()) {
            let e = RawEvent { time: libc::timeval { tv_sec: 0, tv_usec: 0 }, kind, code, value };
            // SAFETY: RawEvent is plain data laid out as the kernel expects.
            let bytes = unsafe {
                std::slice::from_raw_parts((&e as *const RawEvent).cast::<u8>(), std::mem::size_of::<RawEvent>())
            };
            buf.extend_from_slice(bytes);
        }
        self.file.write_all(&buf)?;
        Ok(())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = ioctl(&self.file, UI_DEV_DESTROY, 0);
    }
}

fn ioctl(f: &File, req: libc::c_ulong, arg: libc::c_ulong) -> Result<()> {
    // SAFETY: a uinput request with an integer argument.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), req, arg) };
    anyhow::ensure!(r >= 0, "uinput request {req:#x} failed: {}", std::io::Error::last_os_error());
    Ok(())
}

pub(crate) fn ioctl_ptr<T>(f: &File, req: libc::c_ulong, arg: &T) -> Result<()> {
    // SAFETY: a uinput request reading a struct of the size its number encodes.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), req, arg as *const T) };
    anyhow::ensure!(r >= 0, "uinput request {req:#x} failed: {}", std::io::Error::last_os_error());
    Ok(())
}

pub(crate) fn bits(f: &File, req: libc::c_ulong, codes: impl IntoIterator<Item = u16>) -> Result<()> {
    for c in codes {
        ioctl(f, req, c as libc::c_ulong)?;
    }
    Ok(())
}

/// The virtual devices: a mouse (moves, buttons, wheel), a pointer that jumps
/// to a spot (touch mode on the phone, a mouse on another PC) and a keyboard.
struct Devices {
    mouse: Device,
    pointer: Device,
    keyboard: Device,
    /// Scroll left over below one wheel step, in 1/120 steps.
    wheel_rest: (i32, i32),
}

pub struct GameScreen {
    devices: Mutex<Devices>,
    pub width: u32,
    pub height: u32,
}

impl GameScreen {
    pub fn start() -> Result<Self> {
        let buttons = [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE];
        let mouse = Device::create("Homeport mouse", 1, |f| {
            bits(f, UI_SET_EVBIT, [EV_KEY, EV_REL])?;
            bits(f, UI_SET_KEYBIT, buttons)?;
            bits(f, UI_SET_RELBIT, [REL_X, REL_Y, REL_WHEEL, REL_HWHEEL, REL_WHEEL_HI_RES, REL_HWHEEL_HI_RES])
        })?;
        let pointer = Device::create("Homeport pointer", 2, |f| {
            bits(f, UI_SET_EVBIT, [EV_KEY, EV_ABS])?;
            bits(f, UI_SET_KEYBIT, buttons)?;
            bits(f, UI_SET_ABSBIT, [ABS_X, ABS_Y])?;
            for code in [ABS_X, ABS_Y] {
                let a = UinputAbsSetup {
                    code,
                    absinfo: AbsInfo { value: 0, minimum: 0, maximum: ABS_MAX, fuzz: 0, flat: 0, resolution: 0 },
                };
                ioctl_ptr(f, UI_ABS_SETUP, &a)?;
            }
            Ok(())
        })?;
        let keyboard = Device::create("Homeport keyboard", 3, |f| {
            bits(f, UI_SET_EVBIT, [EV_KEY])?;
            bits(f, UI_SET_KEYBIT, 1..=248)
        })?;
        let (width, height) = screen_size();
        Ok(Self { devices: Mutex::new(Devices { mouse, pointer, keyboard, wheel_rest: (0, 0) }), width, height })
    }

    pub fn send(&self, ev: &InputEvent) -> Result<()> {
        let mut d = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        match ev {
            InputEvent::PointerMove { dx, dy } => {
                d.mouse.send(&[(EV_REL, REL_X, dx.round() as i32), (EV_REL, REL_Y, dy.round() as i32)])?
            }
            InputEvent::PointerTo { x, y } => {
                let to = |v: f32| (v.clamp(0.0, 1.0) * ABS_MAX as f32).round() as i32;
                d.pointer.send(&[(EV_ABS, ABS_X, to(*x)), (EV_ABS, ABS_Y, to(*y))])?
            }
            InputEvent::Button { code, pressed } => {
                if let Ok(c) = u16::try_from(*code)
                    && [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE].contains(&c)
                {
                    d.mouse.send(&[(EV_KEY, c, *pressed as i32)])?
                }
            }
            InputEvent::Scroll { dx, dy } => {
                // The phone sends pixels (positive dy = down); a wheel step is about 50.
                let hi = |px: f32| (px * 120.0 / 50.0).round() as i32;
                let (vy, vx) = (-hi(*dy), hi(*dx));
                let rest = d.wheel_rest;
                let (ty, tx) = (rest.0 + vy, rest.1 + vx);
                let (sy, sx) = (ty / 120, tx / 120);
                d.wheel_rest = (ty - sy * 120, tx - sx * 120);
                let mut ev = vec![];
                if vy != 0 {
                    ev.push((EV_REL, REL_WHEEL_HI_RES, vy));
                }
                if vx != 0 {
                    ev.push((EV_REL, REL_HWHEEL_HI_RES, vx));
                }
                if sy != 0 {
                    ev.push((EV_REL, REL_WHEEL, sy));
                }
                if sx != 0 {
                    ev.push((EV_REL, REL_HWHEEL, sx));
                }
                if !ev.is_empty() {
                    d.mouse.send(&ev)?
                }
            }
            InputEvent::Key { code, pressed } => {
                if let Ok(c) = u16::try_from(*code)
                    && (1..=248).contains(&c)
                {
                    d.keyboard.send(&[(EV_KEY, c, *pressed as i32)])?
                }
            }
            InputEvent::Text { text } => {
                for ch in text.chars() {
                    // Only what a US keyboard types; Game Mode has no way to enter other characters.
                    let Some((code, shift)) = us_key(ch) else { continue };
                    let mut ev = vec![];
                    if shift {
                        ev.push((EV_KEY, KEY_LEFTSHIFT, 1));
                    }
                    ev.extend([(EV_KEY, code, 1)]);
                    d.keyboard.send(&ev)?;
                    let mut ev = vec![(EV_KEY, code, 0)];
                    if shift {
                        ev.push((EV_KEY, KEY_LEFTSHIFT, 0));
                    }
                    d.keyboard.send(&ev)?;
                }
            }
        }
        Ok(())
    }
}

/// The key (and whether Shift is held) that types `c` on a US keyboard.
pub fn us_key(c: char) -> Option<(u16, bool)> {
    const ROW: [(char, char, u16); 47] = [
        ('1', '!', 2), ('2', '@', 3), ('3', '#', 4), ('4', '$', 5), ('5', '%', 6), ('6', '^', 7), ('7', '&', 8),
        ('8', '*', 9), ('9', '(', 10), ('0', ')', 11), ('-', '_', 12), ('=', '+', 13), ('q', 'Q', 16), ('w', 'W', 17),
        ('e', 'E', 18), ('r', 'R', 19), ('t', 'T', 20), ('y', 'Y', 21), ('u', 'U', 22), ('i', 'I', 23), ('o', 'O', 24),
        ('p', 'P', 25), ('[', '{', 26), (']', '}', 27), ('a', 'A', 30), ('s', 'S', 31), ('d', 'D', 32), ('f', 'F', 33),
        ('g', 'G', 34), ('h', 'H', 35), ('j', 'J', 36), ('k', 'K', 37), ('l', 'L', 38), (';', ':', 39), ('\'', '"', 40),
        ('`', '~', 41), ('\\', '|', 43), ('z', 'Z', 44), ('x', 'X', 45), ('c', 'C', 46), ('v', 'V', 47), ('b', 'B', 48),
        ('n', 'N', 49), ('m', 'M', 50), (',', '<', 51), ('.', '>', 52), ('/', '?', 53),
    ];
    match c {
        ' ' => return Some((57, false)),
        '\n' | '\r' => return Some((28, false)),
        '\t' => return Some((15, false)),
        '\u{8}' => return Some((14, false)),
        _ => {}
    }
    ROW.iter().find_map(|&(plain, shifted, code)| {
        if c == plain {
            Some((code, false))
        } else if c == shifted {
            Some((code, true))
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_on_a_us_keyboard() {
        assert_eq!(us_key('a'), Some((30, false)));
        assert_eq!(us_key('A'), Some((30, true)));
        assert_eq!(us_key('?'), Some((53, true)));
        assert_eq!(us_key(' '), Some((57, false)));
        assert_eq!(us_key('\n'), Some((28, false)));
        assert_eq!(us_key('é'), None);
    }

    #[test]
    fn struct_sizes_match_the_kernel() {
        assert_eq!(std::mem::size_of::<UinputSetup>(), 92);
        assert_eq!(std::mem::size_of::<UinputAbsSetup>(), 28);
        assert_eq!(std::mem::size_of::<RawEvent>(), 24);
    }

    #[test]
    fn game_mode_is_detected_from_the_session() {
        // Only checks the parsing; the real value comes from the session.
        let is = |d: &str| d.split(':').any(|p| p.eq_ignore_ascii_case("gamescope"));
        assert!(is("gamescope"));
        assert!(!is("KDE"));
    }
}
