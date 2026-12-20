//! Files Homeport keeps on the PC, all private to the user (mode 0600).
//!
//! - `~/.config/homeport/host.key`      the PC's secret key (its identity)
//! - `~/.config/homeport/paired.json`   phones allowed to connect
//! - `~/.config/homeport/actions.json`  PC actions a paired phone may run (see `actions`)
//! - `~/.local/state/homeport/restore-token`  KDE's "remember this permission" key
//! - `~/.local/state/homeport/pairing.json`   the open one-time pairing offer, if any

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
pub use homeport_proto::now_secs;

pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
}

impl Paths {
    pub fn new() -> Result<Self> {
        let home = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?);
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("homeport");
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/state"))
            .join("homeport");
        Ok(Self::at(config, state))
    }

    pub fn at(config: PathBuf, state: PathBuf) -> Self {
        Self { config, state }
    }

    pub fn host_key(&self) -> PathBuf {
        self.config.join("host.key")
    }
    pub fn paired(&self) -> PathBuf {
        self.config.join("paired.json")
    }
    pub fn settings(&self) -> PathBuf {
        self.config.join("settings.json")
    }
    /// PC actions the phone may run (written by the PC's owner only).
    pub fn actions(&self) -> PathBuf {
        self.config.join("actions.json")
    }
    pub fn devlog(&self) -> PathBuf {
        self.state.join("dev.log")
    }
    pub fn restore_token(&self) -> PathBuf {
        self.state.join("restore-token")
    }
    /// Present when the remembered screen permission covers all screens
    /// (asked with "share all screens"), so they can be switched remotely.
    pub fn all_screens(&self) -> PathBuf {
        self.state.join("share-all-screens")
    }
    /// The main screen's size in the last session with a monitor on
    /// ("2560x1440"), so a stand-in screen can match it.
    pub fn last_screen(&self) -> PathBuf {
        self.state.join("last-screen-size")
    }
    pub fn pairing_offer(&self) -> PathBuf {
        self.state.join("pairing.json")
    }
}

/// Writes a file only the user can read, replacing it atomically.
pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().context("path has no folder")?;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .with_context(|| format!("can't write {}", tmp.display()))?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Reads a JSON file: `None` when it doesn't exist, an error when damaged.
fn read_json<T: serde::de::DeserializeOwned>(path: &Path, what: &str) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(serde_json::from_slice(&b).with_context(|| format!("{what} is damaged"))?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

// -------------------------------------------------------------- identity --

pub fn load_or_create_host_key(paths: &Paths) -> Result<iroh::SecretKey> {
    let p = paths.host_key();
    match fs::read(&p) {
        Ok(bytes) => {
            let bytes: [u8; 32] = bytes
                .try_into()
                .map_err(|_| anyhow::anyhow!("{} is damaged", p.display()))?;
            Ok(iroh::SecretKey::from_bytes(&bytes))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = iroh::SecretKey::generate();
            write_private(&p, &key.to_bytes())?;
            Ok(key)
        }
        Err(e) => Err(e).with_context(|| format!("can't read {}", p.display())),
    }
}

// -------------------------------------------------------------- settings --

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Name phones show for this PC.
    pub name: String,
    /// When off, paired phones can't connect (a quick "pause").
    pub accept_connections: bool,
    /// Allow connections through relay servers when a direct path fails.
    /// Relays only pass encrypted data along.
    pub use_relays: bool,
    /// Show desktop notifications when phones connect and disconnect.
    pub notifications: bool,
    /// Upper limit on video bitrate, whatever the phone asks for.
    pub max_kbps: u32,
    /// Install new versions by themselves (when no one is connected).
    pub auto_update: bool,
}

/// Reads the system hostname from `/etc/hostname` or `/proc/sys/kernel/hostname`
/// (inside a Flatpak `/etc/hostname` isn't mapped, while `/proc` still has it).
fn host_name_from(paths: &[&Path]) -> String {
    paths
        .iter()
        .find_map(|p| {
            fs::read_to_string(p)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("localhost") && !s.eq_ignore_ascii_case("localhost.localdomain"))
        })
        .unwrap_or_else(|| "SteamOS PC".into())
}

