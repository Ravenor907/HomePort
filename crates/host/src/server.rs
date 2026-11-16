//! Accepts phones, checks they're paired, and runs remote-control sessions.

use crate::config::{self, PairedList, Paths, Settings};
use crate::portal::ScreenSession;
use crate::video::{self, Encoder, Frame, Pipeline, PipelineConfig};
use anyhow::{Context, Result};
use homeport_proto::{self as proto, ClientMsg, HostMsg, PairRequest, PairResponse};
use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointId};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, mpsc};

pub struct Server {
    pub endpoint: Endpoint,
    paths: Paths,
    settings: Settings,
    encoders: Mutex<Vec<Encoder>>,
    /// Ends the current session when a new one starts.
    current: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

pub async fn bind(paths: Paths, settings: Settings) -> Result<Arc<Server>> {
    let key = config::load_or_create_host_key(&paths)?;
    let alpns = vec![proto::ALPN_SESSION.to_vec(), proto::ALPN_PAIR.to_vec()];
    let builder = if settings.use_relays {
        Endpoint::builder(iroh::endpoint::presets::N0)
    } else {
        Endpoint::builder(iroh::endpoint::presets::N0DisableRelay)
    };
    let endpoint = builder
        .secret_key(key)
        .alpns(alpns)
        .bind()
        .await
        .context("couldn't open the network connection")?;
    Ok(Arc::new(Server {
        endpoint,
        paths,
        settings,
        encoders: Mutex::new(vec![]),
        current: Mutex::new(None),
    }))
}

impl Server {
    pub async fn run(self: Arc<Self>) -> Result<()> {
        self.refresh_encoders().await;
        tracing::info!(id = %self.endpoint.id(), "Homeport is ready for phones");
        while let Some(incoming) = self.endpoint.accept().await {
            let me = self.clone();
            tokio::spawn(async move {
                let conn = match incoming.await {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::debug!("incoming connection failed: {e}");
                        return;
                    }
                };
                let alpn = conn.alpn().to_vec();
                let who = conn.remote_id();
                let r = if alpn == proto::ALPN_PAIR {
                    me.handle_pair(conn).await
                } else if alpn == proto::ALPN_SESSION {
                    me.handle_session(conn).await
                } else {
                    Ok(())
                };
                if let Err(e) = r {
                    tracing::warn!(phone = %who.fmt_short(), "connection ended: {e:#}");
                }
            });
        }
        Ok(())
    }

    async fn refresh_encoders(&self) -> Vec<Encoder> {
        let mut enc = self.encoders.lock().await;
        if enc.is_empty() {
            for (e, r) in video::probe_encoders().await {
                match r {
                    Ok(()) => {
                        tracing::info!("video encoder works: {}", e.label);
                        enc.push(e);
                    }
                    Err(err) => tracing::info!("video encoder unavailable: {} ({err:#})", e.label),
                }
            }
        }
        enc.clone()
    }

    // ------------------------------------------------------------ pairing --

    async fn handle_pair(&self, conn: Connection) -> Result<()> {
        let phone = conn.remote_id();
        let (mut send, mut recv) = conn.accept_bi().await?;
        let req: PairRequest = tokio::time::timeout(Duration::from_secs(20), proto::read_msg(&mut recv))
            .await
            .context("pairing timed out")??
            .context("phone closed before pairing")?;
        let name = clean_name(&req.device_name);
        let resp = if config::take_offer(&self.paths, &req.secret)? {
            let mut list = PairedList::load(&self.paths)?;
            list.upsert(&phone.to_string(), &name);
            list.save(&self.paths)?;
            tracing::info!(phone = %phone.fmt_short(), %name, "phone paired");
            notify(&format!("{name} is now paired with this PC."));
            PairResponse::Accepted { host_name: self.settings.name.clone() }
        } else {
            tracing::warn!(phone = %phone.fmt_short(), "pairing refused: wrong or expired code");
            // Slow down guessing.
            tokio::time::sleep(Duration::from_secs(2)).await;
            PairResponse::Refused {
                reason: "The pairing code is wrong or expired. Run `homeport pair` on the PC for a new one.".into(),
            }
        };
        proto::write_msg(&mut send, &resp).await?;
        send.finish()?;
        let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
        Ok(())
    }

    // ------------------------------------------------------------ session --

