//! The screen being shared, whichever way: KDE's permission in Desktop Mode
//! (portal.rs), or gamescope's picture and virtual devices in Game Mode
//! (gamemode.rs).

use crate::config::Paths;
use crate::gamemode::{self, GameScreen};
use crate::portal::ScreenSession;
use anyhow::Result;
use homeport_proto::InputEvent;

pub enum Screen {
    Desktop(ScreenSession),
    Game(GameScreen),
}

impl Screen {
    /// `cursor_apart`: leave the pointer out of the picture if possible (Desktop Mode only).
    pub async fn start(paths: &Paths, cursor_apart: bool) -> Result<Self> {
        if gamemode::active() {
            tracing::info!("Game Mode: sharing gamescope's picture");
            return Ok(Self::Game(GameScreen::start()?));
        }
        Ok(Self::Desktop(ScreenSession::start(paths, cursor_apart).await?))
    }

    pub fn width(&self) -> u32 {
        match self {
            Self::Desktop(s) => s.shown().width,
            Self::Game(g) => g.width,
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Self::Desktop(s) => s.shown().height,
            Self::Game(g) => g.height,
        }
    }

    /// The screens that can be shown (more than one only with "share all
    /// screens" on a PC with several) and which one is showing.
    pub fn screens(&self) -> (Vec<homeport_proto::ScreenInfo>, u32) {
        match self {
            Self::Desktop(s) => (
                s.screens
                    .iter()
                    .enumerate()
                    .map(|(i, x)| homeport_proto::ScreenInfo {
                        name: if s.stand_in { "Stand-in screen (monitor off)".into() } else { format!("Screen {}", i + 1) },
                        width: x.width,
                        height: x.height,
                    })
                    .collect(),
                s.current_index() as u32,
            ),
            Self::Game(g) => {
                (vec![homeport_proto::ScreenInfo { name: "Game Mode".into(), width: g.width, height: g.height }], 0)
            }
        }
    }

    /// Shows another screen; false if there is no such screen.
    pub fn choose(&self, i: usize) -> bool {
        match self {
            Self::Desktop(s) => s.choose(i),
            Self::Game(_) => i == 0,
        }
    }

    /// Showing a stand-in screen because no monitor was on.
    pub fn stand_in(&self) -> bool {
        matches!(self, Self::Desktop(s) if s.stand_in)
    }

    /// The pointer travels apart from the picture (the phone draws it).
    pub fn cursor_apart(&self) -> bool {
        matches!(self, Self::Desktop(s) if s.cursor_apart)
    }

    /// Where the picture comes from.
    pub fn source(&self) -> Result<crate::video::Source<'_>> {
        Ok(match self {
            Self::Desktop(s) => crate::video::Source::PipeWire {
                fd: Some(anyhow::Context::context(s.pipewire_fd.as_ref(), "screen connection is gone")?),
                node_id: s.shown().node_id,
                target: None,
            },
            Self::Game(_) => {
                crate::video::Source::PipeWire { fd: None, node_id: 0, target: Some(gamemode::GAMESCOPE_NODE) }
            }
        })
    }

    pub async fn send(&self, ev: &InputEvent) -> Result<()> {
        match self {
            Self::Desktop(s) => s.send(ev).await,
            Self::Game(g) => g.send(ev),
        }
    }

    pub async fn close(self) {
        if let Self::Desktop(s) = self {
            s.close().await;
        }
    }
}
