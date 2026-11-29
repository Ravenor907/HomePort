//! How late a change on a still screen reaches the other PC's picture: the PC
//! side's writer, compressor and reader and the viewer's decoder, all the real
//! code, in one process (no screen, no network). Run: tools/pc-still-delay.sh
//! `FIX=0` switches the still screen fix off (as it was before: no repeats, no
//! end markers, decoding on the processor).

#[allow(dead_code)]
#[path = "../src/capture.rs"]
mod capture;
#[allow(dead_code)]
#[path = "../src/video.rs"]
mod video;
#[allow(dead_code)]
#[path = "../../viewer/src/video.rs"]
mod viewer;

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const W: u32 = 1920;
const H: u32 = 1080;
const FPS: u32 = 60;
const CHANGES: usize = 5;
const LIMIT_MS: u128 = 150;

/// A desktop-like picture with a bright or dark box in the middle.
fn picture(lit: bool) -> Vec<u8> {
    let mut p = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let inside = (W / 4..W * 3 / 4).contains(&x) && (H / 4..H * 3 / 4).contains(&y);
            let v = if inside { if lit { 235 } else { 20 } } else { (40 + (x / 16 + y / 16) % 64) as u8 };
            let i = ((y * W + x) * 4) as usize;
            p[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    p
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let fix = std::env::var("FIX").as_deref() != Ok("0");
    // Before the fix this PC decoded on the processor (only its first card was tried).
    let card = if fix { viewer::hardware_card() } else { None };
    println!("still screen fix: {}; decoding on {}", if fix { "on" } else { "off" }, card.unwrap_or("the processor"));

    // The processor's compressor, with the PC side's real settings. By hand,
    // `ENC=HEVC` or `ENC=H.264` takes the graphics card's compressor instead.
    let want = std::env::var("ENC").ok();
    let encoder = video::probe_encoders()
        .await
        .into_iter()
        .find_map(|(e, r)| {
            let wanted = match &want {
                Some(codec) => !e.label.starts_with("CPU") && video::codec_name(e.codec) == codec,
                None => e.label.starts_with("CPU"),
            };
            (r.is_ok() && wanted).then_some(e)
        })
        .ok_or_else(|| anyhow::anyhow!("that compressor doesn't work here"))?;
    println!("compressor: {}", encoder.label);

    let pictures = [picture(false), picture(true)];
    let capture = capture::Capture::without_screen(FPS, fix);
    let screen = capture.feeder();
    screen(&pictures[0], W, H);
    let layout = capture::Layout { width: W, height: H, format: capture::PixelFormat::Bgrx };
    let cfg = video::PipelineConfig {
        source: video::Source::PipeWire { fd: None, node_id: 0, target: None },
        width: W,
        height: H,
        bitrate_kbps: 20_000,
        fps: FPS,
        encoder: &encoder,
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let pipeline = video::Pipeline::start_with(&cfg, Some((capture, layout)), tx)?;

    // What the viewer shows: the newest decoded picture, and when it turned.
    let shown = Arc::new(viewer::LatestFrame::default());
    let (turned, turns) = mpsc::channel::<(bool, Instant)>();
    let woke: Arc<dyn Fn() + Send + Sync> = {
        let shown = shown.clone();
        let last = Mutex::new(None);
        Arc::new(move || {
            let Some(f) = shown.take() else { return };
            let now = Instant::now();
            let lit = f.rgba[((f.height / 2 * f.width + f.width / 2) * 4) as usize] > 128;
            if last.lock().unwrap().replace(lit) != Some(lit) {
                let _ = turned.send((lit, now));
            }
        })
    };

    // As the viewer does: the decoder starts at the first full picture.
    let feed = std::thread::spawn(move || -> anyhow::Result<()> {
        let mut decoder = None;
        while let Some(f) = rx.blocking_recv() {
            if decoder.is_none() && f.keyframe {
                let mut d = viewer::Decoder::start_on(card, encoder.codec, W, H, shown.clone(), woke.clone())?;
                if !fix {
                    d.without_end_markers();
                }
                decoder = Some(d);
            }
            if let Some(d) = decoder.as_mut() {
                d.feed(&f.data)?;
            }
        }
        Ok(())
    });

    // Still for 3 s, one changed picture, still again. Each wait is a little
    // longer than the last, so the changes fall at different points between the
    // once-a-second repeats.
    let mut late = vec![];
    let mut lit = false;
    for i in 0..CHANGES {
        std::thread::sleep(Duration::from_millis(3000 + 190 * i as u64));
        while turns.try_recv().is_ok() {}
        lit = !lit;
        let put = Instant::now();
        screen(&pictures[lit as usize], W, H);
        let ms = loop {
            match turns.recv_timeout(Duration::from_secs(6).saturating_sub(put.elapsed())) {
                Ok((now_lit, at)) if now_lit == lit => break at.duration_since(put).as_millis(),
                Ok(_) => continue,
                Err(_) => anyhow::bail!("change {} never came out (6 s)", i + 1),
            }
        };
        println!("change {}: {ms} ms", i + 1);
        late.push(ms);
    }
    pipeline.stop().await;
    drop(feed);
    let worst = late.into_iter().max().unwrap_or(0);
    println!("worst: {worst} ms (limit {LIMIT_MS} ms)");
    anyhow::ensure!(worst <= LIMIT_MS, "a change on a still screen shows too late");
    Ok(())
}