    async fn handle_session(&self, conn: Connection) -> Result<()> {
        let phone = conn.remote_id();
        let list = PairedList::load(&self.paths)?;
        let Some(device) = list.find(&phone.to_string()).cloned() else {
            tracing::warn!(phone = %phone.fmt_short(), "refused: this phone isn't paired");
            conn.close(1u32.into(), b"not paired");
            return Ok(());
        };

        // One session at a time: a new connection from a paired phone takes over.
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel();
        if let Some(old) = self.current.lock().await.replace(stop_tx) {
            let _ = old.send(());
        }

        let (mut ctl_send, mut ctl_recv) = conn.accept_bi().await?;
        let hello: ClientMsg = tokio::time::timeout(Duration::from_secs(10), proto::read_msg(&mut ctl_recv))
            .await
            .context("phone didn't say hello")??
            .context("phone left")?;
        let ClientMsg::Hello { codecs, max_width, max_height, bitrate_kbps, fps, .. } = hello else {
            anyhow::bail!("phone sent something before hello");
        };
        tracing::info!(phone = %device.name, "phone connected");
        proto::write_msg(&mut ctl_send, &HostMsg::Welcome { host_name: self.settings.name.clone() }).await?;

        // HOMEPORT_TEST_PATTERN=1 streams a test picture and ignores input
        // (development only: lets the whole path be tested without KDE).
        let test_pattern = std::env::var_os("HOMEPORT_TEST_PATTERN").is_some();
        let screen = if test_pattern {
            None
        } else {
            match ScreenSession::start(&self.paths).await {
                Ok(s) => Some(s),
                Err(e) => {
                    let text = format!(
                        "The PC couldn't share its screen: {e:#}. Someone at the PC may need to click Allow once."
                    );
                    let _ = proto::write_msg(&mut ctl_send, &HostMsg::Bye { reason: text.clone() }).await;
                    anyhow::bail!(text);
                }
            }
        };
        notify(&format!("{} is controlling this PC.", device.name));

        let encoders = self.refresh_encoders().await;
        let mut settings = StreamSettings {
            codecs,
            max_width,
            max_height,
            bitrate_kbps: bitrate_kbps.clamp(500, 100_000),
            fps: fps.clamp(10, 120),
        };

        // Read control messages in their own task: reading isn't safe to
        // interrupt half-way, and the loop below waits on several things.
        let (msg_tx, mut msg_rx) = mpsc::channel::<Result<ClientMsg>>(256);
        let reader = tokio::spawn(async move {
            loop {
                let m = proto::read_msg::<_, ClientMsg>(&mut ctl_recv).await;
                let done = !matches!(m, Ok(Some(_)));
                let item = match m {
                    Ok(Some(m)) => Ok(m),
                    Ok(None) => Ok(ClientMsg::Bye),
                    Err(e) => Err(e),
                };
                if msg_tx.send(item).await.is_err() || done {
                    break;
                }
            }
        });

        let screen = Arc::new(screen);
        let mut video = None;
        let result: Result<()> = async {
            video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
            let mut health = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    _ = &mut stop_rx => {
                        let _ = proto::write_msg(&mut ctl_send, &HostMsg::Bye { reason: "Another session took over.".into() }).await;
                        return Ok(());
                    }
                    _ = health.tick() => {
                        if let Some(v) = video.as_mut()
                            && !v.pipeline.is_running()
                        {
                            tracing::warn!("video stopped; restarting it");
                            video.take().unwrap().stop().await;
                            video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
                        }
                    }
                    msg = msg_rx.recv() => {
                        let Some(msg) = msg else { return Ok(()) };
                        let msg = msg?;
                        match msg {
                            ClientMsg::Input(ev) => {
                                match screen.as_ref() {
                                    Some(sc) => {
                                        if let Err(e) = sc.send(&ev).await {
                                            tracing::debug!("input not delivered: {e:#}");
                                        }
                                    }
                                    None => tracing::info!("test input: {ev:?}"),
                                }
                            }
                            ClientMsg::Ping { client_time_us } => {
                                proto::write_msg(&mut ctl_send, &HostMsg::Pong { client_time_us }).await?;
                            }
                            ClientMsg::SetQuality { bitrate_kbps, fps } => {
                                settings.bitrate_kbps = bitrate_kbps.clamp(500, 100_000);
                                settings.fps = fps.clamp(10, 120);
                                if let Some(v) = video.take() { v.stop().await; }
                                video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
                            }
                            ClientMsg::RequestKeyframe => {
                                if let Some(v) = video.take() { v.stop().await; }
                                video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
                            }
                            ClientMsg::Clipboard { .. } => {}
                            ClientMsg::Hello { .. } => {}
                            ClientMsg::Bye => return Ok(()),
                        }
                    }
                }
            }
        }
        .await;

        reader.abort();
        if let Some(v) = video {
            v.stop().await;
        }
        if let Ok(Some(s)) = Arc::try_unwrap(screen) {
            s.close().await;
        }
        tracing::info!(phone = %device.name, "phone disconnected");
        notify(&format!("{} stopped controlling this PC.", device.name));
        conn.close(0u32.into(), b"bye");
        result
    }
}

