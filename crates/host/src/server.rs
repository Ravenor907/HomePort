//! Accepts phones, checks they're paired, and runs remote-control sessions.

use crate::actions;
use crate::audio::{self, Audio};
use crate::capture::{CursorShape, CursorState};
use crate::clipboard::Clipboard;
use crate::config::{self, PairedList, Paths, Settings};
use crate::files;
use crate::portal::ScreenSession;
use crate::screen::Screen;
use crate::video::{self, Encoder, Frame, Pipeline, PipelineConfig};
use anyhow::{Context, Result};
use homeport_proto::{
    self as proto, ActionReply, ActionRequest, ClientMsg, FileOffer, FileReply, HostMsg, PairRequest, PairResponse,
    clean_device_name,
};
use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointId};
use homeport_control::{LogLine, SessionView, TransferView};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, mpsc, watch};

/// One phone's live fetch: its generation, a stop signal for a newer fetch, and
/// the running task, so a newer fetch can wait for the older to put its file back.
type FetchEntry = (u64, watch::Sender<bool>, tokio::task::JoinHandle<()>);

pub struct Server {
    pub endpoint: Endpoint,
    pub paths: Paths,
    pub settings: std::sync::RwLock<Settings>,
    encoders: Mutex<Vec<Encoder>>,
    /// The running session: its number, phone id, and a way to end it with a reason.
    current: Mutex<Option<(u64, String, tokio::sync::oneshot::Sender<String>)>>,
    next_session: std::sync::atomic::AtomicU64,
    /// Held by the session that has the screen, until its screen is closed:
    /// a phone taking over waits for it, so KDE never has two stand-ins.
    screen_owner: Arc<tokio::sync::Mutex<()>>,
    /// The running session's number, connection and phone name (for sending files).
    session_conn: std::sync::Mutex<Option<(u64, Connection, String)>>,
    /// The running session's phone: its session number, device id, and whether it
    /// fetches files on a connection of its own (caps::FETCH).
    session_phone: std::sync::Mutex<Option<(u64, String, bool)>>,
    /// Files waiting to be fetched by a phone, by its device id (for phones with
    /// caps::FETCH). Kept in memory only.
    waiting: std::sync::Mutex<WaitingList>,
    /// Each phone's live fetch connection (by device id): a newer fetch replaces
    /// the older by signalling it to stop. The number is a generation, so a fetch
    /// only clears its own entry, never a newer one's. The task handle lets a
    /// newer fetch wait for the older to put its file back before moving on.
    fetches: std::sync::Mutex<std::collections::HashMap<String, FetchEntry>>,
    next_fetch: std::sync::atomic::AtomicU64,
    /// Live transfers by id, so the window can cancel one (set to true to stop).
    cancels: std::sync::Mutex<std::collections::HashMap<u64, tokio::sync::watch::Sender<bool>>>,
    /// The running session's outgoing file message (FilesWaiting), tagged with the
    /// session number so a later session doesn't clear it by mistake.
    session_out: std::sync::Mutex<Option<(u64, tokio::sync::mpsc::UnboundedSender<proto::HostMsg>)>>,
    /// The PC's file picker is open at most once, whoever asked.
    picker_open: std::sync::atomic::AtomicBool,
    next_transfer: std::sync::atomic::AtomicU64,
    pub live: std::sync::Mutex<Live>,
    /// Bumped on every change, so the tray and window can refresh.
    pub changed: watch::Sender<u64>,
    /// Whether a text box on the PC has keyboard focus (see `textfocus`).
    pub focus: crate::textfocus::Focus,
    /// Held while a PC action runs, so they run one at a time.
    action_turn: Mutex<()>,
}

/// A file waiting to be fetched by a phone: where it is and when it started waiting.
struct WaitingFile {
    path: PathBuf,
    started: std::time::Instant,
}

/// Files waiting to be fetched by phones, by device id. Kept in memory only, so
/// its own rules (order, expiry, put-back) are easy to test without a network.
#[derive(Default)]
struct WaitingList {
    by_phone: std::collections::HashMap<String, Vec<WaitingFile>>,
}

impl WaitingList {
    /// Adds a file to the back of a phone's queue.
    fn push(&mut self, device_id: &str, path: PathBuf) {
        self.by_phone
            .entry(device_id.to_string())
            .or_default()
            .push(WaitingFile { path, started: std::time::Instant::now() });
    }

    /// Removes the files that waited too long, per phone, so the caller can say
    /// so in the activity log. Phones left with nothing are dropped from the map.
    fn drop_expired(&mut self) -> Vec<(String, Vec<PathBuf>)> {
        let mut dropped = vec![];
        self.by_phone.retain(|device_id, list| {
            let (keep, gone): (Vec<_>, Vec<_>) =
                std::mem::take(list).into_iter().partition(|f| f.started.elapsed() < WAIT_FILE_MAX);
            if !gone.is_empty() {
                dropped.push((device_id.clone(), gone.into_iter().map(|f| f.path).collect()));
            }
            *list = keep;
            !list.is_empty()
        });
        dropped
    }

    /// The next file for a phone. Files that waited too long never come out
    /// (the sweeper drops and says them; this is the backstop so a fetch can
    /// never be handed a stale file).
    fn take(&mut self, device_id: &str) -> Option<WaitingFile> {
        let list = self.by_phone.get_mut(device_id)?;
        list.retain(|f| f.started.elapsed() < WAIT_FILE_MAX);
        if list.is_empty() {
            self.by_phone.remove(device_id);
            None
        } else {
            Some(list.remove(0))
        }
    }

    /// Puts a file back at the front of a phone's queue (it wasn't finished).
    fn put_back(&mut self, device_id: &str, file: WaitingFile) {
        self.by_phone.entry(device_id.to_string()).or_default().insert(0, file);
    }

    /// How many of a phone's files still wait (the expired ones don't count).
    fn len(&self, device_id: &str) -> usize {
        self.by_phone
            .get(device_id)
            .map_or(0, |v| v.iter().filter(|f| f.started.elapsed() < WAIT_FILE_MAX).count())
    }

    /// Whether any files still wait at all (the expired ones don't keep the PC busy).
    fn any_waiting(&self) -> bool {
        self.by_phone
            .values()
            .any(|v| v.iter().any(|f| f.started.elapsed() < WAIT_FILE_MAX))
    }
}

/// What happened to one file on a fetch connection.
enum FetchOutcome {
    /// Sent and confirmed.
    Done,
    /// The phone or the PC cancelled it: the file is gone, not offered again.
    Cancelled,
    /// The connection was lost or a newer fetch took over: offer it from its start.
    Retry,
}

/// How sending one file the PC's way went.
enum Sent {
    /// The phone saved it.
    Saved,
    /// The window cancelled it; the streams were reset with the agreed code.
    CancelledByPc,
    /// The phone cancelled it.
    CanceledByPhone,
    /// The phone refused it (it is full); the reason says why.
    Refused(String),
    /// The file on the PC got shorter than its offer.
    ShortFile,
    /// The file couldn't be opened; the reason says why.
    CantOpen(String),
    /// The connection was lost, or no stream could be opened.
    Lost,
}

/// Files wait at most this long; after that the PC drops them and says so.
const WAIT_FILE_MAX: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Default)]
pub struct Live {
    pub session: Option<SessionView>,
    pub log: VecDeque<LogLine>,
    pub last_paired: Option<(String, u64)>,
    pub permission_message: Option<String>,
    pub encoder_labels: Vec<String>,
    pub transfers: Vec<TransferView>,
    pub update_status: Option<String>,
}

pub async fn bind(paths: Paths, settings: Settings) -> Result<Arc<Server>> {
    let key = config::load_or_create_host_key(&paths)?;
    let alpns = vec![
        proto::ALPN_SESSION.to_vec(),
        proto::ALPN_PAIR.to_vec(),
        proto::ALPN_FILES.to_vec(),
        proto::ALPN_ACTIONS.to_vec(),
        proto::ALPN_FETCH.to_vec(),
    ];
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
        settings: std::sync::RwLock::new(settings),
        encoders: Mutex::new(vec![]),
        current: Mutex::new(None),
        next_session: std::sync::atomic::AtomicU64::new(1),
        screen_owner: Arc::new(tokio::sync::Mutex::new(())),
        session_conn: std::sync::Mutex::new(None),
        session_phone: std::sync::Mutex::new(None),
        waiting: std::sync::Mutex::new(WaitingList::default()),
        fetches: std::sync::Mutex::new(std::collections::HashMap::new()),
        next_fetch: std::sync::atomic::AtomicU64::new(1),
        cancels: std::sync::Mutex::new(std::collections::HashMap::new()),
        session_out: std::sync::Mutex::new(None),
        picker_open: std::sync::atomic::AtomicBool::new(false),
        next_transfer: std::sync::atomic::AtomicU64::new(1),
        live: std::sync::Mutex::new(Live::default()),
        changed: watch::channel(0).0,
        focus: crate::textfocus::Focus::start(),
        action_turn: Mutex::new(()),
    }))
}

