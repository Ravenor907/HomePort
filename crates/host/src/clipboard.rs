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
    /// Whether the clipboard works right now (Klipper is there and accepts text).
    on: Arc<AtomicBool>,
    /// The text last sent or received, so a change isn't echoed back.
    last: Arc<Mutex<String>>,
    /// Sends state changes from `set` failures into the session's event stream.
    tx: mpsc::Sender<ClipEvent>,
    watcher: tokio::task::JoinHandle<()>,
}

impl Clipboard {
    /// Starts watching the clipboard. Events arrive on the returned channel.
    ///
    /// The watcher's first word is the starting state, read here, so `is_on` is
    /// right as soon as this returns. What is already on the clipboard is not sent.
    pub async fn start() -> Result<(Self, mpsc::Receiver<ClipEvent>)> {
        let conn = zbus::Connection::session().await?;
        let (tx, rx) = mpsc::channel(8);
        let on = Arc::new(AtomicBool::new(false));
        let last = Arc::new(Mutex::new(String::new()));
        let (o, l, t) = (on.clone(), last.clone(), tx.clone());
        let mut rx = rx;
        let watcher = tokio::spawn(async move { watch(conn, t, o, l).await });
        // The watcher always says its starting state first; reading it here keeps
        // is_on accurate. It is not passed on: the session sends it from is_on.
        // A desktop that hangs must not hold up the phone: then the state follows later.
        let _ = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await;
        Ok((Self { on, last, tx, watcher }, rx))
    }

    /// Whether the PC's clipboard works right now.
    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// Puts text from the phone on the PC's clipboard. Failing means the
    /// clipboard isn't working: the state goes off and the session is told.
    pub async fn set(&self, text: &str) -> Result<()> {
        if !worth_sending(text) {
            return Ok(());
        }
        *self.last.lock().unwrap() = text.to_string();
        let conn = zbus::Connection::session().await?;
        let proxy = KlipperProxy::new(&conn)
            .await
            .context("KDE's clipboard isn't running")?;
        match proxy.set_clipboard_contents(text).await {
            Ok(()) => Ok(()),
            Err(e) => {
                self.off();
                Err(e).context("couldn't put the text on the PC's clipboard")
            }
        }
    }

