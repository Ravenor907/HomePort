//! The shortcut menu of the phone and of other PCs: keys that are hard to
//! press there, pressed here the way this desktop expects.

use homeport_proto::Shortcut;

const KEY_ESC: u32 = 1;
const KEY_TAB: u32 = 15;
const KEY_D: u32 = 32;
const KEY_L: u32 = 38;
const KEY_LEFTALT: u32 = 56;
const KEY_F4: u32 = 62;
const KEY_SYSRQ: u32 = 99;
const KEY_LEFTMETA: u32 = 125;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    Kde,
    Gnome,
    GameMode,
    Other,
}

impl Desktop {
    pub fn current() -> Self {
        if crate::gamemode::active() {
            return Self::GameMode;
        }
        Self::from_env(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
    }

    fn from_env(d: &str) -> Self {
        let has = |name: &str| d.split(':').any(|p| p.eq_ignore_ascii_case(name));
        if has("gamescope") {
            Self::GameMode
        } else if has("KDE") {
            Self::Kde
        } else if has("GNOME") {
            Self::Gnome
        } else {
            Self::Other
        }
    }

    /// The shortcuts that work here.
    pub fn shortcuts(self) -> Vec<Shortcut> {
        use Shortcut::*;
        match self {
            Self::Kde => vec![SwitchWindow, CloseWindow, AppMenu, ShowDesktop, TaskManager, Screenshot, Lock],
            Self::Gnome => vec![SwitchWindow, CloseWindow, AppMenu, Screenshot, Lock],
            Self::GameMode => vec![SteamMenu, QuickMenu],
            Self::Other => vec![SwitchWindow, CloseWindow, Screenshot],
        }
    }
}

/// What pressing a shortcut means here.
#[derive(Debug, PartialEq, Eq)]
pub enum Press {
    /// Hold these keys in order, then let go in reverse (evdev codes).
    Keys(Vec<u32>),
    /// The controller's Steam button (with A for the quick access menu).
    Guide { with_a: bool },
}

pub fn press(desktop: Desktop, s: Shortcut) -> Option<Press> {
    use Shortcut::*;
    if !desktop.shortcuts().contains(&s) {
        return None;
    }
    Some(match s {
        SwitchWindow => Press::Keys(vec![KEY_LEFTALT, KEY_TAB]),
        CloseWindow => Press::Keys(vec![KEY_LEFTALT, KEY_F4]),
        AppMenu => Press::Keys(vec![KEY_LEFTMETA]),
        ShowDesktop => Press::Keys(vec![KEY_LEFTMETA, KEY_D]),
        // KDE's System Monitor.
        TaskManager => Press::Keys(vec![KEY_LEFTMETA, KEY_ESC]),
        Screenshot => Press::Keys(vec![KEY_SYSRQ]),
        Lock => Press::Keys(vec![KEY_LEFTMETA, KEY_L]),
        SteamMenu => Press::Guide { with_a: false },
        QuickMenu => Press::Guide { with_a: true },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktops_and_shortcuts() {
        assert_eq!(Desktop::from_env("KDE"), Desktop::Kde);
        assert_eq!(Desktop::from_env("ubuntu:GNOME"), Desktop::Gnome);
        assert_eq!(Desktop::from_env("gamescope"), Desktop::GameMode);
        assert_eq!(Desktop::from_env(""), Desktop::Other);
        assert_eq!(press(Desktop::Kde, Shortcut::SwitchWindow), Some(Press::Keys(vec![KEY_LEFTALT, KEY_TAB])));
        assert_eq!(press(Desktop::GameMode, Shortcut::QuickMenu), Some(Press::Guide { with_a: true }));
        assert_eq!(press(Desktop::GameMode, Shortcut::Lock), None);
        assert_eq!(press(Desktop::Gnome, Shortcut::TaskManager), None);
        for d in [Desktop::Kde, Desktop::Gnome, Desktop::GameMode, Desktop::Other] {
            for s in d.shortcuts() {
                assert!(press(d, s).is_some(), "{d:?} {s:?}");
            }
        }
    }
}
