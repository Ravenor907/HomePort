//! The wake helper on the PC, for tests without a TV.
//!   wakehelper <dir> [secs]   start, print the pairing code, run, print the screen's data
use std::time::Duration;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::path::PathBuf::from(args.first().map(String::as_str).unwrap_or("wakehelper-data"));
    let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let h = homeport_phone_core::helper::Helper::start(&dir, "Test TV", "test")?;
    // BROADCASTS=a,b: the home network's broadcast addresses (the app reads them from Android).
    if let Ok(b) = std::env::var("BROADCASTS") {
        h.set_broadcasts(homeport_phone_core::wol::parse_ipv4_list(&b));
    }
    println!("helper id: {}", h.id());
    let (qr, short) = h.pairing_code();
    println!("pairing code: {qr}\nshort code: {short}");
    let mut seen = 0;
    for _ in 0..secs * 2 {
        std::thread::sleep(Duration::from_millis(500));
        if h.changes() != seen {
            seen = h.changes();
            println!("--- screen data:\n{}", h.snapshot().trim_end());
        }
    }
    Ok(())
}
