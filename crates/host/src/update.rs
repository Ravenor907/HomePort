//! Updating by itself (Flatpak only). The Flatpak remembers where it came
//! from (Homeport's update site), and Flatpak's own update portal checks it
//! every half hour. When a new version is there and no one is connected, it
//! is installed and Homeport restarts into it.
//!
//! Installing goes through Flatpak itself, as a one-off systemd job outside
//! the sandbox (`flatpak update`), because the portal's own installer asks on
//! screen the first time, which nobody may be there to answer (a handheld in
//! a bag, Game Mode). Flatpak checks the update's signature either way.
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

pub fn set_status(server: &Server, text: Option<String>) {
    let mut live = server.live.lock().unwrap();
    if live.update_status != text {
        live.update_status = text;
        drop(live);
        server.bump();
    }
}

/// Restarts into the newly installed version. As the service, exiting with an
/// error code makes systemd start it again; otherwise the service is started
/// (its new copy waits for this one to leave) before this copy leaves. Without
/// a service, the new version starts at the next login.
pub async fn restart_into_new(server: &Server) {
    if crate::autostart::running_as_service().await {
        server.event("Restarting into the new version.");
        tokio::time::sleep(Duration::from_millis(300)).await;
        std::process::exit(75);
    }
    match crate::autostart::service_now(false).await {
        Ok(()) => {
            server.event("Handing over to the new version.");
            tokio::time::sleep(Duration::from_millis(300)).await;
            std::process::exit(0);
        }
        Err(e) => {
            tracing::info!("can't restart by itself: {e:#}");
            set_status(server, Some("Updated. The new version starts the next time you log in.".into()));
        }
    }
}

/// Waits until updates may be installed: switched on and no one connected
/// (or connecting, or sending files).
async fn wait_until_free(server: &Server) {
    let mut said_off = false;
    loop {
        let on = server.settings().auto_update;
        if on && !server.busy() {
            return;
        }
        if !on && !said_off {
            set_status(server, Some("A new version is ready. Turn on \"Install updates by themselves\" to get it, or update Homeport in Discover.".into()));
            said_off = true;
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// "--user" or "--system": the Flatpak installation Homeport is in.
fn installation() -> &'static str {
    let info = std::fs::read_to_string("/.flatpak-info").unwrap_or_default();
    let user = info.lines().any(|l| l.starts_with("app-path=") && l.contains("/.local/share/flatpak/"));
    if user { "--user" } else { "--system" }
}

async fn unit_property(bus: &zbus::Connection, unit: &str, iface: &str, name: &str) -> Result<zbus::OwnedVariant> {
    let path: zbus::OwnedObjectPath = bus
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "LoadUnit",
            &(unit,),
        )
        .await?
        .body()
        .deserialize()?;
    Ok(bus
        .call_method(
            Some("org.freedesktop.systemd1"),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, name),
        )
        .await?
        .body()
        .deserialize()?)
}

/// Installs the new version with `flatpak update`, run by systemd outside the
/// sandbox, and waits for it (up to 20 minutes).
async fn install_with_flatpak() -> Result<()> {
    let id = homeport_control::app_id();
    let unit = format!("{id}.Update.service");
    let text = format!(
        "[Unit]\n\
         Description=Homeport update (installs a new version of Homeport)\n\
         \n\
         [Service]\n\
         Type=oneshot\n\
         ExecStart=/usr/bin/flatpak update {} -y --noninteractive {id}\n",
        installation()
    );
    let dir = crate::autostart::unit_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&unit);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&path, &text)?;
        crate::autostart::reload_systemd().await?;
    }
    let bus = zbus::Connection::session().await?;
    let systemd = |path: &str, iface: &'static str, method: &'static str| {
        (Some("org.freedesktop.systemd1"), path.to_string(), Some(iface), method)
    };
    // An earlier failure would otherwise still show afterwards.
    let (d, p, i, m) = systemd("/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "ResetFailedUnit");
    let _ = bus.call_method(d, p.as_str(), i, m, &(unit.as_str(),)).await;
    let (d, p, i, m) = systemd("/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "StartUnit");
    let job: zbus::OwnedObjectPath = bus
        .call_method(d, p.as_str(), i, m, &(unit.as_str(), "replace"))
        .await
        .context("systemd didn't start the update")?
        .body()
        .deserialize()?;
    // The job object exists until the update has finished. (A finished one-off
    // job is forgotten at once, so its unit can't tell when it ran.)
    let started = std::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (d, p, i, m) = systemd(job.as_str(), "org.freedesktop.DBus.Properties", "Get");
        if bus.call_method(d, p.as_str(), i, m, &("org.freedesktop.systemd1.Job", "State")).await.is_err() {
            break;
        }
        anyhow::ensure!(started.elapsed() < Duration::from_secs(20 * 60), "the update took too long");
    }
    // A failed update stays known as failed; a finished one is gone.
    let state = String::try_from(unit_property(&bus, &unit, "org.freedesktop.systemd1.Unit", "ActiveState").await?)
        .unwrap_or_default();
    anyhow::ensure!(state != "failed", "flatpak update failed (see: journalctl --user -u {unit})");
    Ok(())
}

/// `homeport update`: installs a new version now (the running Homeport
/// notices it and restarts into it when no one is connected).
pub async fn install_now() -> Result<()> {
    anyhow::ensure!(homeport_control::flatpak_id().is_some(), "only the Flatpak updates itself");
    install_with_flatpak().await
}

/// Installs through the portal instead (asks on screen the first time).
async fn install_with_portal(
    monitor: &ashpd::flatpak::update_monitor::UpdateMonitor,
    progress: &mut (impl futures_util::Stream<Item = ashpd::flatpak::update_monitor::UpdateProgress> + Unpin),
) -> std::result::Result<(), String> {
    monitor.update(None, Default::default()).await.map_err(|e| format!("the update couldn't start: {e}"))?;
    loop {
        let Some(p) = progress.next().await else { return Err("the update stopped".to_string()) };
        match p.status() {
            Some(UpdateStatus::Done) | Some(UpdateStatus::Empty) => return Ok(()),
            Some(UpdateStatus::Failed) => {
                return Err(p.error_message().or(p.error()).unwrap_or("unknown error").to_string());
            }
            _ => {}
        }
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
            let outcome = match install_with_flatpak().await {
                Ok(()) => Ok(()),
                Err(e) => {
                    tracing::info!("installing with flatpak didn't work ({e:#}); asking Flatpak's portal");
                    install_with_portal(&monitor, &mut progress).await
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
        // The new version is on disk: restart into it, unless someone
        // connected in the meantime.
        wait_until_free(server).await;
        set_status(server, Some("Updated. Restarting…".into()));
        server.event("Homeport was updated and restarts now.");
        tokio::time::sleep(Duration::from_millis(500)).await;
        if server.busy() {
            // Someone just connected: wait for them, then restart.
            wait_until_free(server).await;
        }
        restart_into_new(server).await;
    }
    Ok(())
}
