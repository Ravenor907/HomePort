//! Starting at login when Homeport runs as a Flatpak: KDE does it, through the
//! desktop portal (a normal install uses a systemd service instead).

use anyhow::{Context, Result};
use ashpd::desktop::background::Background;

/// Asks KDE to start (or stop starting) `homeport run` at login, and remembers the choice.
pub async fn set(on: bool) -> Result<()> {
    let reply = Background::request()
        .reason("Start Homeport when you log in, so your phone can connect.")
        .auto_start(on)
        .command(["homeport", "run"])
        .dbus_activatable(false)
        .send()
        .await
        .context("couldn't ask KDE to start Homeport at login")?
        .response()
        .context("KDE didn't answer")?;
    anyhow::ensure!(!on || reply.auto_start(), "KDE didn't allow Homeport to start at login");
    let file = homeport_control::autostart_file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, if on { "on" } else { "off" })?;
    Ok(())
}

/// The first time the Flatpak runs, turn on starting at login (as the old installer did).
pub async fn first_run() {
    if homeport_control::flatpak_id().is_none() || homeport_control::autostart_file().exists() {
        return;
    }
    match set(true).await {
        Ok(()) => tracing::info!("Homeport will start at login"),
        Err(e) => tracing::warn!("{e:#}"),
    }
}
