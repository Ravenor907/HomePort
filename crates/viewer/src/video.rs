//! Turns the PC's compressed video into pictures: ffmpeg (from the Flatpak
//! runtime) decodes on the graphics card when it can, and hands back raw RGBA
//! pictures, of which only the newest is kept.

use anyhow::{Context, Result};
use homeport_proto::Codec;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// One decoded picture.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The newest picture, waiting for the window.
#[derive(Default)]
pub struct LatestFrame {
    slot: Mutex<Option<Frame>>,
}

impl LatestFrame {
    pub fn take(&self) -> Option<Frame> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn put(&self, f: Frame) {
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }
}

pub struct Decoder {
    child: Child,
    stdin: Option<ChildStdin>,
    codec: Codec,
    end_markers: bool,
}

/// The codec's access unit delimiter: "a picture ends here, the next begins".
fn end_marker(codec: Codec) -> &'static [u8] {
    match codec {
        Codec::H264 => &[0, 0, 0, 1, 0x09, 0xf0],
        Codec::Hevc => &[0, 0, 0, 1, 0x46, 0x01, 0x50],
    }
}

/// `data` without the delimiter at its start, if it has one.
fn strip_leading_delimiter(codec: Codec, data: &[u8]) -> &[u8] {
    let header = if data.starts_with(&[0, 0, 0, 1]) {
        4
    } else if data.starts_with(&[0, 0, 1]) {
        3
    } else {
        return data;
    };
    let delimiter = data.get(header).is_some_and(|&b| match codec {
        Codec::H264 => b & 0x1f == 9,
        Codec::Hevc => (b >> 1) & 0x3f == 35,
    });
    if !delimiter {
        return data;
    }
    // On to the next start code (with its leading zero, if it has four bytes).
    match data[header..].windows(3).position(|w| w == [0, 0, 1]) {
        Some(p) => {
            let at = header + p;
            &data[if data[at - 1] == 0 { at - 1 } else { at }..]
        }
        None => &[],
    }
}

/// One picture as the decoder gets it: its end marker after it, and none before
/// it (the previous picture's end marker already stands there).
fn with_end_marker(codec: Codec, data: &[u8]) -> Vec<u8> {
    let body = strip_leading_delimiter(codec, data);
    [body, end_marker(codec)].concat()
}

impl Decoder {
    /// `woke` is called after each new picture (to redraw the window).
    pub fn start(codec: Codec, width: u32, height: u32, out: Arc<LatestFrame>, woke: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        Self::start_on(hardware_card(), codec, width, height, out, woke)
    }

    /// As `start`, on the graphics card named (`None`: the processor).
    pub fn start_on(card: Option<&str>, codec: Codec, width: u32, height: u32, out: Arc<LatestFrame>, woke: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        // Picture out as soon as it's decoded: no reordering, no probing.
        // (Not "-fflags nobuffer": with a pipe, ffmpeg then produces nothing.)
        cmd.args(["-flags", "low_delay", "-probesize", "32", "-analyzeduration", "0"]);
        if let Some(card) = card {
            cmd.args(["-hwaccel", "vaapi", "-hwaccel_device", card]);
        } else {
            cmd.args(["-threads", "4", "-thread_type", "slice"]);
        }
        cmd.args(["-f", match codec {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
        }]);
        cmd.args(["-i", "-", "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgba"]);
        cmd.args(["-s", &format!("{width}x{height}"), "-"]);
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("couldn't start the video decoder (ffmpeg)")?;
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().context("no decoder output")?;
        let size = width as usize * height as usize * 4;
        std::thread::Builder::new().name("homeport-decode".into()).spawn(move || {
            loop {
                let mut rgba = vec![0u8; size];
                if stdout.read_exact(&mut rgba).is_err() {
                    break;
                }
                out.put(Frame { width, height, rgba });
                woke();
            }
        })?;
        Ok(Self { child, stdin, codec, end_markers: true })
    }

    /// Only for `tools/pc-still-delay.sh`: feed pictures as they come, as before.
    #[allow(dead_code)]
    pub fn without_end_markers(&mut self) {
        self.end_markers = false;
    }

