//! The PC's clipboard, through KDE's clipboard service (Klipper, part of Plasma).
//! Text only. Passwords copied from password managers are kept out by KDE.
//!
//! Klipper can come and go (a desktop restart takes it with it), so this module
//! watches its name on the bus and reports every change: text copied on the PC,
//! text too long for the phone, and whether the clipboard works at all.

use anyhow::{Context, Result};
use futures_util::StreamExt;
use homeport_proto::MAX_CLIPBOARD;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// What the session hears from the clipboard: text copied on the PC (or a word
/// that it is too long for the phone), and whether the PC's clipboard works.
#[derive(Debug, Clone, PartialEq)]
pub enum ClipEvent {
    /// Text newly copied on the PC.
    Text(String),
    /// Text copied on the PC is longer than the phone accepts; nothing was sent.
    TooLong,
    /// The PC's clipboard service went away (`false`) or came back (`true`).
    State(bool),
}

#[zbus::proxy(interface = "org.kde.klipper.klipper", default_service = "org.kde.klipper", default_path = "/klipper")]
trait Klipper {
    #[zbus(name = "getClipboardContents")]
    fn get_clipboard_contents(&self) -> zbus::Result<String>;

    #[zbus(name = "setClipboardContents")]
    fn set_clipboard_contents(&self, text: &str) -> zbus::Result<()>;

    #[zbus(signal, name = "clipboardHistoryUpdated")]
    fn clipboard_history_updated(&self) -> zbus::Result<()>;
}

pub struct Clipboard {
    shared: Arc<Shared>,
    watcher: tokio::task::JoinHandle<()>,
}

struct Shared {
    klipper: KlipperProxy<'static>,
    /// Whether the clipboard works right now (Klipper is there and answers).
    on: AtomicBool,
    /// The text last sent or received, so a change isn't echoed back.
    last: Mutex<String>,
    tx: mpsc::Sender<ClipEvent>,
}

impl Clipboard {
    /// Starts watching the clipboard. Events arrive on the returned channel; what
    /// is already on the clipboard is not sent.
    pub async fn start() -> Result<(Self, mpsc::Receiver<ClipEvent>)> {
        let conn = zbus::Connection::session().await?;
        let (tx, mut rx) = mpsc::channel(8);
        let shared = Arc::new(Shared {
            klipper: KlipperProxy::new(&conn).await?,
            on: AtomicBool::new(false),
            last: Mutex::default(),
            tx,
        });
        let s = shared.clone();
        let watcher = tokio::spawn(async move {
            if let Err(e) = s.watch(&conn).await {
                tracing::info!("Clipboard sharing is off: {e:#}");
            }
        });
        // The watcher's first word is the starting state. It is not passed on: the session
        // sends it from is_on. A desktop that hangs must not hold up the phone: then it follows later.
        let _ = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await;
        Ok((Self { shared, watcher }, rx))
    }

    /// Whether the PC's clipboard works right now.
    pub fn is_on(&self) -> bool {
        self.shared.on.load(Ordering::Relaxed)
    }

    /// Puts text from the phone on the PC's clipboard. Failing means the
    /// clipboard isn't working: the state goes off and the session is told.
    pub async fn set(&self, text: &str) -> Result<()> {
        if !worth_sending(text) {
            return Ok(());
        }
        *self.shared.last.lock().unwrap() = text.to_string();
        let r = self.shared.klipper.set_clipboard_contents(text).await;
        // Never waits: the session itself calls this, and it is the one that empties the channel.
        if r.is_err() && self.shared.turned(false) {
            let _ = self.shared.tx.try_send(ClipEvent::State(false));
        }
        r.context("couldn't put the text on the PC's clipboard")
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}

impl Shared {
    /// Follows the clipboard, and Klipper itself coming and going. No polling: the bus says both.
    async fn watch(&self, conn: &zbus::Connection) -> Result<()> {
        let bus = zbus::fdo::DBusProxy::new(conn).await?;
        let mut owners = bus.receive_name_owner_changed_with_args(&[(0, "org.kde.klipper")]).await?;
        let mut changes = self.klipper.receive_clipboard_history_updated().await?;
        self.turned(self.note_current().await);
        let _ = self.tx.send(ClipEvent::State(self.on.load(Ordering::Relaxed))).await;
        loop {
            tokio::select! {
                Some(_) = changes.next() => {
                    // One failed read changes nothing: if the service is gone, its name goes too.
                    if let Ok(text) = self.klipper.get_clipboard_contents().await {
                        self.state(true).await;
                        self.forward(text).await;
                    }
                }
                Some(change) = owners.next() => {
                    let mut works = false;
                    if change.args()?.new_owner().is_some() {
                        // Its name is there a moment before it answers, so try for a few seconds.
                        for _ in 0..10 {
                            works = self.note_current().await;
                            if works { break }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                        }
                    }
                    self.state(works).await;
                }
                else => anyhow::bail!("the session bus is gone"),
            }
        }
    }

    /// Remembers what is on the clipboard now, so it isn't sent as new. False: Klipper doesn't answer.
    async fn note_current(&self) -> bool {
        let Ok(text) = self.klipper.get_clipboard_contents().await else { return false };
        *self.last.lock().unwrap() = text;
        true
    }

    /// Notes whether the clipboard works; true when that is news.
    fn turned(&self, on: bool) -> bool {
        let news = self.on.swap(on, Ordering::Relaxed) != on;
        if news && !on {
            tracing::info!("Clipboard sharing is off: the PC's clipboard service isn't running");
        }
        news
    }

    async fn state(&self, on: bool) {
        if self.turned(on) {
            let _ = self.tx.send(ClipEvent::State(on)).await;
        }
    }

    /// Sends text copied on the PC to the session, or says it is too long for the phone.
    async fn forward(&self, text: String) {
        if text.len() > MAX_CLIPBOARD {
            let _ = self.tx.send(ClipEvent::TooLong).await;
        } else if worth_sending(&text) && *self.last.lock().unwrap() != text {
            *self.last.lock().unwrap() = text.clone();
            let _ = self.tx.send(ClipEvent::Text(text)).await;
        }
    }
}

fn worth_sending(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_CLIPBOARD
}
