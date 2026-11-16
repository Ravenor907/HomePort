//! The phone side of Homeport, in plain Rust so it can be tested on the PC.
//! `jni.rs` wraps it for the Android app.

use anyhow::{Context, Result};
use homeport_proto::{self as proto, ClientMsg, Codec, HostMsg, InputEvent, PairRequest, PairResponse, PairingCode};
use iroh::{Endpoint, EndpointId, SecretKey};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

pub struct Client {
    rt: Runtime,
    endpoint: Endpoint,
}

#[derive(Debug, Clone)]
pub struct ConnectOptions {
    pub device_name: String,
    pub max_width: u32,
    pub max_height: u32,
    pub bitrate_kbps: u32,
    pub fps: u32,
    pub codecs: Vec<Codec>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connected { host_name: String },
    VideoFormat { codec: Codec, width: u32, height: u32, fps: u32 },
    Frame { pts_us: u64, keyframe: bool, data: Vec<u8> },
    Notice(String),
    /// Round-trip time to the PC.
    Latency { rtt_ms: u32 },
    Closed(String),
}

pub fn generate_key() -> [u8; 32] {
    SecretKey::generate().to_bytes()
}

impl Client {
    pub fn new(secret: [u8; 32]) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let endpoint = rt.block_on(async {
            Endpoint::builder(iroh::endpoint::presets::N0)
                .secret_key(SecretKey::from_bytes(&secret))
                .bind()
                .await
        })?;
        Ok(Self { rt, endpoint })
    }

    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// Pairs with a PC using the code from its QR. Returns (PC id, PC name).
    pub fn pair(&self, code: &str, device_name: &str) -> Result<(String, String)> {
        let code = PairingCode::decode(code)?;
        let host = EndpointId::from_str(&code.host_id).context("pairing code has a bad PC id")?;
        self.rt.block_on(async {
            let conn = tokio::time::timeout(Duration::from_secs(30), self.endpoint.connect(host, proto::ALPN_PAIR))
                .await
                .context("couldn't reach the PC (is Homeport running there?)")??;
            let (mut send, mut recv) = conn.open_bi().await?;
            proto::write_msg(&mut send, &PairRequest { secret: code.secret, device_name: device_name.into() }).await?;
            send.finish()?;
            let resp: PairResponse = tokio::time::timeout(Duration::from_secs(30), proto::read_msg(&mut recv))
                .await
                .context("the PC didn't answer")??
                .context("the PC closed the connection")?;
            conn.close(0u32.into(), b"done");
            match resp {
                PairResponse::Accepted { host_name } => Ok((code.host_id.clone(), host_name)),
                PairResponse::Refused { reason } => anyhow::bail!(reason),
            }
        })
    }

    pub fn connect(&self, host_id: &str, opts: ConnectOptions) -> Result<Session> {
        let host = EndpointId::from_str(host_id).context("bad PC id")?;
        let (ev_tx, ev_rx) = mpsc::channel::<Event>(32);
        let (in_tx, mut in_rx) = mpsc::unbounded_channel::<ClientMsg>();
        let conn = self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(30), self.endpoint.connect(host, proto::ALPN_SESSION))
                .await
                .context("couldn't reach the PC (is it on, and is Homeport running?)")?
                .context("the PC refused the connection")
        })?;
        let (mut ctl_send, mut ctl_recv) = self.rt.block_on(conn.open_bi())?;
        self.rt.block_on(proto::write_msg(
            &mut ctl_send,
            &ClientMsg::Hello {
                device_name: opts.device_name.clone(),
                codecs: opts.codecs.clone(),
                max_width: opts.max_width,
                max_height: opts.max_height,
                bitrate_kbps: opts.bitrate_kbps,
                fps: opts.fps,
            },
        ))?;

        let started = Instant::now();
        // Writer: input and other messages to the PC, plus a ping every second.
        let writer = self.rt.spawn(async move {
            let mut ping = tokio::time::interval(Duration::from_secs(1));
            loop {
                let msg = tokio::select! {
                    m = in_rx.recv() => match m { Some(m) => m, None => break },
                    _ = ping.tick() => ClientMsg::Ping { client_time_us: started.elapsed().as_micros() as u64 },
                };
                let bye = matches!(msg, ClientMsg::Bye);
                if proto::write_msg(&mut ctl_send, &msg).await.is_err() || bye {
                    break;
                }
            }
            let _ = ctl_send.finish();
        });

        // Reader: messages from the PC.
        let tx = ev_tx.clone();
        let reader = self.rt.spawn(async move {
            let reason = loop {
                match proto::read_msg::<_, HostMsg>(&mut ctl_recv).await {
                    Ok(Some(m)) => {
                        let ev = match m {
                            HostMsg::Welcome { host_name } => Event::Connected { host_name },
                            HostMsg::VideoFormat { codec, width, height, fps } => {
                                Event::VideoFormat { codec, width, height, fps }
                            }
                            HostMsg::Pong { client_time_us } => {
                                let now = started.elapsed().as_micros() as u64;
                                Event::Latency { rtt_ms: (now.saturating_sub(client_time_us) / 1000) as u32 }
                            }
                            HostMsg::Notice { text } => Event::Notice(text),
                            HostMsg::Clipboard { .. } => continue,
                            HostMsg::Bye { reason } => break reason,
                        };
                        if tx.send(ev).await.is_err() {
                            break String::new();
                        }
                    }
                    Ok(None) => break "The PC ended the session.".into(),
                    Err(e) => break format!("Connection lost: {e}"),
                }
            };
            let _ = tx.send(Event::Closed(reason)).await;
        });

        // Video: each new one-way stream from the PC replaces the previous one.
        let tx = ev_tx;
        let vconn = conn.clone();
        let video = self.rt.spawn(async move {
            let mut current: Option<tokio::task::JoinHandle<()>> = None;
            while let Ok(mut stream) = vconn.accept_uni().await {
                if let Some(old) = current.take() {
                    old.abort();
                }
                let tx = tx.clone();
                current = Some(tokio::spawn(async move {
                    let mut need_key = true;
                    while let Ok(Some((h, data))) = proto::read_frame(&mut stream).await {
                        if need_key && !h.keyframe {
                            continue;
                        }
                        need_key = false;
                        let ev = Event::Frame { pts_us: h.pts_us, keyframe: h.keyframe, data };
                        match tx.try_send(ev) {
                            Ok(()) => {}
                            // The app is behind: skip to the next full picture.
                            Err(mpsc::error::TrySendError::Full(_)) => need_key = true,
                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                        }
                    }
                }));
            }
            if let Some(old) = current.take() {
                old.abort();
            }
        });

        Ok(Session {
            handle: self.rt.handle().clone(),
            events: Mutex::new(ev_rx),
            input: in_tx,
            conn,
            tasks: vec![writer, reader, video],
        })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let ep = self.endpoint.clone();
        self.rt.block_on(async move {
            let _ = tokio::time::timeout(Duration::from_secs(2), ep.close()).await;
        });
    }
}

pub struct Session {
    handle: tokio::runtime::Handle,
    events: Mutex<mpsc::Receiver<Event>>,
    input: mpsc::UnboundedSender<ClientMsg>,
    conn: iroh::endpoint::Connection,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Session {
    /// Waits up to `timeout` for the next event.
    pub fn next_event(&self, timeout: Duration) -> Option<Event> {
        let mut rx = self.events.lock().ok()?;
        self.handle.block_on(async { tokio::time::timeout(timeout, rx.recv()).await.ok().flatten() })
    }

    pub fn send(&self, msg: ClientMsg) {
        let _ = self.input.send(msg);
    }

    pub fn input(&self, ev: InputEvent) {
        self.send(ClientMsg::Input(ev));
    }

    pub fn disconnect(self) {
        self.send(ClientMsg::Bye);
        let conn = self.conn.clone();
        self.handle.block_on(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            conn.close(0u32.into(), b"bye");
        });
        for t in &self.tasks {
            t.abort();
        }
    }
}