    /// Hands one compressed picture to the decoder. Fails once ffmpeg has stopped.
    pub fn feed(&mut self, data: &[u8]) -> Result<()> {
        let w = self.stdin.as_mut().context("decoder closed")?;
        if self.end_markers {
            w.write_all(&with_end_marker(self.codec, data))?;
        } else {
            w.write_all(data)?;
        }
        w.flush()?;
        Ok(())
    }
}

/// Whether a graphics card decodes video here.
pub fn hardware_decoding() -> bool {
    hardware_card().is_some()
}

/// The graphics card that decodes video here (found once: ffmpeg no longer falls
/// back to the CPU by itself when it can't). A PC may have two, and the first
/// one need not work with the video driver set up, so each is tried in turn.
pub fn hardware_card() -> Option<&'static str> {
    static CARD: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CARD.get_or_init(|| {
        let card = render_cards().into_iter().find(|card| decodes_on(card));
        match &card {
            Some(card) => tracing::info!("video decoding on the graphics card ({card})"),
            None => tracing::info!("video decoding on the processor"),
        }
        card
    })
    .as_deref()
}

fn render_cards() -> Vec<String> {
    let mut cards: Vec<String> = std::fs::read_dir("/dev/dri")
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with("renderD"))
                .map(|n| format!("/dev/dri/{n}"))
                .collect()
        })
        .unwrap_or_default();
    cards.sort();
    cards
}

