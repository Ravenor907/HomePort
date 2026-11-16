//! The PC's clipboard, through KDE's clipboard service (Klipper, part of Plasma).
//! Text only. Passwords copied from password managers are kept out by KDE.

use anyhow::{Context, Result};
use futures_util::StreamExt;
use homeport_proto::MAX_CLIPBOARD;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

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
    proxy: KlipperProxy<'static>,
    /// The text last sent or received, so a change isn't echoed back.
    last: Arc<Mutex<String>>,
    watcher: tokio::task::JoinHandle<()>,
}

impl Clipboard {
    /// Starts watching the clipboard. Text newly copied on the PC arrives on
    /// the returned channel; what is already there when this starts does not.
    pub async fn start() -> Result<(Self, mpsc::Receiver<String>)> {
        let conn = zbus::Connection::session().await?;
        let proxy = KlipperProxy::new(&conn).await?;
        let current = proxy
            .get_clipboard_contents()
            .await
            .context("KDE's clipboard isn't running (the Clipboard item in the system tray)")?;
        let last = Arc::new(Mutex::new(current));
        let mut changes = proxy.receive_clipboard_history_updated().await?;
        let (tx, rx) = mpsc::channel(4);
        let (p, l) = (proxy.clone(), last.clone());
        let watcher = tokio::spawn(async move {
            while changes.next().await.is_some() {
                let Ok(text) = p.get_clipboard_contents().await else { continue };
                if !worth_sending(&text) {
                    continue;
                }
                {
                    let mut last = l.lock().unwrap();
                    if *last == text {
                        continue;
                    }
                    *last = text.clone();
                }
                if tx.send(text).await.is_err() {
                    break;
                }
            }
        });
        Ok((Self { proxy, last, watcher }, rx))
    }

    /// Puts text from the phone on the PC's clipboard.
    pub async fn set(&self, text: &str) -> Result<()> {
        if !worth_sending(text) {
            return Ok(());
        }
        *self.last.lock().unwrap() = text.to_string();
        self.proxy.set_clipboard_contents(text).await?;
        Ok(())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}

fn worth_sending(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_CLIPBOARD
}