struct StreamSettings {
    codecs: Vec<proto::Codec>,
    max_width: u32,
    max_height: u32,
    bitrate_kbps: u32,
    fps: u32,
}

struct Video {
    pipeline: Pipeline,
    sender: tokio::task::JoinHandle<()>,
}

impl Video {
    async fn stop(self) {
        self.pipeline.stop().await;
        self.sender.abort();
    }
}

async fn start_video(
    conn: &Connection,
    ctl: &mut iroh::endpoint::SendStream,
    screen: &Option<ScreenSession>,
    encoders: &[Encoder],
    s: &StreamSettings,
) -> Result<Video> {
    let encoder = video::choose(encoders, &s.codecs)
        .context("no video encoder works for this phone's video formats")?;
    let (sw, sh) = screen.as_ref().map(|x| (x.width, x.height)).unwrap_or((1920, 1080));
    let (w, h) = video::fit(sw, sh, s.max_width, s.max_height);
    tracing::info!(encoder = %encoder.label, width = w, height = h, kbps = s.bitrate_kbps, "starting video");
    proto::write_msg(ctl, &HostMsg::VideoFormat { codec: encoder.codec, width: w, height: h, fps: s.fps }).await?;

    let (tx, rx) = mpsc::channel::<Frame>(3);
    let source = match screen {
        Some(sc) => video::Source::PipeWire {
            fd: sc.pipewire_fd.as_ref().context("screen connection is gone")?,
            node_id: sc.node_id,
        },
        None => video::Source::TestPattern,
    };
    let pipeline = Pipeline::start(
        &PipelineConfig {
            source,
            width: w,
            height: h,
            bitrate_kbps: s.bitrate_kbps,
            fps: s.fps,
            encoder: &encoder,
        },
        tx,
    )?;
    let mut stream = conn.open_uni().await?;
    let sender = tokio::spawn(async move {
        if let Err(e) = send_video(&mut stream, rx).await {
            tracing::debug!("video sending stopped: {e:#}");
        }
    });
    Ok(Video { pipeline, sender })
}

/// Sends frames, skipping ahead to the next full picture if the network falls behind.
async fn send_video(stream: &mut iroh::endpoint::SendStream, mut rx: mpsc::Receiver<Frame>) -> Result<()> {
    let mut need_key = true;
    while let Some(mut f) = rx.recv().await {
        // If more frames are already waiting, the link is slow: keep only the newest.
        let mut skipped = false;
        while let Ok(next) = rx.try_recv() {
            skipped = true;
            f = next;
            if f.keyframe {
                need_key = false;
            }
        }
        if skipped && !f.keyframe {
            need_key = true;
        }
        if f.keyframe {
            need_key = false;
        }
        if need_key {
            continue;
        }
        proto::write_frame(stream, f.pts_us, f.keyframe, &f.data).await?;
    }
    Ok(())
}

fn clean_name(s: &str) -> String {
    let n: String = s.chars().filter(|c| !c.is_control()).take(48).collect();
    let n = n.trim().to_string();
    if n.is_empty() { "Phone".into() } else { n }
}

/// Shows a desktop notification on the PC (best effort).
pub fn notify(text: &str) {
    let _ = std::process::Command::new("notify-send")
        .args(["--app-name=Homeport", "--icon=network-connect", "Homeport", text])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

pub fn host_id(paths: &Paths) -> Result<EndpointId> {
    Ok(config::load_or_create_host_key(paths)?.public())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Pixel 9\n"), "Pixel 9");
        assert_eq!(clean_name("\u{7}\u{1b}"), "Phone");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 48);
    }
}