fn decodes_on(card: &str) -> bool {
    Command::new("sh")
        .args([
            "-c",
            "ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=128x128:rate=1 -frames:v 1 -c:v libx264 -f h264 - \
             | ffmpeg -hide_banner -loglevel error -hwaccel vaapi -hwaccel_device \"$1\" -f h264 -i - -f null -",
            "sh",
            card,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

impl Drop for Decoder {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLICE_4: &[u8] = &[0, 0, 0, 1, 0x65, 9, 9, 9];
    const SLICE_3: &[u8] = &[0, 0, 1, 0x41, 7, 7, 7];

    #[test]
    fn h264_delimiter_moves_from_the_start_to_the_end() {
        let marker: &[u8] = &[0, 0, 0, 1, 0x09, 0xf0];
        for body in [SLICE_4, SLICE_3] {
            let want = [body, marker].concat();
            // With a four byte or a three byte delimiter in front, or none.
            for lead in [&[0u8, 0, 0, 1, 0x09, 0xf0][..], &[0, 0, 1, 0x09, 0x30], &[]] {
                assert_eq!(with_end_marker(Codec::H264, &[lead, body].concat()), want);
            }
        }
    }

    #[test]
    fn hevc_delimiter_moves_from_the_start_to_the_end() {
        let marker: &[u8] = &[0, 0, 0, 1, 0x46, 0x01, 0x50];
        let body: &[u8] = &[0, 0, 0, 1, 0x26, 0x01, 5, 5];
        let want = [body, marker].concat();
        for lead in [&[0u8, 0, 0, 1, 0x46, 0x01, 0x50][..], &[0, 0, 1, 0x46, 0x01, 0x10], &[]] {
            assert_eq!(with_end_marker(Codec::Hevc, &[lead, body].concat()), want);
        }
    }

    #[test]
    fn only_a_leading_delimiter_is_removed() {
        // Parameter sets first (H.264 0x67, HEVC 0x40), and bytes that are no stream.
        for (codec, data) in [
            (Codec::H264, &[0u8, 0, 0, 1, 0x67, 1, 2][..]),
            (Codec::Hevc, &[0, 0, 0, 1, 0x40, 1, 2]),
            (Codec::H264, &[1, 2, 3]),
            (Codec::H264, &[0, 0, 1]),
        ] {
            assert_eq!(strip_leading_delimiter(codec, data), data);
        }
        assert!(strip_leading_delimiter(Codec::H264, &[0, 0, 0, 1, 0x09, 0xf0]).is_empty());
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;
    use std::time::{Duration, Instant};

    const W: u32 = 640;
    const H: u32 = 384;
    const STEPS_H264: &[u8] = include_bytes!("../tests/data/steps.h264");
    const STEPS_HEVC: &[u8] = include_bytes!("../tests/data/steps.hevc");

    /// A test stream cut into its pictures (each begins with its delimiter).
    fn pictures(codec: Codec, data: &[u8]) -> Vec<&[u8]> {
        let delimiter = |b: u8| match codec {
            Codec::H264 => b & 0x1f == 9,
            Codec::Hevc => (b >> 1) & 0x3f == 35,
        };
        let mut starts: Vec<usize> = (0..data.len().saturating_sub(4))
            .filter(|&i| data[i..i + 4] == [0, 0, 0, 1] && data.get(i + 4).is_some_and(|&b| delimiter(b)))
            .collect();
        starts.push(data.len());
        starts.windows(2).map(|w| &data[w[0]..w[1]]).collect()
    }

    /// The middle pixel.
    fn middle(f: &Frame) -> [u8; 3] {
        let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
        [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
    }

    /// Which of the grey steps a picture is: picture N has luma 40 + 25 N.
    fn step(f: &Frame) -> i32 {
        let luma = middle(f)[0] as f32 * 219.0 / 255.0 + 16.0;
        ((luma - 40.0) / 25.0).round() as i32
    }

    /// Waits until picture `n` is there; says what came instead.
    fn wait_for(shown: &LatestFrame, n: i32, limit: Duration) -> Result<Duration, String> {
        let t = Instant::now();
        let mut other = vec![];
        loop {
            if let Some(f) = shown.take() {
                if step(&f) == n {
                    return Ok(t.elapsed());
                }
                other.push(step(&f));
            }
            if t.elapsed() > limit {
                return Err(format!("picture {n} not there after {} ms (came instead: {other:?})", limit.as_millis()));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// One picture fed, nothing after it: it must come out all the same.
    fn each_comes_out_at_once(card: Option<&str>, codec: Codec, data: &[u8]) {
        let aus = pictures(codec, data);
        assert_eq!(aus.len(), 8, "the test stream's pictures");
        let shown = Arc::new(LatestFrame::default());
        let mut d = Decoder::start_on(card, codec, W, H, shown.clone(), Arc::new(|| {})).unwrap();
        // Warm up (start-up time is not the fault looked for). A decoder that
        // holds the first picture needs a second one to push it out; noted, and
        // failed below.
        let t = Instant::now();
        d.feed(aus[0]).unwrap();
        let alone = wait_for(&shown, 0, Duration::from_secs(3)).is_ok();
        if !alone {
            println!("{codec:?}: the first picture did not come out alone; feeding a second");
            d.feed(aus[1]).unwrap();
            wait_for(&shown, 0, Duration::from_secs(5)).unwrap_or_else(|e| panic!("{codec:?}: no start: {e}"));
        }
        println!("{codec:?}: warm-up picture after {} ms", t.elapsed().as_millis());
        // The next one alone, then four more, 300 ms apart.
        let next = if alone { 1 } else { 2 };
        for n in next..next + 5 {
            std::thread::sleep(Duration::from_millis(300));
            while shown.take().is_some() {}
            let t = Instant::now();
            d.feed(aus[n]).unwrap();
            wait_for(&shown, n as i32, Duration::from_millis(200).saturating_sub(t.elapsed()))
                .unwrap_or_else(|e| panic!("{codec:?}, one fed, nothing after: {e}"));
            println!("{codec:?}: picture {n} after {} ms", t.elapsed().as_millis());
        }
        assert!(alone, "{codec:?}: the first picture was held until a second was fed");
    }

    #[test]
    fn h264_each_picture_comes_out_at_once() {
        each_comes_out_at_once(None, Codec::H264, STEPS_H264);
    }

    #[test]
    fn hevc_each_picture_comes_out_at_once() {
        each_comes_out_at_once(None, Codec::Hevc, STEPS_HEVC);
    }
}
