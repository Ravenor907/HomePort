//! This device's controllers (a handheld's built-in one, or any plugged in),
//! read straight from /dev/input so it works inside the Flatpak (no udev).
//! In Game Mode, Steam shows the handheld's controls to Homeport as a virtual
//! Xbox controller, which is read like any other.
//!
//! A controller only counts once it is used (a button, or a stick or trigger
//! pushed well away from rest), so idle or duplicate devices never show up as
//! extra controllers on the other PC. Devices Steam asks games to ignore
//! (SDL_GAMECONTROLLER_IGNORE_DEVICES, set when Steam starts Homeport and
//! stands in for them with its own virtual controller) are left out too.

use homeport_proto::{PadState, pad};
use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;
const BTN_SOUTH: u16 = 0x130;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_GAS: u16 = 0x09;
const ABS_BRAKE: u16 = 0x0a;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;
const ABS_COUNT: usize = 0x40;

/// Keys and the button bit each one sets.
const KEYS: [(u16, u32); 15] = [
    (0x130, pad::A),     // BTN_SOUTH
    (0x131, pad::B),     // BTN_EAST
    (0x133, pad::X),     // BTN_X (west on Xbox-style pads)
    (0x134, pad::Y),     // BTN_Y
    (0x136, pad::LB),    // BTN_TL
    (0x137, pad::RB),    // BTN_TR
    (0x13a, pad::BACK),  // BTN_SELECT
    (0x13b, pad::START), // BTN_START
    (0x13c, pad::GUIDE), // BTN_MODE
    (0x13d, pad::LS),    // BTN_THUMBL
    (0x13e, pad::RS),    // BTN_THUMBR
    (0x220, pad::UP),    // BTN_DPAD_UP
    (0x221, pad::DOWN),
    (0x222, pad::LEFT),
    (0x223, pad::RIGHT),
];
const BTN_TL2: u16 = 0x138;
const BTN_TR2: u16 = 0x139;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
/// Sony and Nintendo drivers send the top face button as BTN_NORTH, where
/// Xbox-style ones send it as BTN_Y.
const NORTH_IS_TOP: [u16; 2] = [0x054c, 0x057e];

