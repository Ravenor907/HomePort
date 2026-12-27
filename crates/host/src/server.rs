//! Accepts phones, checks they're paired, and runs remote-control sessions.

use crate::actions;
use crate::audio::{self, Audio};
use crate::capture::{CursorShape, CursorState};
use crate::clipboard::{Clipboard, ClipEvent};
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
use std::time::{Duration, Instant};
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

    /// The next file for a phone. One that waited too long is passed over; it stays
    /// for drop_expired, so its end is always said in the activity log.
    fn take(&mut self, device_id: &str) -> Option<WaitingFile> {
        let list = self.by_phone.get_mut(device_id)?;
        let next = list.iter().position(|f| f.started.elapsed() < WAIT_FILE_MAX)?;
        let file = list.remove(next);
        if list.is_empty() {
            self.by_phone.remove(device_id);
        }
        Some(file)
    }

    /// Puts a file back at the front of a phone's queue (it wasn't finished). Its
    /// time starts again: a big file may have been on its way longer than files wait.
    fn put_back(&mut self, device_id: &str, file: WaitingFile) {
        let file = WaitingFile { started: std::time::Instant::now(), ..file };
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
    /// Sent, cancelled or refused: it isn't offered again.
    Over,
    /// The connection was lost or a newer fetch took over: offer it from its start.
    Retry,
}

/// Somebody to send files to: a phone with the connection it had when the files were asked for.
struct Receiver {
    conn: Connection,
    name: String,
    id: String,
    fetches: bool,
}

