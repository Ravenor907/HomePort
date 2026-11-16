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

pub struct ScreenSession {
    rd: RemoteDesktop,
    session: Session<RemoteDesktop>,
    pub node_id: u32,
    /// Size of the shared screen in desktop (logical) pixels.
    pub width: u32,
    pub height: u32,
    /// PipeWire connection that carries the screen frames.
    pub pipewire_fd: Option<OwnedFd>,
    /// The pointer travels apart from the picture (the phone draws it).
    pub cursor_apart: bool,
}

impl ScreenSession {
    /// `cursor_apart`: leave the mouse pointer out of the picture and send it
    /// separately, if KDE can.
    pub async fn start(paths: &Paths, cursor_apart: bool) -> Result<Self> {
        let rd = RemoteDesktop::new()
            .await
            .context("KDE's remote desktop service isn't available")?;
        let sc = Screencast::new().await.context("KDE's screen sharing service isn't available")?;
        let session = rd.create_session(Default::default()).await?;

        let token = std::fs::read_to_string(paths.restore_token()).ok();
        let token = token.as_deref().map(str::trim).filter(|t| !t.is_empty());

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
                .set_sources(SourceType::MONITOR)
                .set_multiple(false),
        )
        .await
        .context("couldn't ask to share the screen")?;

        tracing::info!(
            restoring = token.is_some(),
            "asking KDE for screen and input access (a window may appear on the PC)"
        );
        let resp = rd
            .start(&session, None, Default::default())
            .await?
            .response()
            .context("screen sharing was not allowed on the PC")?;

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
        let stream = resp
            .streams()
            .first()
            .context("no screen was shared")?
            .clone();
        let (w, h) = stream.size().unwrap_or((1920, 1080));
        let fd = sc
            .open_pipe_wire_remote(&session, Default::default())
            .await
            .context("couldn't open the screen video connection")?;

        Ok(Self {
            rd,
            session,
            node_id: stream.pipe_wire_node_id(),
            width: w.max(1) as u32,
            height: h.max(1) as u32,
            pipewire_fd: Some(fd),
            cursor_apart,
        })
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
                let x = (x.clamp(0.0, 1.0) as f64) * self.width as f64;
                let y = (y.clamp(0.0, 1.0) as f64) * self.height as f64;
                self.rd
                    .notify_pointer_motion_absolute(
                        s,
                        self.node_id,
                        x,
                        y,
                        NotifyPointerMotionAbsoluteOptions::default(),
                    )
                    .await?
            }
            InputEvent::Button { code, pressed } => {
                self.rd
                    .notify_pointer_button(s, *code as i32, key_state(*pressed), NotifyPointerButtonOptions::default())
                    .await?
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
