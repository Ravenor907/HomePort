//! Starting Homeport whenever someone is logged in, as a Flatpak (a normal
//! install uses its own systemd service instead).
//!
//! It is a systemd user service tied to graphical-session.target, which both
//! Desktop Mode (Plasma) and Game Mode (gamescope-session) start, so phones
//! and other PCs can reach the PC in either mode. (KDE's start-at-login, used
//! before 0.6, only runs in Desktop Mode; it is turned off when this is set up.)

use anyhow::{Context, Result};
use ashpd::desktop::background::Background;
use std::path::PathBuf;

fn unit_name() -> String {
    format!("{}.service", homeport_control::app_id())
}

/// ~/.config/systemd/user on the real home (the Flatpak has access to just this).
pub(crate) fn unit_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/systemd/user")
}

fn unit_text() -> String {
    let id = homeport_control::app_id();
    format!(
        "[Unit]\n\
         Description=Homeport (lets your phone and other PCs reach this one)\n\
         PartOf=graphical-session.target\n\
         After=graphical-session.target\n\
         \n\
         [Service]\n\
         ExecStart=/usr/bin/flatpak run --command=homeport {id} run\n\
         # Flatpak moves the app out of this service's processes, so stopping\n\
         # it (logging out, switching to Game Mode) has to ask it to quit.\n\
         ExecStop=/usr/bin/flatpak run --command=homeport {id} quit\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=graphical-session.target\n"
    )
}

/// Asks systemd to read its unit files again.
pub(crate) async fn reload_systemd() -> Result<()> {
    let bus = zbus::Connection::session().await?;
    bus.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "Reload",
        &(),
    )
    .await
    .context("systemd didn't reload")?;
    Ok(())
}

/// Turns KDE's own start-at-login entry off (it would start a second copy in Desktop Mode).
async fn stop_kde_autostart() {
    let r = Background::request()
        .reason("Homeport now starts by itself in Desktop Mode and Game Mode.")
        .auto_start(false)
        .command(["homeport", "run"])
        .dbus_activatable(false)
        .send()
        .await;
    if let Err(e) = r {
        tracing::info!("couldn't turn off KDE's start-at-login entry: {e}");
    }
}

/// Starts (or stops starting) Homeport whenever someone is logged in, and remembers the choice.
pub async fn set(on: bool) -> Result<()> {
    let dir = unit_dir();
    let unit = dir.join(unit_name());
    let wants = dir.join("graphical-session.target.wants");
    let link = wants.join(unit_name());
    if on {
        std::fs::create_dir_all(&wants).context("can't write systemd's settings (~/.config/systemd/user)")?;
        std::fs::write(&unit, unit_text())?;
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(format!("../{}", unit_name()), &link)?;
    } else {
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&unit);
    }
    if let Err(e) = reload_systemd().await {
        tracing::info!("{e:#} (it takes effect at the next login)");
    }
    stop_kde_autostart().await;
    let file = homeport_control::autostart_file();
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&file, if on { "on" } else { "off" })?;
    Ok(())
}

/// Starts or restarts the service now (`restart`: stop it first, so a newly
/// installed version runs). Fails if the service isn't set up.
pub async fn service_now(restart: bool) -> Result<()> {
    anyhow::ensure!(unit_dir().join(unit_name()).exists(), "the Homeport service isn't set up");
    let bus = zbus::Connection::session().await?;
    let method = if restart { "RestartUnit" } else { "StartUnit" };
    bus.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        method,
        &(unit_name(), "replace"),
    )
    .await
    .with_context(|| format!("systemd didn't {}", if restart { "restart Homeport" } else { "start Homeport" }))?;
    Ok(())
}

/// True when this copy is the service's own (so systemd starts it again after
/// it exits with an error code): the process systemd started for this copy
/// (SYSTEMD_EXEC_PID, seen from inside the sandbox too) is the service's main
/// process. (Flatpak moves its apps out of the service's process group, so
/// asking systemd which unit the process belongs to doesn't tell.)
pub async fn running_as_service() -> bool {
    let Some(pid) = std::env::var("SYSTEMD_EXEC_PID").ok().and_then(|p| p.parse::<u32>().ok()) else { return false };
    let check = async {
        let bus = zbus::Connection::session().await?;
        let path: zbus::OwnedObjectPath = bus
            .call_method(
                Some("org.freedesktop.systemd1"),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "LoadUnit",
                &(unit_name(),),
            )
            .await?
            .body()
            .deserialize()?;
        let main: zbus::OwnedVariant = bus
            .call_method(
                Some("org.freedesktop.systemd1"),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.systemd1.Service", "MainPID"),
            )
            .await?
            .body()
            .deserialize()?;
        anyhow::Ok(u32::try_from(main).unwrap_or(0))
    };
    match check.await {
        Ok(main) => main == pid,
        Err(e) => {
            tracing::debug!("couldn't ask systemd about the service: {e:#}");
            false
        }
    }
}

/// Whether starting at login is on (as set here).
pub fn is_on() -> bool {
    unit_dir().join("graphical-session.target.wants").join(unit_name()).exists()
}

/// At start: the first time, turn on starting at login; after an update from
/// 0.5 or older, move it from KDE's start-at-login to the service.
pub async fn first_run() {
    if homeport_control::flatpak_id().is_none() {
        return;
    }
    let choice = std::fs::read_to_string(homeport_control::autostart_file()).ok();
    let want = choice.as_deref().map(str::trim) != Some("off");
    // Also when the service file is from an earlier version.
    let current = std::fs::read_to_string(unit_dir().join(unit_name())).ok().as_deref() == Some(unit_text().as_str());
    if want && (!is_on() || !current) {
        match set(true).await {
            Ok(()) => tracing::info!("Homeport will start in Desktop Mode and Game Mode"),
            Err(e) => tracing::warn!("{e:#}"),
        }
    }
}
