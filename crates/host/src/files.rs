//! Where received files go on the PC, and picking files to send.

use anyhow::Result;
use std::path::{Path, PathBuf};

/// The user's Downloads folder (as set in KDE), or ~/Downloads.
pub fn downloads_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|text| download_dir_from(&text, &home))
        .unwrap_or_else(|| home.join("Downloads"))
}

/// Reads XDG_DOWNLOAD_DIR from a user-dirs.dirs file.
fn download_dir_from(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?;
    let v = line.trim().trim_matches('"');
    let p = match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(v),
    };
    // Pointing at the home folder itself means "not set".
    (p.is_absolute() && p != home).then_some(p)
}

/// `name` in `dir`, or "name (1).ext", "name (2).ext"… if taken.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1u32..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Opens KDE's file picker. Returns no files if it is closed without choosing.
pub async fn pick() -> Result<Vec<PathBuf>> {
    use ashpd::desktop::file_chooser::SelectedFiles;
    let r = SelectedFiles::open_file()
        .title("Send to your phone")
        .accept_label("Send")
        .multiple(true)
        // Without this KDE starts at the top of the disk.
        .current_folder::<PathBuf>(std::env::home_dir())?
        .send()
        .await?
        .response();
    match r {
        Ok(files) => Ok(files.uris().iter().filter_map(|u| file_uri_to_path(u.as_str())).collect()),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Ok(vec![]),
        Err(e) => Err(e.into()),
    }
}

/// "file:///home/deck/a%20b.jpg" → /home/deck/a b.jpg
fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.get(rest.find('/')?..)?;
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(h) = path.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(h, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_download_folder_setting() {
        let home = Path::new("/home/deck");
        let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Stuff/Down\"\n";
        assert_eq!(download_dir_from(text, home), Some(PathBuf::from("/home/deck/Stuff/Down")));
        assert_eq!(download_dir_from("XDG_DOWNLOAD_DIR=\"/data/dl\"", home), Some(PathBuf::from("/data/dl")));
        assert_eq!(download_dir_from("XDG_DOWNLOAD_DIR=\"$HOME/\"", home), None);
        assert_eq!(download_dir_from("", home), None);
    }

    #[test]
    fn taken_names_get_a_number() {
        let dir = std::env::temp_dir().join(format!("homeport-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_path(&dir, "a.jpg"), dir.join("a.jpg"));
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        std::fs::write(dir.join("a (1).jpg"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "a.jpg"), dir.join("a (2).jpg"));
        std::fs::write(dir.join("notes"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "notes"), dir.join("notes (1)"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_uris_become_paths() {
        assert_eq!(file_uri_to_path("file:///home/deck/a%20b.jpg"), Some(PathBuf::from("/home/deck/a b.jpg")));
        assert_eq!(file_uri_to_path("file://localhost/tmp/x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(file_uri_to_path("https://example.com/x"), None);
    }
}
