//! Updating by itself (Flatpak only). The Flatpak remembers where it came
//! from (Homeport's update site), and Flatpak's own update portal checks it
//! about every half hour. When a new version is there and no one is
//! connected, it is installed and Homeport restarts into it.
//!
//! Discover shows the same updates, and installing one there also works: the
//! running Homeport notices and restarts into it when no one is connected.

use crate::server::Server;
use anyhow::{Context, Result};
use ashpd::flatpak::{Flatpak, update_monitor::UpdateStatus};
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::Duration;

pub async fn run(server: Arc<Server>) {
    if homeport_control::flatpak_id().is_none() {
        return;
    }
    loop {
        if let Err(e) = watch(&server).await {
            tracing::info!("update check unavailable: {e:#}");
        }
        tokio::time::sleep(Duration::from_secs(15 * 60)).await;
    }
}

fn set_status(server: &Server, text: Option<String>) {
    let mut live = server.live.lock().unwrap();
    if live.update_status != text {
        live.update_status = text;
        drop(live);
        server.bump();
    }
}

/// Waits until updates may be installed: switched on and no one connected.
async fn wait_until_free(server: &Server) {
    let mut said_off = false;
    loop {
        let on = server.settings().auto_update;
        if on && !server.has_session() {
            return;
        }
        if !on && !said_off {
            set_status(server, Some("A new version is ready. Turn on \"Install updates by themselves\" to get it, or update Homeport in Discover.".into()));
            said_off = true;
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

async fn watch(server: &Arc<Server>) -> Result<()> {
    let fp = Flatpak::new().await.context("Flatpak's portal isn't available")?;
    let monitor = fp.create_update_monitor(Default::default()).await.context("couldn't watch for updates")?;
    let mut available = monitor.receive_update_available().await?;
    let mut progress = monitor.receive_progress().await?;
    tracing::info!("watching for updates");
    while let Some(info) = available.next().await {
        let (running, local, remote) = (info.running_commit(), info.local_commit(), info.remote_commit());
        tracing::info!(running, local, remote, "update available");
        let download = !remote.is_empty() && remote != local;
        if !download && local == running {
            continue;
        }
        wait_until_free(server).await;
        if download {
            set_status(server, Some("Installing a new version…".into()));
            server.event("A new version of Homeport is being installed.");
            monitor.update(None, Default::default()).await.context("the update couldn't start")?;
            let outcome = loop {
                let Some(p) = progress.next().await else { break Err("the update stopped".to_string()) };
                match p.status() {
                    Some(UpdateStatus::Done) => break Ok(()),
                    Some(UpdateStatus::Empty) => break Ok(()),
                    Some(UpdateStatus::Failed) => {
                        break Err(p.error_message().or(p.error()).unwrap_or("unknown error").to_string());
                    }
                    _ => {}
                }
            };
            if let Err(why) = outcome {
                // Most likely the new version needs a new permission, which
                // only Discover may grant.
                let text = format!("The new version couldn't install by itself ({why}). Update Homeport in Discover.");
                server.event(text.clone());
                set_status(server, Some(text));
                continue;
            }
        }
        // The new version is on disk: restart into it (systemd starts it again),
        // unless someone connected in the meantime.
        wait_until_free(server).await;
        set_status(server, Some("Updated. Restarting…".into()));
        server.event("Homeport was updated and restarts now.");
        tokio::time::sleep(Duration::from_millis(500)).await;
        std::process::exit(75);
    }
    Ok(())
}
