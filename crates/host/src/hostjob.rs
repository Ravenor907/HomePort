//! One-off jobs that run outside the Flatpak sandbox, started through the
//! user's systemd: the unit is written to ~/.config/systemd/user, started, and
//! waited for. (Updates use this for `flatpak update`; a stand-in screen uses
//! it to set its size with KDE's `kscreen-doctor`.)

use anyhow::{Context, Result};
use std::time::{Duration, Instant};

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

/// Runs `exec` once as `unit` (a one-off service) and waits up to `limit` for
/// it to finish. `env` lines are KEY=value. Fails if the command failed.
pub async fn run(unit: &str, description: &str, exec: &str, env: &[&str], limit: Duration) -> Result<()> {
    let mut text = format!("[Unit]\nDescription={description}\n\n[Service]\nType=oneshot\n");
    for e in env {
        text.push_str(&format!("Environment={e}\n"));
    }
    text.push_str(&format!("ExecStart={exec}\n"));
    let dir = crate::autostart::unit_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(unit);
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
    let _ = bus.call_method(d, p.as_str(), i, m, &(unit,)).await;
    let (d, p, i, m) = systemd("/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "StartUnit");
    let job: zbus::OwnedObjectPath = bus
        .call_method(d, p.as_str(), i, m, &(unit, "replace"))
        .await
        .with_context(|| format!("systemd didn't start {unit}"))?
        .body()
        .deserialize()?;
    // The job object exists until the command has finished. (A finished
    // one-off job is forgotten at once, so its unit can't tell when it ran.)
    let started = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (d, p, i, m) = systemd(job.as_str(), "org.freedesktop.DBus.Properties", "Get");
        if bus.call_method(d, p.as_str(), i, m, &("org.freedesktop.systemd1.Job", "State")).await.is_err() {
            break;
        }
        anyhow::ensure!(started.elapsed() < limit, "{description}: took too long");
    }
    // A failed command stays known as failed; a finished one is gone.
    let state = String::try_from(unit_property(&bus, unit, "org.freedesktop.systemd1.Unit", "ActiveState").await?)
        .unwrap_or_default();
    anyhow::ensure!(state != "failed", "{description}: failed (see: journalctl --user -u {unit})");
    Ok(())
}
