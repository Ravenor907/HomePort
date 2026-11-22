//! Automatic keyboard, PC side: knowing when a text box on this PC has keyboard
//! focus, so the phone can open or close its own keyboard.
//!
//! KDE (Wayland) tells its chosen "virtual keyboard" program whenever a text box
//! gets or loses focus. Homeport ships a tiny one, `homeport-im`, that shows
//! nothing and types nothing; it only reports to the running Homeport over the
//! control socket ([`homeport_control::Request::TextFocus`]). This file keeps
//! the state (with a short pause so a flicker isn't reported twice), and turns the
//! helper on or off in KDE's settings (`kwinrc`, `[Wayland] InputMethod`).

use anyhow::{Context, Result};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

/// A focus change that flips back within this long is never reported.
pub const QUIET: Duration = Duration::from_millis(150);

/// Turns raw focus reports into settled ones.
#[derive(Debug)]
pub struct Debounce {
    quiet: Duration,
    /// What has been reported on.
    settled: bool,
    /// A change that isn't reported yet, and when it last changed.
    pending: Option<(bool, Instant)>,
}

impl Debounce {
    pub fn new(quiet: Duration) -> Self {
        Self { quiet, settled: false, pending: None }
    }

    /// A raw report from the helper.
    pub fn push(&mut self, active: bool, now: Instant) {
        self.pending = if active == self.settled { None } else { Some((active, now)) };
    }

    /// When to call [`Debounce::poll`] next, if a change is waiting.
    pub fn deadline(&self) -> Option<Instant> {
        self.pending.map(|(_, at)| at + self.quiet)
    }

    /// The new state, once it has stayed the same for the quiet time.
    pub fn poll(&mut self, now: Instant) -> Option<bool> {
        let (v, at) = self.pending?;
        if now.duration_since(at) < self.quiet {
            return None;
        }
        self.pending = None;
        self.settled = v;
        Some(v)
    }

    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.settled
    }
}

/// The settled state, for sessions to follow, and where raw reports go in.
pub struct Focus {
    raw: mpsc::UnboundedSender<bool>,
    pub state: watch::Receiver<bool>,
    /// The helper is set up in KDE's settings (so phones may be told about focus).
    pub enabled: AtomicBool,
}

impl Focus {
    pub fn start() -> Self {
        let (raw, mut raw_rx) = mpsc::unbounded_channel::<bool>();
        let (tx, state) = watch::channel(false);
        tokio::spawn(async move {
            let mut d = Debounce::new(QUIET);
            loop {
                let wait = async {
                    match d.deadline() {
                        Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    got = raw_rx.recv() => {
                        let Some(active) = got else { break };
                        tracing::debug!(active, "text focus: helper says");
                        d.push(active, Instant::now());
                    }
                    () = wait => {
                        if let Some(v) = d.poll(Instant::now()) {
                            tracing::debug!(active = v, "text focus: settled");
                            let _ = tx.send(v);
                        }
                    }
                }
            }
        });
        Self { raw, state, enabled: AtomicBool::new(false) }
    }

    /// A report from the helper.
    pub fn report(&self, active: bool) {
        let _ = self.raw.send(active);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Looks at KDE's settings again.
    pub async fn refresh(&self) {
        let on = matches!(setting().await, Ok(Setting::Ours));
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            // The helper is gone, so no "off" will come from it.
            self.report(false);
        }
    }
}

const FILE_NAME: &str = "TextFocus.desktop";

/// What KDE's virtual keyboard setting holds.
#[derive(Debug, PartialEq, Eq)]
pub enum Setting {
    /// Nothing chosen.
    Unset,
    /// Homeport's helper.
    Ours,
    /// Another program (the path of its entry).
    Other(String),
}

/// KDE's own part of the desktop file's name.
fn desktop_id() -> String {
    format!("{}.{FILE_NAME}", homeport_control::app_id())
}

/// Where the helper's desktop entry is (the file KDE is pointed at). For the
/// Flatpak, the entry Flatpak exports; otherwise one written to the user's applications folder.
fn desktop_path() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if homeport_control::flatpak_id().is_some() {
        let system = std::fs::read_to_string("/.flatpak-info")
            .ok()
            .and_then(|t| t.lines().find_map(|l| l.strip_prefix("app-path=").map(str::to_string)))
            .is_some_and(|p| !p.starts_with(home.to_string_lossy().as_ref()));
        let base = if system { PathBuf::from("/var/lib/flatpak") } else { home.join(".local/share/flatpak") };
        base.join("exports/share/applications").join(desktop_id())
    } else {
        home.join(".local/share/applications").join(desktop_id())
    }
}

fn is_ours(path: &str) -> bool {
    let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.ends_with(&format!(".{FILE_NAME}")) && (name.starts_with("io.github.ravenor907.Homeport") || name.starts_with("app.homeport"))
}

