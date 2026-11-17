//! Controllers from the other side (a handheld's buttons and sticks): each one
//! becomes a virtual Xbox 360 controller here, which games and Steam know
//! without any setup. Works in Desktop Mode and Game Mode alike (/dev/uinput).

use crate::gamemode::{
    AbsInfo, BUS_USB, Device, EV_ABS, EV_KEY, InputId, UI_ABS_SETUP, UI_SET_ABSBIT, UI_SET_EVBIT, UI_SET_KEYBIT, bits,
    ioctl_ptr,
};
use anyhow::Result;
use homeport_proto::{PadState, pad};
use std::time::Duration;

const BTN_A: u16 = 0x130;
const BTN_B: u16 = 0x131;
const BTN_X: u16 = 0x133;
const BTN_Y: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_THUMBL: u16 = 0x13d;
const BTN_THUMBR: u16 = 0x13e;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

/// Button bits and the key each one presses.
const BUTTONS: [(u32, u16); 11] = [
    (pad::A, BTN_A),
    (pad::B, BTN_B),
    (pad::X, BTN_X),
    (pad::Y, BTN_Y),
    (pad::LB, BTN_TL),
    (pad::RB, BTN_TR),
    (pad::BACK, BTN_SELECT),
    (pad::START, BTN_START),
    (pad::GUIDE, BTN_MODE),
    (pad::LS, BTN_THUMBL),
    (pad::RS, BTN_THUMBR),
];

/// True if virtual controllers can be made here.
pub fn available() -> bool {
    std::fs::OpenOptions::new().write(true).open("/dev/uinput").is_ok()
}

/// One virtual controller and what it last reported.
struct Pad {
    dev: Device,
    last: PadState,
}

impl Pad {
    fn create(n: u8) -> Result<Self> {
        // An Xbox 360 controller's identity, so SDL, Steam and games map it right.
        // (The name starts with "Homeport" so a device viewing this one never
        // reads it back as one of its own controllers.)
        let id = InputId { bustype: BUS_USB, vendor: 0x045e, product: 0x028e, version: 0x0110 };
        let dev = Device::create_as(&format!("Homeport controller {n}"), id, |f| {
            bits(f, UI_SET_EVBIT, [EV_KEY, EV_ABS])?;
            bits(f, UI_SET_KEYBIT, BUTTONS.iter().map(|b| b.1))?;
            bits(f, UI_SET_ABSBIT, [ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y])?;
            let axis = |code, minimum, maximum, fuzz, flat| crate::gamemode::UinputAbsSetup {
                code,
                absinfo: AbsInfo { value: 0, minimum, maximum, fuzz, flat, resolution: 0 },
            };
            for a in [
                axis(ABS_X, -32768, 32767, 16, 128),
                axis(ABS_Y, -32768, 32767, 16, 128),
                axis(ABS_RX, -32768, 32767, 16, 128),
                axis(ABS_RY, -32768, 32767, 16, 128),
                axis(ABS_Z, 0, 255, 0, 0),
                axis(ABS_RZ, 0, 255, 0, 0),
                axis(ABS_HAT0X, -1, 1, 0, 0),
                axis(ABS_HAT0Y, -1, 1, 0, 0),
            ] {
                ioctl_ptr(f, UI_ABS_SETUP, &a)?;
            }
            Ok(())
        })?;
        Ok(Self { dev, last: PadState::default() })
    }

    fn set(&mut self, s: &PadState) -> Result<()> {
        let old = self.last;
        let mut ev = vec![];
        for (bit, key) in BUTTONS {
            if (s.buttons ^ old.buttons) & bit != 0 {
                ev.push((EV_KEY, key, (s.buttons & bit != 0) as i32));
            }
        }
        let hat = |minus: u32, plus: u32, b: u32| -> i32 {
            match (b & minus != 0, b & plus != 0) {
                (true, false) => -1,
                (false, true) => 1,
                _ => 0,
            }
        };
        for (code, new, was) in [
            (ABS_X, s.lx as i32, old.lx as i32),
            (ABS_Y, s.ly as i32, old.ly as i32),
            (ABS_RX, s.rx as i32, old.rx as i32),
            (ABS_RY, s.ry as i32, old.ry as i32),
            (ABS_Z, s.lt as i32, old.lt as i32),
            (ABS_RZ, s.rt as i32, old.rt as i32),
            (ABS_HAT0X, hat(pad::LEFT, pad::RIGHT, s.buttons), hat(pad::LEFT, pad::RIGHT, old.buttons)),
            (ABS_HAT0Y, hat(pad::UP, pad::DOWN, s.buttons), hat(pad::UP, pad::DOWN, old.buttons)),
        ] {
            if new != was {
                ev.push((EV_ABS, code, new));
            }
        }
        self.last = *s;
        if ev.is_empty() { Ok(()) } else { self.dev.send(&ev) }
    }
}

/// The virtual controllers of one session (removed when it ends).
#[derive(Default)]
pub struct Pads {
    pads: [Option<Pad>; pad::MAX_PADS as usize],
    /// Made only to press the Steam button for the shortcut menu.
    shortcut_pad: Option<Pad>,
    failed: bool,
}

impl Pads {
    pub fn set(&mut self, n: u8, s: &PadState) {
        let Some(slot) = self.pads.get_mut(n as usize) else { return };
        if slot.is_none() {
            if self.failed {
                return;
            }
            match Pad::create(n + 1) {
                Ok(p) => {
                    tracing::info!("controller {} connected", n + 1);
                    *slot = Some(p);
                }
                Err(e) => {
                    tracing::warn!("couldn't add a controller: {e:#}");
                    self.failed = true;
                    return;
                }
            }
        }
        if let Some(p) = slot
            && let Err(e) = p.set(s)
        {
            tracing::debug!("controller input not delivered: {e:#}");
        }
    }

    pub fn remove(&mut self, n: u8) {
        if let Some(slot) = self.pads.get_mut(n as usize)
            && slot.take().is_some()
        {
            tracing::info!("controller {} disconnected", n + 1);
        }
    }

    /// Gets a controller ready for pressing the Steam button: the other
    /// side's first one, or one made for this. True if it was just made
    /// (Steam needs a moment to notice it).
    pub fn prepare_guide(&mut self) -> Result<bool> {
        if self.pads.iter().any(Option::is_some) || self.shortcut_pad.is_some() {
            return Ok(false);
        }
        self.shortcut_pad = Some(Pad::create(pad::MAX_PADS + 1)?);
        Ok(true)
    }

    /// Holds `held` (Steam button bits) on that controller, on top of what
    /// its real buttons do.
    pub fn hold_guide(&mut self, held: u32) -> Result<()> {
        let Some(p) = self.pads.iter_mut().flatten().next().or(self.shortcut_pad.as_mut()) else { return Ok(()) };
        let mut s = p.last;
        s.buttons = (s.buttons & !(pad::GUIDE | pad::A)) | held;
        p.set(&s)
    }
}

/// Presses the Steam button (with A for the quick access menu), without
/// holding the controllers while waiting, so other input keeps flowing.
pub async fn press_guide(pads: &tokio::sync::Mutex<Pads>, with_a: bool) -> Result<()> {
    if pads.lock().await.prepare_guide()? {
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    let mut steps = vec![(pad::GUIDE, 80)];
    if with_a {
        steps.extend([(pad::GUIDE | pad::A, 80), (pad::GUIDE, 40)]);
    }
    steps.push((0, 0));
    for (held, wait) in steps {
        pads.lock().await.hold_guide(held)?;
        tokio::time::sleep(Duration::from_millis(wait)).await;
    }
    Ok(())

}
