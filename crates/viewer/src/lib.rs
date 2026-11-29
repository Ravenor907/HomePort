//! Seeing and using another Homeport PC from this one: PC to PC, handheld to
//! PC, PC to handheld. It is the phone app's connection (homeport-phone-core)
//! with a desktop decoder and speaker; the window (crates/app) draws the
//! pictures and turns the keyboard, mouse and touch into input.

mod audio;
mod gamepad;
pub mod video;

use anyhow::{Context, Result};
use homeport_phone_core::{Client, ConnectOptions, Event, Paired, Session};
use homeport_proto::{Codec, InputEvent, ScreenInfo, Shortcut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use homeport_proto::InputEvent as Input;
pub use video::Frame;

/// A paired PC this device can connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePc {
    pub id: String,
    pub name: String,
    /// Its network cards that can wake it (learned when connected).
    pub macs: Vec<[u8; 6]>,
}

/// The PC's screens and which one shows.
pub type Screens = (Vec<ScreenInfo>, u32);

/// A paired wake helper (a TV at home that can wake PCs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteHelper {
    pub id: String,
    pub name: String,
}

/// What a PC can do beyond the basics (from 0.6 on).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Features {
    pub bits: u32,
    pub shortcuts: Vec<Shortcut>,
    pub game_mode: bool,
}

impl Features {
    pub fn gamepads(&self) -> bool {
        self.bits & homeport_proto::features::GAMEPADS != 0
    }
}