/// Runs a command on the real PC (KDE's tools aren't inside the Flatpak's
/// sandbox): through a one-time systemd user service, the way Homeport already
/// starts itself at login. Returns what it printed.
async fn host_run(cmd: &str) -> Result<String> {
    if homeport_control::flatpak_id().is_none() {
        let cmd = cmd.to_string();
        let out = tokio::task::spawn_blocking(move || std::process::Command::new("sh").args(["-c", &cmd]).output()).await??;
        anyhow::ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
        return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
    }
    let id = homeport_control::app_id();
    let run_dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join("app").join(&id);
    let (out, done) = (run_dir.join("kde-setting.out"), run_dir.join("kde-setting.done"));
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&done);
    let dir = crate::autostart::unit_dir();
    std::fs::create_dir_all(&dir)?;
    let unit = "homeport-kde-setting.service";
    // "%t" is the runtime folder, as the real PC sees it.
    let (o, d) = (format!("%t/app/{id}/kde-setting.out"), format!("%t/app/{id}/kde-setting.done"));
    std::fs::write(
        dir.join(unit),
        format!(
            "[Unit]\nDescription=Homeport changes one KDE setting\n\n[Service]\nType=oneshot\n\
             ExecStart=/bin/sh -c \"({cmd}) > {o} 2>&1; echo $? > {d}\"\n"
        )
        .replace('$', "$$"),
    )?;
    crate::autostart::reload_systemd().await?;
    let bus = zbus::Connection::session().await?;
    bus.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "StartUnit",
        &(unit, "replace"),
    )
    .await
    .context("systemd didn't run the KDE settings command")?;
    let started = Instant::now();
    let code = loop {
        if let Ok(c) = std::fs::read_to_string(&done) {
            break c.trim().to_string();
        }
        anyhow::ensure!(started.elapsed() < Duration::from_secs(10), "KDE's settings command didn't finish");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&done);
    let _ = std::fs::remove_file(dir.join(unit));
    anyhow::ensure!(code == "0", "{}", text.trim());
    Ok(text.trim().to_string())
}

/// KDE only exists as Plasma on Wayland here; in Game Mode the helper has nothing to hook into.
pub fn supported() -> bool {
    crate::shortcuts::Desktop::current() == crate::shortcuts::Desktop::Kde
        && std::env::var("XDG_SESSION_TYPE").map(|t| t == "wayland").unwrap_or(true)
}

pub async fn setting() -> Result<Setting> {
    let v = host_run("kreadconfig6 --file kwinrc --group Wayland --key InputMethod").await?;
    Ok(if v.is_empty() {
        Setting::Unset
    } else if is_ours(&v) {
        Setting::Ours
    } else {
        Setting::Other(v)
    })
}

fn previous_file() -> PathBuf {
    homeport_control::autostart_file().with_file_name("textfocus-previous")
}

/// Writes the helper's desktop entry (a normal install; the Flatpak exports its own).
fn write_entry() -> Result<()> {
    if homeport_control::flatpak_id().is_some() {
        return Ok(());
    }
    let exe = std::env::current_exe()?.with_file_name("homeport-im");
    anyhow::ensure!(exe.exists(), "homeport-im isn't installed next to homeport");
    let path = desktop_path();
    std::fs::create_dir_all(path.parent().context("no folder")?)?;
    std::fs::write(
        path,
        format!(
            "[Desktop Entry]\nType=Application\nName=Homeport keyboard hint\n\
             Comment=Tells Homeport when a text box needs the keyboard (types nothing, shows nothing)\n\
             Exec={}\nNoDisplay=true\nX-KDE-Wayland-VirtualKeyboard=true\n",
            exe.display()
        ),
    )?;
    Ok(())
}

/// Turns the helper on (and remembers what was chosen before) or off (and gives that back).
/// Returns a plain-words result.
pub async fn set(on: bool) -> Result<String> {
    anyhow::ensure!(supported(), "this needs KDE Plasma on Wayland (Desktop Mode)");
    let now = setting().await?;
    if on {
        if now == Setting::Ours {
            return Ok("Already on.".into());
        }
        write_entry()?;
        let note = match &now {
            Setting::Other(p) => {
                std::fs::write(previous_file(), p)?;
                format!(" (it replaces the keyboard {p}; `homeport textfocus off` brings it back)")
            }
            _ => {
                let _ = std::fs::remove_file(previous_file());
                String::new()
            }
        };
        let path = desktop_path();
        host_run(&format!("kwriteconfig6 --notify --file kwinrc --group Wayland --key InputMethod {}", path.display())).await?;
        tracing::info!("textfocus: KDE's virtual keyboard is now Homeport's helper{note}");
        Ok(format!("On. KDE now tells Homeport when a text box needs the keyboard{note}."))
    } else {
        match now {
            Setting::Ours => {
                let back = std::fs::read_to_string(previous_file()).ok().filter(|s| !s.trim().is_empty());
                let cmd = match &back {
                    Some(p) => format!("kwriteconfig6 --notify --file kwinrc --group Wayland --key InputMethod {}", p.trim()),
                    None => "kwriteconfig6 --notify --file kwinrc --group Wayland --key InputMethod --delete".into(),
                };
                host_run(&cmd).await?;
                let _ = std::fs::remove_file(previous_file());
                if homeport_control::flatpak_id().is_none() {
                    let _ = std::fs::remove_file(desktop_path());
                }
                tracing::info!("textfocus: KDE's virtual keyboard setting was put back");
                Ok(match back {
                    Some(p) => format!("Off. KDE's own choice, {}, is back.", p.trim()),
                    None => "Off. KDE's virtual keyboard setting is back to nothing.".into(),
                })
            }
            _ => Ok("Already off (Homeport's helper isn't KDE's virtual keyboard).".into()),
        }
    }
}

