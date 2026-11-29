//! The viewer without a window, for tests.
//!   view find                       list Homeport PCs on the network
//!   view pair <pc-id> <short-code>  pair with one
//!   view watch <pc-id> [secs]       connect, decode the video, play the sound, print what arrived
//!   view delay <pc-id> [moves]    how late the picture is after a pointer move (VIEW_MAX=1920x1080)
//!   view find-all                   also list wake helpers that show a pairing code
//!   view pair-helper <id> <code>    pair with a wake helper
//!   view wake <pc-id>               wake a paired PC (this network and wake helpers)
//! VIEWER_DIR sets where the viewer keeps its key (default ./viewer-data).
//! VIEWER_NAME sets the name the other side lists this viewer under (default "Test viewer").
//! With watch: SHORTCUT=<number> presses that shortcut after 2 s, SCREEN=<n>
//! shows screen n; POINTER="x,y;x,y" puts the pointer at each place (0 to 1), POINTER_MS apart;
//! this device's controllers go to the PC (NO_PADS=1: not).
use homeport_viewer::{Remote, Status};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::env::var("VIEWER_DIR").unwrap_or_else(|_| "viewer-data".into());
    let me = std::env::var("VIEWER_NAME").unwrap_or_else(|_| "Test viewer".into());
    match args.first().map(String::as_str) {
        Some("find") => {
            for (id, name) in Remote::discover() {
                println!("{name}\t{id}");
            }
        }
        Some("pair") => {
            let r = Remote::open(dir.as_ref())?;
            println!("paired with {}", r.pair(&args[1], &args[2], &me)?);
        }
        Some("watch") => {
            let r = Remote::open(dir.as_ref())?;
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let wakes = Arc::new(AtomicU32::new(0));
            let w = wakes.clone();
            let t = Instant::now();
            let v = r.connect(&args[1], &me, (1280, 720), Arc::new(move || {
                w.fetch_add(1, Ordering::Relaxed);
            }))?;
            println!("connected after {} ms", t.elapsed().as_millis());
            if std::env::var_os("NO_PADS").is_some() {
                v.set_controllers(false);
            }
            let (mut frames, mut first) = (0u32, None);
            let mut size = (0, 0);
            let (mut said_features, mut said_screens, mut pressed) = (false, None, false);
            let mut pads = 0;
            while t.elapsed() < Duration::from_secs(secs) {
                if let Some(f) = v.features()
                    && !said_features
                {
                    println!("features: {f:?}");
                    said_features = true;
                }
                if let Some(s) = v.screens()
                    && said_screens.as_ref() != Some(&s)
                {
                    println!("screens: {s:?}");
                    said_screens = Some(s);
                }
                if let Some(m) = v.take_wake_info() {
                    println!("wake info: {}", m.iter().map(homeport_proto::mac_to_string).collect::<Vec<_>>().join(","));
                    let _ = r.set_macs(&args[1], m);
                }
                if v.controllers_active() != pads {
                    pads = v.controllers_active();
                    println!("controllers in use: {pads}");
                }
                if !pressed && t.elapsed() > Duration::from_secs(2) {
                    pressed = true;
                    if let Some(n) = std::env::var("SHORTCUT").ok().and_then(|n| n.parse().ok()).and_then(homeport_proto::Shortcut::from_number) {
                        println!("pressing {n:?}");
                        v.shortcut(n);
                    }
                    if let Some(n) = std::env::var("SCREEN").ok().and_then(|n| n.parse().ok()) {
                        println!("showing screen {n}");
                        v.choose_screen(n);
                    }
                    // POINTER="0.25,0.5;0.9,0.9": puts the PC's pointer at each place (0 to 1 across and down),
                    // POINTER_MS apart (default 1500), so a check can read where it really went.
                    if let Ok(list) = std::env::var("POINTER") {
                        let gap = std::env::var("POINTER_MS").ok().and_then(|n| n.parse().ok()).unwrap_or(1500);
                        for spot in list.split(';') {
                            let mut xy = spot.split(',').filter_map(|n| n.trim().parse::<f32>().ok());
                            if let (Some(x), Some(y)) = (xy.next(), xy.next()) {
                                v.input(homeport_proto::InputEvent::PointerTo { x, y });
                                println!("pointer to {x} {y} after {} ms", t.elapsed().as_millis());
                                std::thread::sleep(Duration::from_millis(gap));
                            }
                        }
                    }
                }
                if let Some(f) = v.take_frame() {
                    frames += 1;
                    size = (f.width, f.height);
                    first.get_or_insert(t.elapsed());
                    assert_eq!(f.pixels.len(), f.width as usize * f.height as usize);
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
        Some("delay") => {
            // How late the picture is: moves the PC's pointer between places whose look changes under it
            // (POINTER, default two desktop icons at the top left) and times how long it takes until a
            // changed picture has arrived and is decoded. Takes over the connection; no clicks.
            let r = Remote::open(dir.as_ref())?;
            let n: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(20);
            let max = std::env::var("VIEW_MAX")
                .ok()
                .and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
                .unwrap_or((1920, 1080));
            let spots: Vec<(f32, f32)> = std::env::var("POINTER")
                .unwrap_or_else(|_| "0.03,0.05;0.0875,0.05".into())
                .split(';')
                .filter_map(|s| s.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))))
                .collect();
            anyhow::ensure!(!spots.is_empty(), "POINTER has no places");
            let v = r.connect(&args[1], &me, max, Arc::new(|| {}))?;
            v.set_controllers(false);
            let mut last: Option<Vec<u32>> = None;
            let mut size = (0, 0);
            let settle = |v: &homeport_viewer::Viewer, last: &mut Option<Vec<u32>>, size: &mut (u32, u32), ms: u64| {
                let t = Instant::now();
                let mut seen = 0u32;
                while t.elapsed() < Duration::from_millis(ms) {
                    if let Some(f) = v.take_frame() {
                        *size = (f.width, f.height);
                        *last = Some(f.pixels);
                        seen += 1;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                seen
            };
            settle(&v, &mut last, &mut size, 3000);
            anyhow::ensure!(last.is_some(), "no picture arrived in 3 s (status {:?})", v.status());
            let quiet = settle(&v, &mut last, &mut size, 1000);
            println!("picture {}x{}; with nothing moving, {quiet} new pictures arrived in 1 s", size.0, size.1);
            let mut times = Vec::new();
            for i in 0..n {
                let (x, y) = spots[i % spots.len()];
                let t0 = Instant::now();
                v.input(homeport_proto::InputEvent::PointerTo { x, y });
                let mut got = None;
                while t0.elapsed() < Duration::from_secs(2) && got.is_none() {
                    if let Some(f) = v.take_frame() {
                        if last.as_deref() != Some(&f.pixels[..]) {
                            got = Some(t0.elapsed().as_millis() as u64);
                        }
                        last = Some(f.pixels);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                match got {
                    Some(ms) => {
                        println!("move {} to {x},{y}: the picture changed after {ms} ms (network delay {:?} ms)", i + 1, v.rtt_ms());
                        times.push(ms);
                    }
                    None => println!("move {} to {x},{y}: no change in the picture within 2 s", i + 1),
                }
                settle(&v, &mut last, &mut size, 700);
            }
            times.sort_unstable();
            if times.is_empty() {
                println!("delay: nothing measured (the picture never changed; are the places on something that lights up?)");
            } else {
                println!(
                    "delay from a pointer move to the changed picture: middle {} ms, best {} ms, worst {} ms ({} of {n} moves seen)",
                    times[times.len() / 2],
                    times[0],
                    times[times.len() - 1],
                    times.len()
                );
            }
        }
        Some("find-all") => {
            for (id, name, helper) in Remote::discover_all() {
                println!("{}{name}\t{id}", if helper { "wake helper: " } else { "" });
            }
        }
        Some("pair-helper") => {
            let r = Remote::open(dir.as_ref())?;
            println!("paired with {}", r.pair_helper(&args[1], &args[2], &me)?);
        }
        Some("wake") => {
            let r = Remote::open(dir.as_ref())?;
            let pc = r.pcs().into_iter().find(|p| p.id == args[1]).ok_or_else(|| anyhow::anyhow!("not paired"))?;
            println!("{}", r.wake(&pc)?);
        }
        _ => println!("view find | find-all | pair <pc-id> <code> | pair-helper <id> <code> | watch <pc-id> [secs] | wake <pc-id>"),
    }
    Ok(())
}