/// This device as a viewer: its own identity (kept apart from the PC's own
/// identity) and the PCs it is paired with.
pub struct Remote {
    client: Client,
    dir: PathBuf,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Remote {
    /// `dir` keeps the viewer's key and its list of PCs.
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let key_path = dir.join("viewer.key");
        let key: [u8; 32] = match std::fs::read(&key_path) {
            Ok(b) => b.try_into().map_err(|_| anyhow::anyhow!("the viewer's key file is damaged"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let k = homeport_phone_core::generate_key();
                write_private(&key_path, &k)?;
                k
            }
            Err(e) => return Err(e).context("couldn't read the viewer's key"),
        };
        Ok(Self { client: Client::new(key)?, dir: dir.to_path_buf() })
    }

    /// Lines of a list file: "id\tname\t…".
    fn read_list(&self, file: &str) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.dir.join(file))
            .unwrap_or_default()
            .lines()
            .map(|l| l.split('\t').map(str::to_string).collect::<Vec<_>>())
            .filter(|f| f.len() >= 2 && !f[0].is_empty())
            .collect()
    }

    pub fn pcs(&self) -> Vec<RemotePc> {
        self.read_list("pcs.txt")
            .into_iter()
            .map(|f| RemotePc {
                id: f[0].clone(),
                name: f[1].clone(),
                macs: f.get(2).map(|m| m.split(',').filter_map(homeport_proto::parse_mac).collect()).unwrap_or_default(),
            })
            .collect()
    }

    fn save_pcs(&self, pcs: &[RemotePc]) -> Result<()> {
        let s: String = pcs
            .iter()
            .map(|p| {
                let macs = p.macs.iter().map(homeport_proto::mac_to_string).collect::<Vec<_>>().join(",");
                format!("{}\t{}\t{macs}\n", p.id, clean(&p.name))
            })
            .collect();
        write_private(&self.dir.join("pcs.txt"), s.as_bytes())
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        let pcs: Vec<_> = self.pcs().into_iter().filter(|p| p.id != id).collect();
        self.save_pcs(&pcs)
    }

    /// Remembers a PC's network cards (from [`Viewer::take_wake_info`]).
    pub fn set_macs(&self, id: &str, macs: Vec<[u8; 6]>) -> Result<()> {
        let mut pcs = self.pcs();
        let Some(pc) = pcs.iter_mut().find(|p| p.id == id) else { return Ok(()) };
        if pc.macs == macs || macs.is_empty() {
            return Ok(());
        }
        pc.macs = macs;
        self.save_pcs(&pcs)
    }

    pub fn helpers(&self) -> Vec<RemoteHelper> {
        self.read_list("helpers.txt").into_iter().map(|f| RemoteHelper { id: f[0].clone(), name: f[1].clone() }).collect()
    }

    fn save_helpers(&self, list: &[RemoteHelper]) -> Result<()> {
        let s: String = list.iter().map(|h| format!("{}\t{}\n", h.id, clean(&h.name))).collect();
        write_private(&self.dir.join("helpers.txt"), s.as_bytes())
    }

    pub fn forget_helper(&self, id: &str) -> Result<()> {
        let list: Vec<_> = self.helpers().into_iter().filter(|h| h.id != id).collect();
        self.save_helpers(&list)
    }

    /// Homeport PCs on the home network (id, name), taking about 1.5 s.
    pub fn discover() -> Vec<(String, String)> {
        Client::discover(Duration::from_millis(1500))
    }

    /// Homeport PCs and wake helpers on the home network: (id, name, is a
    /// helper). Helpers answer only while they show a pairing code.
    pub fn discover_all() -> Vec<(String, String, bool)> {
        Client::discover_all(Duration::from_millis(1500))
    }

    /// Pairs with a PC using the short code it shows. Returns its name.
    pub fn pair(&self, host_id: &str, short_code: &str, device_name: &str) -> Result<String> {
        let Paired { id, name, .. } = self.client.pair_short(host_id, short_code, device_name)?;
        let mut pcs = self.pcs();
        let macs = pcs.iter().find(|p| p.id == id).map(|p| p.macs.clone()).unwrap_or_default();
        pcs.retain(|p| p.id != id);
        pcs.push(RemotePc { id, name: name.clone(), macs });
        self.save_pcs(&pcs)?;
        Ok(name)
    }

    /// Pairs with a wake helper using the short code its screen shows. Returns its name.
    pub fn pair_helper(&self, helper_id: &str, short_code: &str, device_name: &str) -> Result<String> {
        let Paired { id, name, .. } = self.client.pair_short_kind(helper_id, short_code, device_name, true)?;
        let mut list = self.helpers();
        list.retain(|h| h.id != id);
        list.push(RemoteHelper { id, name: name.clone() });
        self.save_helpers(&list)?;
        Ok(name)
    }

    /// Wakes a sleeping PC: wake packets on this network (works at home), and
    /// through each paired wake helper (works from anywhere). Returns what
    /// was done, in plain words; fails only if nothing worked.
    pub fn wake(&self, pc: &RemotePc) -> Result<String> {
        anyhow::ensure!(
            !pc.macs.is_empty(),
            "this device doesn't know {}'s network card yet: connect to it once while it's awake",
            pc.name
        );
        let local = homeport_phone_core::wol::send_wake(&pc.macs, &local_broadcasts()).is_ok();
        let helpers = self.helpers();
        let results: Vec<Result<String, String>> = std::thread::scope(|sc| {
            let jobs: Vec<_> = helpers
                .iter()
                .map(|h| {
                    sc.spawn(|| {
                        self.client.wake_via(&h.id, &pc.name, &pc.macs).map_err(|e| format!("{}: {e:#}", h.name))
                    })
                })
                .collect();
            jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err("a wake helper failed".into()))).collect()
        });
        let asked: Vec<String> = results.iter().filter_map(|r| r.as_ref().ok().cloned()).collect();
        let failed: Vec<String> = results.iter().filter_map(|r| r.as_ref().err().cloned()).collect();
        anyhow::ensure!(
            local || !asked.is_empty(),
            "couldn't send the wake signal{}",
            if failed.is_empty() { String::new() } else { format!(" ({})", failed.join("; ")) }
        );
        let mut said = vec![];
        if local {
            said.push("Sent the wake signal on this network".to_string());
        }
        if !asked.is_empty() {
            said.push(format!("{} {} to wake it", if local { "and asked" } else { "Asked" }, asked.join(" and ")));
        }
        Ok(format!("{}. {} should be ready in about half a minute.", said.join(" "), pc.name))
    }

    /// Connects to a paired PC. `max` is the largest picture worth sending
    /// (this screen's size); `woke` is called when there is something new to draw.
    pub fn connect(&self, id: &str, device_name: &str, max: (u32, u32), woke: Arc<dyn Fn() + Send + Sync>) -> Result<Viewer> {
        let hw = video::hardware_decoding();
        let opts = ConnectOptions {
            device_name: device_name.into(),
            max_width: max.0.max(320),
            max_height: max.1.max(240),
            bitrate_kbps: 20_000,
            fps: 60,
            // Without a graphics card to decode, H.264 is much lighter.
            codecs: if hw { vec![Codec::Hevc, Codec::H264] } else { vec![Codec::H264] },
            cache_dir: self.dir.join("cache"),
            // This screen's own pointer stands for the PC's (no delay).
            draws_cursor: true,
            audio: true,
            mute_pc: true,
        };
        let session = Arc::new(self.client.connect(id, opts)?);
        Ok(Viewer::start(session, woke))
    }

    /// Whether a paired PC answers now (it's awake and Homeport runs there).
    pub fn reachable(&self, id: &str) -> bool {
        self.client.reachable(id, Duration::from_secs(4))
    }
}