/// A plain-words line for `homeport textfocus status` and `homeport doctor`.
pub async fn status_line() -> String {
    if !supported() {
        return "n/a     automatic phone keyboard (needs KDE Plasma on Wayland; not available in Game Mode)".into();
    }
    match setting().await {
        Ok(Setting::Ours) => "ok      automatic phone keyboard: on (KDE tells Homeport when a text box needs the keyboard)".into(),
        Ok(Setting::Unset) => "off     automatic phone keyboard: off (turn on with `homeport textfocus on`)".into(),
        Ok(Setting::Other(p)) => format!(
            "off     automatic phone keyboard: off, KDE uses another virtual keyboard ({p}); `homeport textfocus on` would replace it"
        ),
        Err(e) => format!("unknown automatic phone keyboard: couldn't read KDE's settings ({e:#})"),
    }
}

/// At start: the very first time, if KDE has no virtual keyboard chosen, use Homeport's
/// helper. A keyboard the user chose is never replaced, and a choice made with
/// `homeport textfocus off` is kept.
pub async fn first_run(focus: &Focus) {
    let decided = homeport_control::autostart_file().with_file_name("textfocus");
    if supported() {
        let asked_before = decided.exists();
        match setting().await {
            Ok(Setting::Unset) if !asked_before => {
                match set(true).await {
                    Ok(m) => tracing::info!("textfocus: set up once by itself: {m}"),
                    Err(e) => tracing::info!("textfocus: couldn't set up: {e:#}"),
                }
                if let Some(d) = decided.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(&decided, "set up once");
            }
            Ok(Setting::Other(p)) => tracing::info!("textfocus: KDE already uses another virtual keyboard ({p}); leaving it"),
            Ok(_) => {}
            Err(e) => tracing::info!("textfocus: couldn't read KDE's settings: {e:#}"),
        }
    }
    focus.refresh().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_reports_a_steady_change_once() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debounce::new(QUIET);
        d.push(true, t0);
        assert_eq!(d.poll(t0 + ms(149)), None);
        assert_eq!(d.poll(t0 + ms(150)), Some(true));
        assert_eq!(d.poll(t0 + ms(400)), None, "reported once");
        assert!(d.settled());
        // Same value again: nothing to say.
        d.push(true, t0 + ms(500));
        assert_eq!(d.deadline(), None);
    }

    #[test]
    fn debounce_swallows_a_flicker() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debounce::new(QUIET);
        // On, off again after 100 ms: never reported.
        d.push(true, t0);
        d.push(false, t0 + ms(100));
        assert_eq!(d.poll(t0 + ms(1000)), None);
        assert!(!d.settled());
        // Focus moving between two text boxes (off, on within 100 ms) while on: stays on.
        d.push(true, t0 + ms(2000));
        assert_eq!(d.poll(t0 + ms(2150)), Some(true));
        d.push(false, t0 + ms(3000));
        d.push(true, t0 + ms(3100));
        assert_eq!(d.poll(t0 + ms(4000)), None);
        assert!(d.settled());
        // A real off after the quiet time is reported.
        d.push(false, t0 + ms(5000));
        assert_eq!(d.poll(t0 + ms(5150)), Some(false));
    }

    #[test]
    fn debounce_waits_from_the_last_change() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debounce::new(QUIET);
        d.push(true, t0);
        d.push(false, t0 + ms(60));
        d.push(true, t0 + ms(120));
        assert_eq!(d.poll(t0 + ms(200)), None, "120 + 150 is the earliest");
        assert_eq!(d.deadline(), Some(t0 + ms(270)));
        assert_eq!(d.poll(t0 + ms(270)), Some(true));
    }

    #[test]
    fn our_entry_is_recognised() {
        assert!(is_ours("/home/deck/.local/share/flatpak/exports/share/applications/io.github.ravenor907.Homeport.TextFocus.desktop"));
        assert!(is_ours("/home/deck/.local/share/applications/app.homeport.TextFocus.desktop"));
        assert!(!is_ours("/usr/share/applications/org.kde.plasma.keyboard.desktop"));
    }
}
