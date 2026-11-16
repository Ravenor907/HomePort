//! Homeport's icon in the system tray: shows the state at a glance and gives
//! quick actions. Clicking it opens the Homeport window.

use crate::server::Server;
use homeport_control::Status;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use ksni::{TrayMethods, ToolTip};
use std::sync::Arc;

struct HomeportTray {
    server: Arc<Server>,
    rt: tokio::runtime::Handle,
    status: Status,
}

fn open_window(args: &[&str]) {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("homeport-app")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "homeport-app".into());
    let _ = std::process::Command::new(exe).args(args).spawn();
}

impl HomeportTray {
    fn headline(&self) -> String {
        if let Some(s) = &self.status.session {
            format!("{} is connected", s.device_name)
        } else if !self.status.settings.accept_connections {
            "Connections are paused".into()
        } else if self.status.devices.is_empty() {
            "No phone paired yet".into()
        } else {
            "Ready for your phone".into()
        }
    }
}

impl ksni::Tray for HomeportTray {
    fn id(&self) -> String {
        homeport_control::app_id()
    }

    fn title(&self) -> String {
        "Homeport".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Communications
    }

    fn status(&self) -> ksni::Status {
        if self.status.session.is_some() { ksni::Status::Active } else { ksni::Status::Passive }
    }

    fn icon_name(&self) -> String {
        if self.status.session.is_some() {
            format!("{}-connected", homeport_control::app_id())
        } else if !self.status.settings.accept_connections {
            format!("{}-paused", homeport_control::app_id())
        } else {
            homeport_control::app_id()
        }
        .into()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Homeport".into(),
            description: self.headline(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        open_window(&[]);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem { label: self.headline(), enabled: false, ..Default::default() }.into(),
            MenuItem::Separator,
            StandardItem {
                label: "Open Homeport".into(),
                icon_name: homeport_control::app_id(),
                activate: Box::new(|_| open_window(&[])),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Pair a phone…".into(),
                icon_name: "list-add".into(),
                activate: Box::new(|_| open_window(&["--pair"])),
                ..Default::default()
            }
            .into(),
        ];
        if let Some(s) = &self.status.session {
            items.push(
                StandardItem {
                    label: format!("Send files to {}…", s.device_name),
                    icon_name: "document-send".into(),
                    activate: Box::new(|t: &mut Self| {
                        let server = t.server.clone();
                        t.rt.spawn(async move {
                            let _ = crate::control::handle(&server, homeport_control::Request::SendFiles { paths: vec![] }).await;
                        });
                    }),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: format!("Disconnect {}", s.device_name),
                    icon_name: "network-disconnect".into(),
                    activate: Box::new(|t: &mut Self| {
                        let server = t.server.clone();
                        t.rt.spawn(async move { server.disconnect("Disconnected from the PC.").await });
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(MenuItem::Separator);
        items.push(
            CheckmarkItem {
                label: "Allow phones to connect".into(),
                checked: self.status.settings.accept_connections,
                activate: Box::new(|t: &mut Self| {
                    let server = t.server.clone();
                    let mut v = t.status.settings.clone();
                    v.accept_connections = !v.accept_connections;
                    t.status.settings.accept_connections = v.accept_connections;
                    t.rt.spawn(async move {
                        let _ = crate::control::handle(&server, homeport_control::Request::SetSettings { settings: v }).await;
                    });
                }),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

/// Shows the tray icon and keeps it up to date. Returns quietly if there is
/// no tray (for example in Game Mode).
pub async fn run(server: Arc<Server>) {
    if std::env::var_os("HOMEPORT_NO_TRAY").is_some() {
        return;
    }
    let status = crate::control::status(&server).unwrap_or_default();
    let tray = HomeportTray { server: server.clone(), rt: tokio::runtime::Handle::current(), status };
    // In a Flatpak sandbox the tray can't own its usual D-Bus name; it works without one.
    let sandboxed = homeport_control::flatpak_id().is_some();
    let handle = match tray.disable_dbus_name(sandboxed).spawn().await {
        Ok(h) => h,
        Err(e) => {
            tracing::info!("no system tray available: {e}");
            return;
        }
    };
    let mut changed = server.changed.subscribe();
    while changed.changed().await.is_ok() {
        if let Ok(s) = crate::control::status(&server) {
            handle.update(|t| t.status = s).await;
        }
    }
}
