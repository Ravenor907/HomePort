//! The phone side of Homeport, in plain Rust so it can be tested on the PC.
//! `jni.rs` wraps it for the Android app.

use anyhow::{Context, Result};
use homeport_proto::{
    self as proto, ActionReply, ActionRequest, ClientMsg, Codec, FileOffer, FileReply, HelperStatus, HostMsg, InputEvent,
    PairRequest, PairResponse, PairingCode, PcAction, WakeReply, WakeRequest,
};
use iroh::endpoint::{Connection, ReadError, RecvStream, SendStream, WriteError};
use iroh::{Endpoint, EndpointId, SecretKey};
use std::collections::HashMap;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

pub struct Client {
    rt: Runtime,
    endpoint: Endpoint,
    /// Where PCs are, learned from past connections, so the next connect goes
    /// straight there instead of looking the PC up on the internet.
    book: iroh::address_lookup::MemoryLookup,
}

#[derive(Debug, Clone)]
pub struct ConnectOptions {
    pub device_name: String,
    pub max_width: u32,
    pub max_height: u32,
    pub bitrate_kbps: u32,
    pub fps: u32,
    pub codecs: Vec<Codec>,
    /// Where files from the PC are stored until the app moves them to Downloads.
    pub cache_dir: PathBuf,
    /// Draw the PC's pointer on the phone (the PC then leaves it out of the picture).
    pub draws_cursor: bool,
    /// Play the PC's sound on the phone.
    pub audio: bool,
    /// Mute the PC's own speakers meanwhile.
    pub mute_pc: bool,
    /// The phone fetches files itself on its own connection ([`proto::ALPN_FETCH`]),
    /// so the PC keeps them in a waiting list instead of sending them over this
    /// session. Sets [`proto::caps::FETCH`] in the hello.
    pub fetches_files: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connected { host_name: String },
    VideoFormat { codec: Codec, width: u32, height: u32, fps: u32 },
    Frame { pts_us: u64, keyframe: bool, data: Vec<u8> },
    Notice(String),
    /// Round-trip time to the PC.
    Latency { rtt_ms: u32 },
    /// Text copied on the PC.
    Clipboard(String),
    /// A file is on its way (`incoming`: PC → phone).
    Transfer { id: u32, incoming: bool, name: String, done: u64, total: u64 },
    /// A file finished. When `ok`, `detail` is where an incoming file was
    /// stored, or the name the PC saved an outgoing one under; otherwise the reason.
    TransferDone { id: u32, incoming: bool, name: String, ok: bool, detail: String },
    /// The session ended. `lost`: the connection itself broke (the phone may
    /// try again by itself); false when the PC ended it on purpose.
    Closed(String, bool),
    /// Where the PC's pointer tip is (0–1 across the picture). Only the latest
    /// one waits for the app, so a busy app never falls behind on these.
    Cursor { x: f32, y: f32, visible: bool },
    /// What the PC's pointer looks like (see [`HostMsg::CursorShape`]).
    CursorShape { width: u16, height: u16, hot_x: u16, hot_y: u16, screen_width: u32, screen_height: u32, rgba: Vec<u8> },
    /// The PC's sound starts (or starts again): Opus packets follow, read with [`Session::next_audio`].
    AudioStart { sample_rate: u32, channels: u8 },
    /// The PC's network cards that can wake it, to keep for [`Client::wake_via`].
    WakeInfo { macs: Vec<[u8; 6]> },
    /// What the PC can do (see [`HostMsg::Features`]).
    Features { bits: u32, shortcuts: Vec<proto::Shortcut>, game_mode: bool },
    /// The PC's screens and which one is showing.
    Screens { screens: Vec<proto::ScreenInfo>, current: u32 },
    /// A text box on the PC got or lost keyboard focus (see [`HostMsg::TextFocus`]).
    /// The PC sends it only when it lists [`proto::features::TEXT_FOCUS`].
    TextFocus { active: bool },
    /// Whether the PC's clipboard works right now (see [`HostMsg::ClipboardState`]).
    /// The PC sends it only to phones that set [`proto::caps::CLIPBOARD_STATE`].
    ClipboardState { on: bool },
    /// The PC has this many files waiting for the phone to fetch on its own
    /// connection (see [`HostMsg::FilesWaiting`] and [`proto::caps::FETCH`]).
    FilesWaiting { count: u32 },
}

/// Something paired: a PC, or a wake helper (a TV or other always-on device).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub id: String,
    pub name: String,
    pub helper: bool,
}

/// Opus packets from the PC, waiting for the app's audio thread. Kept short, so
/// sound never falls behind: when the app is slow, the oldest packets go.
#[derive(Default)]
struct AudioQueue {
    packets: Mutex<std::collections::VecDeque<Vec<u8>>>,
    ready: std::sync::Condvar,
}

/// Most packets kept waiting (10 ms each).
const AUDIO_QUEUE_MAX: usize = 20;

impl AudioQueue {
    fn push(&self, p: Vec<u8>) {
        if let Ok(mut q) = self.packets.lock() {
            while q.len() >= AUDIO_QUEUE_MAX {
                q.pop_front();
            }
            q.push_back(p);
        }
        self.ready.notify_one();
    }

    fn pop(&self, timeout: Duration) -> Option<Vec<u8>> {
        let q = self.packets.lock().ok()?;
        let (mut q, _) = self.ready.wait_timeout_while(q, timeout, |q| q.is_empty()).ok()?;
        q.pop_front()
    }
}

/// The newest pointer position, waiting for the app.
#[derive(Default)]
struct LatestCursor {
    slot: Mutex<Option<Event>>,
    ready: tokio::sync::Notify,
}

impl LatestCursor {
    fn put(&self, ev: Event) {
        if let Ok(mut s) = self.slot.lock() {
            *s = Some(ev);
        }
        self.ready.notify_one();
    }

