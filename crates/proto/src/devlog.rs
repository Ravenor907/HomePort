//! The developer log: a detailed, size-capped log file kept on each device so
//! problems can be traced afterwards. When the file reaches its limit it
//! becomes `<name>.1` (replacing the older one) and a new file starts, so at
//! most twice the limit is ever kept. Each event is written with one call, and
//! never synced to disk on its own.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct DevLog {
    path: PathBuf,
    max_bytes: u64,
    state: Mutex<Option<(File, u64)>>,
}

impl DevLog {
    pub fn open(path: impl Into<PathBuf>, max_bytes: u64) -> io::Result<Self> {
        let path = path.into();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self { path, max_bytes, state: Mutex::new(Some((file, size))) })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The older file, kept after the current one filled up.
    pub fn old_path(&self) -> PathBuf {
        let mut p = self.path.clone().into_os_string();
        p.push(".1");
        PathBuf::from(p)
    }

    /// Appends one entry (a whole line or more).
    pub fn write_entry(&self, entry: &[u8]) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.as_ref().is_some_and(|(_, size)| *size >= self.max_bytes) {
            *state = None;
            let _ = fs::rename(&self.path, self.old_path());
            if let Ok(f) = OpenOptions::new().create(true).append(true).open(&self.path) {
                *state = Some((f, 0));
            }
        }
        if let Some((file, size)) = state.as_mut()
            && file.write_all(entry).is_ok()
        {
            *size += entry.len() as u64;
        }
    }

    /// A writer that collects one entry and writes it when dropped.
    pub fn entry(&self) -> Entry<'_> {
        Entry { log: self, buf: Vec::with_capacity(256) }
    }
}

pub struct Entry<'a> {
    log: &'a DevLog,
    buf: Vec<u8>,
}

impl Write for Entry<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        if !self.buf.is_empty() {
            self.log.write_entry(&self.buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_the_limit_and_keeps_one_old_file() {
        let dir = std::env::temp_dir().join(format!("homeport-devlog-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let log = DevLog::open(dir.join("dev.log"), 100).unwrap();
        for i in 0..30 {
            writeln!(log.entry(), "entry number {i:03}").unwrap();
        }
        let now = fs::read_to_string(log.path()).unwrap();
        let old = fs::read_to_string(log.old_path()).unwrap();
        assert!(now.len() <= 100 + 17 && old.len() <= 100 + 17, "each file stays within one entry of the limit");
        assert!(now.ends_with("entry number 029\n"));
        assert!(!dir.join("dev.log.1.1").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