fn clean(name: &str) -> String {
    name.replace(['\t', '\n'], " ")
}

/// This device's IPv4 broadcast addresses (like 192.168.1.255), which some
/// routers pass wake packets to more reliably than 255.255.255.255.
fn local_broadcasts() -> Vec<std::net::Ipv4Addr> {
    let mut out = vec![];
    let mut ifs: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list we free below; entries are read only.
    unsafe {
        if libc::getifaddrs(&mut ifs) != 0 {
            return out;
        }
        let mut p = ifs;
        while !p.is_null() {
            let i = &*p;
            let flags = i.ifa_flags;
            if flags & libc::IFF_BROADCAST as u32 != 0
                && flags & libc::IFF_UP as u32 != 0
                && !i.ifa_addr.is_null()
                && (*i.ifa_addr).sa_family as i32 == libc::AF_INET
                && !i.ifa_ifu.is_null()
            {
                let b = &*(i.ifa_ifu as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(b.sin_addr.s_addr));
                if !ip.is_unspecified() && !out.contains(&ip) {
                    out.push(ip);
                }
            }
            p = i.ifa_next;
        }
        libc::freeifaddrs(ifs);
    }
    out
}

fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    std::io::Write::write_all(&mut f, data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Connecting,
    /// Connected; the picture follows.
    Live { pc_name: String },
    Ended { reason: String },
}

