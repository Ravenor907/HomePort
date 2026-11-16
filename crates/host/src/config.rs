//! Files Homeport keeps on the PC, all private to the user (mode 0600).
//!
//! - `~/.config/homeport/host.key`      the PC's secret key (its identity)
//! - `~/.config/homeport/paired.json`   phones allowed to connect
//! - `~/.local/state/homeport/restore-token`  KDE's "remember this permission" key
//! - `~/.local/state/homeport/pairing.json`   the open one-time pairing offer, if any

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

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
    pub fn restore_token(&self) -> PathBuf {
        self.state.join("restore-token")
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

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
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
    /// Allow connections through relay servers when a direct path fails.
    /// Relays only pass encrypted data along.
    pub use_relays: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let name = fs::read_to_string("/etc/hostname")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "SteamOS PC".into());
        Self { name, use_relays: true }
    }
}

pub fn load_settings(paths: &Paths) -> Result<Settings> {
    match fs::read(paths.settings()) {
        Ok(b) => serde_json::from_slice(&b).context("settings.json is damaged"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.into()),
    }
}

// ---------------------------------------------------------------- paired --

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairedDevice {
    /// The phone's public key.
    pub id: String,
    pub name: String,
    pub paired_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PairedList {
    pub devices: Vec<PairedDevice>,
}

impl PairedList {
    pub fn load(paths: &Paths) -> Result<Self> {
        match fs::read(paths.paired()) {
            Ok(b) => serde_json::from_slice(&b).context("paired.json is damaged"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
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
            });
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
    /// SHA-256 isn't in our dependency set; we store the secret's BLAKE3 hash.
    pub secret_hash: String,
    pub expires_at: u64,
}

pub const PAIRING_OFFER_SECS: u64 = 10 * 60;

pub fn hash_secret(secret: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(blake3::hash(secret).as_bytes())
}

pub fn save_offer(paths: &Paths, secret: &[u8]) -> Result<PairingOffer> {
    let offer = PairingOffer {
        secret_hash: hash_secret(secret),
        expires_at: now_secs() + PAIRING_OFFER_SECS,
    };
    write_private(&paths.pairing_offer(), &serde_json::to_vec(&offer)?)?;
    Ok(offer)
}

/// Checks a secret against the open offer and uses the offer up if it matches.
pub fn take_offer(paths: &Paths, secret: &[u8]) -> Result<bool> {
    let p = paths.pairing_offer();
    let offer: PairingOffer = match fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if offer.expires_at < now_secs() {
        let _ = fs::remove_file(&p);
        return Ok(false);
    }
    use subtle::ConstantTimeEq;
    let ok: bool = hash_secret(secret).as_bytes().ct_eq(offer.secret_hash.as_bytes()).into();
    if ok {
        fs::remove_file(&p)?;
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
    fn expired_offer_is_refused() {
        let p = temp_paths("expired");
        let offer = PairingOffer { secret_hash: hash_secret(b"s"), expires_at: 1 };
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
}