    fn take(&self) -> Option<Event> {
        self.slot.lock().ok()?.take()
    }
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
        // Known PC addresses (seeded by the app) answer before any lookup service.
        let book = iroh::address_lookup::MemoryLookup::new();
        endpoint.address_lookup()?.add(book.clone());
        Ok(Self { rt, endpoint, book })
    }

    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// Test aid for machines without internet: tells the client where a PC is
    /// instead of looking it up.
    #[doc(hidden)]
    pub fn add_pc_address(&self, host_id: &str, addr: std::net::SocketAddr) -> Result<()> {
        self.seed_addrs(host_id, &[format!("ip:{addr}")])
    }

    /// Remembers where a PC is, from a previous connection's [`Client::remote_addrs`],
    /// so the next connect dials it directly instead of looking it up (the lookup
    /// needs the internet and fails when the phone's network is slow or offline).
    pub fn seed_addrs(&self, host_id: &str, addrs: &[String]) -> Result<()> {
        if addrs.is_empty() {
            return Ok(());
        }
        let id = EndpointId::from_str(host_id).context("bad PC id")?;
        let mut ea = iroh::EndpointAddr::new(id);
        for a in addrs {
            match a.split_once(':') {
                Some(("ip", rest)) => ea = ea.with_ip_addr(rest.parse().context("bad IP address")?),
                Some(("relay", rest)) => ea = ea.with_relay_url(rest.parse().context("bad relay address")?),
                _ => {}
            }
        }
        self.book.add_endpoint_info(ea);
        Ok(())
    }

    /// Where a PC is right after connecting: tagged addresses ("ip:host:port",
    /// "relay:url") to keep for [`Client::seed_addrs`]. Empty when unknown.
    pub fn remote_addrs(&self, host_id: &str) -> Vec<String> {
        let Ok(id) = EndpointId::from_str(host_id) else { return vec![] };
        self.rt.block_on(async {
            self.endpoint
                .remote_info(id)
                .await
                .map(|info| {
                    info.into_addrs()
                        .filter_map(|a| match a.into_addr() {
                            iroh::TransportAddr::Ip(s) => Some(format!("ip:{s}")),
                            iroh::TransportAddr::Relay(r) => Some(format!("relay:{r}")),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// Pairs with a PC found on the home network, using the short code it shows
    /// (`K7Q-M2X-9PD`). For PCs and handhelds, which have no camera for the QR.
    pub fn pair_short(&self, host_id: &str, short: &str, device_name: &str) -> Result<Paired> {
        self.pair_short_kind(host_id, short, device_name, false)
    }

    /// Pairs with a PC (`helper` false) or a wake helper using its short code.
    pub fn pair_short_kind(&self, host_id: &str, short: &str, device_name: &str, helper: bool) -> Result<Paired> {
        let short = proto::short_code::normalize(short).context("that isn't a whole code (9 letters and digits)")?;
        let code = PairingCode { host_id: host_id.to_string(), secret: proto::short_code::secret(&short), helper };
        self.pair(&code.encode(), device_name)
    }

    /// Homeport PCs on the home network: (id, name), found within `wait`.
    pub fn discover(wait: Duration) -> Vec<(String, String)> {
        Self::discover_all(wait).into_iter().filter(|f| !f.2).map(|(id, name, _)| (id, name)).collect()
    }

    /// Homeport PCs and wake helpers on the home network: (id, name, is a
    /// wake helper), found within `wait`.
    pub fn discover_all(wait: Duration) -> Vec<(String, String, bool)> {
        let Ok(sock) = std::net::UdpSocket::bind(("0.0.0.0", 0)) else { return vec![] };
        let _ = sock.set_broadcast(true);
        let _ = sock.set_read_timeout(Some(Duration::from_millis(100)));
        let mut found: Vec<(String, String, bool)> = vec![];
        let start = Instant::now();
        let mut asked = 0;
        let mut buf = [0u8; 512];
        while start.elapsed() < wait {
            // Ask a few times: a broadcast can get lost on Wi-Fi.
            if asked < 3 && start.elapsed() >= Duration::from_millis(400 * asked) {
                let _ = sock.send_to(proto::DISCOVER_ASK, ("255.255.255.255", proto::DISCOVERY_PORT));
                asked += 1;
            }
            if let Ok((n, _)) = sock.recv_from(&mut buf)
                && let Some(pc) = proto::parse_discover_any(&buf[..n])
                && !found.iter().any(|f| f.0 == pc.0)
            {
                found.push(pc);
            }
        }
        found
    }

    /// Pairs with a PC, or a wake helper, using the code from its QR.
    pub fn pair(&self, code: &str, device_name: &str) -> Result<Paired> {
        let code = PairingCode::decode(code)?;
        let host = EndpointId::from_str(&code.host_id).context("pairing code has a bad id")?;
        let unreachable = if code.helper {
            "couldn't reach the wake helper (is it on, with the Homeport Wake Helper app open?)"
        } else {
            "couldn't reach the PC (is Homeport running there?)"
        };
        self.rt.block_on(async {
            let conn = match tokio::time::timeout(Duration::from_secs(30), self.endpoint.connect(host, proto::ALPN_PAIR)).await {
                Ok(Ok(conn)) => conn,
                Ok(Err(e)) => {
                    tracing::info!("pairing connect failed: {e:#}");
                    anyhow::bail!(unreachable)
                }
                Err(_) => anyhow::bail!(unreachable),
            };
            let (mut send, mut recv) = conn.open_bi().await?;
            proto::write_msg(&mut send, &PairRequest { secret: code.secret, device_name: device_name.into() }).await?;
            send.finish()?;
            let resp: PairResponse = tokio::time::timeout(Duration::from_secs(30), proto::read_msg(&mut recv))
                .await
                .context("the PC didn't answer")??
                .context("the PC closed the connection")?;
            conn.close(0u32.into(), b"done");
            match resp {
                PairResponse::Accepted { host_name } => {
                    Ok(Paired { id: code.host_id.clone(), name: host_name, helper: code.helper })
                }
                PairResponse::Refused { reason } => anyhow::bail!(reason),
            }
        })
    }

    /// One request to a wake helper.
    fn ask_helper(&self, helper_id: &str, req: &WakeRequest) -> Result<WakeReply> {
        let helper = EndpointId::from_str(helper_id).context("bad wake helper id")?;
        self.rt.block_on(async {
            let conn = tokio::time::timeout(Duration::from_secs(20), self.endpoint.connect(helper, proto::ALPN_WAKE))
                .await
                .context("couldn't reach the wake helper (is it plugged in and online?)")?
                .context("the wake helper refused the connection")?;
            let r = async {
                let (mut send, mut recv) = conn.open_bi().await?;
                proto::write_msg(&mut send, req).await?;
                send.finish()?;
                tokio::time::timeout(Duration::from_secs(15), proto::read_msg::<_, WakeReply>(&mut recv))
                    .await
                    .context("the wake helper didn't answer")??
                    .context("the wake helper closed the connection")
            }
            .await;
            let r = match r {
                Err(_) if matches!(conn.close_reason(), Some(iroh::endpoint::ConnectionError::ApplicationClosed(ref c)) if &c.reason[..] == b"not paired") => {
                    Err(anyhow::anyhow!("The wake helper doesn't know this phone any more. Pair it again."))
                }
                r => r,
            };
            conn.close(0u32.into(), b"done");
            r
        })
    }

    /// Asks a wake helper at home to wake a PC. Returns the helper's name.
    pub fn wake_via(&self, helper_id: &str, pc_name: &str, macs: &[[u8; 6]]) -> Result<String> {
        anyhow::ensure!(!macs.is_empty(), "this phone doesn't know the PC's network card yet; connect to it once first");
        let req = WakeRequest::Wake { pc_name: pc_name.into(), macs: macs.to_vec() };
        match self.ask_helper(helper_id, &req)? {
            WakeReply::Sent { helper_name, .. } => Ok(helper_name),
            WakeReply::Refused { reason } => anyhow::bail!(reason),
            WakeReply::Status(_) => anyhow::bail!("the wake helper answered something else"),
        }
    }

    /// One request for the PC's quick actions (AI mode, Game mode, ...).
    fn ask_pc_actions(&self, host_id: &str, req: &ActionRequest) -> Result<ActionReply> {
        let host = EndpointId::from_str(host_id).context("bad PC id")?;
        // A run can take up to two minutes on the PC (it waits for things to stop or start).
        let wait = if matches!(req, ActionRequest::Run { .. }) {
            150
        } else {
            15
        };
        self.rt.block_on(async {
            let conn = tokio::time::timeout(Duration::from_secs(20), self.endpoint.connect(host, proto::ALPN_ACTIONS))
                .await
                .context("couldn't reach the PC (is it on?)")?
                .context("the PC refused the connection")?;
            let r = async {
                let (mut send, mut recv) = conn.open_bi().await?;
                proto::write_msg(&mut send, req).await?;
                send.finish()?;
                tokio::time::timeout(Duration::from_secs(wait), proto::read_msg::<_, ActionReply>(&mut recv))
                    .await
                    .context("the PC didn't answer in time")??
                    .context("the PC closed the connection")
            }
            .await;
            let r = match r {
                Err(_) if matches!(conn.close_reason(), Some(iroh::endpoint::ConnectionError::ApplicationClosed(ref c)) if &c.reason[..] == b"not paired") => {
                    Err(anyhow::anyhow!("The PC doesn't know this phone any more. Pair it again."))
                }
                r => r,
            };
            conn.close(0u32.into(), b"done");
            r
        })
    }

    /// The quick actions the PC offers (empty when it has none set up).
    pub fn pc_actions(&self, host_id: &str) -> Result<Vec<PcAction>> {
        match self.ask_pc_actions(host_id, &ActionRequest::List)? {
            ActionReply::List(a) => Ok(a),
            ActionReply::Refused { reason } => anyhow::bail!(reason),
            ActionReply::Done { .. } => anyhow::bail!("the PC answered something else"),
        }
    }

    /// Runs one of the PC's quick actions. Returns what the PC says happened.
    pub fn run_pc_action(&self, host_id: &str, id: &str) -> Result<String> {
        match self.ask_pc_actions(host_id, &ActionRequest::Run { id: id.into() })? {
            ActionReply::Done { text } => Ok(text),
            ActionReply::Refused { reason } => anyhow::bail!(reason),
            ActionReply::List(_) => anyhow::bail!("the PC answered something else"),
        }
    }

    /// How a wake helper is doing.
    pub fn helper_status(&self, helper_id: &str) -> Result<HelperStatus> {
        match self.ask_helper(helper_id, &WakeRequest::Status)? {
            WakeReply::Status(s) => Ok(s),
            WakeReply::Refused { reason } => anyhow::bail!(reason),
            WakeReply::Sent { .. } => anyhow::bail!("the wake helper answered something else"),
        }
    }

    /// Whether the PC answers within `timeout` (used while it wakes up). Opens
    /// and closes a files connection, which the PC accepts quietly.
    pub fn reachable(&self, host_id: &str, timeout: Duration) -> bool {
        let Ok(host) = EndpointId::from_str(host_id) else { return false };
        self.rt.block_on(async {
            match tokio::time::timeout(timeout, self.endpoint.connect(host, proto::ALPN_FILES)).await {
                Ok(Ok(conn)) => {
                    conn.close(0u32.into(), b"probe");
                    true
                }
                _ => false,
            }
        })
    }

    /// The phone's network changed (wifi to mobile data and back): tell the
    /// endpoint so it looks for the best path again at once. Without this a
    /// session dies when the network switches, because Android's sockets are
    /// bound to the old network and iroh cannot see the change by itself.
    pub fn network_change(&self) {
        let ep = self.endpoint.clone();
        self.rt.spawn(async move { ep.network_change().await });
    }

    pub fn connect(&self, host_id: &str, opts: ConnectOptions) -> Result<Session> {
        self.connect_within(host_id, opts, Duration::from_secs(30))
    }

    /// The same, giving up after `limit`. A try given up on is really over: one left
    /// hanging would get through later and take the PC away from the session that did.
    pub fn connect_within(&self, host_id: &str, opts: ConnectOptions, limit: Duration) -> Result<Session> {
        let host = EndpointId::from_str(host_id).context("bad PC id")?;
        let (ev_tx, ev_rx) = mpsc::channel::<Event>(32);
        let (in_tx, mut in_rx) = mpsc::unbounded_channel::<ClientMsg>();
        let conn = self.rt.block_on(async {
            tokio::time::timeout(limit, self.endpoint.connect(host, proto::ALPN_SESSION))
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
                draws_cursor: opts.draws_cursor,
                audio: opts.audio,
                caps: proto::caps::WAKE_INFO
                    | proto::caps::HOST_FEATURES
                    | proto::caps::TEXT_FOCUS
                    | proto::caps::CLIPBOARD_STATE
                    | if opts.mute_pc { proto::caps::MUTE_PC_SPEAKERS } else { 0 }
                    | if opts.fetches_files { proto::caps::FETCH } else { 0 },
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
        let cursor = Arc::new(LatestCursor::default());
        // What the PC said it can do; the newer messages go only to PCs that did.
        let host_can = Arc::new(Mutex::new(HostCan::default()));
        let can = host_can.clone();
        let latest = cursor.clone();
        let rconn = conn.clone();
        let reader = self.rt.spawn(async move {
            // (reason, lost): lost says the connection itself broke, so the app may try again.
            let (reason, lost) = loop {
                match proto::read_msg_lenient::<_, HostMsg>(&mut ctl_recv).await {
                    // Something from a newer PC: skip it.
                    Err(e) if e.is::<proto::UnknownMsg>() => continue,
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
                            HostMsg::Clipboard { text } => Event::Clipboard(text),
                            HostMsg::Bye { reason } => break (reason, false),
                            HostMsg::Cursor { x, y, visible } => {
                                latest.put(Event::Cursor { x, y, visible });
                                continue;
                            }
                            HostMsg::CursorShape { width, height, hot_x, hot_y, screen_width, screen_height, rgba } => {
                                if rgba.len() != width as usize * height as usize * 4 {
                                    continue;
                                }
                                Event::CursorShape { width, height, hot_x, hot_y, screen_width, screen_height, rgba }
                            }
                            HostMsg::AudioStart { sample_rate, channels } => Event::AudioStart { sample_rate, channels },
                            HostMsg::WakeInfo { mut macs } => {
                                macs.retain(proto::wakeable_mac);
                                macs.truncate(proto::MAX_WAKE_MACS);
                                // Nothing usable: keep what the phone already knows.
                                if macs.is_empty() {
                                    continue;
                                }
                                Event::WakeInfo { macs }
                            }
                            HostMsg::Features { bits, shortcuts, game_mode } => {
                                // Shortcuts of later versions are left out.
                                let shortcuts: Vec<proto::Shortcut> =
                                    shortcuts.into_iter().filter_map(proto::Shortcut::from_number).collect();
                                if let Ok(mut c) = can.lock() {
                                    c.bits = bits;
                                    c.shortcuts = shortcuts.clone();
                                }
                                Event::Features { bits, shortcuts, game_mode }
                            }
                            HostMsg::Screens { mut screens, current } => {
                                screens.truncate(16);
                                if let Ok(mut c) = can.lock() {
                                    c.screens = screens.len();
                                }
                                Event::Screens { screens, current }
                            }
                            HostMsg::TextFocus { active } => Event::TextFocus { active },
                            HostMsg::ClipboardState { on } => Event::ClipboardState { on },
                            HostMsg::FilesWaiting { count } => Event::FilesWaiting { count },
                        };
                        if tx.send(ev).await.is_err() {
                            break (String::new(), false);
                        }
                    }
                    Ok(None) => break ("The PC ended the session.".into(), false),
                    Err(e) => {
                        break match rconn.close_reason() {
                            Some(iroh::endpoint::ConnectionError::ApplicationClosed(c)) if &c.reason[..] == b"not paired" => {
                                ("This PC doesn't know this phone (it isn't paired, or it was removed on the PC). Pair it again.".into(), false)
                            }
                            _ => {
                                tracing::info!("connection lost: {e:#}");
                                ("The connection to the PC was lost. It may be asleep, off, or out of reach.".into(), true)
                            }
                        };
                    }
                }
            };
            let _ = tx.send(Event::Closed(reason, lost)).await;
        });

        // Files from the PC arrive on new two-way streams.
        let next_id = Arc::new(AtomicU32::new(1));
        let cancels: Cancels = Arc::new(Mutex::new(HashMap::new()));
        let files = {
            let (fconn, tx, ids, cancels) = (conn.clone(), ev_tx.clone(), next_id.clone(), cancels.clone());
            let dir = opts.cache_dir.join("incoming");
            self.rt.spawn(async move {
                while let Ok((s, r)) = fconn.accept_bi().await {
                    let id = ids.fetch_add(1, Ordering::Relaxed);
                    tokio::spawn(receive_file(id, s, r, dir.clone(), tx.clone(), cancels.clone()));
                }
            })
        };

        // Video: each new one-way stream from the PC replaces the previous one.
        let tx = ev_tx.clone();
        let vconn = conn.clone();
        let ask = in_tx.clone();
        let video = self.rt.spawn(async move {
            let mut current: Option<tokio::task::JoinHandle<()>> = None;
            while let Ok(mut stream) = vconn.accept_uni().await {
                if let Some(old) = current.take() {
                    old.abort();
                }
                let tx = tx.clone();
                let ask = ask.clone();
                current = Some(tokio::spawn(async move {
                    let mut need_key = true;
                    // While skipping frames because the app is behind, ask the PC
                    // for a full picture, at most once every 2 s. Without this the
                    // phone would sit on a broken picture until the PC's next
                    // keyframe, which a still screen may not send for minutes.
                    let mut last_ask: Option<Instant> = None;
                    while let Ok(Some((h, data))) = proto::read_frame(&mut stream).await {
                        if need_key && !h.keyframe {
                            if last_ask.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
                                last_ask = Some(Instant::now());
                                let _ = ask.send(ClientMsg::RequestKeyframe);
                            }
                            continue;
                        }
                        need_key = false;
                        let ev = Event::Frame { pts_us: h.pts_us, keyframe: h.keyframe, data };
                        match tx.try_send(ev) {
                            Ok(()) => {}
                            // The app is behind: skip to the next full picture and ask for one.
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

        // Sound: one Opus packet per datagram.
        let audio = Arc::new(AudioQueue::default());
        let sound = {
            let (aconn, q) = (conn.clone(), audio.clone());
            self.rt.spawn(async move {
                while let Ok(d) = aconn.read_datagram().await {
                    if let Some((_, opus)) = proto::parse_audio_datagram(&d) {
                        q.push(opus.to_vec());
                    }
                }
            })
        };

        Ok(Session {
            handle: self.rt.handle().clone(),
            events: Mutex::new(ev_rx),
            ev_tx,
            cursor,
            audio,
            input: in_tx,
            conn,
            next_id,
            send_turn: Arc::new(tokio::sync::Mutex::new(())),
            cancels,
            tasks: vec![writer, reader, video, files, sound],
            fetching: None,
            host_can,
            started,
        })
    }

    /// Connects only to send files (the Share menu): no picture, no control.
    pub fn connect_files(&self, host_id: &str) -> Result<Session> {
        let host = EndpointId::from_str(host_id).context("bad PC id")?;
        let conn = self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(30), self.endpoint.connect(host, proto::ALPN_FILES))
                .await
                .context("couldn't reach the PC (is it on, and is Homeport running?)")?
                .context("the PC refused the connection")
        })?;
        let (ev_tx, ev_rx) = mpsc::channel::<Event>(32);
        let (in_tx, _) = mpsc::unbounded_channel::<ClientMsg>();
        Ok(Session {
            handle: self.rt.handle().clone(),
            events: Mutex::new(ev_rx),
            ev_tx,
            cursor: Arc::new(LatestCursor::default()),
            audio: Arc::new(AudioQueue::default()),
            input: in_tx,
            conn,
            next_id: Arc::new(AtomicU32::new(1)),
            send_turn: Arc::new(tokio::sync::Mutex::new(())),
            cancels: Arc::new(Mutex::new(HashMap::new())),
            tasks: vec![],
            fetching: None,
            host_can: Default::default(),
            started: Instant::now(),
        })
    }

    /// Connects on the PC's own file-fetch connection ([`proto::ALPN_FETCH`]) and
    /// stores the files waiting for this phone, one after another. The same
    /// [`Event::Transfer`] and [`Event::TransferDone`] events arrive as over a
    /// session; at the end comes [`Event::Closed`], empty when the PC was simply
    /// done, or plain words if the connection was lost.
    pub fn fetch_files(&self, host_id: &str, cache_dir: PathBuf) -> Result<Session> {
        let host = EndpointId::from_str(host_id).context("bad PC id")?;
        let conn = self.rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(30), self.endpoint.connect(host, proto::ALPN_FETCH))
                .await
                .context("couldn't reach the PC (is it on, and is Homeport running?)")?
                .context("the PC refused the connection")
        })?;
        let (ev_tx, ev_rx) = mpsc::channel::<Event>(32);
        let (in_tx, _) = mpsc::unbounded_channel::<ClientMsg>();
        let next_id = Arc::new(AtomicU32::new(1));
        let cancels: Cancels = Arc::new(Mutex::new(HashMap::new()));
        // The PC opens a new two-way stream per waiting file; store each one.
        let files = {
            let (fconn, tx, ids, cancels) = (conn.clone(), ev_tx.clone(), next_id.clone(), cancels.clone());
            self.rt.spawn(async move {
                // Each file's receiving task, so the end can wait for them all.
                let mut receiving = tokio::task::JoinSet::new();
                // Why the connection ended (empty when the PC was simply done), and whether it broke.
                let (closed, lost) = loop {
                    match fconn.accept_bi().await {
                        Ok((s, r)) => {
                            let id = ids.fetch_add(1, Ordering::Relaxed);
                            receiving.spawn(receive_file(id, s, r, cache_dir.clone(), tx.clone(), cancels.clone()));
                        }
                        Err(e) => {
                            // The PC is done (it closed with code 0), it doesn't know
                            // this phone, or the connection was lost.
                            break match &e {
                                iroh::endpoint::ConnectionError::ApplicationClosed(c) if &c.reason[..] == b"done" => {
                                    (String::new(), false)
                                }
                                iroh::endpoint::ConnectionError::ApplicationClosed(c) if &c.reason[..] == b"not paired" => {
                                    ("This PC doesn't know this phone (it isn't paired, or it was removed on the PC). Pair it again.".to_string(), false)
                                }
                                _ => ("The connection to the PC was lost. It may be asleep, off, or out of reach.".to_string(), true),
                            };
                        }
                    }
                };
                // The end comes only after every file has been said (TransferDone),
                // so a file in flight when the PC died is heard of before the end.
                while receiving.join_next().await.is_some() {}
                let _ = tx.send(Event::Closed(closed, lost)).await;
            })
        };
        Ok(Session {
            handle: self.rt.handle().clone(),
            events: Mutex::new(ev_rx),
            ev_tx,
            cursor: Arc::new(LatestCursor::default()),
            audio: Arc::new(AudioQueue::default()),
            input: in_tx,
            conn,
            next_id,
            send_turn: Arc::new(tokio::sync::Mutex::new(())),
            cancels,
            tasks: vec![],
            fetching: Some(files),
            host_can: Default::default(),
            started: Instant::now(),
        })
    }
}

/// Live transfers the app can cancel, by transfer id. Each holds the sender end
/// of that transfer's cancel signal; the transfer task holds the receiver.
type Cancels = Arc<Mutex<HashMap<u32, mpsc::UnboundedSender<()>>>>;

/// How a file transfer ended.
enum FileOutcome {
    /// Finished; holds where a received file was stored, or the name an outgoing
    /// one was saved under.
    Done(String),
    /// The app cancelled it ([`Session::cancel`]).
    CancelledLocally,
    /// The other side cancelled it: the stream was reset or stopped with the
    /// agreed [`proto::CANCEL_CODE`].
    CancelledByPeer,
    /// Failed some other way.
    Failed(anyhow::Error),
}

/// Reports a transfer's progress a few times a second.
struct Progress {
    tx: mpsc::Sender<Event>,
    id: u32,
    incoming: bool,
    name: String,
    total: u64,
    last: Option<Instant>,
}

impl Progress {
    fn new(tx: &mpsc::Sender<Event>, id: u32, incoming: bool, name: &str, total: u64) -> Self {
        Self { tx: tx.clone(), id, incoming, name: name.to_string(), total, last: None }
    }

    fn update(&mut self, done: u64) {
        if self.last.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) && done < self.total {
            return;
        }
        self.last = Some(Instant::now());
        let (id, incoming, name, total) = (self.id, self.incoming, self.name.clone(), self.total);
        let _ = self.tx.try_send(Event::Transfer { id, incoming, name, done, total });
    }
}

/// Stores one file from the PC in `dir` (the app then moves it to Downloads).
/// The app can cancel it by its id with [`Session::cancel`]; the PC can cancel it
/// by resetting the stream with [`proto::CANCEL_CODE`]. Either way nothing is left
/// half-finished and the PC moves on to the next file.
async fn receive_file(
    id: u32,
    mut send: SendStream,
    mut recv: RecvStream,
    dir: PathBuf,
    tx: mpsc::Sender<Event>,
    cancels: Cancels,
) {
    let (ctx, mut crx) = mpsc::unbounded_channel::<()>();
    if let Ok(mut c) = cancels.lock() {
        c.insert(id, ctx);
    }
    let offer = match tokio::time::timeout(Duration::from_secs(20), proto::read_msg::<_, FileOffer>(&mut recv)).await {
        Ok(Ok(Some(o))) => o,
        _ => {
            if let Ok(mut c) = cancels.lock() {
                c.remove(&id);
            }
            return;
        }
    };
    let name = proto::clean_file_name(&offer.name);
    let path = dir.join(id.to_string());
    let mut progress = Progress::new(&tx, id, true, &name, offer.size);
    progress.update(0);

    // Copy the bytes, but stop at once if the app cancels or the PC resets.
    let outcome = tokio::select! {
        o = store_file(&mut recv, &dir, &path, offer.size, &mut progress) => o,
        _ = crx.recv() => FileOutcome::CancelledLocally,
    };
    if let Ok(mut c) = cancels.lock() {
        c.remove(&id);
    }

    let (ok, detail) = match outcome {
        FileOutcome::Done(p) => {
            let _ = proto::write_msg(&mut send, &FileReply::Saved { name: name.clone() }).await;
            let _ = send.finish();
            (true, p)
        }
        // The app cancelled: tell the PC to stop sending, so it learns too.
        FileOutcome::CancelledLocally => {
            let _ = tokio::fs::remove_file(&path).await;
            let _ = recv.stop(proto::CANCEL_CODE.into());
            let _ = proto::write_msg(&mut send, &FileReply::Refused { reason: "Cancelled".into() }).await;
            let _ = send.finish();
            (false, "Cancelled".to_string())
        }
        // The PC cancelled: it reset the stream with the agreed code.
        FileOutcome::CancelledByPeer => {
            let _ = tokio::fs::remove_file(&path).await;
            let _ = recv.stop(proto::CANCEL_CODE.into());
            let _ = proto::write_msg(&mut send, &FileReply::Refused { reason: "Cancelled on the PC".into() }).await;
            let _ = send.finish();
            (false, "Cancelled on the PC".to_string())
        }
        FileOutcome::Failed(e) => {
            let _ = tokio::fs::remove_file(&path).await;
            let _ = proto::write_msg(&mut send, &FileReply::Refused { reason: format!("The phone couldn't save {name}: {e:#}") }).await;
            let _ = send.finish();
            (false, format!("{e:#}"))
        }
    };
    let _ = tx.send(Event::TransferDone { id, incoming: true, name, ok, detail }).await;
}

/// Reads `size` bytes from the PC into `path`, reporting progress. A reset by the
/// PC with the agreed code means the PC cancelled, not that the connection was lost.
async fn store_file(recv: &mut RecvStream, dir: &PathBuf, path: &PathBuf, size: u64, progress: &mut Progress) -> FileOutcome {
    use tokio::io::AsyncWriteExt;
    let copy = async {
        tokio::fs::create_dir_all(dir).await?;
        let mut f = tokio::fs::File::create(path).await?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        while done < size {
            let want = ((size - done).min(buf.len() as u64)) as usize;
            match recv.read(&mut buf[..want]).await {
                Ok(Some(n)) => {
                    f.write_all(&buf[..n]).await?;
                    done += n as u64;
                    progress.update(done);
                }
                // The PC stopped before the file was complete.
                Ok(None) => return Err(anyhow::anyhow!("the PC stopped sending early")),
                Err(ReadError::Reset(code)) => {
                    if code == proto::CANCEL_CODE.into() {
                        return Ok(FileOutcome::CancelledByPeer);
                    }
                    return Ok(FileOutcome::Failed(anyhow::anyhow!("the PC reset the stream")));
                }
                // The connection broke mid-way: plain words, not the library's.
                Err(ReadError::ConnectionLost(_)) => {
                    return Ok(FileOutcome::Failed(anyhow::anyhow!("The connection to the PC was lost.")));
                }
                Err(e) => return Ok(FileOutcome::Failed(anyhow::anyhow!("{e}"))),
            }
        }
        f.sync_all().await?;
        Ok(FileOutcome::Done(path.to_string_lossy().into_owned()))
    };
    match copy.await {
        Ok(o) => o,
        Err(e) => FileOutcome::Failed(e),
    }
}

/// Sends one file to the PC: the offer, the bytes, then the reply that confirms it.
/// A stop by the PC with the agreed code means the PC cancelled, not a lost connection.
async fn send_one(
    send: &mut SendStream,
    recv: &mut RecvStream,
    data: &mut tokio::fs::File,
    name: &str,
    size: u64,
    progress: &mut Progress,
) -> FileOutcome {
    use tokio::io::AsyncReadExt;
    // Offer and bytes. A cancel by the PC ends it at once; anything that cuts
    // sending short may still get a reason from the PC's reply, so don't give up
    // on the first failure.
    enum Cut { CancelledByPeer, Failed(anyhow::Error) }
    let sent: Result<(), Cut> = async {
        proto::write_msg(send, &FileOffer { name: name.to_string(), size })
            .await
            .map_err(|e| Cut::Failed(anyhow::anyhow!("{e}")))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        while done < size {
            let want = ((size - done).min(buf.len() as u64)) as usize;
            let n = match data.read(&mut buf[..want]).await {
                Ok(0) => return Err(Cut::Failed(anyhow::anyhow!("the file ended early"))),
                Ok(n) => n,
                Err(e) => return Err(Cut::Failed(anyhow::anyhow!("{e}"))),
            };
            match send.write_all(&buf[..n]).await {
                Ok(()) => {}
                // The PC stopped the stream: with the agreed code it cancelled.
                Err(WriteError::Stopped(code)) if code == proto::CANCEL_CODE.into() => {
                    return Err(Cut::CancelledByPeer);
                }
                Err(WriteError::Stopped(_)) => return Err(Cut::Failed(anyhow::anyhow!("the PC stopped the stream"))),
                // The connection broke mid-way: plain words, not the library's.
                Err(WriteError::ConnectionLost(_)) => {
                    return Err(Cut::Failed(anyhow::anyhow!("The connection to the PC was lost.")));
                }
                Err(e) => return Err(Cut::Failed(anyhow::anyhow!("{e}"))),
            }
            done += n as u64;
            progress.update(done);
        }
        send.finish().map_err(|e| Cut::Failed(anyhow::anyhow!("{e}")))?;
        Ok(())
    }
    .await;

    // A cancel needs no reply: the PC said it by stopping the stream.
    if let Err(Cut::CancelledByPeer) = sent {
        return FileOutcome::CancelledByPeer;
    }

    // The reply explains a refusal even when sending was cut short, so wait for
    // it: a long wait when the send went fine, only a few seconds when cut short.
    let wait = if sent.is_ok() { 600 } else { 3 };
    let reply = tokio::time::timeout(Duration::from_secs(wait), proto::read_msg::<_, FileReply>(recv)).await;
    match reply {
        Ok(Ok(Some(FileReply::Saved { name }))) => match sent {
            Ok(()) => FileOutcome::Done(name),
            Err(Cut::Failed(e)) => FileOutcome::Failed(e),
            Err(Cut::CancelledByPeer) => FileOutcome::CancelledByPeer,
        },
        Ok(Ok(Some(FileReply::Refused { reason }))) => FileOutcome::Failed(anyhow::anyhow!("{reason}")),
        _ => match sent {
            Ok(()) => FileOutcome::Failed(anyhow::anyhow!("the other side didn't confirm the file")),
            Err(Cut::Failed(e)) => FileOutcome::Failed(e),
            Err(Cut::CancelledByPeer) => FileOutcome::CancelledByPeer,
        },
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

/// What the PC said it can do ([`HostMsg::Features`], [`HostMsg::Screens`]).
#[derive(Default)]
struct HostCan {
    bits: u32,
    shortcuts: Vec<proto::Shortcut>,
    screens: usize,
}

pub struct Session {
    handle: tokio::runtime::Handle,
    events: Mutex<mpsc::Receiver<Event>>,
    ev_tx: mpsc::Sender<Event>,
    cursor: Arc<LatestCursor>,
    audio: Arc<AudioQueue>,
    input: mpsc::UnboundedSender<ClientMsg>,
    conn: Connection,
    next_id: Arc<AtomicU32>,
    /// Outgoing files go one at a time, in the order they were chosen.
    send_turn: Arc<tokio::sync::Mutex<()>>,
    /// Live transfers the app can cancel, by id (see [`Session::cancel`]).
    cancels: Cancels,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// The task that stores files, on a connection only for fetching them.
    fetching: Option<tokio::task::JoinHandle<()>>,
    host_can: Arc<Mutex<HostCan>>,
    started: Instant,
}

impl Session {
    fn can(&self, f: impl FnOnce(&HostCan) -> bool) -> bool {
        self.host_can.lock().map(|c| f(&c)).unwrap_or(false)
    }

    /// Waits up to `timeout` for the next event.
    pub fn next_event(&self, timeout: Duration) -> Option<Event> {
        let mut rx = self.events.lock().ok()?;
        let cursor = &self.cursor;
        self.handle.block_on(async {
            tokio::time::timeout(timeout, async {
                loop {
                    if let Some(ev) = cursor.take() {
                        return Some(ev);
                    }
                    tokio::select! {
                        biased;
                        ev = rx.recv() => return ev,
                        _ = cursor.ready.notified() => {}
                    }
                }
            })
            .await
            .ok()
            .flatten()
        })
    }

    /// Waits up to `timeout` for the next Opus packet of the PC's sound.
    /// Safe to call from another thread than [`Session::next_event`].
    pub fn next_audio(&self, timeout: Duration) -> Option<Vec<u8>> {
        self.audio.pop(timeout)
    }

    pub fn send(&self, msg: ClientMsg) {
        let _ = self.input.send(msg);
    }

    pub fn input(&self, ev: InputEvent) {
        self.send(ClientMsg::Input(ev));
    }

    /// A shortcut from the menu. Sent only if the PC listed it in
    /// [`Event::Features`] (older PCs would end the session over it).
    pub fn shortcut(&self, s: proto::Shortcut) {
        if self.can(|c| c.shortcuts.contains(&s)) {
            self.send(ClientMsg::Shortcut(s));
        }
    }

    /// A controller's new state. Sent only to PCs with [`proto::features::GAMEPADS`].
    pub fn gamepad(&self, pad: u8, state: proto::PadState) {
        if pad < proto::pad::MAX_PADS && self.can(|c| c.bits & proto::features::GAMEPADS != 0) {
            self.send(ClientMsg::Gamepad { pad, state });
        }
    }

    pub fn gamepad_gone(&self, pad: u8) {
        if self.can(|c| c.bits & proto::features::GAMEPADS != 0) {
            self.send(ClientMsg::GamepadGone { pad });
        }
    }

    /// Show another screen. Sent only to PCs that listed more than `index` screens.
    pub fn choose_screen(&self, index: u32) {
        if self.can(|c| c.bits & proto::features::SCREENS != 0 && (index as usize) < c.screens) {
            self.send(ClientMsg::ChooseScreen { index });
        }
    }

    /// Starts passing the phone's microphone to the PC. Sent only to PCs with [`proto::features::MIC`].
    pub fn mic_start(&self, sample_rate: u32, channels: u8) {
        if self.can(|c| c.bits & proto::features::MIC != 0) {
            self.send(ClientMsg::MicStart { sample_rate, channels });
        }
    }

    /// Stops passing the phone's microphone to the PC.
    pub fn mic_stop(&self) {
        if self.can(|c| c.bits & proto::features::MIC != 0) {
            self.send(ClientMsg::MicStop);
        }
    }

    /// Sends one Opus packet from the phone's microphone as a datagram.
    pub fn send_mic(&self, opus: &[u8]) {
        if !opus.is_empty() && opus.len() <= 1500 && self.can(|c| c.bits & proto::features::MIC != 0) {
            let d = proto::mic_datagram(self.started.elapsed().as_micros() as u64, opus);
            let _ = self.conn.send_datagram(d.into());
        }
    }

    /// Text copied on the phone, for the PC's clipboard.
    pub fn clipboard(&self, text: String) {
        if !text.trim().is_empty() && text.len() <= proto::MAX_CLIPBOARD {
            self.send(ClientMsg::Clipboard { text });
        }
    }

    /// Sends a file to the PC (queued behind earlier ones). `size` is used when
    /// the file's own size can't be read. Returns the transfer's id.
    /// The app can cancel it by its id with [`Session::cancel`].
    pub fn send_file(&self, file: std::fs::File, name: &str, size: u64) -> u32 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (conn, tx, turn, cancels) = (self.conn.clone(), self.ev_tx.clone(), self.send_turn.clone(), self.cancels.clone());
        let name = proto::clean_file_name(name);
        let size = match file.metadata() {
            Ok(m) if m.is_file() => m.len(),
            _ => size,
        };
        self.handle.spawn(async move {
            let (ctx, mut crx) = mpsc::unbounded_channel::<()>();
            if let Ok(mut c) = cancels.lock() {
                c.insert(id, ctx);
            }
            let mut progress = Progress::new(&tx, id, false, &name, size);
            progress.update(0);
            // Wait for the turn, but a cancel ends it at once even while waiting,
            // so a file cancelled before its turn never reaches the PC.
            let turn_fut = turn.lock();
            tokio::pin!(turn_fut);
            let _turn = tokio::select! {
                g = &mut turn_fut => g,
                _ = crx.recv() => {
                    if let Ok(mut c) = cancels.lock() {
                        c.remove(&id);
                    }
                    let _ = tx.send(Event::TransferDone { id, incoming: false, name, ok: false, detail: "Cancelled".to_string() }).await;
                    return;
                }
            };
            let mut f = tokio::fs::File::from_std(file);
            // Offer and bytes on a fresh stream, but stop at once if the app
            // cancels or the PC stops the stream.
            let outcome = async {
                let (mut s, mut r) = match conn.open_bi().await {
                    Ok(sr) => sr,
                    Err(e) => return FileOutcome::Failed(anyhow::anyhow!("{e}")),
                };
                tokio::select! {
                    o = send_one(&mut s, &mut r, &mut f, &name, size, &mut progress) => o,
                    _ = crx.recv() => {
                        // The app cancelled: end our side and tell the PC to stop.
                        let _ = s.reset(proto::CANCEL_CODE.into());
                        let _ = r.stop(proto::CANCEL_CODE.into());
                        FileOutcome::CancelledLocally
                    }
                }
            }
            .await;
            if let Ok(mut c) = cancels.lock() {
                c.remove(&id);
            }
            let (ok, detail) = match outcome {
                FileOutcome::Done(saved) => (true, saved),
                FileOutcome::CancelledLocally => (false, "Cancelled".to_string()),
                FileOutcome::CancelledByPeer => (false, "Cancelled on the PC".to_string()),
                FileOutcome::Failed(e) => (false, format!("{e:#}")),
            };
            let _ = tx.send(Event::TransferDone { id, incoming: false, name, ok, detail }).await;
        });
        id
    }

    /// Cancels a file transfer by its id, incoming or outgoing. The side that
    /// cancels is told "Cancelled"; the other side learns where it stopped.
    /// Does nothing when the transfer is already over.
    pub fn cancel(&self, id: u32) {
        let tx = self.cancels.lock().ok().and_then(|c| c.get(&id).cloned());
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }

    /// Asks the PC to open its file picker and send what is chosen to this phone.
    pub fn pick_files(&self) {
        self.send(ClientMsg::PickFiles);
    }

    pub fn disconnect(self) {
        self.send(ClientMsg::Bye);
        // Fetching stops first: a phone that is leaving must not keep taking and
        // confirming files. The PC sees them cut short and keeps them for next time.
        if let Some(t) = &self.fetching {
            t.abort();
        }
        let conn = self.conn.clone();
        self.handle.block_on(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            conn.close(0u32.into(), b"bye");
        });
        // Only now: the writer still had to send the goodbye and what was typed last.
        for t in &self.tasks {
            t.abort();
        }
    }
}

#[cfg(test)]
mod audio_tests {
    use super::*;

    #[test]
    fn audio_queue_keeps_only_the_newest() {
        let q = AudioQueue::default();
        for i in 0..30u8 {
            q.push(vec![i]);
        }
        assert_eq!(q.pop(Duration::ZERO), Some(vec![10]));
        assert_eq!(q.packets.lock().unwrap().len(), AUDIO_QUEUE_MAX - 1);
        let empty = AudioQueue::default();
        assert_eq!(empty.pop(Duration::from_millis(5)), None);
    }
}
