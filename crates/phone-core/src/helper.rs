//! The wake helper: runs on an always-on device at home (the Homeport Wake
//! Helper app on a TV) and wakes PCs for paired phones that are away.
//!
//! It listens on [`proto::ALPN_PAIR`] (phones pair by scanning its QR code) and
//! [`proto::ALPN_WAKE`] (paired phones ask it to wake a PC). Everything it
//! keeps lives in one folder: its key, the paired phones, the PCs it has woken
//! and a short log, which also records when the device paused it (that tells
//! whether the TV keeps the helper running in standby).

use anyhow::{Context, Result};
use homeport_proto::{self as proto, HelperStatus, PairRequest, PairResponse, PairingCode, WakeReply, WakeRequest};
use iroh::endpoint::Connection;
use iroh::{Endpoint, SecretKey, Watcher};
use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use tokio::runtime::Runtime;

/// How long a pairing code works.
pub const PAIRING_SECS: u64 = 10 * 60;
/// Wrong codes allowed before the current one stops working.
const PAIRING_TRIES: u32 = 5;
const LOG_KEEP: usize = 200;
/// Log lines sent in a status reply.
const STATUS_LOG: usize = 40;

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Locks even if a thread panicked while holding the lock.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A name from another device, made safe to show and store: one line, no
/// tabs or control characters, at most 40 characters.
pub fn clean_name(s: &str) -> String {
    // Invisible formatting marks (text direction, zero-width) are dropped.
    let invisible = |c: char| matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}');
    let n: String = s.chars().filter(|c| !invisible(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    let n: String = n.chars().take(40).collect();
    if n.is_empty() { "Phone".into() } else { n }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub paired_at: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pc {
    pub name: String,
    pub macs: Vec<[u8; 6]>,
    pub last_woken: u64,
}

struct Offer {
    secret: [u8; proto::PAIR_SECRET_LEN],
    made: Instant,
    wrong: u32,
}

struct State {
    dir: PathBuf,
    name: Mutex<String>,
    version: String,
    started: Instant,
    offer: Mutex<Option<Offer>>,
    broadcasts: Mutex<Vec<Ipv4Addr>>,
    wakes: AtomicU32,
    log: Mutex<VecDeque<(u64, String)>>,
    phones: Mutex<Vec<Phone>>,
    pcs: Mutex<Vec<Pc>>,
    online: std::sync::atomic::AtomicBool,
    /// Goes up whenever something shown on screen changes.
    changes: AtomicU64,
    /// When a refused stranger was last logged (at most one line a minute).
    refused_noted: Mutex<Option<Instant>>,
}

impl State {
    /// Logs a refused connection, at most once a minute, so strangers can't
    /// flood the log or wear out storage.
    fn note_refused(&self, text: String) {
        let mut last = lock(&self.refused_noted);
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        *last = Some(Instant::now());
        drop(last);
        self.note(text);
    }

    fn bump(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    fn note(&self, text: impl Into<String>) {
        let text = text.into();
        tracing::info!("{text}");
        let line = (now_secs(), text);
        {
            let mut log = lock(&self.log);
            log.push_back(line);
            while log.len() > LOG_KEEP {
                log.pop_front();
            }
            let all: String = log.iter().map(|(t, s)| format!("{t}\t{s}\n")).collect();
            let _ = write_file(&self.dir.join("log.txt"), all.as_bytes());
        }
        self.bump();
    }

    fn save_phones(&self, phones: &[Phone]) -> Result<()> {
        let s: String = phones.iter().map(|p| format!("{}\t{}\t{}\n", p.id, p.name, p.paired_at)).collect();
        write_file(&self.dir.join("phones.txt"), s.as_bytes())
    }

    fn save_pcs(&self, pcs: &[Pc]) -> Result<()> {
        let s: String = pcs
            .iter()
            .map(|p| {
                let macs = p.macs.iter().map(proto::mac_to_string).collect::<Vec<_>>().join(",");
                format!("{}\t{}\t{}\n", p.name, macs, p.last_woken)
            })
            .collect();
        write_file(&self.dir.join("pcs.txt"), s.as_bytes())
    }

    fn phone(&self, id: &str) -> Option<Phone> {
        lock(&self.phones).iter().find(|p| p.id == id).cloned()
    }

    /// Sends the wake packets and remembers the PC. Returns packets sent.
    /// `asked_by`: the phone's name, or None for this device's own button.
    async fn wake(&self, pc_name: &str, macs: Vec<[u8; 6]>, asked_by: Option<&str>) -> Result<u32> {
        let mut macs: Vec<[u8; 6]> = macs.into_iter().filter(proto::wakeable_mac).collect();
        macs.dedup();
        macs.truncate(proto::MAX_WAKE_MACS);
        anyhow::ensure!(!macs.is_empty(), "no network card to wake was given");
        let pc_name = clean_name(pc_name);
        let broadcasts = lock(&self.broadcasts).clone();
        let m = macs.clone();
        let sent = tokio::task::spawn_blocking(move || crate::wol::send_wake(&m, &broadcasts)).await??;
        {
            let mut pcs = lock(&self.pcs);
            // Same PC: same name, or a card in common (it was renamed).
            pcs.retain(|p| p.name != pc_name && !p.macs.iter().any(|a| macs.contains(a)));
            pcs.insert(0, Pc { name: pc_name.clone(), macs, last_woken: now_secs() });
            pcs.truncate(16);
            let _ = self.save_pcs(&pcs);
        }
        self.wakes.fetch_add(1, Ordering::Relaxed);
        self.note(match asked_by {
            Some(phone) => format!("Woke {pc_name} for {phone}."),
            None => format!("Woke {pc_name} from here."),
        });
        Ok(sent)
    }
}

/// Replaces a file in one step, flushed to storage first, so a TV unplugged
/// mid-write keeps either the old or the new file, never half of one.
fn write_file(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent()
        && let Ok(d) = std::fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    Ok(())
}

fn read_lines(path: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}

fn load_phones(dir: &Path) -> Vec<Phone> {
    read_lines(&dir.join("phones.txt"))
        .into_iter()
        .filter_map(|f| {
            Some(Phone { id: f.first()?.clone(), name: f.get(1)?.clone(), paired_at: f.get(2)?.parse().unwrap_or(0) })
        })
        .collect()
}

fn load_pcs(dir: &Path) -> Vec<Pc> {
    read_lines(&dir.join("pcs.txt"))
        .into_iter()
        .filter_map(|f| {
            let macs = crate::wol::parse_mac_list(f.get(1)?);
            (!macs.is_empty()).then(|| Pc {
                name: f[0].clone(),
                macs,
                last_woken: f.get(2).and_then(|t| t.parse().ok()).unwrap_or(0),
            })
        })
        .collect()
}

fn load_log(dir: &Path) -> VecDeque<(u64, String)> {
    read_lines(&dir.join("log.txt"))
        .into_iter()
        .filter_map(|f| Some((f.first()?.parse().ok()?, f.get(1)?.clone())))
        .collect()
}

/// The helper's identity. Returns the key and whether an unreadable one had to
/// be replaced (then phones must pair again, which the log says).
fn load_or_create_key(dir: &Path) -> Result<(SecretKey, bool)> {
    let path = dir.join("helper.key");
    let replaced = match std::fs::read(&path) {
        Ok(b) => match <[u8; 32]>::try_from(b.as_slice()) {
            Ok(k) => return Ok((SecretKey::from_bytes(&k), false)),
            Err(_) => {
                // Keep the damaged one for a closer look; never fail to start over it.
                let _ = std::fs::rename(&path, dir.join("helper.key.damaged"));
                true
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        // Can't read it right now (storage not ready?): don't replace the identity.
        Err(e) => return Err(e).context("couldn't read the helper's key"),
    };
    let key = SecretKey::generate();
    write_file(&path, &key.to_bytes()).context("couldn't save the helper's key")?;
    Ok((key, replaced))
}

/// Compares secrets without stopping at the first difference.
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub struct Helper {
    rt: Runtime,
    endpoint: Endpoint,
    state: Arc<State>,
}

impl Helper {
    /// Starts listening. `dir` keeps everything (created if missing); `name` is
    /// what phones see; `version` is the app's.
    pub fn start(dir: &Path, name: &str, version: &str) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let (key, key_replaced) = load_or_create_key(dir)?;
        let endpoint = rt.block_on(async {
            Endpoint::builder(iroh::endpoint::presets::N0)
                .secret_key(key)
                .alpns(vec![proto::ALPN_PAIR.to_vec(), proto::ALPN_WAKE.to_vec()])
                .bind()
                .await
        })?;
        let state = Arc::new(State {
            dir: dir.to_path_buf(),
            name: Mutex::new(clean_name(name)),
            version: version.into(),
            started: Instant::now(),
            offer: Mutex::new(None),
            broadcasts: Mutex::new(vec![]),
            wakes: AtomicU32::new(0),
            log: Mutex::new(load_log(dir)),
            phones: Mutex::new(load_phones(dir)),
            pcs: Mutex::new(load_pcs(dir)),
            online: false.into(),
            changes: AtomicU64::new(1),
            refused_noted: Mutex::new(None),
        });
        state.note(format!("Wake helper started (version {version})."));
        if key_replaced {
            state.note("This helper's saved identity was damaged and was renewed. Pair your phones again.");
        }

        // Phones. A few at a time is plenty; more are turned away.
        let (ep, st) = (endpoint.clone(), state.clone());
        let slots = Arc::new(tokio::sync::Semaphore::new(16));
        rt.spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let st = st.clone();
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                tokio::spawn(async move {
                    let _slot = slot;
                    let Ok(conn) = incoming.await else { return };
                    let alpn = conn.alpn().to_vec();
                    let r = if alpn == proto::ALPN_PAIR {
                        handle_pair(&st, conn).await
                    } else if alpn == proto::ALPN_WAKE {
                        handle_wake(&st, conn).await
                    } else {
                        Ok(())
                    };
                    if let Err(e) = r {
                        tracing::info!("phone connection ended: {e:#}");
                    }
                });
            }
        });

        // While pairing is open, answer PCs and handhelds looking for helpers on
        // the home network (they pair with the short code instead of the QR).
        let (ep, st) = (endpoint.clone(), state.clone());
        rt.spawn(async move {
            let sock = match tokio::net::UdpSocket::bind(("0.0.0.0", proto::DISCOVERY_PORT)).await {
                Ok(s) => s,
                Err(e) => {
                    tracing::info!("not findable on the home network: {e}");
                    return;
                }
            };
            let mut buf = [0u8; 64];
            while let Ok((n, from)) = sock.recv_from(&mut buf).await {
                let pairing = lock(&st.offer).as_ref().is_some_and(|o| o.made.elapsed().as_secs() < PAIRING_SECS);
                if pairing && &buf[..n] == proto::DISCOVER_ASK {
                    let name = lock(&st.name).clone();
                    let _ = sock.send_to(&proto::discover_reply_helper(&ep.id().to_string(), &name), from).await;
                }
            }
        });

        // Online or not (connected to the relay that lets phones find it from anywhere).
        let (ep, st) = (endpoint.clone(), state.clone());
        rt.spawn(async move {
            let mut w = ep.home_relay_status();
            // What the log last said; short drops (a reconnect) aren't worth a line.
            let mut reported: Option<bool> = None;
            loop {
                let now = w.get().iter().any(|r| r.is_connected());
                if st.online.swap(now, Ordering::Relaxed) != now {
                    st.bump();
                }
                if now && reported != Some(true) {
                    st.note("Online: phones can reach this helper from anywhere.");
                    reported = Some(true);
                } else if !now && reported == Some(true) {
                    let back = tokio::time::timeout(Duration::from_secs(15), async {
                        while w.updated().await.is_ok() {
                            if w.get().iter().any(|r| r.is_connected()) {
                                return true;
                            }
                        }
                        false
                    })
                    .await;
                    if back != Ok(true) {
                        st.note("Lost the connection to the internet.");
                        reported = Some(false);
                    }
                    continue;
                }
                if w.updated().await.is_err() {
                    break;
                }
            }
        });

        // Notice when the device paused the helper: a timer that fires late
        // means the app was frozen; a wall clock that ran ahead of the steady
        // clock means the whole device slept.
        let st = state.clone();
        rt.spawn(async move {
            const EVERY: Duration = Duration::from_secs(30);
            let mut last = (Instant::now(), SystemTime::now());
            loop {
                tokio::time::sleep(EVERY).await;
                let now = (Instant::now(), SystemTime::now());
                let steady = now.0 - last.0;
                let wall = now.1.duration_since(last.1).unwrap_or_default();
                let mins = |d: Duration| d.as_secs().div_ceil(60);
                if wall > steady + Duration::from_secs(60) {
                    st.note(format!("The device was asleep for about {} min; the helper couldn't wake PCs then.", mins(wall - steady)));
                } else if steady > EVERY + Duration::from_secs(60) {
                    st.note(format!("The helper was paused for about {} min.", mins(steady - EVERY)));
                }
                last = now;
            }
        });

        Ok(Self { rt, endpoint, state })
    }

    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// A new one-time pairing offer, valid for [`PAIRING_SECS`]: (the QR
    /// text for phones, the short code to type on a PC or handheld, like
    /// `K7Q-M2X-9PD`). Both carry the same secret.
    pub fn pairing_code(&self) -> (String, String) {
        let mut bytes = [0u8; proto::short_code::LEN];
        rand::RngCore::fill_bytes(&mut rand::rng(), &mut bytes);
        let short = proto::short_code::from_random(&bytes);
        let secret = proto::short_code::secret(&short);
        *lock(&self.state.offer) = Some(Offer { secret, made: Instant::now(), wrong: 0 });
        self.state.bump();
        (PairingCode { host_id: self.id(), secret, helper: true }.encode(), proto::short_code::display(&short))
    }

    pub fn cancel_pairing(&self) {
        *lock(&self.state.offer) = None;
        self.state.bump();
    }

    /// The home network's broadcast addresses (the app reads them from Android).
    pub fn set_broadcasts(&self, b: Vec<Ipv4Addr>) {
        *lock(&self.state.broadcasts) = b;
    }

    /// The network changed (the app tells): look for the best path again at once.
    pub fn network_changed(&self) {
        let ep = self.endpoint.clone();
        self.rt.spawn(async move { ep.network_change().await });
    }

    /// Adds a line to the log (the app reports screen on/off, network changes…).
    pub fn note(&self, text: &str) {
        self.state.note(text);
    }

    pub fn remove_phone(&self, id: &str) {
        let mut phones = lock(&self.state.phones);
        let before = phones.len();
        phones.retain(|p| p.id != id);
        if phones.len() != before {
            let _ = self.state.save_phones(&phones);
            drop(phones);
            self.state.note("A phone was removed.");
        }
    }

    pub fn remove_pc(&self, name: &str) {
        let mut pcs = lock(&self.state.pcs);
        pcs.retain(|p| p.name != name);
        let _ = self.state.save_pcs(&pcs);
        drop(pcs);
        self.state.bump();
    }

    /// Wakes a PC this helper knows (the button on the TV). Returns what happened.
    pub fn wake_now(&self, pc_name: &str) -> Result<u32> {
        let pc = lock(&self.state.pcs).iter().find(|p| p.name == pc_name).cloned().context("unknown PC")?;
        self.rt.block_on(self.state.wake(&pc.name, pc.macs, None))
    }

    pub fn changes(&self) -> u64 {
        self.state.changes.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> HelperStatus {
        status(&self.state)
    }

    pub fn phones(&self) -> Vec<Phone> {
        lock(&self.state.phones).clone()
    }

    pub fn pcs(&self) -> Vec<Pc> {
        lock(&self.state.pcs).clone()
    }

    pub fn online(&self) -> bool {
        self.state.online.load(Ordering::Relaxed)
    }

    /// Seconds the current pairing code still works (0 = none).
    pub fn pairing_secs_left(&self) -> u64 {
        match &*lock(&self.state.offer) {
            Some(o) => PAIRING_SECS.saturating_sub(o.made.elapsed().as_secs()),
            None => 0,
        }
    }

    /// Everything the screen shows, one item per line, fields split by tabs:
    /// `N name`, `O 0|1` (online), `F secs-left` (pairing code open),
    /// `P id name paired-at`, `C name macs last-woken`, `W wakes`,
    /// `L time text` (newest last).
    pub fn snapshot(&self) -> String {
        let mut s = String::new();
        s += &format!("N\t{}\n", lock(&self.state.name));
        s += &format!("O\t{}\n", self.online() as u8);
        s += &format!("F\t{}\n", self.pairing_secs_left());
        for p in self.phones() {
            s += &format!("P\t{}\t{}\t{}\n", p.id, p.name, p.paired_at);
        }
        for p in self.pcs() {
            let macs = p.macs.iter().map(proto::mac_to_string).collect::<Vec<_>>().join(",");
            s += &format!("C\t{}\t{}\t{}\n", p.name, macs, p.last_woken);
        }
        s += &format!("W\t{}\n", self.state.wakes.load(Ordering::Relaxed));
        for (t, text) in lock(&self.state.log).iter() {
            s += &format!("L\t{t}\t{text}\n");
        }
        s
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let ep = self.endpoint.clone();
        self.rt.block_on(async move {
            let _ = tokio::time::timeout(Duration::from_secs(2), ep.close()).await;
        });
    }
}

fn status(st: &State) -> HelperStatus {
    let log = lock(&st.log);
    HelperStatus {
        name: lock(&st.name).clone(),
        version: st.version.clone(),
        up_secs: st.started.elapsed().as_secs(),
        wakes: st.wakes.load(Ordering::Relaxed),
        log: log.iter().skip(log.len().saturating_sub(STATUS_LOG)).cloned().collect(),
    }
}

async fn handle_pair(st: &Arc<State>, conn: Connection) -> Result<()> {
    let phone = conn.remote_id().to_string();
    let (mut send, mut recv) = conn.accept_bi().await?;
    let req: PairRequest = tokio::time::timeout(Duration::from_secs(20), proto::read_msg(&mut recv))
        .await
        .context("pairing timed out")??
        .context("phone closed before pairing")?;
    let accepted = {
        let mut offer = lock(&st.offer);
        match offer.as_mut() {
            Some(o) if o.made.elapsed().as_secs() < PAIRING_SECS => {
                if same_secret(&o.secret, &req.secret) {
                    *offer = None;
                    true
                } else {
                    o.wrong += 1;
                    if o.wrong >= PAIRING_TRIES {
                        *offer = None;
                    }
                    false
                }
            }
            _ => {
                *offer = None;
                false
            }
        }
    };
    let resp = if accepted {
        let name = clean_name(&req.device_name);
        // Saved before it counts, so the phone and the helper never disagree.
        let saved = {
            let mut phones = lock(&st.phones);
            let mut next = phones.clone();
            next.retain(|p| p.id != phone);
            next.push(Phone { id: phone.clone(), name: name.clone(), paired_at: now_secs() });
            let r = st.save_phones(&next);
            if r.is_ok() {
                *phones = next;
            }
            r
        };
        match saved {
            Ok(()) => {
                st.note(format!("{name} was paired."));
                PairResponse::Accepted { host_name: lock(&st.name).clone() }
            }
            Err(e) => {
                st.note(format!("Couldn't save the pairing with {name}: {e:#}"));
                PairResponse::Refused { reason: format!("The wake helper couldn't save the pairing ({e:#}). Try again.") }
            }
        }
    } else {
        st.note_refused("A pairing attempt was refused (wrong or expired code).".into());
        // Slow down guessing.
        tokio::time::sleep(Duration::from_secs(2)).await;
        PairResponse::Refused {
            reason: "The pairing code is wrong or expired. Choose \"Pair a phone\" on the TV for a new one.".into(),
        }
    };
    st.bump();
    proto::write_msg(&mut send, &resp).await?;
    send.finish()?;
    let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
    Ok(())
}

async fn handle_wake(st: &Arc<State>, conn: Connection) -> Result<()> {
    let id = conn.remote_id().to_string();
    let Some(phone) = st.phone(&id) else {
        st.note_refused(format!("Refused a phone that isn't paired ({}).", &id[..id.len().min(10)]));
        conn.close(1u32.into(), b"not paired");
        return Ok(());
    };
    // A few requests per connection at most; each on its own stream.
    for _ in 0..8 {
        let Ok(Ok((mut send, mut recv))) = tokio::time::timeout(Duration::from_secs(30), conn.accept_bi()).await else {
            break;
        };
        let req: WakeRequest = match tokio::time::timeout(Duration::from_secs(10), proto::read_msg(&mut recv)).await {
            Ok(Ok(Some(r))) => r,
            _ => break,
        };
        let reply = match req {
            WakeRequest::Wake { pc_name, macs } => match st.wake(&pc_name, macs, Some(&phone.name)).await {
                Ok(packets) => WakeReply::Sent { helper_name: lock(&st.name).clone(), packets },
                Err(e) => {
                    st.note(format!("Couldn't wake {} for {}: {e:#}", clean_name(&pc_name), phone.name));
                    WakeReply::Refused { reason: format!("The wake helper couldn't send the wake signal: {e:#}") }
                }
            },
            WakeRequest::Status => WakeReply::Status(status(st)),
        };
        proto::write_msg(&mut send, &reply).await?;
        send.finish()?;
    }
    let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Pixel\t9\nPro "), "Pixel 9 Pro");
        assert_eq!(clean_name(""), "Phone");
        assert_eq!(clean_name("\u{200E}\u{200F}AOSP TV\u{200E}"), "AOSP TV");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 40);
    }

    #[test]
    fn secrets_compare() {
        assert!(same_secret(&[1, 2, 3], &[1, 2, 3]));
        assert!(!same_secret(&[1, 2, 3], &[1, 2, 4]));
        assert!(!same_secret(&[1, 2], &[1, 2, 3]));
    }

    #[test]
    fn lists_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("homeport-helper-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let st = State {
            dir: dir.clone(),
            name: Mutex::new("TV".into()),
            version: "t".into(),
            started: Instant::now(),
            offer: Mutex::new(None),
            broadcasts: Mutex::new(vec![]),
            wakes: AtomicU32::new(0),
            log: Mutex::new(VecDeque::new()),
            phones: Mutex::new(vec![]),
            pcs: Mutex::new(vec![]),
            online: false.into(),
            changes: AtomicU64::new(0),
            refused_noted: Mutex::new(None),
        };
        let phones = vec![Phone { id: "abc".into(), name: "My phone".into(), paired_at: 5 }];
        st.save_phones(&phones).unwrap();
        let pcs = vec![Pc { name: "Desktop".into(), macs: vec![[0x34, 0x5a, 0x60, 0x7c, 0xca, 0x2e]], last_woken: 9 }];
        st.save_pcs(&pcs).unwrap();
        st.note("hello");
        assert_eq!(load_phones(&dir), phones);
        assert_eq!(load_pcs(&dir), pcs);
        assert_eq!(load_log(&dir).back().unwrap().1, "hello");
        let (k1, new1) = load_or_create_key(&dir).unwrap();
        let (k2, new2) = load_or_create_key(&dir).unwrap();
        assert_eq!(k1.to_bytes(), k2.to_bytes());
        assert!(!new1 && !new2);
        // A damaged key is set aside and replaced, and that is reported.
        std::fs::write(dir.join("helper.key"), b"short").unwrap();
        let (k3, replaced) = load_or_create_key(&dir).unwrap();
        assert!(replaced && k3.to_bytes() != k1.to_bytes());
        assert!(dir.join("helper.key.damaged").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
