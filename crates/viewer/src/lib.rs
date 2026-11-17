//! Seeing and using another Homeport PC from this one: PC to PC, handheld to
//! PC, PC to handheld. It is the phone app's connection (homeport-phone-core)
//! with a desktop decoder and speaker; the window (crates/app) draws the
//! pictures and turns the keyboard, mouse and touch into input.

mod audio;
mod video;

use anyhow::{Context, Result};
use homeport_phone_core::{Client, ConnectOptions, Event, Paired, Session};
use homeport_proto::{Codec, InputEvent};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use homeport_proto::InputEvent as Input;
pub use video::Frame;

/// A paired PC this device can connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePc {
    pub id: String,
    pub name: String,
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

    pub fn pcs(&self) -> Vec<RemotePc> {
        std::fs::read_to_string(self.dir.join("pcs.txt"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(id, name)| RemotePc { id: id.into(), name: name.into() })
            .collect()
    }

    fn save_pcs(&self, pcs: &[RemotePc]) -> Result<()> {
        let s: String = pcs.iter().map(|p| format!("{}\t{}\n", p.id, p.name.replace(['\t', '\n'], " "))).collect();
        write_private(&self.dir.join("pcs.txt"), s.as_bytes())
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        let pcs: Vec<_> = self.pcs().into_iter().filter(|p| p.id != id).collect();
        self.save_pcs(&pcs)
    }

    /// Homeport PCs on the home network (id, name), taking about 1.5 s.
    pub fn discover() -> Vec<(String, String)> {
        Client::discover(Duration::from_millis(1500))
    }

    /// Pairs with a PC using the short code it shows. Returns its name.
    pub fn pair(&self, host_id: &str, short_code: &str, device_name: &str) -> Result<String> {
        let Paired { id, name, .. } = self.client.pair_short(host_id, short_code, device_name)?;
        let mut pcs = self.pcs();
        pcs.retain(|p| p.id != id);
        pcs.push(RemotePc { id, name: name.clone() });
        self.save_pcs(&pcs)?;
        Ok(name)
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
        let mut threads = vec![];

        // Messages and video from the PC.
        {
            let (s, frames, status, clip, rtt, stop, woke, audio_on) =
                (session.clone(), frames.clone(), status.clone(), clipboard.clone(), rtt_ms.clone(), stop.clone(), woke.clone(), audio_on.clone());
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

        Self { session: Some(session), frames, status, clipboard, rtt_ms, stop, threads }
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// The newest picture, if there is one since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.frames.take()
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
