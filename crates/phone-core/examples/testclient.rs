//! PC stand-in for the phone, for end-to-end tests.
//!   testclient pair <code>       pair, saving a key in ./testclient.key
//!   testclient stream <pc-id> N  connect, receive N seconds of video, send some input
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
                },
            )?;
            println!("connected after {} ms", start.elapsed().as_millis());
            let (mut frames, mut keys, mut bytes) = (0, 0, 0usize);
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
                    Some(e) => println!("event: {e:?}"),
                    None => {}
                }
                if !sent_input && t0.elapsed() > Duration::from_secs(1) {
                    s.input(InputEvent::PointerMove { dx: 5.0, dy: 3.0 });
                    s.input(InputEvent::Button { code: homeport_proto::button::LEFT, pressed: true });
                    s.input(InputEvent::Button { code: homeport_proto::button::LEFT, pressed: false });
                    s.input(InputEvent::Text { text: "hi".into() });
                    sent_input = true;
                }
            }
            println!("{frames} frames, {keys} full pictures, {:.1} Mbit/s", bytes as f64 * 8.0 / secs as f64 / 1e6);
            s.disconnect();
        }
        _ => println!("usage: testclient pair <code> | testclient stream <pc-id> [seconds]"),
    }
    Ok(())
}
