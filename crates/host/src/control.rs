//! Serves the Homeport window and tray over a private Unix socket.

use crate::config::{self, PairedList, Settings};
use crate::server::Server;
use anyhow::{Context, Result};
use homeport_control::{Device, NetworkView, Reply, Request, Status};
use homeport_proto::{PairingCode, short_code};
use rand::RngCore;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

pub async fn serve(server: Arc<Server>) -> Result<()> {
    let path = homeport_control::socket_path();
    let dir = path.parent().context("bad socket path")?;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    loop {
        let (stream, _) = listener.accept().await?;
        // Only this user may talk to Homeport.
        if stream.peer_cred().map(|c| c.uid()).ok() != Some(rustix::process::getuid().as_raw()) {
            continue;
        }
        let server = server.clone();
        tokio::spawn(async move {
            let (r, mut w) = stream.into_split();
            let mut lines = BufReader::new(r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let reply = match serde_json::from_str::<Request>(&line) {
                    Ok(req) => handle(&server, req).await.unwrap_or_else(|e| Reply::Error { message: format!("{e:#}") }),
                    Err(e) => Reply::Error { message: format!("bad request: {e}") },
                };
                let mut out = serde_json::to_string(&reply).unwrap_or_default();
                out.push('\n');
                if w.write_all(out.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
    }
}

pub async fn handle(server: &Arc<Server>, req: Request) -> Result<Reply> {
    Ok(match req {
        Request::Status => Reply::Status(Box::new(status(server)?)),
        Request::StartPairing => {
            let (code, short_code, secs) = start_pairing(server)?;
            server.event("Waiting for a phone or PC to pair.");
            Reply::Pairing { code, expires_in_secs: secs, short_code }
        }
        Request::CancelPairing => {
            config::cancel_offer(&server.paths);
            server.bump();
            Reply::Ok
        }
        Request::Forget { id } => {
            let mut list = PairedList::load(&server.paths)?;
            let gone = list.remove(&id);
            list.save(&server.paths)?;
            for d in &gone {
                server.disconnect_device(&d.id, "This phone was unpaired on the PC.").await;
                server.event(format!("{} was unpaired.", d.name));
            }
            Reply::Ok
        }
        Request::Rename { id, name } => {
            let mut list = PairedList::load(&server.paths)?;
            anyhow::ensure!(list.rename(&id, &name), "that phone isn't paired, or the name is empty");
            list.save(&server.paths)?;
            server.bump();
            Reply::Ok
        }
        Request::SetSettings { settings } => {
            let new = Settings::from_view(&settings);
            let old = server.settings();
            config::save_settings(&server.paths, &new)?;
            *server.settings.write().unwrap() = new.clone();
            if old.accept_connections && !new.accept_connections {
                server.disconnect("Connections were paused on the PC.").await;
                server.event("Connections paused.");
            } else if !old.accept_connections && new.accept_connections {
                server.event("Connections turned back on.");
            }
            server.bump();
            if old.use_relays != new.use_relays {
                // The network setup is fixed at start: restart to apply it.
                // (systemd starts Homeport again.)
                server.event("Restarting to apply the network setting.");
                tokio::spawn(async {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    std::process::exit(75);
                });
            }
            Reply::Ok
        }
        Request::Quit => {
            let server = server.clone();
            tokio::spawn(async move {
                server.disconnect("Homeport on the PC was stopped.").await;
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                std::process::exit(0);
            });
            Reply::Ok
        }
        Request::Restart => {
            anyhow::ensure!(!server.busy(), "Someone is connected; try again when they're done.");
            let server = server.clone();
            tokio::spawn(async move { crate::update::restart_into_new(&server).await });
            Reply::Ok
        }
        Request::TextFocus { active } => {
            server.focus.report(active);
            Reply::Ok
        }
        Request::TextFocusRefresh => {
            server.focus.refresh().await;
            Reply::Ok
        }
        Request::Disconnect => {
            server.disconnect("Disconnected from the PC.").await;
            Reply::Ok
        }
        Request::SetUpPermission { all_screens } => {
            server.set_up_permission(all_screens).await?;
            Reply::Ok
        }
        Request::SendFiles { paths } => {
            anyhow::ensure!(server.has_session(), "No phone is connected.");
            let server = server.clone();
            // Picking and sending can take a while: reply now, report in the activity list.
            tokio::spawn(async move {
                let paths = if paths.is_empty() {
                    match crate::files::pick().await {
                        Ok(p) => p,
                        Err(e) => {
                            server.event(format!("Couldn't open the file picker: {e:#}"));
                            return;
                        }
                    }
                } else {
                    paths.into_iter().map(std::path::PathBuf::from).collect()
                };
                if !paths.is_empty()
                    && let Err(e) = server.send_files(paths).await
                {
                    server.event(format!("Couldn't send files: {e:#}"));
                }
            });
            Reply::Ok
        }
        Request::CancelTransfer { id } => {
            // Ok also when the transfer is already over, so a late tap is harmless.
            server.cancel_transfer(id);
            Reply::Ok
        }
        Request::ResetPermission => {
            let _ = std::fs::remove_file(server.paths.restore_token());
            let _ = std::fs::remove_file(server.paths.all_screens());
            server.live.lock().unwrap().permission_message = None;
            server.event("The remembered screen permission was cleared.");
            Reply::Ok
        }
    })
}

/// A new pairing offer: the QR text for phones and the short code for PCs and
/// handhelds (both carry the same secret). Returns (QR text, short code, seconds valid).
pub fn start_pairing(server: &Server) -> Result<(String, String, u64)> {
    let (code, short) = new_offer(&server.paths, &server.endpoint.id().to_string())?;
    server.bump();
    Ok((code, short, config::PAIRING_OFFER_SECS))
}

/// Saves a new one-time offer and returns (QR text, short code as shown).
pub fn new_offer(paths: &config::Paths, host_id: &str) -> Result<(String, String)> {
    let mut random = [0u8; short_code::LEN];
    rand::rng().fill_bytes(&mut random);
    let short = short_code::from_random(&random);
    let secret = short_code::secret(&short);
    config::save_offer(paths, &secret)?;
    Ok((PairingCode { host_id: host_id.to_string(), secret, helper: false }.encode(), short_code::display(&short)))
}

pub fn status(server: &Server) -> Result<Status> {
    let settings = server.settings();
    let devices = PairedList::load(&server.paths)?
        .devices
        .into_iter()
        .map(|d| Device { id: d.id, name: d.name, paired_at: d.paired_at, last_seen: d.last_seen })
        .collect();
    let addr = server.endpoint.addr();
    let live = server.live.lock().unwrap();
    Ok(Status {
        // Shown as two parts (0.3); Cargo itself needs three.
        version: concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR")).into(),
        pc_name: settings.name.clone(),
        pc_id: server.endpoint.id().to_string(),
        settings: settings.view(),
        devices,
        session: live.session.clone(),
        pairing_secs_left: config::offer_secs_left(&server.paths),
        last_paired: live.last_paired.clone(),
        permission_remembered: server.paths.restore_token().exists(),
        permission_message: live.permission_message.clone(),
        network: NetworkView {
            relay: addr.relay_urls().next().map(|u| u.to_string()),
            direct_addresses: addr.ip_addrs().map(|a| a.to_string()).collect(),
        },
        encoders: live.encoder_labels.clone(),
        log: live.log.iter().cloned().collect(),
        transfers: live.transfers.clone(),
        screens_connected: crate::portal::connected_screens() as u32,
        all_screens: server.paths.all_screens().exists(),
        update_status: live.update_status.clone(),
    })
}
