//! PC actions: buttons the PC's owner sets up for the phone, such as "AI mode"
//! and "Game mode". They are listed in `~/.config/homeport/actions.json`, which
//! only the PC can change, so a phone can run exactly what is listed and
//! nothing else. Each runs once outside the Flatpak sandbox (see `hostjob`).
//!
//! ```json
//! [
//!   { "id": "ai-mode", "label": "AI mode", "command": "/home/me/.local/bin/gaming off",
//!     "done": "AI mode is on", "failed": "Couldn't switch. Is a game still running?",
//!     "active_unless": "/home/me/.local/state/gaming-mode/on" },
//!   { "id": "game-mode", "label": "Game mode", "command": "/home/me/.local/bin/gaming on",
//!     "active_if": "/home/me/.local/state/gaming-mode/on" }
//! ]
//! ```
//!
//! `active_if` / `active_unless` (a file that exists, or doesn't, while the PC is in
//! that mode) make an action one of a set of modes: the phone shows the set as one
//! toggle with the current mode, instead of separate buttons.

use crate::config::Paths;
use anyhow::{Context, Result};
use homeport_proto::{MAX_ACTIONS, PcAction};
use serde::Deserialize;
use std::time::Duration;

/// How long one action may take before Homeport gives up waiting.
const LIMIT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Action {
    pub id: String,
    pub label: String,
    /// What runs, in systemd's ExecStart form: an absolute program path, then arguments.
    pub command: String,
    /// Shown on the phone when it worked (default: "<label>: done").
    #[serde(default)]
    pub done: Option<String>,
    /// Shown on the phone when the command failed (default: "<label> didn't work on the PC").
    #[serde(default)]
    pub failed: Option<String>,
    /// The PC is in this mode while this file exists.
    #[serde(default)]
    pub active_if: Option<String>,
    /// The PC is in this mode while this file doesn't exist.
    #[serde(default)]
    pub active_unless: Option<String>,
}

impl Action {
    pub fn view(&self) -> PcAction {
        PcAction {
            id: self.id.clone(),
            label: self.label.clone(),
            active: self.active(),
        }
    }

    /// Whether the PC is in this mode now; `None` for a plain action.
    pub fn active(&self) -> Option<bool> {
        let exists = |f: &String| std::path::Path::new(f).exists();
        match (&self.active_if, &self.active_unless) {
            (Some(f), _) => Some(exists(f)),
            (None, Some(f)) => Some(!exists(f)),
            (None, None) => None,
        }
    }
}

fn valid(a: &Action) -> bool {
    let id_ok = !a.id.is_empty()
        && a.id.len() <= 32
        && a.id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let label = a.label.trim();
    id_ok
        && !label.is_empty()
        && label.chars().count() <= 40
        && a.command.starts_with('/')
        && !a.command.contains('\n')
        && [&a.active_if, &a.active_unless]
            .iter()
            .all(|f| f.as_ref().is_none_or(|f| f.starts_with('/')))
}

/// Reads the actions list. No file means no actions; a broken file is an error.
/// Entries that don't look right are skipped, and at most [`MAX_ACTIONS`] are kept.
pub fn load(paths: &Paths) -> Result<Vec<Action>> {
    let path = paths.actions();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e).with_context(|| format!("couldn't read {}", path.display())),
    };
    let all: Vec<Action> =
        serde_json::from_str(&text).with_context(|| format!("{} isn't valid", path.display()))?;
    let mut out: Vec<Action> = vec![];
    for a in all {
        if valid(&a) && !out.iter().any(|o| o.id == a.id) && out.len() < MAX_ACTIONS {
            out.push(a);
        } else {
            tracing::warn!(id = %a.id, "skipped a PC action that doesn't look right");
        }
    }
    Ok(out)
}