/// A running connection to another PC.
pub struct Viewer {
    session: Option<Arc<Session>>,
    frames: Arc<video::LatestFrame>,
    status: Arc<Mutex<Status>>,
    clipboard: Arc<Mutex<Option<String>>>,
    rtt_ms: Arc<Mutex<Option<u32>>>,
    features: Arc<Mutex<Option<Features>>>,
    screens: Arc<Mutex<Option<Screens>>>,
    wake_info: Arc<Mutex<Option<Vec<[u8; 6]>>>>,
    stages: Mutex<video::StageTimes>,
    /// Send this device's controllers to the PC.
    controllers_on: Arc<AtomicBool>,
    controllers_active: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Viewer {
    fn start(session: Arc<Session>, woke: Arc<dyn Fn() + Send + Sync>) -> Self {
        let frames = Arc::new(video::LatestFrame::default());
        let status = Arc::new(Mutex::new(Status::Connecting));
        let clipboard = Arc::new(Mutex::new(None));
        let rtt_ms = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let audio_on = Arc::new(AtomicBool::new(false));
        let features: Arc<Mutex<Option<Features>>> = Arc::new(Mutex::new(None));
        let screens = Arc::new(Mutex::new(None));
        let wake_info = Arc::new(Mutex::new(None));
        let controllers_on = Arc::new(AtomicBool::new(true));
        let controllers_active = Arc::new(AtomicUsize::new(0));
        let mut threads = vec![];

        // Messages and video from the PC.
        {
            let (s, frames, status, clip, rtt, stop, woke, audio_on) =
                (session.clone(), frames.clone(), status.clone(), clipboard.clone(), rtt_ms.clone(), stop.clone(), woke.clone(), audio_on.clone());
            let (feats, scr, wake) = (features.clone(), screens.clone(), wake_info.clone());
            threads.push(std::thread::spawn(move || {
                let mut decoder: Option<video::Decoder> = None;
                let mut format = None;
                while !stop.load(Ordering::Relaxed) {
                    let Some(ev) = s.next_event(Duration::from_millis(100)) else { continue };
                    match ev {
                        Event::Connected { host_name } => {
                            *lock(&status) = Status::Live { pc_name: host_name };
                            woke();
                        }
                        Event::VideoFormat { codec, width, height, .. } => {
                            format = Some((codec, width, height));
                            decoder = start_decoder(format, &frames, &woke);
                        }
                        Event::Frame { data, keyframe, .. } => {
                            if decoder.is_none() && keyframe {
                                decoder = start_decoder(format, &frames, &woke);
                            }
                            if let Some(d) = decoder.as_mut()
                                && d.feed(&data).is_err()
                            {
                                // The decoder stopped: start again from the next full picture.
                                decoder = None;
                                s.send(homeport_proto::ClientMsg::RequestKeyframe);
                            }
                        }
                        Event::Clipboard(text) => {
                            *lock(&clip) = Some(text);
                            woke();
                        }
                        Event::Latency { rtt_ms } => *lock(&rtt) = Some(rtt_ms),
                        Event::AudioStart { .. } => audio_on.store(true, Ordering::Relaxed),
                        Event::Features { bits, shortcuts, game_mode } => {
                            *lock(&feats) = Some(Features { bits, shortcuts, game_mode });
                            woke();
                        }
                        Event::Screens { screens, current } => {
                            *lock(&scr) = Some((screens, current));
                            woke();
                        }
                        Event::WakeInfo { macs } => *lock(&wake) = Some(macs),
                        Event::Closed(reason) => {
                            *lock(&status) = Status::Ended { reason };
                            woke();
                            break;
                        }
                        _ => {}
                    }
                }
            }));
        }

        // The PC's sound.
        {
            let (s, stop, audio_on) = (session.clone(), stop.clone(), audio_on.clone());
            threads.push(std::thread::spawn(move || {
                let mut player: Option<audio::Player> = None;
                let mut failed = false;
                while !stop.load(Ordering::Relaxed) {
                    let Some(packet) = s.next_audio(Duration::from_millis(100)) else { continue };
                    if !audio_on.load(Ordering::Relaxed) || failed {
                        continue;
                    }
                    if player.is_none() {
                        match audio::Player::open() {
                            Ok(p) => player = Some(p),
                            Err(e) => {
                                tracing::info!("no sound here: {e:#}");
                                failed = true;
                                continue;
                            }
                        }
                    }
                    if let Some(p) = player.as_mut()
                        && let Err(e) = p.play(&packet)
                    {
                        tracing::info!("{e:#}");
                        player = None;
                    }
                }
            }));
        }

        // This device's controllers, for PCs that take them.
        {
            let (s, stop, on, feats, active) =
                (session.clone(), stop.clone(), controllers_on.clone(), features.clone(), controllers_active.clone());
            threads.push(std::thread::spawn(move || {
                let mut pads = gamepad::Gamepads::default();
                let send = |c: gamepad::Change| match c {
                    gamepad::Change::State(n, st) => s.gamepad(n, st),
                    gamepad::Change::Gone(n) => s.gamepad_gone(n),
                };
                while !stop.load(Ordering::Relaxed) {
                    let wanted = on.load(Ordering::Relaxed) && lock(&feats).as_ref().is_some_and(Features::gamepads);
                    if !wanted {
                        pads.release_all().into_iter().for_each(send);
                        active.store(0, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                    pads.poll(Duration::from_millis(100)).into_iter().for_each(send);
                    active.store(pads.active(), Ordering::Relaxed);
                }
            }));
        }

        Self {
            session: Some(session),
            frames,
            status,
            clipboard,
            rtt_ms,
            features,
            screens,
            wake_info,
            stages: Default::default(),
            controllers_on,
            controllers_active,
            stop,
            threads,
        }
    }

    /// What the PC can do (None from PCs before 0.6, or before it says).
    pub fn features(&self) -> Option<Features> {
        lock(&self.features).clone()
    }

    /// The PC's screens and which one shows (only with more than one).
    pub fn screens(&self) -> Option<Screens> {
        lock(&self.screens).clone()
    }

    /// The PC's network cards, once, to keep with [`Remote::set_macs`].
    pub fn take_wake_info(&self) -> Option<Vec<[u8; 6]>> {
        lock(&self.wake_info).take()
    }

    pub fn shortcut(&self, s: Shortcut) {
        if let Some(se) = &self.session {
            se.shortcut(s);
        }
    }

    pub fn choose_screen(&self, index: u32) {
        if let Some(se) = &self.session {
            se.choose_screen(index);
        }
    }

    /// Sends this device's controllers to the PC (on at first).
    pub fn set_controllers(&self, on: bool) {
        self.controllers_on.store(on, Ordering::Relaxed);
    }

    pub fn controllers_on(&self) -> bool {
        self.controllers_on.load(Ordering::Relaxed)
    }

    /// Controllers being sent right now.
    pub fn controllers_active(&self) -> usize {
        self.controllers_active.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// The newest picture, if there is one since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.frames.take()
    }

    /// The window has the picture taken (its times); every 10 s one line says
    /// how long pictures took, in the developer log.
    pub fn handed_over(&self, arrived: Instant, decoded: Instant) {
        if let Some(line) = lock(&self.stages).add(arrived, decoded, Instant::now()) {
            tracing::info!("{line}");
            dev_log(&line);
        }
    }

    /// Text copied on the PC, to put on this device's clipboard.
    pub fn take_clipboard(&self) -> Option<String> {
        lock(&self.clipboard).take()
    }

    pub fn rtt_ms(&self) -> Option<u32> {
        *lock(&self.rtt_ms)
    }

    pub fn input(&self, ev: InputEvent) {
        if let Some(s) = &self.session {
            s.input(ev);
        }
    }

    /// Text copied on this device, for the PC's clipboard.
    pub fn clipboard(&self, text: String) {
        if let Some(s) = &self.session {
            s.clipboard(text);
        }
    }
}

/// Ends the connection (waits up to about a quarter second).
impl Drop for Viewer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        if let Some(s) = self.session.take() {
            match Arc::try_unwrap(s) {
                Ok(s) => s.disconnect(),
                Err(_) => tracing::debug!("session still in use at close"),
            }
        }
    }
}

/// Adds a line to the developer log (`homeport devlog`), which the PC side
/// writes and rotates: the window has no logger of its own.
fn dev_log(line: &str) {
    let Some(state) = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
    else {
        return;
    };
    // The time as the other lines have it (UTC).
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    // SAFETY: gmtime_r fills the zeroed struct from a valid time.
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::gmtime_r(&secs, &mut t);
        t
    };
    let entry = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z  INFO {line}\n",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec,
        now.subsec_micros()
    );
    let path = state.join("homeport").join("dev.log");
    // (No size limit here: the PC side rotates the file.)
    if let Ok(log) = homeport_proto::devlog::DevLog::open(path, u64::MAX) {
        log.write_entry(entry.as_bytes());
    }
}

fn start_decoder(
    format: Option<(Codec, u32, u32)>,
    frames: &Arc<video::LatestFrame>,
    woke: &Arc<dyn Fn() + Send + Sync>,
) -> Option<video::Decoder> {
    let (codec, w, h) = format?;
    match video::Decoder::start(codec, w, h, frames.clone(), woke.clone()) {
        Ok(d) => Some(d),
        Err(e) => {
            tracing::warn!("{e:#}");
            None
        }
    }
}
