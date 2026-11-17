//! Waking this PC from far away: the phone learns this PC's network cards
//! (sent in each session), and after sleep the network connection is renewed
//! at once so the phone can reach the PC within seconds of it waking.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// The network cards that can wake this PC (Wake-on-LAN): physical Ethernet
/// cards, wired before wireless (Wi-Fi cards rarely wake a PC). Read from
/// /sys, which the Flatpak can see too.
pub fn macs() -> Vec<[u8; 6]> {
    macs_in(Path::new("/sys/class/net"))
}

fn macs_in(root: &Path) -> Vec<[u8; 6]> {
    let Ok(dir) = std::fs::read_dir(root) else { return vec![] };
    let mut cards: Vec<(bool, String, [u8; 6])> = dir
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            // Only real cards have a device; virtual ones (bridges, VPNs, docker) don't.
            if !p.join("device").exists() {
                return None;
            }
            // 1 = Ethernet-style addresses.
            if std::fs::read_to_string(p.join("type")).ok()?.trim() != "1" {
                return None;
            }
            let mac = homeport_proto::parse_mac(&std::fs::read_to_string(p.join("address")).ok()?)?;
            if !homeport_proto::wakeable_mac(&mac) {
                return None;
            }
            let wireless = p.join("wireless").exists() || p.join("phy80211").exists();
            // Wi-Fi cards often use a made-up address (the "locally administered"
            // bit), which no wake packet can match.
            if wireless && mac[0] & 2 != 0 {
                return None;
            }
            Some((wireless, e.file_name().to_string_lossy().into_owned(), mac))
        })
        .collect();
    cards.sort();
    cards.dedup_by_key(|c| c.2);
    cards.into_iter().take(homeport_proto::MAX_WAKE_MACS).map(|c| c.2).collect()
}

/// Calls `woke` whenever this PC comes back from sleep. The steady clock stops
/// during sleep while the wall clock keeps going, so a gap between them that
/// grows means the PC slept.
pub async fn watch_sleep<F: FnMut(Duration)>(mut woke: F) {
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    let mut last = (Instant::now(), SystemTime::now());
    loop {
        tick.tick().await;
        let now = (Instant::now(), SystemTime::now());
        let steady = now.0 - last.0;
        let wall = now.1.duration_since(last.1).unwrap_or_default();
        if wall > steady + Duration::from_secs(5) {
            woke(wall - steady);
        }
        last = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(root: &Path, name: &str, mac: &str, ty: &str, physical: bool, wireless: bool) {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("address"), format!("{mac}\n")).unwrap();
        std::fs::write(d.join("type"), format!("{ty}\n")).unwrap();
        if physical {
            std::fs::create_dir_all(d.join("device")).unwrap();
        }
        if wireless {
            std::fs::create_dir_all(d.join("wireless")).unwrap();
        }
    }

    #[test]
    fn finds_wired_cards_first() {
        let root = std::env::temp_dir().join(format!("homeport-wake-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        card(&root, "wlan0", "a8:aa:aa:aa:aa:01", "1", true, true);
        card(&root, "wlan1", "1e:ec:d9:7b:06:92", "1", true, true);
        card(&root, "enp8s0", "34:5a:60:7c:ca:2e", "1", true, false);
        card(&root, "lo", "00:00:00:00:00:00", "772", false, false);
        card(&root, "docker0", "02:42:00:00:00:01", "1", false, false);
        card(&root, "wg0", "", "65534", false, false);
        let m = macs_in(&root);
        assert_eq!(m, vec![[0x34, 0x5a, 0x60, 0x7c, 0xca, 0x2e], [0xa8, 0xaa, 0xaa, 0xaa, 0xaa, 0x01]]);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(macs_in(&root).is_empty());
    }
}