/// Runs one action and waits for it. Returns the text to show on the phone.
pub async fn run(a: &Action) -> Result<String, String> {
    let unit = format!("homeport-action-{}.service", a.id);
    let started = std::time::Instant::now();
    match crate::hostjob::run(
        &unit,
        &format!("Homeport PC action: {}", a.label),
        &a.command,
        &[],
        LIMIT,
    )
    .await
    {
        Ok(()) => Ok(a
            .done
            .clone()
            .unwrap_or_else(|| format!("{}: done", a.label))),
        // Past the limit the command is still going on the PC; only the wait ended.
        Err(_) if started.elapsed() >= LIMIT => {
            tracing::warn!(id = %a.id, "PC action still running after {} s", LIMIT.as_secs());
            Err(format!("{} is taking a long time. It's still going on the PC.", a.label))
        }
        Err(e) => {
            tracing::warn!(id = %a.id, "PC action failed: {e:#}");
            Err(a
                .failed
                .clone()
                .unwrap_or_else(|| format!("{} didn't work on the PC", a.label)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh config folder for one test, removed when the guard drops.
    struct Tmp(std::path::PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn paths(tag: &str) -> (Tmp, Paths) {
        let d = std::env::temp_dir().join(format!("homeport-actions-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = Paths::at(d.join("c"), d.join("s"));
        std::fs::create_dir_all(&p.config).unwrap();
        (Tmp(d), p)
    }

    #[test]
    fn no_file_means_no_actions() {
        let (_d, p) = paths("none");
        assert!(load(&p).unwrap().is_empty());
    }

    #[test]
    fn keeps_good_entries_only() {
        let (_d, p) = paths("good");
        std::fs::write(
            p.actions(),
            r#"[
              {"id":"ai-mode","label":"AI mode","command":"/bin/true","done":"AI mode is on"},
              {"id":"ai-mode","label":"Twice","command":"/bin/true"},
              {"id":"Bad Id","label":"x","command":"/bin/true"},
              {"id":"rel","label":"Relative","command":"true"},
              {"id":"empty","label":"  ","command":"/bin/true"},
              {"id":"game-mode","label":"Game mode","command":"/bin/true"}
            ]"#,
        )
        .unwrap();
        let got: Vec<String> = load(&p).unwrap().into_iter().map(|a| a.id).collect();
        assert_eq!(got, ["ai-mode", "game-mode"]);
    }

    #[test]
    fn modes_report_whether_they_are_on() {
        let (_d, p) = paths("modes");
        let flag = p.config.join("flag");
        std::fs::write(
            p.actions(),
            format!(
                r#"[
                  {{"id":"ai","label":"AI","command":"/bin/true","active_unless":"{f}"}},
                  {{"id":"game","label":"Game","command":"/bin/true","active_if":"{f}"}},
                  {{"id":"plain","label":"Plain","command":"/bin/true"}},
                  {{"id":"rel","label":"Rel","command":"/bin/true","active_if":"flag"}}
                ]"#,
                f = flag.display()
            ),
        )
        .unwrap();
        let states = |p: &Paths| -> Vec<(String, Option<bool>)> {
            load(p).unwrap().iter().map(|a| (a.id.clone(), a.view().active)).collect()
        };
        let s = |id: &str, a| (id.to_string(), a);
        assert_eq!(states(&p), [s("ai", Some(true)), s("game", Some(false)), s("plain", None)]);
        std::fs::write(&flag, "").unwrap();
        assert_eq!(states(&p), [s("ai", Some(false)), s("game", Some(true)), s("plain", None)]);
    }

    #[test]
    fn broken_file_is_an_error() {
        let (_d, p) = paths("broken");
        std::fs::write(p.actions(), "not json").unwrap();
        assert!(load(&p).is_err());
    }

    #[test]
    fn at_most_eight() {
        let (_d, p) = paths("eight");
        let list: Vec<String> = (0..12)
            .map(|i| format!(r#"{{"id":"a{i}","label":"A{i}","command":"/bin/true"}}"#))
            .collect();
        std::fs::write(p.actions(), format!("[{}]", list.join(","))).unwrap();
        assert_eq!(load(&p).unwrap().len(), MAX_ACTIONS);
    }
}
