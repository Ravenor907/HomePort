//! PC stand-in for the phone, for end-to-end tests.
//!   testclient pair <code>       pair, saving a key in ./testclient.key
//!   testclient stream <pc-id> N  connect, receive N seconds of video, send some input
//!   testclient send <pc-id> <file>...  send files the Share-menu way (no session)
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
            let (id, name) = c.pair(&args[1], "Test client")?;
            println!("paired with {name} ({id})");
        }
        Some("stream") => {
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            let start = Instant::now();
            let s = c.connect(
                &args[1],
                ConnectOptions {
                    device_name: "Test client".into(),
                    max_width: 1280,
                    max_height: 720,
                    bitrate_kbps: 8000,
                    fps: 60,
                    codecs: vec![Codec::Hevc, Codec::H264],
                    cache_dir: std::env::temp_dir().join("homeport-testclient"),
                    // EMBED=1: act like a phone before 0.4 (the pointer stays in the picture).
                    draws_cursor: std::env::var_os("EMBED").is_none(),
                },
            )?;
            println!("connected after {} ms", start.elapsed().as_millis());
            let (mut frames, mut keys, mut bytes, mut cursors) = (0, 0, 0usize, 0u32);
            // QUIET=1: only moves the pointer (in a small circle), no clicks or typing.
            let quiet = std::env::var_os("QUIET").is_some();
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
                        frames += 1;
                        keys += keyframe as u32;
                        bytes += data.len();
                    }
                    Some(Event::Closed(r)) => {
                        println!("closed: {r}");
                        break;
                    }
                    Some(Event::Cursor { x, y, visible }) => {
                        if cursors == 0 {
                            println!("first pointer position: {x:.3}, {y:.3} visible={visible}");
                        }
                        cursors += 1;
                    }
                    Some(Event::CursorShape { width, height, hot_x, hot_y, screen_width, screen_height, rgba }) => {
                        let opaque = rgba.chunks(4).filter(|p| p[3] > 0).count();
                        println!("pointer shape {width}x{height}, tip {hot_x},{hot_y}, screen {screen_width}x{screen_height}, {opaque} visible pixels");
                    }
                    Some(e) => println!("event: {e:?}"),
                    None => {}
                }
                if quiet {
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
            s.disconnect();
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
        _ => println!("usage: testclient pair <code> | stream <pc-id> [seconds] | send <pc-id> <file>..."),
    }
    Ok(())
}