impl Default for Settings {
    fn default() -> Self {
        let name = host_name_from(&[Path::new("/etc/hostname"), Path::new("/proc/sys/kernel/hostname")]);
        Self { name, accept_connections: true, use_relays: true, notifications: true, max_kbps: 40_000, auto_update: true }
    }
}

pub fn save_settings(paths: &Paths, s: &Settings) -> Result<()> {
    write_private(&paths.settings(), &serde_json::to_vec_pretty(s)?)
}

impl Settings {
    pub fn view(&self) -> homeport_control::SettingsView {
        homeport_control::SettingsView {
            name: self.name.clone(),
            accept_connections: self.accept_connections,
            use_relays: self.use_relays,
            notifications: self.notifications,
            max_kbps: self.max_kbps,
            auto_update: self.auto_update,
        }
    }

    pub fn from_view(v: &homeport_control::SettingsView) -> Self {
        let name: String = v.name.chars().filter(|c| !c.is_control()).take(48).collect();
        let name = name.trim().to_string();
        Self {
            name: if name.is_empty() { Settings::default().name } else { name },
            accept_connections: v.accept_connections,
            use_relays: v.use_relays,
            notifications: v.notifications,
            max_kbps: v.max_kbps.clamp(1_000, 100_000),
            auto_update: v.auto_update,
        }
    }
}

pub fn load_settings(paths: &Paths) -> Result<Settings> {
    Ok(read_json(&paths.settings(), "settings.json")?.unwrap_or_default())
}

// ---------------------------------------------------------------- paired --

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairedDevice {
    /// The phone's public key.
    pub id: String,
    pub name: String,
    pub paired_at: u64,
    #[serde(default)]
    pub last_seen: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PairedList {
    pub devices: Vec<PairedDevice>,
}

impl PairedList {
    pub fn load(paths: &Paths) -> Result<Self> {
        Ok(read_json(&paths.paired(), "paired.json")?.unwrap_or_default())
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        write_private(&paths.paired(), &serde_json::to_vec_pretty(self)?)
    }

    pub fn find(&self, id: &str) -> Option<&PairedDevice> {
        self.devices.iter().find(|d| d.id == id)
    }

    /// Adds or renames a device.
    pub fn upsert(&mut self, id: &str, name: &str) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
            d.name = name.to_string();
        } else {
            self.devices.push(PairedDevice {
                id: id.to_string(),
                name: name.to_string(),
                paired_at: now_secs(),
                last_seen: None,
            });
        }
    }

    pub fn touch(&mut self, id: &str) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == id) {
            d.last_seen = Some(now_secs());
        }
    }

    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        let name: String = name.chars().filter(|c| !c.is_control()).take(48).collect();
        let name = name.trim();
        match self.devices.iter_mut().find(|d| d.id == id) {
            Some(d) if !name.is_empty() => {
                d.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    /// Removes devices whose id starts with `key` or whose name equals it.
    /// Returns what was removed.
    pub fn remove(&mut self, key: &str) -> Vec<PairedDevice> {
        let (gone, keep): (Vec<_>, Vec<_>) = self
            .devices
            .drain(..)
            .partition(|d| d.name == key || (key.len() >= 6 && d.id.starts_with(key)));
        self.devices = keep;
        gone
    }
}

// --------------------------------------------------------- pairing offer --

/// A one-time pairing offer. Only a hash of the secret is stored on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingOffer {
    /// BLAKE3 hash of the secret.
    pub secret_hash: String,
    pub expires_at: u64,
    /// Wrong codes tried so far (the offer ends after [`PAIRING_TRIES`]).
    #[serde(default)]
    pub wrong: u32,
}

/// Wrong codes allowed before the current pairing code stops working.
pub const PAIRING_TRIES: u32 = 10;

pub const PAIRING_OFFER_SECS: u64 = 10 * 60;

pub fn hash_secret(secret: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(blake3::hash(secret).as_bytes())
}

pub fn save_offer(paths: &Paths, secret: &[u8]) -> Result<PairingOffer> {
    let offer = PairingOffer {
        secret_hash: hash_secret(secret),
        expires_at: now_secs() + PAIRING_OFFER_SECS,
        wrong: 0,
    };
    write_private(&paths.pairing_offer(), &serde_json::to_vec(&offer)?)?;
    Ok(offer)
}

