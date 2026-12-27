//! PC stand-in for the phone, for end-to-end tests.
//!   testclient pair <code>       pair, saving a key in ./testclient.key
//!   testclient stream <pc-id> N  connect, receive N seconds of video, send some input
//!   testclient send <pc-id> <file>...  send files the Share-menu way (no session)
//!   testclient keys <pc-id> 29+110 30 ...      press keys (Linux key codes, + holds them together), one per half second;
//!                                              click@X,Y and double@X,Y (0-1 across the picture) use the mouse;
//!                                              drag@X,Y,DX,DY,MS clicks, waits MS, then presses and drags (MS 0: no click first)
//!   testclient listen <pc-id> <secs>           a session that fetches files itself: prints what the PC says about files
//!   testclient listen-old <pc-id> <secs> [cancel]  the same as a phone before 0.21 (files come over the session; cancel: stop the first one)
//!   testclient pick <pc-id>                    a session that asks for the PC's file picker
//!   testclient fetch <pc-id> <dir> [cancel|one]  fetch the files waiting on the PC (cancel: stop the first one mid-way; one: leave after the first)
//!   testclient upload <pc-id> <file> [cancel]  send a file without a session (cancel: stop it mid-way)
//!   testclient upload-two <pc-id> <file> <file>  send two files and cancel the second while it waits its turn
//!   testclient helper-status <helper-id>       a wake helper's status and log
//!   testclient wake <helper-id> <pc-name> <mac,mac>  ask a wake helper to wake a PC
//!   testclient wake-local <mac,mac> [bcast,bcast]   send wake packets from here
//!   testclient reachable <pc-id> [secs]        wait until the PC answers
use homeport_phone_core::{Client, ConnectOptions, Event};
use homeport_proto::{Codec, InputEvent};
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let key_path = "testclient.key";
    let key: [u8; 32] = match std::fs::read(key_path) {
        Ok(b) => b.try_into().unwrap(),
        Err(_) => {
            let k = homeport_phone_core::generate_key();
            std::fs::write(key_path, k)?;
            k
        }
    };
    let c = Client::new(key)?;
    println!("my id: {}", c.id());
    // HOMEPORT_PC=<pc-id>@<ip:port> skips the online address lookup (offline tests).
    if let Some((id, addr)) = std::env::var("HOMEPORT_PC").ok().as_deref().and_then(|v| v.split_once('@')) {
        c.add_pc_address(id, addr.parse()?)?;
    }
    match args.first().map(String::as_str) {
        Some("pair") => {
            let p = c.pair(&args[1], "Test client")?;
            println!("paired with {} ({}){}", p.name, p.id, if p.helper { " [wake helper]" } else { "" });
        }
        Some("keys") => {
            let s = c.connect(
                &args[1],
                ConnectOptions {
                    device_name: "Test client".into(),
                    max_width: 1280,
                    max_height: 720,
                    bitrate_kbps: 2000,
                    fps: 30,
                    codecs: vec![Codec::H264],
                    cache_dir: std::env::temp_dir().join("homeport-testclient"),
                    draws_cursor: true,
                    audio: false,
                    mute_pc: false,
                    fetches_files: false,
                },
            )?;
            std::thread::sleep(Duration::from_secs(2));
            for combo in &args[2..] {
                if let Some((what, at)) = combo.split_once('@') {
                    let v: Vec<f32> = at.split(',').map(|v| v.parse()).collect::<Result<_, _>>()?;
                    if what == "drag" {
                        let left = |pressed| s.input(InputEvent::Button { code: homeport_proto::button::LEFT, pressed });
                        s.input(InputEvent::PointerTo { x: v[0], y: v[1] });
                        std::thread::sleep(Duration::from_millis(600));
                        if v[4] > 0.0 {
                            left(true);
                            left(false);
                            std::thread::sleep(Duration::from_millis(v[4] as u64));
                        }
                        left(true);
                        for i in 1..=30 {
                            let k = i as f32 / 30.0;
                            s.input(InputEvent::PointerTo { x: v[0] + v[2] * k, y: v[1] + v[3] * k });
                            std::thread::sleep(Duration::from_millis(15));
                        }
                        left(false);
                        std::thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                    let (x, y) = (v[0], v[1]);
                    s.input(InputEvent::PointerTo { x, y });
                    std::thread::sleep(Duration::from_millis(200));
                    for _ in 0..if what == "double" { 2 } else { 1 } {
                        s.input(InputEvent::Button { code: homeport_proto::button::LEFT, pressed: true });
                        s.input(InputEvent::Button { code: homeport_proto::button::LEFT, pressed: false });
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    std::thread::sleep(Duration::from_millis(400));
                    continue;
                }
                let codes: Vec<u32> = combo.split('+').map(|v| v.parse()).collect::<Result<_, _>>()?;
                codes.iter().for_each(|&code| s.input(InputEvent::Key { code, pressed: true }));
                codes.iter().rev().for_each(|&code| s.input(InputEvent::Key { code, pressed: false }));
                std::thread::sleep(Duration::from_millis(500));
            }
            s.disconnect();
        }
        Some(what @ ("listen" | "listen-old" | "pick")) => {
            let dir = std::env::temp_dir().join("homeport-testclient");
            let s = c.connect(&args[1], files_session(dir, what != "listen-old"))?;
            if what == "pick" {
                std::thread::sleep(Duration::from_secs(1)); // the PC says what it can do first
                s.pick_files();
            }
            let secs = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(8);
            let mut cancel = args.get(3).is_some_and(|a| a == "cancel");
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(secs) {
                match s.next_event(Duration::from_millis(200)) {
                    Some(Event::Transfer { id, name, done, .. }) if cancel && done > 0 => {
                        println!("moving {name}");
                        s.cancel(id);
                        cancel = false;
                    }
                    Some(Event::FilesWaiting { count }) => println!("waiting {count}"),
                    Some(Event::TransferDone { name, ok, detail, .. }) => println!("session file {name} ok={ok} {detail}"),
                    Some(Event::Closed(r, _)) => {
                        println!("closed: {r}");
                        break;
                    }
                    _ => {}
                }
            }
            s.disconnect();
        }
        Some(what @ ("fetch" | "upload")) => {
            let cancel = args.get(3).is_some_and(|a| a == "cancel");
            let dir = std::path::PathBuf::from(&args[2]);
            let s = if what == "fetch" {
                c.fetch_files(&args[1], dir.join("incoming"))?
            } else {
                let s = c.connect_files(&args[1])?;
                let name = dir.file_name().unwrap().to_string_lossy().into_owned();
                s.send_file(std::fs::File::open(&dir)?, &name, 0);
                s
            };
            let mut cancelled = false;
            loop {
                match s.next_event(Duration::from_secs(60)) {
                    Some(Event::Transfer { id, name, done, total, .. }) => {
                        if done > 0 && done < total {
                            if !cancelled {
                                println!("moving {name}");
                            }
                            if cancel && !cancelled {
                                s.cancel(id);
                            }
                            cancelled = true;
                        }
                    }
                    Some(Event::TransferDone { name, ok, detail, .. }) => {
                        if ok && what == "fetch" {
                            std::fs::rename(&detail, dir.join(&name))?;
                        }
                        println!("{} {name}: {detail}", if ok { "done" } else { "failed" });
                        if what == "upload" || args.get(3).is_some_and(|a| a == "one") {
                            break;
                        }
                    }
                    Some(Event::Closed(r, _)) => {
                        println!("closed: {r}");
                        break;
                    }
                    Some(_) => {}
                    None => {
                        println!("nothing for 60 s");
                        break;
                    }
                }
            }
            s.disconnect();
        }
        Some("upload-two") => {
            let s = c.connect_files(&args[1])?;
            let mut ids = vec![];
            for f in &args[2..4] {
                let name = std::path::Path::new(f).file_name().unwrap().to_string_lossy().into_owned();
                ids.push(s.send_file(std::fs::File::open(f)?, &name, 0));
            }
            std::thread::sleep(Duration::from_secs(1));
            s.cancel(ids[1]);
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(5) {
                if let Some(Event::TransferDone { name, ok, detail, .. }) = s.next_event(Duration::from_millis(200)) {
                    println!("{} {name}: {detail} after {} ms", if ok { "done" } else { "failed" }, t.elapsed().as_millis());
                }
            }
            s.disconnect();
        }
        Some("helper-status") => {
            let s = c.helper_status(&args[1])?;
            println!("{} (version {}), up {} s, {} wakes", s.name, s.version, s.up_secs, s.wakes);
            for (t, text) in s.log {
                println!("  {t}  {text}");
            }
        }
        Some("wake") => {
            let macs = homeport_phone_core::wol::parse_mac_list(&args[3]);
            let t = Instant::now();
            let name = c.wake_via(&args[1], &args[2], &macs)?;
            println!("{name} sent the wake signal ({} ms)", t.elapsed().as_millis());
        }
        Some("actions") => {
            for a in c.pc_actions(&args[1])? {
                println!("{}\t{}\t{:?}", a.id, a.label, a.active);
            }
        }
        Some("run-action") => {
            let t = Instant::now();
            let text = c.run_pc_action(&args[1], &args[2])?;
            println!("{text} ({} ms)", t.elapsed().as_millis());
        }
        Some("wake-local") => {
            let macs = homeport_phone_core::wol::parse_mac_list(&args[1]);
            let b = homeport_phone_core::wol::parse_ipv4_list(args.get(2).map(String::as_str).unwrap_or(""));
            println!("sent {} packets", homeport_phone_core::wol::send_wake(&macs, &b)?);
        }
        Some("reachable") => {
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let t = Instant::now();
            while t.elapsed().as_secs() < secs {
                let try_start = Instant::now();
                if c.reachable(&args[1], Duration::from_secs(4)) {
                    println!("reachable after {} ms", t.elapsed().as_millis());
                    return Ok(());
                }
                std::thread::sleep(Duration::from_secs(1).saturating_sub(try_start.elapsed()));
            }
            println!("not reachable within {secs} s");
        }
        Some("stream") => {
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let size: (u32, u32) = std::env::var("SIZE")
                .ok()
                .and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
                .unwrap_or((1280, 720));
            let start = Instant::now();
            let s = c.connect(
                &args[1],
                ConnectOptions {
                    device_name: "Test client".into(),
                    // SIZE=WxH: the largest picture asked for (default 1280x720).
                    max_width: size.0,
                    max_height: size.1,
                    bitrate_kbps: 8000,
                    fps: 60,
                    // CODEC=h264: as a phone without HEVC.
                    codecs: if std::env::var("CODEC").as_deref() == Ok("h264") { vec![Codec::H264] } else { vec![Codec::Hevc, Codec::H264] },
                    cache_dir: std::env::temp_dir().join("homeport-testclient"),
                    // EMBED=1: act like a phone before 0.4 (the pointer stays in the picture).
                    draws_cursor: std::env::var_os("EMBED").is_none(),
                    // NO_AUDIO=1: don't ask for the PC's sound.
                    audio: std::env::var_os("NO_AUDIO").is_none(),
                    // MUTE=1: mute the PC's speakers meanwhile.
                    mute_pc: std::env::var_os("MUTE").is_some(),
                    fetches_files: false,
                },
            )?;
            println!("connected after {} ms", start.elapsed().as_millis());
            // Count the sound on its own thread, as the app does.
            let s = std::sync::Arc::new(s);
            let audio_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let audio_counter = {
                let (s, done) = (s.clone(), audio_done.clone());
                std::thread::spawn(move || {
                    let (mut n, mut bytes) = (0u64, 0usize);
                    while !done.load(std::sync::atomic::Ordering::Relaxed) {
                        if let Some(p) = s.next_audio(Duration::from_millis(50)) {
                            n += 1;
                            bytes += p.len();
                        }
                    }
                    (n, bytes)
                })
            };
            let (mut frames, mut keys, mut bytes, mut cursors) = (0, 0, 0usize, 0u32);
            // QUIET=1: only moves the pointer (in a small circle), no clicks or typing.
            let quiet = std::env::var_os("QUIET").is_some();
            let mut last_visible = true;
            // STRESS=1: also change the quality and ask for full pictures every 0.7 s.
            let stress = std::env::var_os("STRESS").is_some();
            let (mut last_frame, mut worst_gap, mut restarts, mut next_poke) = (None::<Instant>, Duration::ZERO, 0u32, 1u32);
            let t0 = Instant::now();
            let mut sent_input = false;
            let mut dump = std::env::var("DUMP").ok().map(|p| std::fs::File::create(p).unwrap());
            while t0.elapsed() < Duration::from_secs(secs) {
                match s.next_event(Duration::from_millis(200)) {
                    Some(Event::Frame { keyframe, data, .. }) => {
                        if let Some(f) = dump.as_mut() {
                            use std::io::Write;
                            f.write_all(&data).unwrap();
                        }
                        if frames == 0 {
                            println!("first frame after {} ms", start.elapsed().as_millis());
                        }
                        if let Some(l) = last_frame {
                            worst_gap = worst_gap.max(l.elapsed());
                        }
                        last_frame = Some(Instant::now());
                        frames += 1;
                        keys += keyframe as u32;
                        bytes += data.len();
                    }
                    Some(Event::Closed(r, _lost)) => {
                        println!("closed: {r}");
                        break;
                    }
                    Some(Event::Cursor { x, y, visible }) => {
                        if cursors == 0 {
                            println!("first pointer position: {x:.3}, {y:.3} visible={visible}");
                        }
                        cursors += 1;
                        if visible != last_visible {
                            println!("pointer visible={visible} after {cursors} updates");
                            last_visible = visible;
                        }
                    }
                    Some(Event::CursorShape { width, height, hot_x, hot_y, screen_width, screen_height, rgba }) => {
                        let opaque = rgba.chunks(4).filter(|p| p[3] > 0).count();
                        println!("pointer shape {width}x{height}, tip {hot_x},{hot_y}, screen {screen_width}x{screen_height}, {opaque} visible pixels");
                    }
                    Some(Event::Latency { .. }) => {}
                    Some(Event::TextFocus { active }) => println!("text focus: {active} (at {} ms)", t0.elapsed().as_millis()),
                    Some(e) => println!("event: {e:?}"),
                    None => {}
                }
                if stress && t0.elapsed() > Duration::from_millis(700 * next_poke as u64) && t0.elapsed() + Duration::from_secs(2) < Duration::from_secs(secs) {
                    next_poke += 1;
                    restarts += 1;
                    if next_poke % 2 == 0 {
                        let (kbps, fps) = [(3000, 30), (20000, 60), (8000, 120), (500, 10)][next_poke as usize / 2 % 4];
                        s.send(homeport_proto::ClientMsg::SetQuality { bitrate_kbps: kbps, fps });
                    } else {
                        s.send(homeport_proto::ClientMsg::RequestKeyframe);
                    }
                }
                // NO_INPUT=1: send no input at all (safe against a real screen).
                if std::env::var_os("NO_INPUT").is_some() {
                } else if quiet {
                    let t = t0.elapsed().as_secs_f32();
                    if t > 1.0 && t < secs as f32 - 1.0 {
                        s.input(InputEvent::PointerTo { x: 0.5 + 0.05 * (t * 3.0).cos(), y: 0.5 + 0.05 * (t * 3.0).sin() });
                    }
                } else if !sent_input && t0.elapsed() > Duration::from_secs(1) {
                    s.input(InputEvent::PointerMove { dx: 5.0, dy: 3.0 });
                    s.input(InputEvent::Button { code: homeport_proto::button::LEFT, pressed: true });
                    s.input(InputEvent::Button { code: homeport_proto::button::LEFT, pressed: false });
                    s.input(InputEvent::Text { text: "hi".into() });
                    s.clipboard("copied on the test client".into());
                    // SEND=<file> also sends a file during the session.
                    if let Ok(f) = std::env::var("SEND") {
                        s.send_file(std::fs::File::open(&f)?, &f, 0);
                    }
                    sent_input = true;
                }
            }
            println!("{frames} frames, {keys} full pictures, {cursors} pointer updates, {:.1} Mbit/s", bytes as f64 * 8.0 / secs as f64 / 1e6);
            println!("longest wait between frames: {} ms, video restarts asked: {restarts}", worst_gap.as_millis());
            audio_done.store(true, std::sync::atomic::Ordering::Relaxed);
            let (n, bytes) = audio_counter.join().unwrap();
            println!("{n} audio packets, {bytes} bytes");
            match std::sync::Arc::try_unwrap(s) {
                Ok(s) => s.disconnect(),
                Err(_) => println!("session still in use"),
            }
        }
        Some("send") => {
            let s = c.connect_files(&args[1])?;
            let files = &args[2..];
            for f in files {
                s.send_file(std::fs::File::open(f)?, f, 0);
            }
            let mut left = files.len();
            while left > 0 {
                match s.next_event(Duration::from_secs(30)) {
                    Some(Event::TransferDone { name, ok, detail, .. }) => {
                        println!("{name}: {} {detail}", if ok { "saved as" } else { "failed:" });
                        left -= 1;
                    }
                    Some(Event::Transfer { .. }) => {}
                    other => {
                        println!("stopped: {other:?}");
                        break;
                    }
                }
            }
            s.disconnect();
        }
        _ => println!("usage: testclient pair <code> | stream <pc-id> [seconds] | send <pc-id> <file>... | actions <pc-id> | run-action <pc-id> <id>"),
    }
    Ok(())
}

/// A small, quiet session for the file commands.
fn files_session(cache_dir: std::path::PathBuf, fetches_files: bool) -> ConnectOptions {
    ConnectOptions {
        device_name: "Test client".into(),
        max_width: 1280,
        max_height: 720,
        bitrate_kbps: 2000,
        fps: 30,
        codecs: vec![Codec::H264],
        cache_dir,
        draws_cursor: true,
        audio: false,
        mute_pc: false,
        fetches_files,
    }
}