impl Server {
    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    /// Records an event for the window's activity list and logs it.
    pub fn event(&self, text: impl Into<String>) {
        let text = text.into();
        tracing::info!("{text}");
        {
            let mut live = self.live.lock().unwrap();
            live.log.push_back(LogLine { at: config::now_secs(), text });
            while live.log.len() > 50 {
                live.log.pop_front();
            }
        }
        self.bump();
    }

    pub fn bump(&self) {
        self.changed.send_modify(|v| *v += 1);
    }

    fn notify(&self, text: &str) {
        if self.settings().notifications {
            notify(text);
        }
    }

    /// Ends the running session from the PC.
    pub async fn disconnect(&self, reason: &str) -> bool {
        match self.current.lock().await.take() {
            Some((_, _, stop)) => stop.send(reason.to_string()).is_ok(),
            None => false,
        }
    }

    /// Ends the session of one phone, if it is the one connected.
    pub async fn disconnect_device(&self, id: &str, reason: &str) {
        let mut cur = self.current.lock().await;
        if cur.as_ref().is_some_and(|(_, d, _)| d == id)
            && let Some((_, _, stop)) = cur.take()
        {
            let _ = stop.send(reason.to_string());
        }
    }

    /// Asks KDE for screen and input permission now (someone is at the PC);
    /// for every screen if `all_screens`.
    pub async fn set_up_permission(&self, all_screens: bool) -> Result<()> {
        let r = if all_screens {
            ScreenSession::ask_again(&self.paths, true).await
        } else {
            ScreenSession::start(&self.paths, false).await
        };
        let msg = match &r {
            Ok(s) if s.screens.len() > 1 => {
                format!("Screen sharing is allowed and remembered for {} screens.", s.screens.len())
            }
            Ok(_) if all_screens => {
                let _ = std::fs::remove_file(self.paths.all_screens());
                "Screen sharing is allowed and remembered for one screen (only one was chosen).".to_string()
            }
            Ok(_) => "Screen sharing is allowed and remembered.".to_string(),
            Err(e) => format!("Not allowed: {e:#}"),
        };
        self.live.lock().unwrap().permission_message = Some(msg.clone());
        self.event(msg);
        r?.close().await;
        Ok(())
    }
    pub async fn run(self: Arc<Self>) -> Result<()> {
        let enc = self.refresh_encoders().await;
        self.live.lock().unwrap().encoder_labels = enc.iter().map(|e| e.label.clone()).collect();
        crate::mute::recover(&self.paths.state);
        crate::mic::recover(&self.paths.state);
        // Answer "is there a Homeport PC here?" from devices on the home network.
        {
            let me = self.clone();
            tokio::spawn(async move {
                let sock = match tokio::net::UdpSocket::bind(("0.0.0.0", proto::DISCOVERY_PORT)).await {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::info!("not findable on the home network: {e}");
                        return;
                    }
                };
                let mut buf = [0u8; 64];
                while let Ok((n, from)) = sock.recv_from(&mut buf).await {
                    if &buf[..n] == proto::DISCOVER_ASK {
                        let reply = proto::discover_reply(&me.endpoint.id().to_string(), &me.settings().name);
                        let _ = sock.send_to(&reply, from).await;
                    }
                }
            });
        }
        self.event("Homeport started and is waiting for phones.");
        // Files wait at most WAIT_FILE_MAX; this says so in the activity log the
        // moment a file's time is up, whether or not a phone ever comes for it.
        {
            let me = self.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    let dropped = me.waiting.lock().unwrap().drop_expired();
                    for (device_id, paths) in dropped {
                        let name = me.phone_name(&device_id);
                        let msg = if paths.len() == 1 {
                            format!("Dropped a file that waited too long for {name}.")
                        } else {
                            format!("Dropped {} files that waited too long for {name}.", paths.len())
                        };
                        me.event(msg);
                    }
                }
            });
        }
        // After sleep, renew the network connection at once rather than waiting
        // to notice, so a phone that just woke this PC can reach it quickly.
        {
            let me = self.clone();
            tokio::spawn(async move {
                crate::wake::watch_sleep(|slept| {
                    me.event(format!("This PC woke up after {} min asleep.", slept.as_secs().div_ceil(60)));
                    let ep = me.endpoint.clone();
                    tokio::spawn(async move { ep.network_change().await });
                })
                .await
            });
        }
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
                } else if alpn == proto::ALPN_FILES {
                    me.handle_files(conn).await
                } else if alpn == proto::ALPN_ACTIONS {
                    me.handle_actions(conn).await
                } else if alpn == proto::ALPN_FETCH {
                    me.handle_fetch(conn).await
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
        let name = clean_device_name(&req.device_name);
        let resp = if config::take_offer(&self.paths, &req.secret)? {
            let mut list = PairedList::load(&self.paths)?;
            list.upsert(&phone.to_string(), &name);
            list.save(&self.paths)?;
            self.live.lock().unwrap().last_paired = Some((name.clone(), config::now_secs()));
            self.event(format!("{name} was paired."));
            self.notify(&format!("{name} is now paired with this PC."));
            PairResponse::Accepted { host_name: self.settings().name }
        } else {
            self.event("A pairing attempt was refused (wrong or expired code).");
            // Slow down guessing.
            tokio::time::sleep(Duration::from_secs(2)).await;
            PairResponse::Refused {
                reason: "The pairing code is wrong or expired. Make a new one in Homeport on the PC.".into(),
            }
        };
        proto::write_msg(&mut send, &resp).await?;
        send.finish()?;
        let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
        Ok(())
    }

    // ------------------------------------------------------------ session --

    async fn handle_session(self: &Arc<Self>, conn: Connection) -> Result<()> {
        let phone = conn.remote_id();
        let list = PairedList::load(&self.paths)?;
        let Some(device) = list.find(&phone.to_string()).cloned() else {
            self.event(format!("Refused a phone that isn't paired ({}).", phone.fmt_short()));
            conn.close(1u32.into(), b"not paired");
            return Ok(());
        };
        let settings_now = self.settings();
        if !settings_now.accept_connections {
            self.event(format!("{} tried to connect while connections are paused.", device.name));
            let (mut s, _r) = conn.accept_bi().await?;
            let _ = proto::write_msg(
                &mut s,
                &HostMsg::Bye { reason: "Connections are paused on the PC. Turn them back on in Homeport.".into() },
            )
            .await;
            let _ = s.finish();
            let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
            return Ok(());
        }

        // One session at a time: a new connection from a paired phone takes over.
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<String>();
        let session_no = self.next_session.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some((_, old_dev, old)) = self.current.lock().await.replace((session_no, device.id.clone(), stop_tx)) {
            let reason = if old_dev == device.id {
                "This phone connected again."
            } else {
                "Another phone took over."
            };
            let _ = old.send(reason.into());
        }
        {
            let mut l = PairedList::load(&self.paths)?;
            l.touch(&device.id);
            l.save(&self.paths)?;
        }

        let (mut ctl_send, mut ctl_recv) = conn.accept_bi().await?;
        let hello: ClientMsg = tokio::time::timeout(Duration::from_secs(10), proto::read_client_msg(&mut ctl_recv))
            .await
            .context("phone didn't say hello")??
            .context("phone left")?;
        let ClientMsg::Hello { codecs, max_width, max_height, bitrate_kbps, fps, draws_cursor, audio: wants_audio, caps, .. } = hello else {
            anyhow::bail!("phone sent something before hello");
        };
        proto::write_msg(&mut ctl_send, &HostMsg::Welcome { host_name: settings_now.name.clone() }).await?;
        if caps & proto::caps::WAKE_INFO != 0 {
            let macs = crate::wake::macs();
            if !macs.is_empty() {
                proto::write_msg(&mut ctl_send, &HostMsg::WakeInfo { macs }).await?;
            }
        }

        // HOMEPORT_TEST_PATTERN=1 streams a test picture and ignores input
        // (development only: lets the whole path be tested without KDE).
        let test_pattern = std::env::var_os("HOMEPORT_TEST_PATTERN").is_some();
        // A session being taken over still has the screen for a moment.
        let screen_turn = if test_pattern {
            None
        } else {
            tokio::time::timeout(Duration::from_secs(10), self.screen_owner.clone().lock_owned()).await.ok()
        };
        let screen = if test_pattern {
            None
        } else {
            match Screen::start(&self.paths, draws_cursor).await {
                Ok(s) => Some(s),
                Err(e) => {
                    let no_monitor = crate::portal::no_monitor();
                    let text = if crate::gamemode::active() {
                        format!("The PC is in Game Mode and couldn't share its screen: {e:#}.")
                    } else if no_monitor {
                        format!("The PC's monitor is off, and the PC couldn't share a stand-in screen: {e:#}.")
                    } else {
                        format!(
                            "The PC couldn't share its screen: {e:#}. Open Homeport on the PC and choose \"Allow screen sharing\" once."
                        )
                    };
                    self.event(if no_monitor {
                        format!("{} couldn't connect: the monitor is off and no stand-in screen could be made.", device.name)
                    } else {
                        format!("{} couldn't connect: screen sharing isn't allowed yet.", device.name)
                    });
                    let _ = proto::write_msg(&mut ctl_send, &HostMsg::Bye { reason: text.clone() }).await;
                    let _ = ctl_send.finish();
                    let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
                    anyhow::bail!(text);
                }
            }
        };
        let mut focus_rx = self.focus.state.clone();
        let mut focus_rx_on = false;
        // What else this PC can do, for phones that understand it.
        if caps & proto::caps::HOST_FEATURES != 0 {
            let screens = screen.as_ref().map(Screen::screens);
            let mut bits = 0;
            if crate::gamepad::available() {
                bits |= proto::features::GAMEPADS;
            }
            if screens.as_ref().is_some_and(|s| s.0.len() > 1) {
                bits |= proto::features::SCREENS;
            }
            let text_focus = caps & proto::caps::TEXT_FOCUS != 0 && self.focus.is_enabled();
            if text_focus {
                bits |= proto::features::TEXT_FOCUS;
            }
            bits |= proto::features::MIC;
            let desktop = crate::shortcuts::Desktop::current();
            let shortcuts = if test_pattern { proto::Shortcut::ALL.to_vec() } else { desktop.shortcuts() };
            let shortcuts = shortcuts.into_iter().map(proto::Shortcut::number).collect();
            let game_mode = desktop == crate::shortcuts::Desktop::GameMode;
            // Picking files needs the real desktop, so not in Game Mode or the test picture.
            if !game_mode && !test_pattern {
                bits |= proto::features::PICK_FILES;
            }
            proto::write_msg(&mut ctl_send, &HostMsg::Features { bits, shortcuts, game_mode }).await?;
            if let Some((screens, current)) = screens.filter(|s| s.0.len() > 1) {
                proto::write_msg(&mut ctl_send, &HostMsg::Screens { screens, current }).await?;
            }
            if text_focus {
                // The state right now, then every change (in the loop below).
                let active = *focus_rx.borrow_and_update();
                tracing::debug!(active, "text focus: sent to {} on connect", device.name);
                proto::write_msg(&mut ctl_send, &HostMsg::TextFocus { active }).await?;
                focus_rx_on = true;
            }
        }
        self.event(format!("{} connected.", device.name));
        self.notify(&format!("{} is controlling this PC.", device.name));
        *self.session_conn.lock().unwrap() = Some((session_no, conn.clone(), device.name.clone()));
        // Whether this phone fetches files on a connection of its own.
        let fetches_files = caps & proto::caps::FETCH != 0;
        *self.session_phone.lock().unwrap() = Some((session_no, device.id.clone(), fetches_files));
        // Outgoing file messages (FilesWaiting) for send_files to use.
        let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<proto::HostMsg>();
        // Files already waiting for this phone: tell it right away, so a phone
        // that connects to collect them doesn't have to ask first.
        if fetches_files {
            let count = self.waiting.lock().unwrap().len(&device.id);
            if count > 0 {
                let _ = out_tx.send(proto::HostMsg::FilesWaiting { count: count as u32 });
            }
        }
        *self.session_out.lock().unwrap() = Some((session_no, out_tx));
        // Stops listening on out_rx once its sender is gone, so the loop below
        // doesn't spin on a closed channel.
        let mut out_listening = true;

        // Clipboard: text copied on either side goes to the other.
        let (clipboard, mut clip_rx) = if test_pattern {
            (None, None)
        } else {
            match Clipboard::start().await {
                Ok((c, rx)) => (Some(c), Some(rx)),
                Err(e) => {
                    self.event(format!("Clipboard sharing is off: {e:#}"));
                    (None, None)
                }
            }
        };

        // Files from the phone arrive on new two-way streams.
        let incoming_files = {
            let (me, conn, name) = (self.clone(), conn.clone(), device.name.clone());
            tokio::spawn(async move {
                while let Ok((s, r)) = conn.accept_bi().await {
                    let (me, name) = (me.clone(), name.clone());
                    tokio::spawn(async move {
                        if let Err(e) = me.receive_file(&name, s, r).await {
                            tracing::debug!("file not received: {e:#}");
                        }
                    });
                }
            })
        };

        let encoders = self.refresh_encoders().await;
        let mut settings = StreamSettings {
            codecs,
            max_width,
            max_height,
            bitrate_kbps: bitrate_kbps.clamp(500, settings_now.max_kbps.max(500)),
            fps: fps.clamp(10, 120),
            on_relay: false,
        };
        self.live.lock().unwrap().session = Some(SessionView {
            device_id: device.id.clone(),
            device_name: device.name.clone(),
            since: config::now_secs(),
            ..Default::default()
        });
        self.bump();

        // Read control messages in their own task: reading isn't safe to
        // interrupt half-way, and the loop below waits on several things.
        let (msg_tx, mut msg_rx) = mpsc::channel::<Result<ClientMsg>>(256);
        let reader = tokio::spawn(async move {
            loop {
                let m = proto::read_client_msg_lenient(&mut ctl_recv).await;
                // Something from a newer phone: skip it.
                if m.as_ref().is_err_and(|e| e.is::<proto::UnknownMsg>()) {
                    tracing::debug!("skipped a message from a newer phone");
                    continue;
                }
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

        let mut cursor_apart = screen.as_ref().is_some_and(|s| s.cursor_apart());
        // The PC's sound, for phones that play it (not with the test picture).
        let wants_audio = wants_audio && !test_pattern;
        let mut audio: Option<Audio> = None;
        // Muted while the phone gets the sound (dropped, so undone, when the session ends).
        let wants_mute = caps & proto::caps::MUTE_PC_SPEAKERS != 0;
        tracing::debug!(wants_audio, wants_mute, caps, "sound settings from the phone");
        let mut speakers_muted: Option<crate::mute::SpeakerMute> = None;
        let mut audio_tried = std::time::Instant::now();
        let mut screen = Arc::new(screen);
        // Seconds in a row the monitor has disagreed with the screen being shown
        // (switched off while sharing it, or on while sharing a stand-in).
        let mut monitor_changed = 0u32;
        // Controllers from the other side (removed when the session ends).
        let pads = Arc::new(Mutex::new(crate::gamepad::Pads::default()));
        // Phone microphone pass-through (created only when the phone asks with MicStart).
        let mic: Arc<std::sync::Mutex<Option<crate::mic::Mic>>> = Arc::new(std::sync::Mutex::new(None));
        let test_mic_on = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let test_mic_packets = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let incoming_mic = {
            let (mconn, mic_slot, tm_on, tm_pkts) = (conn.clone(), mic.clone(), test_mic_on.clone(), test_mic_packets.clone());
            tokio::spawn(async move {
                while let Ok(d) = mconn.read_datagram().await {
                    if let Some((_, opus)) = proto::parse_mic_datagram(&d) {
                        if test_pattern {
                            if tm_on.load(std::sync::atomic::Ordering::Relaxed) {
                                let n = tm_pkts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if n == 0 {
                                    tracing::info!("test mic: packet ({} bytes)", opus.len());
                                }
                            }
                        } else if let Some(m) = proto::lock(&mic_slot).as_mut() {
                            m.feed(opus);
                        }
                    }
                }
            })
        };
        let mut video: Option<Video> = None;
        // The pointer, when the phone draws it: the current video's updates, and what the phone has.
        let mut cursor_rx: Option<watch::Receiver<CursorState>> = None;
        let mut sent_cursor = SentCursor::default();
        let result: Result<()> = async {
            video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
            self.update_session_video(&video, &settings);
            if wants_audio {
                audio = start_audio(&conn, &mut ctl_send).await?;
                if wants_mute && audio.is_some() {
                    speakers_muted = crate::mute::SpeakerMute::start(&self.paths.state);
                }
            }
            let mut health = tokio::time::interval(Duration::from_secs(1));
            health.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut stop_armed = true;
            // The phone pings every second; this long without a word means it is gone
            // (QUIC alone takes about 30 s to notice).
            let mut last_heard = std::time::Instant::now();
            let mut input_failures: u64 = 0;
            let mut last_input_error = String::new();
            loop {
                if cursor_apart
                    && let Some(rx) = video.as_ref().and_then(|v| v.pipeline.cursor.as_ref())
                    && !cursor_rx.as_ref().is_some_and(|c| c.same_channel(rx))
                {
                    let mut rx = rx.clone();
                    rx.mark_changed();
                    cursor_rx = Some(rx);
                }
                tokio::select! {
                    Ok(()) = async {
                        if focus_rx_on { focus_rx.changed().await } else { std::future::pending().await }
                    } => {
                        let active = *focus_rx.borrow_and_update();
                        tracing::debug!(active, "text focus: sent to {}", device.name);
                        proto::write_msg(&mut ctl_send, &HostMsg::TextFocus { active }).await?;
                    }
                    Some(state) = async {
                        match cursor_rx.as_mut() {
                            Some(rx) => match rx.changed().await {
                                Ok(()) => Some(rx.borrow_and_update().clone()),
                                // This video ended; wait for the next one.
                                Err(_) => std::future::pending().await,
                            },
                            None => std::future::pending().await,
                        }
                    } => {
                        sent_cursor.send(&mut ctl_send, &state).await?;
                    }
                    reason = &mut stop_rx, if stop_armed => {
                        let Ok(reason) = reason else {
                            // Only a deliberate stop ends a session; a dropped handle doesn't.
                            stop_armed = false;
                            continue;
                        };
                        let _ = proto::write_msg(&mut ctl_send, &HostMsg::Bye { reason }).await;
                        let _ = ctl_send.finish();
                        let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
                        return Ok(());
                    }
                    Some(text) = async {
                        match clip_rx.as_mut() {
                            Some(rx) => rx.recv().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        proto::write_msg(&mut ctl_send, &HostMsg::Clipboard { text }).await?;
                    }
                    _ = health.tick() => {
                        if last_heard.elapsed() > PHONE_SILENT {
                            tracing::info!("the phone stopped answering");
                            return Ok(());
                        }
                        // Sound that stopped (e.g. the PC's sound service restarted) is
                        // tried again every few seconds.
                        if wants_audio
                            && !audio.as_ref().is_some_and(Audio::is_running)
                            && audio_tried.elapsed() > Duration::from_secs(5)
                        {
                            audio_tried = std::time::Instant::now();
                            audio = start_audio(&conn, &mut ctl_send).await?;
                            if wants_mute && audio.is_some() && speakers_muted.is_none() {
                                speakers_muted = crate::mute::SpeakerMute::start(&self.paths.state);
                            }
                        }
                        let on_relay = self.update_session_path(&conn);
                        let mut restart = None;
                        if on_relay != settings.on_relay {
                            settings.on_relay = on_relay;
                            restart = Some(if on_relay {
                                "connection is going through a relay: lowering quality"
                            } else {
                                "direct connection: restoring quality"
                            });
                        }
                        if let Some(v) = video.as_mut() {
                            if !v.pipeline.is_running() {
                                restart = Some("video stopped; restarting it");
                            } else if v.sender.is_finished() {
                                restart = Some("network fell behind; starting the picture fresh");
                            }
                        }
                        // The monitor went off or came back: share what is there now.
                        let watch_monitor = !test_pattern && !crate::gamemode::active();
                        let stand_in = screen.as_ref().as_ref().is_some_and(Screen::stand_in);
                        if watch_monitor && screen.is_some() && crate::portal::no_monitor() != stand_in {
                            monitor_changed += 1;
                        } else {
                            monitor_changed = 0;
                        }
                        // Going off waits longer: a monitor may drop out for a moment.
                        if monitor_changed >= if stand_in { 3 } else { 5 } {
                            monitor_changed = 0;
                            tracing::info!(
                                "{}",
                                if stand_in { "the monitor is on again: sharing it" } else { "the monitor went off: sharing a stand-in screen" }
                            );
                            if let Some(v) = video.take() { v.stop().await; }
                            // The old screen goes first: KDE removes a stand-in only when
                            // its session ends, and would otherwise share both.
                            if let Ok(Some(old)) = Arc::try_unwrap(std::mem::replace(&mut screen, Arc::new(None))) {
                                old.close().await;
                            }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            let started = tokio::time::timeout(Duration::from_secs(30), Screen::start(&self.paths, draws_cursor))
                                .await
                                .unwrap_or_else(|_| Err(anyhow::anyhow!("the PC took too long")));
                            // The phone's pings waited meanwhile; don't count that as silence.
                            last_heard = std::time::Instant::now();
                            match started {
                                Ok(sc) => {
                                    cursor_apart = sc.cursor_apart();
                                    screen = Arc::new(Some(sc));
                                }
                                Err(e) => {
                                    let reason = format!("The PC couldn't switch screens: {e:#}.");
                                    let _ = proto::write_msg(&mut ctl_send, &HostMsg::Bye { reason: reason.clone() }).await;
                                    let _ = ctl_send.finish();
                                    let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
                                    anyhow::bail!(reason);
                                }
                            }
                            if caps & proto::caps::HOST_FEATURES != 0
                                && let Some(sc) = screen.as_ref()
                            {
                                let (screens, current) = sc.screens();
                                proto::write_msg(&mut ctl_send, &HostMsg::Screens { screens, current }).await?;
                            }
                            restart = Some("sharing the new screen");
                        }
                        if let Some(why) = restart {
                            tracing::info!("{why}");
                            if let Some(v) = video.take() { v.stop().await; }
                            video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
                            self.update_session_video(&video, &settings);
                        }
                    }
                    msg = out_rx.recv(), if out_listening => {
                        // send_files queued a message (FilesWaiting) for this session.
                        match msg {
                            Some(msg) => proto::write_msg(&mut ctl_send, &msg).await?,
                            // The sender is gone: stop listening, or this ready
                            // branch would spin the loop doing nothing.
                            None => out_listening = false,
                        }
                    }
                    msg = msg_rx.recv() => {
                        let Some(msg) = msg else { return Ok(()) };
                        let msg = msg?;
                        last_heard = std::time::Instant::now();
                        match msg {
                            ClientMsg::Input(ev) => {
                                let noisy = matches!(ev, proto::InputEvent::PointerMove { .. } | proto::InputEvent::PointerTo { .. } | proto::InputEvent::Scroll { .. });
                                if !noisy {
                                    tracing::debug!("input from the phone: {ev:?}");
                                }
                                match screen.as_ref() {
                                    Some(sc) => {
                                        if let Err(e) = sc.send(&ev).await {
                                            input_failures += 1;
                                            let text = format!("{e:#}");
                                            if text != last_input_error || input_failures % 200 == 1 {
                                                tracing::warn!("input not delivered ({input_failures} so far): {ev:?}: {text}");
                                                last_input_error = text;
                                            }
                                        }
                                    }
                                    None => tracing::info!("test input: {ev:?}"),
                                }
                            }
                            ClientMsg::Ping { client_time_us } => {
                                proto::write_msg(&mut ctl_send, &HostMsg::Pong { client_time_us }).await?;
                            }
                            ClientMsg::SetQuality { bitrate_kbps, fps } => {
                                settings.bitrate_kbps = bitrate_kbps.clamp(500, self.settings().max_kbps.max(500));
                                settings.fps = fps.clamp(10, 120);
                                if let Some(v) = video.take() { v.stop().await; }
                                video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
                                self.update_session_video(&video, &settings);
                            }
                            ClientMsg::RequestKeyframe => {
                                if let Some(v) = video.take() { v.stop().await; }
                                video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
                            }
                            ClientMsg::Clipboard { text } => {
                                if let Some(c) = &clipboard
                                    && let Err(e) = c.set(&text).await
                                {
                                    tracing::info!("couldn't set the clipboard: {e:#}");
                                }
                            }
                            ClientMsg::Hello { .. } => {}
                            ClientMsg::Bye => return Ok(()),
                            ClientMsg::Shortcut(sc) => {
                                use crate::shortcuts::{Desktop, Press, press};
                                match (press(Desktop::current(), sc), screen.as_ref()) {
                                    (Some(Press::Keys(keys)), Some(scr)) => {
                                        if let Err(e) = press_keys(scr, &keys).await {
                                            tracing::debug!("shortcut not delivered: {e:#}");
                                        }
                                    }
                                    (Some(Press::Guide { with_a }), _) => {
                                        let pads = pads.clone();
                                        tokio::spawn(async move {
                                            if let Err(e) = crate::gamepad::press_guide(&pads, with_a).await {
                                                tracing::info!("couldn't press the Steam button: {e:#}");
                                            }
                                        });
                                    }
                                    (p, _) => tracing::info!("shortcut {sc:?}: {p:?}"),
                                }
                            }
                            ClientMsg::Gamepad { pad, state } => pads.lock().await.set(pad, &state),
                            ClientMsg::GamepadGone { pad } => pads.lock().await.remove(pad),
                            ClientMsg::ChooseScreen { index } => {
                                if let Some(sc) = screen.as_ref()
                                    && sc.screens().0.len() > 1
                                    && sc.choose(index as usize)
                                {
                                    tracing::info!("showing screen {}", index + 1);
                                    if let Some(v) = video.take() { v.stop().await; }
                                    video = Some(start_video(&conn, &mut ctl_send, &screen, &encoders, &settings).await?);
                                    self.update_session_video(&video, &settings);
                                    let (screens, current) = sc.screens();
                                    proto::write_msg(&mut ctl_send, &HostMsg::Screens { screens, current }).await?;
                                }
                            }
                            ClientMsg::MicStart { channels, .. } => {
                                if test_pattern {
                                    test_mic_packets.store(0, std::sync::atomic::Ordering::Relaxed);
                                    test_mic_on.store(true, std::sync::atomic::Ordering::Relaxed);
                                    tracing::info!("test mic: start (channels={channels})");
                                } else {
                                    match crate::mic::Mic::start(channels, Some(&self.paths.state)) {
                                        Ok(m) => {
                                            *proto::lock(&mic) = Some(m);
                                            tracing::info!("phone microphone on ({})", device.name);
                                        }
                                        Err(e) => tracing::warn!("couldn't start phone microphone: {e:#}"),
                                    }
                                }
                            }
                            ClientMsg::MicStop => {
                                if test_pattern {
                                    test_mic_on.store(false, std::sync::atomic::Ordering::Relaxed);
                                    tracing::info!("test mic: stop");
                                } else if proto::lock(&mic).take().is_some() {
                                    tracing::info!("phone microphone off ({})", device.name);
                                }
                            }
                            ClientMsg::PickFiles => {
                                // One picker at a time, whoever asks; what is chosen
                                // goes to the phone that asked.
                                self.pick_and_send();
                            }
                        }
                    }
                }
            }
        }
        .await;

        reader.abort();
        incoming_files.abort();
        incoming_mic.abort();
        drop(mic);
        drop(audio);
        drop(pads);
        drop(clipboard);
        {
            let mut sc = self.session_conn.lock().unwrap();
            if sc.as_ref().is_some_and(|(n, _, _)| *n == session_no) {
                *sc = None;
            }
        }
        {
            // Only clear these if this session still owns them.
            let mut so = self.session_out.lock().unwrap();
            if so.as_ref().is_some_and(|(n, _)| *n == session_no) {
                *so = None;
            }
        }
        {
            let mut sp = self.session_phone.lock().unwrap();
            if sp.as_ref().is_some_and(|(n, _, _)| *n == session_no) {
                *sp = None;
            }
        }
        if let Some(v) = video {
            v.stop().await;
        }
        if let Ok(Some(s)) = Arc::try_unwrap(screen) {
            s.close().await;
        }
        drop(screen_turn);
        {
            let mut cur = self.current.lock().await;
            if cur.as_ref().is_some_and(|(n, _, _)| *n == session_no) {
                *cur = None;
                self.live.lock().unwrap().session = None;
            }
        }
        self.event(format!("{} disconnected.", device.name));
        self.notify(&format!("{} stopped controlling this PC.", device.name));
        conn.close(0u32.into(), b"bye");
        result
    }

    // -------------------------------------------------------------- files --

    /// A phone sending files from its Share menu, without a remote session.
    async fn handle_files(self: &Arc<Self>, conn: Connection) -> Result<()> {
        let phone = conn.remote_id();
        let Some(device) = PairedList::load(&self.paths)?.find(&phone.to_string()).cloned() else {
            self.event(format!("Refused files from a phone that isn't paired ({}).", phone.fmt_short()));
            conn.close(1u32.into(), b"not paired");
            return Ok(());
        };
        while let Ok((s, r)) = conn.accept_bi().await {
            if let Err(e) = self.receive_file(&device.name, s, r).await {
                tracing::debug!("file not received: {e:#}");
            }
        }
        Ok(())
    }

    /// PC actions (see `actions`): a paired phone lists them or runs one.
    async fn handle_actions(self: &Arc<Self>, conn: Connection) -> Result<()> {
        let phone = conn.remote_id();
        let Some(device) = PairedList::load(&self.paths)?
            .find(&phone.to_string())
            .cloned()
        else {
            self.event(format!(
                "Refused a PC action from a phone that isn't paired ({}).",
                phone.fmt_short()
            ));
            conn.close(1u32.into(), b"not paired");
            return Ok(());
        };
        while let Ok((mut send, mut recv)) = conn.accept_bi().await {
            let req: ActionRequest =
                match tokio::time::timeout(Duration::from_secs(20), proto::read_msg(&mut recv))
                    .await
                {
                    Ok(Ok(Some(r))) => r,
                    _ => break,
                };
            let reply = self.answer_action(&device.name, req).await;
            proto::write_msg(&mut send, &reply).await?;
            send.finish()?;
        }
        Ok(())
    }

    async fn answer_action(&self, device: &str, req: ActionRequest) -> ActionReply {
        let list = match actions::load(&self.paths) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("PC actions: {e:#}");
                return ActionReply::Refused {
                    reason: "The PC's actions list has a mistake in it.".into(),
                };
            }
        };
        let id = match req {
            ActionRequest::List => {
                return ActionReply::List(list.iter().map(actions::Action::view).collect());
            }
            ActionRequest::Run { id } => id,
        };
        if !self.settings().accept_connections {
            return ActionReply::Refused {
                reason: "Connections are paused on the PC. Turn them back on in Homeport.".into(),
            };
        }
        let Some(action) = list.into_iter().find(|a| a.id == id) else {
            return ActionReply::Refused {
                reason: "The PC doesn't offer that any more.".into(),
            };
        };
        // One at a time: a second tap waits for the first to finish.
        let _turn = self.action_turn.lock().await;
        self.event(format!("{device} ran the PC action \"{}\".", action.label));
        match actions::run(&action).await {
            Ok(text) => ActionReply::Done { text },
            Err(reason) => {
                self.event(format!("The PC action \"{}\" didn't work.", action.label));
                ActionReply::Refused { reason }
            }
        }
    }

    /// A paired phone collects the files waiting for it on a connection of its own,
    /// one after another. A newer fetch from the same phone replaces the older.
    async fn handle_fetch(self: &Arc<Self>, conn: Connection) -> Result<()> {
        let phone = conn.remote_id();
        let Some(device) = PairedList::load(&self.paths)?.find(&phone.to_string()).cloned() else {
            self.event(format!("Refused files from a phone that isn't paired ({}).", phone.fmt_short()));
            conn.close(1u32.into(), b"not paired");
            return Ok(());
        };
        let device_id = phone.to_string();
        // A newer fetch replaces the older: tell it to stop and wait for it to put
        // its file back, so this fetch never closes while the file is in limbo.
        let old = self.fetches.lock().unwrap().remove(&device_id);
        if let Some((_, old_stop, old_task)) = old {
            let _ = old_stop.send(true);
            // Bounded: a fetch that doesn't answer in time can't hold this one up.
            let _ = tokio::time::timeout(Duration::from_secs(10), old_task).await;
        }
        let (stop_tx, stop_rx) = watch::channel(false);
        let generation = self.next_fetch.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let me = self.clone();
        let device_id_for_task = device_id.clone();
        let task = tokio::spawn(async move {
            me.run_fetch(device_id_for_task, device.name, conn, generation, stop_rx).await;
        });
        self.fetches.lock().unwrap().insert(device_id, (generation, stop_tx, task));
        Ok(())
    }

    /// Sends the files waiting for one phone, then closes the connection when
    /// nothing has waited for a second.
    async fn run_fetch(
        self: &Arc<Self>,
        device_id: String,
        device_name: String,
        conn: Connection,
        generation: u64,
        mut stop_rx: watch::Receiver<bool>,
    ) {
        // A newer fetch may already be waiting for this one to put its file back;
        // it only looks at the waiting list once this task is done with it.
        let mut idle = false;
        loop {
            if *stop_rx.borrow() {
                break;
            }
            let Some(file) = self.take_next(&device_id) else {
                // Nothing waiting: give it a second for one to arrive, then close.
                if idle {
                    break;
                }
                idle = true;
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                    _ = stop_rx.changed() => {}
                }
                continue;
            };
            idle = false;
            match self.send_one_fetch(&device_name, &file, &conn, &mut stop_rx).await {
                // The phone or the PC cancelled: the file is gone, the next goes on.
                FetchOutcome::Cancelled => {}
                // The connection was lost or a newer fetch took over: offer it again.
                FetchOutcome::Retry => {
                    self.put_back(&device_id, file);
                    break;
                }
                FetchOutcome::Done => {}
            }
        }
        // Clear this fetch's entry, but only if a newer one hasn't taken over.
        let mut fetches = self.fetches.lock().unwrap();
        if fetches.get(&device_id).is_some_and(|(g, ..)| *g == generation) {
            fetches.remove(&device_id);
        }
        conn.close(0u32.into(), b"done");
    }

    /// The next file waiting for a phone, dropping ones that waited too long.
    fn take_next(&self, device_id: &str) -> Option<WaitingFile> {
        self.waiting.lock().unwrap().take(device_id)
    }

    /// Puts a file back at the front of a phone's waiting list (it wasn't finished).
    fn put_back(&self, device_id: &str, file: WaitingFile) {
        self.waiting.lock().unwrap().put_back(device_id, file);
        self.bump();
    }

    /// A paired phone's name for the activity log; its id when it is gone.
    fn phone_name(&self, device_id: &str) -> String {
        PairedList::load(&self.paths)
            .ok()
            .and_then(|l| l.find(device_id).map(|d| d.name.clone()))
            .unwrap_or_else(|| device_id.to_string())
    }

    /// Sends one waiting file on a fresh two-way stream the PC opens. The window can
    /// cancel it by its transfer id; the phone can stop it; a lost connection ends it.
    async fn send_one_fetch(
        &self,
        device_name: &str,
        file: &WaitingFile,
        conn: &Connection,
        stop_rx: &mut watch::Receiver<bool>,
    ) -> FetchOutcome {
        let name = file.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        match self.send_one_file(conn, &file.path, device_name, Some(stop_rx)).await {
            Sent::Saved => FetchOutcome::Done,
            Sent::CancelledByPc => {
                self.event(format!("Cancelled {name} from {device_name}."));
                FetchOutcome::Cancelled
            }
            Sent::CanceledByPhone => {
                self.event(format!("{device_name} cancelled {name}."));
                FetchOutcome::Cancelled
            }
            // The phone refuses a file (it is full), the file got shorter, or it
            // can't be opened: not a lost connection. Say why, drop it, go on.
            Sent::Refused(reason) => {
                self.event(format!("Couldn't send {name} to {device_name}: {reason}"));
                FetchOutcome::Done
            }
            Sent::ShortFile => {
                self.event(format!("Couldn't send {name} to {device_name}: the file ended early."));
                FetchOutcome::Done
            }
            Sent::CantOpen(reason) => {
                self.event(format!("Couldn't send {name} to {device_name}: {reason}"));
                FetchOutcome::Done
            }
            // A lost connection or a newer fetch: the file goes back, offered from its start.
            Sent::Lost => FetchOutcome::Retry,
        }
    }

    /// Cancels a live file transfer by its id. Does nothing when it is already over.
    pub fn cancel_transfer(&self, id: u64) {
        if let Some(tx) = self.cancels.lock().unwrap().get(&id) {
            let _ = tx.send(true);
        }
    }

    /// Receives one file into Downloads/Homeport, so phone files stay together.
    async fn receive_file(
        &self,
        device: &str,
        mut send: iroh::endpoint::SendStream,
        mut recv: iroh::endpoint::RecvStream,
    ) -> Result<()> {
        let offer: FileOffer = tokio::time::timeout(Duration::from_secs(20), proto::read_msg(&mut recv))
            .await
            .context("the phone didn't say which file")??
            .context("the phone left")?;
        let name = proto::clean_file_name(&offer.name);
        if !self.settings().accept_connections {
            let reason = "Connections are paused on the PC. Turn them back on in Homeport.".to_string();
            proto::write_msg(&mut send, &FileReply::Refused { reason }).await?;
            send.finish()?;
            self.event(format!("{device} tried to send {name} while connections are paused."));
            return Ok(());
        }
        let dir = files::downloads_dir().join("Homeport");
        let id = self.transfer_start(&name, device, true, offer.size);
        let part = dir.join(format!(".homeport-{id}.part"));
        // The window can cancel this by its transfer id.
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.cancels.lock().unwrap().insert(id, cancel_tx);
        // Who stopped the file, for a plain line in the log: the PC, the phone,
        // or neither (a real error).
        let mut stopped_by = None;
        let saved = async {
            tokio::fs::create_dir_all(&dir).await?;
            let mut f = tokio::fs::File::create(&part).await?;
            // Read in chunks so a cancel can stop it at once, and never read past
            // what the phone offered.
            let mut buf = vec![0u8; 64 * 1024];
            let mut done = 0u64;
            let mut cancelled = false;
            while done < offer.size && !cancelled {
                let want = ((offer.size - done).min(buf.len() as u64)) as usize;
                tokio::select! {
                    _ = cancel_rx.changed() => {
                        if *cancel_rx.borrow() {
                            cancelled = true;
                        }
                    }
                    r = recv.read(&mut buf[..want]) => {
                        match r {
                            Ok(Some(n)) => {
                                tokio::io::AsyncWriteExt::write_all(&mut f, &buf[..n]).await?;
                                done += n as u64;
                                self.transfer_progress(id, done);
                            }
                            Ok(None) => anyhow::bail!("the phone stopped sending early"),
                            // The phone reset the stream with the agreed code: it
                            // cancelled, which is not a lost connection.
                            Err(iroh::endpoint::ReadError::Reset(code)) if code == proto::CANCEL_CODE.into() => {
                                stopped_by = Some("phone");
                                anyhow::bail!("cancelled by the phone");
                            }
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
            }
            if cancelled {
                // The window cancelled: tell the phone to stop and leave nothing behind.
                let _ = recv.stop(proto::CANCEL_CODE.into());
                drop(f);
                let _ = tokio::fs::remove_file(&part).await;
                stopped_by = Some("pc");
                anyhow::bail!("cancelled on the PC");
            }
            f.sync_all().await?;
            let dest = files::unique_path(&dir, &name);
            tokio::fs::rename(&part, &dest).await?;
            Ok::<_, anyhow::Error>(dest)
        }
        .await;
        self.cancels.lock().unwrap().remove(&id);
        self.transfer_end(id);
        match saved {
            Ok(dest) => {
                let saved = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
                let downloads = dir.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
                let folder = format!("{}/Homeport", downloads.unwrap_or_else(|| "Downloads".into()));
                proto::write_msg(&mut send, &FileReply::Saved { name: saved.clone() }).await?;
                send.finish()?;
                self.event(format!("Received {saved} from {device}."));
                self.notify(&format!("{device} sent {saved}. It's in {folder}."));
                Ok(())
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                let reason = format!("The PC couldn't save {name}: {e:#}");
                let _ = proto::write_msg(&mut send, &FileReply::Refused { reason }).await;
                let _ = send.finish();
                // A cancel is said plainly, who did it; anything else is an error.
                match stopped_by {
                    Some("pc") => self.event(format!("Cancelled {name} from {device}.")),
                    Some("phone") => self.event(format!("{device} cancelled {name}.")),
                    _ => self.event(format!("Couldn't receive {name} from {device}: {e:#}")),
                }
                Err(e)
            }
        }
    }

    /// True while a phone is connected (files can be sent to it).
    pub fn has_session(&self) -> bool {
        self.session_conn.lock().unwrap().is_some()
    }

    /// True while anyone is connected, connecting, or files wait or move: no time
    /// to restart.
    pub fn busy(&self) -> bool {
        self.has_session()
            || self.current.try_lock().map(|c| c.is_some()).unwrap_or(true)
            || !self.live.lock().unwrap().transfers.is_empty()
            || self.waiting.lock().unwrap().any_waiting()
    }

    /// Opens the PC's file picker, at most once. The phone the files are for is
    /// captured now, so what is chosen goes to the phone that asked even if
    /// another phone connects or the session ends meanwhile. Used by both a phone
    /// that asks (PickFiles) and the PC's own window (SendFiles without paths).
    pub fn pick_and_send(self: &Arc<Server>) {
        use std::sync::atomic::Ordering;
        if self.picker_open.compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            return; // one picker at a time, whoever asks
        }
        // Who the files are for, captured before the picker opens.
        let phone = self.session_phone.lock().unwrap().clone();
        let sess = self.session_conn.lock().unwrap().clone();
        let me = self.clone();
        tokio::spawn(async move {
            let picked = match crate::files::pick().await {
                Ok(p) => p,
                Err(e) => {
                    me.event(format!("Couldn't open the file picker: {e:#}"));
                    me.picker_open.store(false, Ordering::Relaxed);
                    return;
                }
            };
            me.picker_open.store(false, Ordering::Relaxed);
            if picked.is_empty() {
                return;
            }
            let Some((_, device_id, fetches)) = phone else {
                me.event("Couldn't send files: the phone is gone.");
                return;
            };
            if fetches {
                // Queued for its id; the phone collects them on a connection of its own.
                let count = {
                    let mut waiting = me.waiting.lock().unwrap();
                    for path in picked {
                        waiting.push(&device_id, path);
                    }
                    waiting.len(&device_id) as u32
                };
                // Tell the phone over the session, if it is still the one connected.
                if let Some((_, id, _)) = me.session_phone.lock().unwrap().clone()
                    && id == device_id
                    && let Some((_, out)) = me.session_out.lock().unwrap().clone()
                {
                    let _ = out.send(proto::HostMsg::FilesWaiting { count });
                }
                me.bump();
                return;
            }
            // An older phone: send over the connection it had, one after another.
            let Some((_, conn, device_name)) = sess else {
                me.event("Couldn't send files: the phone is gone.");
                return;
            };
            for path in picked {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
                match me.send_one_file(&conn, &path, &device_name, None).await {
                    Sent::Saved => me.event(format!("Sent {name} to {device_name}.")),
                    Sent::CancelledByPc => me.event(format!("Cancelled {name} from {device_name}.")),
                    Sent::CanceledByPhone => me.event(format!("{device_name} cancelled {name}.")),
                    Sent::Refused(reason) => me.event(format!("Couldn't send {name} to {device_name}: {reason}")),
                    Sent::ShortFile => me.event(format!("Couldn't send {name} to {device_name}: the file ended early.")),
                    Sent::CantOpen(reason) => me.event(format!("Couldn't send {name} to {device_name}: {reason}")),
                    Sent::Lost => {
                        me.event(format!("Couldn't send {name} to {device_name}: the connection was lost."));
                        break;
                    }
                }
            }
        });
    }

    /// Sends files to the connected phone, one after another. A phone that fetches
    /// files itself only has them queued (and told how many wait); it collects them
    /// on a connection of its own.
    pub async fn send_files(&self, paths: Vec<PathBuf>) -> Result<()> {
        let (_, conn, device) = self.session_conn.lock().unwrap().clone().context("No phone is connected.")?;
        let (device_id, fetches) = self
            .session_phone
            .lock()
            .unwrap()
            .clone()
            .map(|(_, id, f)| (id, f))
            .unwrap_or((String::new(), false));
        if fetches {
            let count = {
                let mut waiting = self.waiting.lock().unwrap();
                for path in paths {
                    waiting.push(&device_id, path);
                }
                waiting.len(&device_id) as u32
            };
            // Tell the phone how many files wait, over the session.
            if let Some((_, out)) = self.session_out.lock().unwrap().clone() {
                let _ = out.send(proto::HostMsg::FilesWaiting { count });
            }
            self.bump();
            return Ok(());
        }
        // An older phone: files come over the session, one after another. A file
        // the window or the phone cancels doesn't stop the ones after it.
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
            match self.send_one_file(&conn, &path, &device, None).await {
                Sent::Saved => self.event(format!("Sent {name} to {device}.")),
                Sent::CancelledByPc => self.event(format!("Cancelled {name} from {device}.")),
                Sent::CanceledByPhone => self.event(format!("{device} cancelled {name}.")),
                Sent::Refused(reason) => {
                    self.event(format!("Couldn't send {name} to {device}: {reason}"));
                    self.notify(&format!("Couldn't send {name} to {device}: {reason}"));
                }
                Sent::ShortFile => {
                    self.event(format!("Couldn't send {name} to {device}: the file ended early."));
                    self.notify(&format!("Couldn't send {name} to {device}: the file ended early."));
                }
                Sent::CantOpen(reason) => {
                    self.event(format!("Couldn't send {name} to {device}: {reason}"));
                    self.notify(&format!("Couldn't send {name} to {device}: {reason}"));
                }
                Sent::Lost => {
                    self.event(format!("Couldn't send {name} to {device}: the connection was lost."));
                    self.notify(&format!("Couldn't send {name} to {device}: the connection was lost."));
                    break;
                }
            }
        }
        Ok(())
    }

    /// Sends one file the PC's way on a fresh two-way stream: offer, bytes, then
    /// the reply. The window can cancel it by its transfer id; `stop_rx`, when
    /// given, ends it at once for a newer fetch. Returns how it went; the caller
    /// says so in the log and decides what happens to the file.
    async fn send_one_file(
        &self,
        conn: &Connection,
        path: &Path,
        device_name: &str,
        mut stop_rx: Option<&mut tokio::sync::watch::Receiver<bool>>,
    ) -> Sent {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        // Can't open the file: the caller skips it with a line in the log.
        let (mut f, size) = match tokio::fs::File::open(path).await {
            Ok(f) => match f.metadata().await {
                Ok(meta) if meta.is_file() => (f, meta.len()),
                Ok(_) => return Sent::CantOpen("it isn't a file".into()),
                Err(e) => return Sent::CantOpen(format!("{e:#}")),
            },
            Err(e) => return Sent::CantOpen(format!("{e:#}")),
        };
        // Can't open a stream: the connection is gone, nothing is skipped.
        let (mut send, mut recv) = match conn.open_bi().await {
            Ok(sr) => sr,
            Err(e) => {
                tracing::debug!("stream to {device_name} not opened: {e:#}");
                return Sent::Lost;
            }
        };
        let id = self.transfer_start(&name, device_name, false, size);
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancels.lock().unwrap().insert(id, cancel_tx);

        // The whole transfer (offer, bytes, reply) is one future, so a cancel or
        // a newer fetch ends it at once, even when the phone doesn't answer and a
        // write is stuck between two pieces. The future is scoped to its own block
        // so it is dropped before the streams are reset below; only one place may
        // hold the streams at a time.
        enum Cut { Cancelled, Stopped }
        let outcome = {
            let transfer = async {
                proto::write_msg(&mut send, &FileOffer { name: name.clone(), size }).await?;
                let mut buf = vec![0u8; 64 * 1024];
                let mut done = 0u64;
                while done < size {
                    let want = ((size - done).min(buf.len() as u64)) as usize;
                    let n = tokio::io::AsyncReadExt::read(&mut f, &mut buf[..want]).await?;
                    if n == 0 {
                        return Ok(Sent::ShortFile);
                    }
                    match send.write_all(&buf[..n]).await {
                        Ok(()) => {}
                        // The phone stopped the stream: with the agreed code it
                        // cancelled. The caller says so in the log.
                        Err(iroh::endpoint::WriteError::Stopped(code)) if code == proto::CANCEL_CODE.into() => {
                            return Ok(Sent::CanceledByPhone);
                        }
                        // The phone stopped the stream some other way: it may have
                        // refused the file (it is full) and said so on the reply.
                        // Read that reply before giving up on the file.
                        Err(iroh::endpoint::WriteError::Stopped(_)) => {
                            let reply = tokio::time::timeout(Duration::from_secs(10), proto::read_msg::<_, FileReply>(&mut recv)).await;
                            return match reply {
                                Ok(Ok(Some(FileReply::Refused { reason }))) => Ok(Sent::Refused(reason)),
                                Ok(Ok(Some(FileReply::Saved { .. }))) => Ok(Sent::Saved),
                                _ => Err(anyhow::anyhow!("the phone stopped the stream")),
                            };
                        }
                        Err(e) => return Err(e.into()),
                    }
                    done += n as u64;
                    self.transfer_progress(id, done);
                }
                let _ = send.finish();
                // The reply explains a refusal even when sending was cut short.
                let reply = tokio::time::timeout(Duration::from_secs(600), proto::read_msg::<_, FileReply>(&mut recv)).await;
                match reply {
                    Ok(Ok(Some(FileReply::Saved { .. }))) => Ok(Sent::Saved),
                    Ok(Ok(Some(FileReply::Refused { reason }))) => Ok(Sent::Refused(reason)),
                    _ => anyhow::bail!("the phone didn't confirm the file"),
                }
            };
            tokio::pin!(transfer);
            let mut cancel_rx = cancel_rx;
            loop {
                tokio::select! {
                    o = &mut transfer => break Ok(o),
                    _ = cancel_rx.changed() => {
                        if *cancel_rx.borrow() {
                            break Err(Cut::Cancelled);
                        }
                    }
                    _ = async {
                        // Stop is only ever set to true (a newer fetch), so when
                        // it changes the file must go back. None never ends this.
                        match stop_rx.as_mut() {
                            Some(rx) => rx.changed().await,
                            None => std::future::pending().await,
                        }
                    } => break Err(Cut::Stopped),
                }
            }
        };
        // The transfer future is dropped here, so the streams are free to reset.

        self.cancels.lock().unwrap().remove(&id);
        self.transfer_end(id);
        match outcome {
            Ok(Ok(sent)) => sent,
            Ok(Err(e)) => {
                // A lost connection: the caller decides what happens to the file.
                tracing::debug!("file {name} to {device_name} not sent: {e:#}");
                Sent::Lost
            }
            Err(Cut::Cancelled) => {
                // The window cancelled: reset with the agreed code so the phone
                // knows, and stop the receive side too (its reply is not wanted).
                let _ = send.reset(proto::CANCEL_CODE.into());
                let _ = recv.stop(proto::CANCEL_CODE.into());
                Sent::CancelledByPc
            }
            Err(Cut::Stopped) => Sent::Lost,
        }
    }

    fn transfer_start(&self, name: &str, device: &str, incoming: bool, total: u64) -> u64 {
        let id = self.next_transfer.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.live.lock().unwrap().transfers.push(TransferView {
            id,
            name: name.to_string(),
            device_name: device.to_string(),
            incoming,
            done: 0,
            total,
        });
        self.bump();
        id
    }

    /// The window asks for status often, so progress needs no change signal.
    fn transfer_progress(&self, id: u64, done: u64) {
        if let Some(t) = self.live.lock().unwrap().transfers.iter_mut().find(|t| t.id == id) {
            t.done = done;
        }
    }

    fn transfer_end(&self, id: u64) {
        self.live.lock().unwrap().transfers.retain(|t| t.id != id);
        self.bump();
    }

    fn update_session_video(&self, video: &Option<Video>, s: &StreamSettings) {
        if let Some(v) = video {
            let mut live = self.live.lock().unwrap();
            if let Some(sess) = live.session.as_mut() {
                sess.encoder = v.encoder.clone();
                sess.width = v.width;
                sess.height = v.height;
                sess.kbps = s.kbps();
                sess.fps = s.fps();
            }
        }
        self.bump();
    }

    /// Records the connection path for the window; returns true when it's a relay.
    fn update_session_path(&self, conn: &Connection) -> bool {
        let paths = conn.paths();
        let Some(p) = paths.iter().find(|p| p.is_selected()) else { return false };
        let on_relay = p.is_relay();
        let path = if p.is_relay() { "relay" } else { "direct" }.to_string();
        let rtt = p.rtt().as_millis() as u32;
        let mut changed = false;
        if let Some(sess) = self.live.lock().unwrap().session.as_mut() {
            changed = sess.path != path || sess.rtt_ms.is_none_or(|r| r.abs_diff(rtt) > 2);
            sess.path = path;
            sess.rtt_ms = Some(rtt);
        }
        if changed {
            self.bump();
        }
        on_relay
    }
}

struct StreamSettings {
    codecs: Vec<proto::Codec>,
    max_width: u32,
    max_height: u32,
    bitrate_kbps: u32,
    fps: u32,
    /// Relays are shared and limited, so video through one is kept small.
    on_relay: bool,
}

/// A phone that sends nothing for this long is treated as gone.
const PHONE_SILENT: Duration = Duration::from_secs(15);

/// Highest quality used while the connection goes through a relay.
const RELAY_KBPS: u32 = 2500;
const RELAY_FPS: u32 = 30;

impl StreamSettings {
    fn kbps(&self) -> u32 {
        if self.on_relay { self.bitrate_kbps.min(RELAY_KBPS) } else { self.bitrate_kbps }
    }
    fn fps(&self) -> u32 {
        if self.on_relay { self.fps.min(RELAY_FPS) } else { self.fps }
    }
}

struct Video {
    pipeline: Pipeline,
    sender: tokio::task::JoinHandle<()>,
    encoder: String,
    width: u32,
    height: u32,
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
    screen: &Option<Screen>,
    encoders: &[Encoder],
    s: &StreamSettings,
) -> Result<Video> {
    let encoder = video::choose(encoders, &s.codecs)
        .context("no video encoder works for this phone's video formats")?;
    let (sw, sh) = screen.as_ref().map(|x| (x.width(), x.height())).unwrap_or((1920, 1080));
    let (w, h) = video::fit(sw, sh, s.max_width, s.max_height);
    tracing::info!(encoder = %encoder.label, width = w, height = h, kbps = s.kbps(), relay = s.on_relay, "starting video");
    proto::write_msg(ctl, &HostMsg::VideoFormat { codec: encoder.codec, width: w, height: h, fps: s.fps() }).await?;

    let (tx, rx) = mpsc::channel::<Frame>(3);
    let source = match screen {
        Some(sc) => sc.source()?,
        None => video::Source::TestPattern,
    };
    let pipeline = Pipeline::start(
        &PipelineConfig {
            source,
            width: w,
            height: h,
            bitrate_kbps: s.kbps(),
            fps: s.fps(),
            encoder: &encoder,
        },
        tx,
    )
    .await?;
    let mut stream = conn.open_uni().await?;
    let sender = tokio::spawn(async move {
        if let Err(e) = send_video(&mut stream, rx).await {
            tracing::debug!("video sending stopped: {e:#}");
        }
    });
    Ok(Video { pipeline, sender, encoder: encoder.label.clone(), width: w, height: h })
}

/// Holds the keys down in order, then lets go in reverse (a shortcut).
async fn press_keys(screen: &Screen, keys: &[u32]) -> Result<()> {
    for &code in keys {
        screen.send(&proto::InputEvent::Key { code, pressed: true }).await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(40)).await;
    for &code in keys.iter().rev() {
        screen.send(&proto::InputEvent::Key { code, pressed: false }).await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Ok(())
}

/// Starts the PC's sound and tells the phone; `None` if it can't (the session goes on silent).
async fn start_audio(conn: &Connection, ctl: &mut iroh::endpoint::SendStream) -> Result<Option<Audio>> {
    match Audio::start(conn.clone()) {
        Ok(a) => {
            let msg = HostMsg::AudioStart { sample_rate: audio::SAMPLE_RATE, channels: audio::CHANNELS };
            proto::write_msg(ctl, &msg).await?;
            tracing::info!("sending the PC's sound");
            Ok(Some(a))
        }
        Err(e) => {
            tracing::info!("no sound for the phone: {e:#}");
            Ok(None)
        }
    }
}

/// The pointer as the phone last heard it, so only changes are sent.
#[derive(Default)]
struct SentCursor {
    pos: Option<(f32, f32, bool)>,
    shape: Option<Arc<CursorShape>>,
}

impl SentCursor {
    async fn send(&mut self, ctl: &mut iroh::endpoint::SendStream, c: &CursorState) -> Result<()> {
        // A video that just (re)started knows nothing about the pointer yet; the
        // phone keeps what it has until it does.
        if c.shape.is_none() {
            return Ok(());
        }
        if let Some(shape) = &c.shape
            && !self.shape.as_ref().is_some_and(|s| Arc::ptr_eq(s, shape) || s == shape)
        {
            proto::write_msg(ctl, &shape_msg(shape)).await?;
            self.shape = Some(shape.clone());
        }
        let pos = (c.x, c.y, c.visible && c.on_screen && c.shape.is_some());
        if self.pos != Some(pos) {
            proto::write_msg(ctl, &HostMsg::Cursor { x: pos.0, y: pos.1, visible: pos.2 }).await?;
            self.pos = Some(pos);
        }
        Ok(())
    }
}

/// The pointer's picture as a message, halved until it fits in one.
fn shape_msg(s: &CursorShape) -> HostMsg {
    let (mut w, mut h, mut rgba) = (s.width as usize, s.height as usize, s.rgba.clone());
    let (mut hx, mut hy, mut sw, mut sh) = (s.hot_x.max(0) as usize, s.hot_y.max(0) as usize, s.screen_width, s.screen_height);
    while w * h * 4 > 48 * 1024 || w > u16::MAX as usize || h > u16::MAX as usize {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut out = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            for x in 0..nw {
                let i = ((y * 2).min(h - 1) * w + (x * 2).min(w - 1)) * 4;
                out.extend_from_slice(&rgba[i..i + 4]);
            }
        }
        (w, h, rgba) = (nw, nh, out);
        (hx, hy, sw, sh) = (hx / 2, hy / 2, (sw / 2).max(1), (sh / 2).max(1));
    }
    HostMsg::CursorShape {
        width: w as u16,
        height: h as u16,
        hot_x: hx.min(w.saturating_sub(1)) as u16,
        hot_y: hy.min(h.saturating_sub(1)) as u16,
        screen_width: sw,
        screen_height: sh,
        rgba,
    }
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
        // A frame that can't be sent within 2 s means the network is far behind.
        // Give up on this stream (dropping everything queued in it); the session
        // then starts a fresh stream with a full picture.
        match tokio::time::timeout(Duration::from_secs(2), proto::write_frame(stream, f.pts_us, f.keyframe, &f.data)).await {
            Ok(r) => r?,
            Err(_) => {
                let _ = stream.reset(0u32.into());
                anyhow::bail!("video stream fell behind");
            }
        }
    }
    Ok(())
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

    fn file(name: &str) -> WaitingFile {
        WaitingFile { path: PathBuf::from(name), started: std::time::Instant::now() }
    }

    /// A file that started waiting `age` ago (for the expiry test).
    fn aged(name: &str, age: std::time::Duration) -> WaitingFile {
        WaitingFile {
            path: PathBuf::from(name),
            started: std::time::Instant::now().checked_sub(age).unwrap(),
        }
    }

    #[test]
    fn waiting_list_takes_in_order() {
        let mut list = WaitingList::default();
        list.push("phone", "/a".into());
        list.push("phone", "/b".into());
        assert_eq!(list.len("phone"), 2);
        assert!(list.any_waiting());
        assert_eq!(list.take("phone").unwrap().path, PathBuf::from("/a"));
        assert_eq!(list.take("phone").unwrap().path, PathBuf::from("/b"));
        assert!(list.take("phone").is_none());
        assert!(!list.any_waiting());
    }

    #[test]
    fn waiting_list_put_back_goes_first() {
        let mut list = WaitingList::default();
        list.push("phone", "/a".into());
        list.push("phone", "/b".into());
        let first = list.take("phone").unwrap();
        list.put_back("phone", first);
        assert_eq!(list.take("phone").unwrap().path, PathBuf::from("/a"));
    }

    #[test]
    fn waiting_list_drops_files_that_waited_too_long() {
        let mut list = WaitingList::default();
        list.by_phone
            .insert("phone".into(), vec![aged("/old", WAIT_FILE_MAX + Duration::from_secs(1)), file("/new")]);
        assert_eq!(list.take("phone").unwrap().path, PathBuf::from("/new"));
        assert!(list.take("phone").is_none());
    }

    #[test]
    fn waiting_list_is_per_phone() {
        let mut list = WaitingList::default();
        list.push("a", "/x".into());
        assert_eq!(list.len("b"), 0);
        assert!(list.take("b").is_none());
        assert_eq!(list.len("a"), 1);
    }
}