/// _IOC(read, 'E', nr, len).
const fn eviocg(nr: u64, len: u64) -> libc::c_ulong {
    ((2u64 << 30) | (len << 16) | ((b'E' as u64) << 8) | nr) as libc::c_ulong
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
struct RawEvent {
    time: libc::timeval,
    kind: u16,
    code: u16,
    value: i32,
}

fn has_bit(bits: &[u8], n: usize) -> bool {
    bits.get(n / 8).is_some_and(|b| b & (1 << (n % 8)) != 0)
}

/// The device's bits of one event type.
fn event_bits(f: &File, ev: u64, len: usize) -> Vec<u8> {
    let mut bits = vec![0u8; len];
    // SAFETY: EVIOCGBIT writes at most `len` bytes into the buffer.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), eviocg(0x20 + ev, len as u64), bits.as_mut_ptr()) };
    if r < 0 { vec![] } else { bits }
}

fn abs_info(f: &File, code: u16) -> Option<AbsInfo> {
    let mut a = AbsInfo::default();
    // SAFETY: EVIOCGABS fills one input_absinfo.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), eviocg(0x40 + code as u64, 24), &mut a as *mut AbsInfo) };
    (r >= 0 && a.maximum > a.minimum).then_some(a)
}

#[repr(C)]
#[derive(Default)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

fn device_id(f: &File) -> InputId {
    let mut id = InputId::default();
    // SAFETY: EVIOCGID fills one input_id.
    unsafe { libc::ioctl(f.as_raw_fd(), eviocg(0x02, 8), &mut id as *mut InputId) };
    id
}

/// Vendor/product pairs in SDL's list format: "0x045e/0x028e,0x28de/0x11ff".
fn sdl_list(var: &str) -> Option<Vec<(u16, u16)>> {
    let v = std::env::var(var).ok()?;
    let hex = |s: &str| u16::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok();
    Some(
        v.split(',')
            .filter_map(|p| p.split_once('/'))
            .filter_map(|(a, b)| Some((hex(a)?, hex(b)?)))
            .collect(),
    )
}

/// Whether Steam (or the user) asked games to leave this controller alone.
fn ignored(vendor: u16, product: u16) -> bool {
    if sdl_list("SDL_GAMECONTROLLER_IGNORE_DEVICES").is_some_and(|l| l.contains(&(vendor, product))) {
        return true;
    }
    sdl_list("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT").is_some_and(|l| !l.is_empty() && !l.contains(&(vendor, product)))
}

fn device_name(f: &File) -> String {
    let mut buf = [0u8; 128];
    // SAFETY: EVIOCGNAME writes at most the buffer's length.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), eviocg(0x06, buf.len() as u64), buf.as_mut_ptr()) };
    if r <= 0 {
        return String::new();
    }
    String::from_utf8_lossy(&buf[..(r as usize).min(buf.len())]).trim_end_matches('\0').to_string()
}

/// Where the right stick and the triggers are on this device.
#[derive(Clone, Copy)]
struct Layout {
    right: (u16, u16),
    triggers: Option<(u16, u16)>,
}

struct Device {
    path: PathBuf,
    file: File,
    abs: Vec<Option<AbsInfo>>,
    layout: Layout,
    /// Raw state, updated per event; turned into `state` at each report.
    keys: u32,
    digital_triggers: (bool, bool),
    values: [i32; ABS_COUNT],
    state: PadState,
    /// Which controller it is on the other PC, once used.
    slot: Option<u8>,
    /// The top and left face buttons are the other way round (Sony, Nintendo).
    swap_xy: bool,
    /// Events may have been missed: read the whole state again.
    stale: bool,
}

impl Device {
    fn open(path: PathBuf) -> Option<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&path).ok()?;
        let keys = event_bits(&file, EV_KEY as u64, 0x300 / 8);
        let abs = event_bits(&file, EV_ABS as u64, ABS_COUNT / 8);
        // A gamepad: a south face button and a left stick.
        if !has_bit(&keys, BTN_SOUTH as usize) || !has_bit(&abs, ABS_X as usize) || !has_bit(&abs, ABS_Y as usize) {
            return None;
        }
        let name = device_name(&file);
        // Homeport's own virtual devices are for the other direction.
        if name.starts_with("Homeport") {
            return None;
        }
        let id = device_id(&file);
        if ignored(id.vendor, id.product) {
            tracing::info!("controller left out (Steam stands in for it): {name}");
            return None;
        }
        let mut info = vec![None; ABS_COUNT];
        for (code, slot) in info.iter_mut().enumerate() {
            if has_bit(&abs, code) {
                *slot = abs_info(&file, code as u16);
            }
        }
        let has = |c: u16| info[c as usize].is_some();
        let layout = if has(ABS_RX) && has(ABS_RY) {
            Layout { right: (ABS_RX, ABS_RY), triggers: (has(ABS_Z) && has(ABS_RZ)).then_some((ABS_Z, ABS_RZ)) }
        } else {
            Layout {
                right: (ABS_Z, ABS_RZ),
                triggers: (has(ABS_BRAKE) && has(ABS_GAS)).then_some((ABS_BRAKE, ABS_GAS)),
            }
        };
        let mut values = [0i32; ABS_COUNT];
        for (code, a) in info.iter().enumerate() {
            if let Some(a) = a {
                values[code] = a.value;
            }
        }
        tracing::info!("controller found: {name} ({})", path.display());
        let mut d = Self {
            path,
            file,
            abs: info,
            layout,
            keys: 0,
            digital_triggers: (false, false),
            values,
            state: PadState::default(),
            slot: None,
            swap_xy: NORTH_IS_TOP.contains(&id.vendor),
            stale: true,
        };
        d.resync();
        d.state = d.compute();
        Some(d)
    }

    /// Reads which keys are down and where every axis is, from the kernel.
    fn resync(&mut self) {
        self.stale = false;
        let mut keys = vec![0u8; 0x300 / 8];
        // SAFETY: EVIOCGKEY writes at most the buffer's length.
        let r = unsafe { libc::ioctl(self.file.as_raw_fd(), eviocg(0x18, keys.len() as u64), keys.as_mut_ptr()) };
        if r >= 0 {
            self.keys = 0;
            for code in KEYS.iter().map(|k| k.0).chain([BTN_TL2, BTN_TR2]) {
                self.key(code, has_bit(&keys, code as usize));
            }
        }
        for code in 0..ABS_COUNT {
            if self.abs[code].is_some()
                && let Some(a) = abs_info(&self.file, code as u16)
            {
                self.values[code] = a.value;
            }
        }
    }

    fn key(&mut self, code: u16, down: bool) {
        let code = match code {
            BTN_NORTH if self.swap_xy => BTN_WEST,
            BTN_WEST if self.swap_xy => BTN_NORTH,
            c => c,
        };
        match code {
            BTN_TL2 => self.digital_triggers.0 = down,
            BTN_TR2 => self.digital_triggers.1 = down,
            _ => {
                if let Some((_, bit)) = KEYS.iter().find(|k| k.0 == code) {
                    if down {
                        self.keys |= bit;
                    } else {
                        self.keys &= !bit;
                    }
                }
            }
        }
    }

    /// -32768..32767 from the device's range.
    fn stick(&self, code: u16) -> i16 {
        let Some(a) = self.abs.get(code as usize).copied().flatten() else { return 0 };
        let v = self.values[code as usize].clamp(a.minimum, a.maximum) as f64;
        let mid = (a.minimum as f64 + a.maximum as f64) / 2.0;
        let half = (a.maximum as f64 - a.minimum as f64) / 2.0;
        ((v - mid) / half * 32767.0).round().clamp(-32768.0, 32767.0) as i16
    }

    /// 0..255 from the device's range.
    fn trigger(&self, code: u16) -> u8 {
        let Some(a) = self.abs.get(code as usize).copied().flatten() else { return 0 };
        let v = self.values[code as usize].clamp(a.minimum, a.maximum) as f64;
        ((v - a.minimum as f64) / (a.maximum as f64 - a.minimum as f64) * 255.0).round() as u8
    }

    fn compute(&self) -> PadState {
        let mut buttons = self.keys;
        let hat = |code: u16| self.values[code as usize].signum();
        if self.abs[ABS_HAT0X as usize].is_some() {
            match hat(ABS_HAT0X) {
                -1 => buttons |= pad::LEFT,
                1 => buttons |= pad::RIGHT,
                _ => {}
            }
        }
        if self.abs[ABS_HAT0Y as usize].is_some() {
            match hat(ABS_HAT0Y) {
                -1 => buttons |= pad::UP,
                1 => buttons |= pad::DOWN,
                _ => {}
            }
        }
        let (lt, rt) = match self.layout.triggers {
            Some((l, r)) => (self.trigger(l), self.trigger(r)),
            None => (0, 0),
        };
        PadState {
            buttons,
            lx: self.stick(ABS_X),
            ly: self.stick(ABS_Y),
            rx: self.stick(self.layout.right.0),
            ry: self.stick(self.layout.right.1),
            lt: lt.max(if self.digital_triggers.0 { 255 } else { 0 }),
            rt: rt.max(if self.digital_triggers.1 { 255 } else { 0 }),
        }
    }

    /// Reads what's waiting. Some(new state) after a report that changed it;
    /// Err when the device is gone.
    fn read(&mut self) -> Result<Option<PadState>, ()> {
        let size = std::mem::size_of::<RawEvent>();
        let mut buf = vec![0u8; size * 64];
        let mut changed = None;
        loop {
            // SAFETY: reading raw bytes into a buffer of that length.
            let n = unsafe { libc::read(self.file.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                return if e.kind() == std::io::ErrorKind::WouldBlock { Ok(changed) } else { Err(()) };
            }
            if n == 0 {
                return Err(());
            }
            for chunk in buf[..n as usize].chunks_exact(size) {
                // SAFETY: each chunk is one whole input_event from the kernel.
                let e = unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast::<RawEvent>()) };
                match (e.kind, e.code) {
                    (EV_KEY, code) => self.key(code, e.value != 0),
                    (EV_ABS, code) if (code as usize) < ABS_COUNT => self.values[code as usize] = e.value,
                    // Events were lost: read the whole state at the next report.
                    (EV_SYN, SYN_DROPPED) => self.stale = true,
                    (EV_SYN, SYN_REPORT) => {
                        if self.stale {
                            self.resync();
                        }
                        let s = self.compute();
                        if s != self.state {
                            self.state = s;
                            changed = Some(s);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Clearly in use: a button, or a stick or trigger well away from rest.
fn in_use(s: &PadState) -> bool {
    const STICK: i16 = 12_000;
    s.buttons != 0
        || [s.lx, s.ly, s.rx, s.ry].iter().any(|v| v.unsigned_abs() > STICK as u16)
        || s.lt > 100
        || s.rt > 100
}

/// What changed for the other PC: a controller's new state, or that it is gone.
#[derive(Debug, PartialEq)]
pub enum Change {
    State(u8, PadState),
    Gone(u8),
}

#[derive(Default)]
pub struct Gamepads {
    devices: Vec<Device>,
    last_scan: Option<Instant>,
    /// Devices that aren't controllers (by node identity), so they aren't
    /// opened again at every scan.
    not_pads: HashMap<PathBuf, (u64, i64)>,
}

impl Gamepads {
    /// Controllers in use right now.
    pub fn active(&self) -> usize {
        self.devices.iter().filter(|d| d.slot.is_some()).count()
    }

    /// Looks for new controllers every two seconds.
    fn scan(&mut self) {
        if self.last_scan.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.last_scan = Some(Instant::now());
        let Ok(dir) = std::fs::read_dir("/dev/input") else { return };
        let mut paths: Vec<PathBuf> = dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("event")))
            .collect();
        paths.sort();
        self.not_pads.retain(|p, _| paths.contains(p));
        for p in paths {
            if self.devices.iter().any(|d| d.path == p) {
                continue;
            }
            // A node that was looked at and isn't a controller: unless it was
            // replaced by a new device since.
            let node = std::fs::metadata(&p).map(|m| (m.ino(), m.ctime())).ok();
            if node.is_some() && self.not_pads.get(&p) == node.as_ref() {
                continue;
            }
            match Device::open(p.clone()) {
                Some(d) => self.devices.push(d),
                None => {
                    // Not readable yet may mean its permissions aren't set up: try again later.
                    if let Some(n) = node
                        && std::fs::File::open(&p).is_ok()
                    {
                        self.not_pads.insert(p, n);
                    }
                }
            }
        }
    }

    /// Waits up to `wait` for input and returns what changed.
    pub fn poll(&mut self, wait: Duration) -> Vec<Change> {
        self.scan();
        let mut out = vec![];
        if self.devices.is_empty() {
            std::thread::sleep(wait);
            return out;
        }
        let mut fds: Vec<libc::pollfd> =
            self.devices.iter().map(|d| libc::pollfd { fd: d.file.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        // SAFETY: fds is a valid array of pollfd of that length.
        unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait.as_millis() as libc::c_int) };
        let mut gone = vec![];
        for (i, fd) in fds.iter().enumerate() {
            if fd.revents == 0 {
                continue;
            }
            let d = &mut self.devices[i];
            match d.read() {
                Ok(Some(s)) => {
                    if d.slot.is_none() && in_use(&s) {
                        d.slot = Some(0);
                        let taken: Vec<u8> =
                            self.devices.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, x)| x.slot).collect();
                        match (0..pad::MAX_PADS).find(|n| !taken.contains(n)) {
                            Some(n) => self.devices[i].slot = Some(n),
                            None => self.devices[i].slot = None,
                        }
                    }
                    if let Some(n) = self.devices[i].slot {
                        out.push(Change::State(n, s));
                    }
                }
                Ok(None) => {}
                Err(()) => gone.push(i),
            }
        }
        for i in gone.into_iter().rev() {
            let d = self.devices.remove(i);
            tracing::info!("controller gone: {}", d.path.display());
            if let Some(n) = d.slot {
                out.push(Change::Gone(n));
            }
        }
        out
    }

    /// Forgets which controllers were in use (they count again once used).
    /// Returns the ones the other PC should drop.
    pub fn release_all(&mut self) -> Vec<Change> {
        for d in &mut self.devices {
            // What happens meanwhile isn't read: read the state again later.
            d.stale = true;
        }
        self.devices.iter_mut().filter_map(|d| d.slot.take()).map(Change::Gone).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_numbers_match_the_kernel() {
        // EVIOCGNAME(128) and EVIOCGABS(ABS_X) from linux/input.h.
        assert_eq!(eviocg(0x06, 128), 0x8080_4506);
        assert_eq!(eviocg(0x40, 24), 0x8018_4540);
        assert_eq!(std::mem::size_of::<RawEvent>(), 24);
    }

    #[test]
    fn sdl_lists() {
        // SAFETY: tests in this module don't read these variables concurrently.
        unsafe { std::env::set_var("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x045e/0x028e, 0x28DE/0x1205") };
        assert!(ignored(0x045e, 0x028e));
        assert!(ignored(0x28de, 0x1205));
        assert!(!ignored(0x054c, 0x0ce6));
        unsafe { std::env::remove_var("SDL_GAMECONTROLLER_IGNORE_DEVICES") };
        assert!(!ignored(0x045e, 0x028e));
        assert_eq!(std::mem::size_of::<InputId>(), 8);
    }

    #[test]
    fn use_is_noticed() {
        assert!(!in_use(&PadState::default()));
        assert!(!in_use(&PadState { lx: 3000, ry: -5000, lt: 20, ..Default::default() }));
        assert!(in_use(&PadState { buttons: pad::A, ..Default::default() }));
        assert!(in_use(&PadState { ly: -20000, ..Default::default() }));
        assert!(in_use(&PadState { rt: 200, ..Default::default() }));
    }
}
