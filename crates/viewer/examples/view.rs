//! The viewer without a window, for tests.
//!   view find                       list Homeport PCs on the network
//!   view pair <pc-id> <short-code>  pair with one
//!   view watch <pc-id> [secs]       connect, decode the video, play the sound, print what arrived
//! VIEWER_DIR sets where the viewer keeps its key (default ./viewer-data).
use homeport_viewer::{Remote, Status};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::env::var("VIEWER_DIR").unwrap_or_else(|_| "viewer-data".into());
    match args.first().map(String::as_str) {
        Some("find") => {
            for (id, name) in Remote::discover() {
                println!("{name}\t{id}");
            }
        }
        Some("pair") => {
            let r = Remote::open(dir.as_ref())?;
            println!("paired with {}", r.pair(&args[1], &args[2], "Test viewer")?);
        }
        Some("watch") => {
            let r = Remote::open(dir.as_ref())?;
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let wakes = Arc::new(AtomicU32::new(0));
            let w = wakes.clone();
            let t = Instant::now();
            let v = r.connect(&args[1], "Test viewer", (1280, 720), Arc::new(move || {
                w.fetch_add(1, Ordering::Relaxed);
            }))?;
            println!("connected after {} ms", t.elapsed().as_millis());
            let (mut frames, mut first) = (0u32, None);
            let mut size = (0, 0);
            while t.elapsed() < Duration::from_secs(secs) {
                if let Some(f) = v.take_frame() {
                    frames += 1;
                    size = (f.width, f.height);
                    first.get_or_insert(t.elapsed());
                    assert_eq!(f.rgba.len(), f.width as usize * f.height as usize * 4);
                }
                if let Status::Ended { reason } = v.status() {
                    println!("ended: {reason}");
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            println!(
                "{frames} pictures shown ({}x{}), first after {} ms, status {:?}, delay {:?} ms",
                size.0,
                size.1,
                first.map(|d| d.as_millis()).unwrap_or(0),
                v.status(),
                v.rtt_ms()
            );
        }
        _ => println!("view find | pair <pc-id> <code> | watch <pc-id> [secs]"),
    }
    Ok(())
}