/// Seconds left on the open offer, if any.
pub fn offer_secs_left(paths: &Paths) -> Option<u64> {
    let offer: PairingOffer = serde_json::from_slice(&fs::read(paths.pairing_offer()).ok()?).ok()?;
    offer.expires_at.checked_sub(now_secs()).filter(|s| *s > 0)
}

pub fn cancel_offer(paths: &Paths) {
    let _ = fs::remove_file(paths.pairing_offer());
}

/// Checks a secret against the open offer and uses the offer up if it matches.
pub fn take_offer(paths: &Paths, secret: &[u8]) -> Result<bool> {
    let p = paths.pairing_offer();
    let Some(offer): Option<PairingOffer> = read_json(&p, "pairing.json")? else {
        return Ok(false);
    };
    if offer.expires_at < now_secs() {
        let _ = fs::remove_file(&p);
        return Ok(false);
    }
    use subtle::ConstantTimeEq;
    let ok: bool = hash_secret(secret).as_bytes().ct_eq(offer.secret_hash.as_bytes()).into();
    if ok {
        fs::remove_file(&p)?;
    } else if offer.wrong + 1 >= PAIRING_TRIES {
        let _ = fs::remove_file(&p);
    } else {
        let next = PairingOffer { wrong: offer.wrong + 1, ..offer };
        write_private(&p, &serde_json::to_vec(&next)?)?;
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> Paths {
        let base = std::env::temp_dir().join(format!("homeport-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        Paths::at(base.join("config"), base.join("state"))
    }

    #[test]
    fn host_key_is_stable_and_private() {
        let p = temp_paths("key");
        let a = load_or_create_host_key(&p).unwrap();
        let b = load_or_create_host_key(&p).unwrap();
        assert_eq!(a.public(), b.public());
        let mode = fs::metadata(p.host_key()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn offer_is_one_time_and_checks_secret() {
        let p = temp_paths("offer");
        save_offer(&p, b"right-secret").unwrap();
        assert!(!take_offer(&p, b"wrong-secret").unwrap());
        assert!(take_offer(&p, b"right-secret").unwrap());
        assert!(!take_offer(&p, b"right-secret").unwrap(), "offer must be used up");
    }

    #[test]
    fn offer_ends_after_too_many_wrong_codes() {
        let p = temp_paths("tries");
        save_offer(&p, b"right-secret").unwrap();
        for _ in 0..PAIRING_TRIES {
            assert!(!take_offer(&p, b"wrong-secret").unwrap());
        }
        assert!(!take_offer(&p, b"right-secret").unwrap(), "offer must be gone after too many wrong codes");
    }

    #[test]
    fn expired_offer_is_refused() {
        let p = temp_paths("expired");
        let offer = PairingOffer { secret_hash: hash_secret(b"s"), expires_at: 1, wrong: 0 };
        write_private(&p.pairing_offer(), &serde_json::to_vec(&offer).unwrap()).unwrap();
        assert!(!take_offer(&p, b"s").unwrap());
    }

    #[test]
    fn paired_list_add_find_remove() {
        let p = temp_paths("paired");
        let mut l = PairedList::load(&p).unwrap();
        l.upsert("abcdef123456", "Pixel");
        l.upsert("abcdef123456", "My Pixel");
        l.save(&p).unwrap();
        let mut l = PairedList::load(&p).unwrap();
        assert_eq!(l.devices.len(), 1);
        assert_eq!(l.find("abcdef123456").unwrap().name, "My Pixel");
        assert!(l.remove("abc").is_empty(), "too-short id prefixes must not match");
        assert_eq!(l.remove("My Pixel").len(), 1);
        assert!(l.devices.is_empty());
    }

    #[test]
    fn host_name_falls_back_through_proc_hostname() {
        let p = temp_paths("hostname");
        let dir = p.state;
        fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing");
        let proc_like = dir.join("kernel-hostname");
        fs::write(&proc_like, "steamdeck\n").unwrap();
        let etc_like = dir.join("etc-hostname");
        fs::write(&etc_like, "Main PC\n").unwrap();

        assert_eq!(host_name_from(&[&missing, &proc_like]), "steamdeck");
        assert_eq!(host_name_from(&[&etc_like, &proc_like]), "Main PC");
        assert_eq!(host_name_from(&[&missing]), "SteamOS PC");
    }
}