/// How sending one file the PC's way went.
enum Sent {
    /// The phone saved it.
    Saved,
    /// The window cancelled it; the streams were reset with the agreed code.
    CancelledByPc,
    /// The phone cancelled it.
    CancelledByPhone,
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
        // Clipboard: text copied on either side goes to the other. Started before
        // the features so its state can be sent right after them.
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
        // Game Mode and the test picture have no clipboard at all: nothing to report there.
        let has_clipboard = !test_pattern && crate::shortcuts::Desktop::current() != crate::shortcuts::Desktop::GameMode;
        if caps & proto::caps::CLIPBOARD_STATE != 0 && has_clipboard {
            // The state right now, then every change (in the loop below).
            let on = clipboard.as_ref().is_some_and(|c| c.is_on());
            tracing::debug!("sending clipboard state on={on} to the phone at connect");
            proto::write_msg(&mut ctl_send, &HostMsg::ClipboardState { on }).await?;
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
            pace: PaceRule::new(bitrate_kbps.clamp(500, settings_now.max_kbps.max(500))),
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
                    Some(ev) = async {
                        match clip_rx.as_mut() {
                            Some(rx) => rx.recv().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        match ev {
                            ClipEvent::Text(text) => {
                                proto::write_msg(&mut ctl_send, &HostMsg::Clipboard { text }).await?;
                            }
                            ClipEvent::TooLong => {
                                proto::write_msg(&mut ctl_send, &HostMsg::Notice {
                                    text: "The text copied on the PC is too long for the phone (the limit is about 60,000 letters).".into(),
                                }).await?;
                            }
                            ClipEvent::State(on) => {
                                if caps & proto::caps::CLIPBOARD_STATE != 0 {
                                    proto::write_msg(&mut ctl_send, &HostMsg::ClipboardState { on }).await?;
                                }
                            }
                        }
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
                        let mut restart: Option<String> = None;
                        if on_relay != settings.on_relay {
                            settings.on_relay = on_relay;
                            restart = Some(if on_relay {
                                "connection is going through a relay: lowering quality".into()
                            } else {
                                "direct connection: restoring quality".into()
                            });
                        }
                        if let Some(v) = video.as_mut() {
                            // The sender gives up when the line cannot carry the picture;
                            // check it first, because the encoder then dies on the broken
                            // pipe and the pipeline check below would hide the fall behind.
                            if v.sender.is_finished() {
                                let before = settings.pace.kbps;
                                let kbps = settings.pace.fell_behind(Instant::now());
                                restart = Some(if kbps != before { format!("the line is slow: picture now at {:.1} Mbit/s", kbps as f64 / 1000.0) } else { "network fell behind; starting the picture fresh".into() });
                            } else if !v.pipeline.is_running() {
                                restart = Some("video stopped; restarting it".into());
                            } else if restart.is_none() && let Some(kbps) = settings.pace.step_up(Instant::now()) {
                                // Quiet long enough: one step higher, never above what the person chose.
                                restart = Some(format!("the line is better: picture now at {:.1} Mbit/s", kbps as f64 / 1000.0));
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
                            restart = Some("sharing the new screen".into());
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
                                // A rate the person chose starts the adapting
                                // again from that rate; the relay cap stays.
                                settings.pace.set_chosen(bitrate_kbps.clamp(500, self.settings().max_kbps.max(500)), Instant::now());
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
        // Two new ones at the same moment: the later one wins here too.
        if let Some((_, other_stop, _)) = self.fetches.lock().unwrap().insert(device_id, (generation, stop_tx, task)) {
            let _ = other_stop.send(true);
        }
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
                // Sent, cancelled or refused: it is done with, the next goes on.
                FetchOutcome::Over => {}
                // The connection was lost or a newer fetch took over: offer it again.
                FetchOutcome::Retry => {
                    self.put_back(&device_id, file);
                    break;
                }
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
            // A lost connection or a newer fetch: the file goes back, offered from its start.
            Sent::Lost => FetchOutcome::Retry,
            sent => {
                self.say_sent(&name, device_name, &sent);
                FetchOutcome::Over
            }
        }
    }

    /// Says in the activity log how sending a file went, and on the desktop when it didn't go.
    fn say_sent(&self, name: &str, device: &str, sent: &Sent) {
        let why = match sent {
            Sent::Saved => return self.event(format!("Sent {name} to {device}.")),
            Sent::CancelledByPc => return self.event(format!("Cancelled sending {name} to {device}.")),
            Sent::CancelledByPhone => return self.event(format!("{device} cancelled {name}.")),
            Sent::Refused(reason) | Sent::CantOpen(reason) => reason.as_str(),
            Sent::ShortFile => "the file ended early",
            Sent::Lost => "the connection was lost",
        };
        self.event(format!("Couldn't send {name} to {device}: {why}"));
        self.notify(&format!("Couldn't send {name} to {device}: {why}"));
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
        let to = self.receiver();
        let me = self.clone();
        tokio::spawn(async move {
            let picked = crate::files::pick().await;
            me.picker_open.store(false, Ordering::Relaxed);
            match (picked, to) {
                (Ok(paths), Some(to)) => me.send_to(&to, paths).await,
                (Ok(_), None) => me.event("Couldn't send files: no phone is connected."),
                (Err(e), _) => me.event(format!("Couldn't open the file picker: {e:#}")),
            }
        });
    }

    /// The phone that is connected now, as somebody to send files to.
    fn receiver(&self) -> Option<Receiver> {
        let (_, conn, name) = self.session_conn.lock().unwrap().clone()?;
        let (_, id, fetches) = self.session_phone.lock().unwrap().clone()?;
        Some(Receiver { conn, name, id, fetches })
    }

    /// Sends files to the connected phone, one after another.
    pub async fn send_files(&self, paths: Vec<PathBuf>) -> Result<()> {
        let to = self.receiver().context("No phone is connected.")?;
        self.send_to(&to, paths).await;
        Ok(())
    }

    /// A phone that fetches files itself only has them queued (and is told how many
    /// wait); it collects them on a connection of its own. An older phone gets them
    /// over the session, where a cancelled file doesn't stop the ones after it.
    async fn send_to(&self, to: &Receiver, paths: Vec<PathBuf>) {
        if to.fetches {
            let count = {
                let mut waiting = self.waiting.lock().unwrap();
                for path in paths {
                    waiting.push(&to.id, path);
                }
                waiting.len(&to.id) as u32
            };
            // Told over the session, if that phone is still the one connected.
            let here = self.session_phone.lock().unwrap().as_ref().is_some_and(|(_, id, _)| *id == to.id);
            if here && count > 0 && let Some((_, out)) = self.session_out.lock().unwrap().as_ref() {
                let _ = out.send(proto::HostMsg::FilesWaiting { count });
            }
            self.bump();
            return;
        }
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
            let sent = self.send_one_file(&to.conn, &path, &to.name, None).await;
            self.say_sent(&name, &to.name, &sent);
            if matches!(sent, Sent::Lost) {
                break;
            }
        }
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
                            return Ok(Sent::CancelledByPhone);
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
    /// The picture rate and how it follows the line.
    pace: PaceRule,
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
        if self.on_relay { self.pace.kbps.min(RELAY_KBPS) } else { self.pace.kbps }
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

/// What to do with a frame in `send_video`: send it, drop it and wait for a
/// full picture, or give up on the stream (the session then starts a fresh
/// one with a full picture).
#[derive(Debug, PartialEq, Eq)]
enum SendAction {
    Send,
    Skip,
    GiveUp,
}

/// The skipping rule of `send_video`, on its own so it can be tested without a
/// network: when the link falls behind, skip to the next full picture, and if
/// none comes within a second, give up on the stream. A still screen may not
/// send a full picture for minutes (the encoder counts frame time, and a still
/// screen sends one frame a second), so without the give-up the phone would
/// sit on an old, broken picture.
struct SkipRule {
    /// Everything since the last full picture is broken until one arrives.
    need_key: bool,
    /// When the wait for a full picture started, after frames were skipped.
    waiting_since: Option<Instant>,
}

impl SkipRule {
    fn new() -> Self {
        Self { need_key: true, waiting_since: None }
    }

    /// One frame came out of the queue. `skipped` says newer frames were
    /// dropped to get to it; `now` is the current time.
    fn take(&mut self, keyframe: bool, skipped: bool, now: Instant) -> SendAction {
        if keyframe {
            self.need_key = false;
            self.waiting_since = None;
            return SendAction::Send;
        }
        if skipped {
            // The dropped frames were mid-picture: wait for a full one.
            self.need_key = true;
            self.waiting_since.get_or_insert(now);
        }
        if !self.need_key {
            return SendAction::Send;
        }
        match self.waiting_since {
            Some(t) if now.duration_since(t) >= Duration::from_secs(1) => SendAction::GiveUp,
            _ => SendAction::Skip,
        }
    }
}

/// The picture rate follows the line, on its own so it can be tested without a
/// network: a fall behind drops the rate to 60% (never below the floor), and a
/// quiet spell steps it back up (x1.5, never above what the person chose). A
/// step that falls behind again waits twice as long before the next one (60 s,
/// then 120 s at most), so a line that cannot carry it is not probed again.
struct PaceRule {
    /// What the person chose on the phone: the ceiling for the steps up.
    chosen_kbps: u32,
    /// The rate the picture is at now.
    kbps: u32,
    /// How long the line must stay quiet before a step up.
    wait: Duration,
    /// When the last fall behind (or step up) happened; the quiet clock.
    quiet_since: Instant,
    /// True when the last change was a step up, so a fall behind after it
    /// doubles the wait before the next step.
    stepped: bool,
}

/// The rate never drops below this. The first quiet spell before a step up is
/// 30 s; a failed step doubles it, to this cap.
const PACE_FLOOR_KBPS: u32 = 800;
const PACE_FIRST_WAIT: Duration = Duration::from_secs(30);
const PACE_MAX_WAIT: Duration = Duration::from_secs(120);

impl PaceRule {
    fn new(chosen_kbps: u32) -> Self {
        Self { chosen_kbps, kbps: chosen_kbps, wait: PACE_FIRST_WAIT, quiet_since: Instant::now(), stepped: false }
    }

    /// The line fell behind: drop the rate, start the quiet clock again.
    fn fell_behind(&mut self, now: Instant) -> u32 {
        self.kbps = (self.kbps * 6 / 10).max(PACE_FLOOR_KBPS);
        if self.stepped {
            self.wait = (self.wait * 2).min(PACE_MAX_WAIT);
        }
        self.stepped = false;
        self.quiet_since = now;
        self.kbps
    }

    /// Quiet long enough and below what the person chose: step one step up.
    fn step_up(&mut self, now: Instant) -> Option<u32> {
        if self.kbps >= self.chosen_kbps || now.duration_since(self.quiet_since) < self.wait {
            return None;
        }
        self.kbps = (self.kbps * 3 / 2).min(self.chosen_kbps);
        self.stepped = true;
        self.quiet_since = now;
        Some(self.kbps)
    }

    /// The person chose a new rate on the phone: start again from that rate.
    fn set_chosen(&mut self, chosen_kbps: u32, now: Instant) {
        self.chosen_kbps = chosen_kbps;
        self.kbps = chosen_kbps;
        self.wait = PACE_FIRST_WAIT;
        self.stepped = false;
        self.quiet_since = now;
    }
}

/// Sends frames, skipping ahead to the next full picture if the network falls behind.
async fn send_video(stream: &mut iroh::endpoint::SendStream, mut rx: mpsc::Receiver<Frame>) -> Result<()> {
    let mut rule = SkipRule::new();
    loop {
        // While waiting for a full picture the wait itself is limited: on a
        // still screen no frame may come at all, and then the give-up below
        // has to happen on time, not whenever the next frame does.
        let got = if rule.waiting_since.is_some() {
            tokio::time::timeout(Duration::from_secs(1), rx.recv()).await
        } else {
            Ok(rx.recv().await)
        };
        let mut f = match got {
            Ok(Some(f)) => f,
            // The pipeline is gone; end quietly (the health tick restarts it).
            Ok(None) => return Ok(()),
            // No full picture within a second of skipped frames: give up on
            // this stream the way the 2 s case below does.
            Err(_) => {
                let _ = stream.reset(0u32.into());
                anyhow::bail!("no full picture after skipped frames");
            }
        };
        // If more frames are already waiting, the link is slow: keep only the newest.
        let mut skipped = false;
        // A full picture is never passed over: everything after it builds on it.
        while !f.keyframe && let Ok(next) = rx.try_recv() {
            skipped = true;
            f = next;
        }
        match rule.take(f.keyframe, skipped, Instant::now()) {
            SendAction::Send => {}
            SendAction::Skip => continue,
            SendAction::GiveUp => {
                let _ = stream.reset(0u32.into());
                anyhow::bail!("no full picture after skipped frames");
            }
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
        // Taking never drops it silently: it is still there to be said.
        assert_eq!(list.drop_expired(), vec![("phone".to_string(), vec![PathBuf::from("/old")])]);
        assert!(list.drop_expired().is_empty());
    }

    #[test]
    fn waiting_list_put_back_waits_anew() {
        let mut list = WaitingList::default();
        list.put_back("phone", aged("/big", WAIT_FILE_MAX + Duration::from_secs(1)));
        assert!(list.drop_expired().is_empty());
        assert_eq!(list.take("phone").unwrap().path, PathBuf::from("/big"));
    }

    #[test]
    fn waiting_list_is_per_phone() {
        let mut list = WaitingList::default();
        list.push("a", "/x".into());
        assert_eq!(list.len("b"), 0);
        assert!(list.take("b").is_none());
        assert_eq!(list.len("a"), 1);
    }

    #[test]
    fn skip_rule_sends_a_fresh_stream_when_no_full_picture_comes() {
        let now = Instant::now();
        let mut rule = SkipRule::new();
        // A full picture goes out right away.
        assert_eq!(rule.take(true, false, now), SendAction::Send);
        // The link falls behind: frames were skipped, and the newest is not a
        // full picture, so everything until one arrives is broken.
        assert_eq!(rule.take(false, true, now), SendAction::Skip);
        assert_eq!(rule.take(false, false, now + Duration::from_millis(500)), SendAction::Skip);
        // A second without a full picture: give up on the stream so the session
        // starts a fresh one (this is what a still screen would otherwise wait
        // minutes for).
        assert_eq!(rule.take(false, false, now + Duration::from_secs(1)), SendAction::GiveUp);
    }

    #[test]
    fn skip_rule_waits_while_a_full_picture_is_on_the_way() {
        let now = Instant::now();
        let mut rule = SkipRule::new();
        assert_eq!(rule.take(false, true, now), SendAction::Skip);
        // The wait restarts when a full picture arrives, and sending goes on.
        assert_eq!(rule.take(true, false, now + Duration::from_millis(900)), SendAction::Send);
        assert_eq!(rule.take(false, false, now + Duration::from_secs(5)), SendAction::Send);
        // A later skip starts a new wait; a full picture within the second saves it.
        assert_eq!(rule.take(false, true, now + Duration::from_secs(6)), SendAction::Skip);
        assert_eq!(rule.take(true, false, now + Duration::from_secs(6) + Duration::from_millis(900)), SendAction::Send);
    }

    #[test]
    fn skip_rule_does_not_give_up_before_a_second_passed() {
        let now = Instant::now();
        let mut rule = SkipRule::new();
        // First frames of a fresh stream: the first one must be a full picture.
        assert_eq!(rule.take(false, false, now), SendAction::Skip);
        assert_eq!(rule.take(false, false, now + Duration::from_secs(59)), SendAction::Skip);
        assert_eq!(rule.take(true, false, now + Duration::from_secs(59)), SendAction::Send);
    }

    #[test]
    fn pace_drops_to_sixty_percent_and_never_below_the_floor() {
        let now = Instant::now();
        let mut pace = PaceRule::new(12_000);
        assert_eq!(pace.fell_behind(now), 7_200);
        assert_eq!(pace.fell_behind(now), 4_320);
        let mut low = PaceRule::new(1_000);
        assert_eq!(low.fell_behind(now), 800);
        assert_eq!(low.fell_behind(now), 800);
    }

    #[test]
    fn pace_steps_up_only_after_a_quiet_spell_and_never_above_the_choice() {
        let now = Instant::now();
        let mut pace = PaceRule::new(12_000);
        pace.fell_behind(now);
        assert_eq!(pace.step_up(now + Duration::from_secs(29)), None);
        // Thirty seconds quiet: one step up (x1.5), then another after a wait.
        assert_eq!(pace.step_up(now + Duration::from_secs(30)), Some(10_800));
        assert_eq!(pace.step_up(now + Duration::from_secs(59)), None);
        assert_eq!(pace.step_up(now + Duration::from_secs(60)), Some(12_000));
        // At what the person chose there is nothing left to step up to.
        assert_eq!(pace.step_up(now + Duration::from_secs(500)), None);
    }

    #[test]
    fn pace_waits_twice_as_long_after_a_step_that_falls_behind() {
        let now = Instant::now();
        let mut pace = PaceRule::new(12_000);
        pace.fell_behind(now);
        assert_eq!(pace.step_up(now + Duration::from_secs(30)), Some(10_800));
        // The step fell behind: the next one waits 60 s, not 30.
        pace.fell_behind(now + Duration::from_secs(40));
        assert_eq!(pace.step_up(now + Duration::from_secs(99)), None);
        assert_eq!(pace.step_up(now + Duration::from_secs(100)), Some(9_720));
        // And again: 120 s at most.
        pace.fell_behind(now + Duration::from_secs(110));
        assert_eq!(pace.step_up(now + Duration::from_secs(229)), None);
        assert_eq!(pace.step_up(now + Duration::from_secs(230)), Some(8_748));
    }

    #[test]
    fn pace_starts_again_from_a_rate_the_person_sets() {
        let now = Instant::now();
        let mut pace = PaceRule::new(12_000);
        pace.fell_behind(now);
        pace.step_up(now + Duration::from_secs(30));
        pace.fell_behind(now + Duration::from_secs(40)); // the wait is 60 s now
        pace.set_chosen(4_000, now + Duration::from_secs(50));
        assert_eq!(pace.kbps, 4_000);
        assert_eq!(pace.fell_behind(now + Duration::from_secs(51)), 2_400);
        // The wait is 30 s again, not the doubled one.
        assert_eq!(pace.step_up(now + Duration::from_secs(80)), None);
        assert_eq!(pace.step_up(now + Duration::from_secs(81)), Some(3_600));
    }

    #[test]
    fn pace_does_nothing_on_a_line_that_keeps_up() {
        let now = Instant::now();
        let mut pace = PaceRule::new(12_000);
        for t in 0..100 {
            assert_eq!(pace.step_up(now + Duration::from_secs(t)), None);
        }
        assert_eq!(pace.kbps, 12_000);
    }

    #[test]
    fn the_relay_cap_stays_over_the_adapting_rate() {
        let s = StreamSettings { codecs: vec![], max_width: 1920, max_height: 1080, pace: PaceRule::new(12_000), fps: 60, on_relay: true };
        assert_eq!(s.kbps(), RELAY_KBPS);
    }
}