    /// Marks the clipboard as not working and tells the session, once. Never waits:
    /// the session itself calls this, and it is the one that empties the channel.
    fn off(&self) {
        if self.on.swap(false, Ordering::Relaxed) {
            tracing::info!("Clipboard sharing is off: the PC's clipboard stopped working");
            let _ = self.tx.try_send(ClipEvent::State(false));
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}

/// Watches Klipper's name on the bus and follows its clipboard. No polling: the
/// bus says when the name appears or goes away. Says the starting state first.
async fn watch(conn: zbus::Connection, tx: mpsc::Sender<ClipEvent>, on: Arc<AtomicBool>, last: Arc<Mutex<String>>) {
    let dbus = match zbus::fdo::DBusProxy::new(&conn).await {
        Ok(d) => d,
        Err(e) => {
            tracing::info!("Clipboard sharing is off: no session bus ({e:#})");
            on.store(false, Ordering::Relaxed);
            let _ = tx.send(ClipEvent::State(false)).await;
            return;
        }
    };
    // Only the changes of Klipper's own name interest us.
    let mut owners = match dbus
        .receive_name_owner_changed_with_args(&[(0, "org.kde.klipper")])
        .await
    {
        Ok(s) => s,
        Err(e) => {
            tracing::info!("Clipboard sharing is off: can't watch the clipboard service ({e:#})");
            on.store(false, Ordering::Relaxed);
            let _ = tx.send(ClipEvent::State(false)).await;
            return;
        }
    };
    // What is already there when this starts does not get sent.
    let mut attached: Option<Attached> = None;
    if let Ok(owner) = dbus.get_name_owner("org.kde.klipper".try_into().unwrap()).await
        && !owner.as_str().is_empty()
    {
        attached = attach(&conn, &last).await.ok();
    }
    // Say the starting state once, so the session knows it right away.
    let now_on = attached.is_some();
    on.store(now_on, Ordering::Relaxed);
    if !now_on {
        tracing::info!("Clipboard sharing is off: the PC's clipboard service isn't running");
    }
    let _ = tx.send(ClipEvent::State(now_on)).await;
    loop {
        // While Klipper is there, follow its clipboard; when its name goes, let go.
        // The select only reports what happened; the state changes are applied
        // after it, so nothing is borrowed across the handlers.
        enum Happened {
            /// A clipboard change signal arrived.
            Clip,
            /// The change stream ended: Klipper is gone.
            ClipGone,
            /// Klipper's name changed (None: the bus itself went away).
            Owner(Option<zbus::fdo::NameOwnerChanged>),
        }
        let happened = if let Some(a) = attached.as_mut() {
            tokio::select! {
                c = a.changes.next() => {
                    if c.is_some() { Happened::Clip } else { Happened::ClipGone }
                }
                o = owners.next() => Happened::Owner(o),
            }
        } else {
            match owners.next().await {
                Some(o) => Happened::Owner(Some(o)),
                // The bus went away: nothing left to watch.
                None => return,
            }
        };
        match happened {
            Happened::Clip => {
                // Re-borrow now that the select is done.
                let a = attached.as_mut().unwrap();
                // One failed read changes nothing: if the service is gone, its name goes too.
                if let Ok(t) = a.proxy.get_clipboard_contents().await {
                    // It answers, so it works (again, after a failed `set`).
                    set_state(&on, &tx, true).await;
                    forward(&t, &last, &tx).await;
                }
            }
            Happened::ClipGone => {
                attached = None;
                set_state(&on, &tx, false).await;
            }
            Happened::Owner(change) => {
                let Some(change) = change else { return };
                let owned = change.args().map(|a| a.new_owner().is_some()).unwrap_or(false);
                if owned {
                    // Klipper is back: what it holds now is not sent, only later changes.
                    // Its name is there a moment before it answers, so try for a few seconds.
                    for _ in 0..10 {
                        attached = attach(&conn, &last).await.ok();
                        if attached.is_some() {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    set_state(&on, &tx, attached.is_some()).await;
                } else if attached.take().is_some() {
                    set_state(&on, &tx, false).await;
                }
            }
        }
    }
}

/// The Klipper proxy plus its change stream, while the service is there.
struct Attached {
    proxy: KlipperProxy<'static>,
    changes: clipboardHistoryUpdatedStream,
}

/// Connects to Klipper and reads what is already on the clipboard, so it isn't
/// sent as a change.
async fn attach(conn: &zbus::Connection, last: &Arc<Mutex<String>>) -> Result<Attached> {
    let proxy = KlipperProxy::new(conn).await?;
    let current = proxy.get_clipboard_contents().await.context("KDE's clipboard isn't running")?;
    *last.lock().unwrap() = current;
    let changes = proxy.receive_clipboard_history_updated().await?;
    Ok(Attached { proxy, changes })
}

/// Sends one clipboard change, or says it was too long for the phone.
async fn forward(text: &str, last: &Arc<Mutex<String>>, tx: &mpsc::Sender<ClipEvent>) {
    if text.trim().is_empty() {
        return;
    }
    if text.len() > MAX_CLIPBOARD {
        let _ = tx.send(ClipEvent::TooLong).await;
        return;
    }
    {
        let mut last = last.lock().unwrap();
        if *last == text {
            return;
        }
        *last = text.to_string();
    }
    let _ = tx.send(ClipEvent::Text(text.to_string())).await;
}

/// Tells the session the clipboard state changed, and logs it going off.
async fn set_state(on: &Arc<AtomicBool>, tx: &mpsc::Sender<ClipEvent>, now: bool) {
    if on.swap(now, Ordering::Relaxed) != now {
        if !now {
            tracing::info!("Clipboard sharing is off: the PC's clipboard service isn't running");
        }
        let _ = tx.send(ClipEvent::State(now)).await;
    }
}

fn worth_sending(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_CLIPBOARD
}
