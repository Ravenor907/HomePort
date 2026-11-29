//! Turns the PC's compressed video into pictures: ffmpeg's libraries (from the
//! Flatpak runtime; src/decode.c) decode inside the app, on the graphics card
//! when they can. Each picture is decoded the moment it arrives, and only the
//! newest is kept.

use anyhow::{Context as _, Result};
use homeport_proto::Codec;
use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One decoded picture.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// One pixel each, row by row: the bytes R, G, B, A in memory, A always 255.
    /// (Whole words, so that the window can take them as its own pixels.)
    pub pixels: Vec<u32>,
    /// When its compressed picture arrived, and when it was decoded.
    pub arrived: Instant,
    pub decoded: Instant,
}

impl Frame {
    /// The pixels as bytes (R, G, B, A, …).
    pub fn rgba(&self) -> &[u8] {
        // SAFETY: the same memory, four bytes to each word; bytes need no alignment.
        unsafe { std::slice::from_raw_parts(self.pixels.as_ptr().cast(), self.pixels.len() * 4) }
    }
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

/// How long pictures take through this app, summed up every 10 seconds.
#[derive(Default)]
pub struct StageTimes {
    since: Option<Instant>,
    /// From arrival: to decoded, and to handed to the window.
    decoded: Vec<Duration>,
    handed: Vec<Duration>,
}

impl StageTimes {
    const EVERY: Duration = Duration::from_secs(10);

    /// Notes one picture; returns the log line when 10 seconds are full.
    pub fn add(&mut self, arrived: Instant, decoded: Instant, handed: Instant) -> Option<String> {
        let since = *self.since.get_or_insert(handed);
        self.decoded.push(decoded.saturating_duration_since(arrived));
        self.handed.push(handed.saturating_duration_since(arrived));
        if handed.saturating_duration_since(since) < Self::EVERY {
            return None;
        }
        let middle_and_worst = |v: &mut Vec<Duration>| {
            v.sort_unstable();
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            format!("middle {:.1} ms, worst {:.1} ms", ms(v[v.len() / 2]), ms(v[v.len() - 1]))
        };
        let line = format!(
            "viewer: {} pictures; arrival to decoded {}; arrival to handed to the window {}",
            self.handed.len(),
            middle_and_worst(&mut self.decoded),
            middle_and_worst(&mut self.handed)
        );
        *self = Self { since: Some(handed), ..Self::default() };
        Some(line)
    }
}

#[repr(C)]
struct HpCtx {
    _private: [u8; 0],
}

// src/decode.c
unsafe extern "C" {
    fn hp_open(hevc: c_int, render_node: *const c_char, width: c_int, height: c_int) -> *mut HpCtx;
    fn hp_decode(ctx: *mut HpCtx, data: *const u8, len: c_int, out_rgba: *mut u8, out_stride: c_int) -> c_int;
    fn hp_close(ctx: *mut HpCtx);
}

/// `hp_decode`'s answer when the graphics card did not take the stream.
const NOT_ON_CARD: c_int = 2;

/// The largest picture taken: no side longer than this, and no more pixels than
/// 8192 x 4320 (the PC side names the size, and each picture is reserved whole).
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 8192 * 4320;

/// What the C decoder made of one compressed picture.
enum Decoded {
    Picture(Vec<u32>),
    NoneYet,
    NotOnCard,
}

/// The C decoder.
struct Context {
    ptr: NonNull<HpCtx>,
    width: u32,
    height: u32,
    /// For the tests: whether it was opened on a graphics card.
    #[cfg(test)]
    on_card: bool,
}

// SAFETY: one owner at a time uses it; ffmpeg doesn't tie it to a thread.
unsafe impl Send for Context {}

impl Context {
    fn open(codec: Codec, card: Option<&str>, width: u32, height: u32) -> Result<Self> {
        let sides = 1..=MAX_SIDE;
        anyhow::ensure!(
            sides.contains(&width) && sides.contains(&height) && u64::from(width) * u64::from(height) <= MAX_PIXELS,
            "an impossible picture size"
        );
        let card = card.map(CString::new).transpose()?;
        let node: Option<&CStr> = card.as_deref();
        // SAFETY: the name is NUL-terminated and lives through the call.
        let ptr = unsafe {
            hp_open(matches!(codec, Codec::Hevc) as c_int, node.map_or(std::ptr::null(), CStr::as_ptr), width as c_int, height as c_int)
        };
        let ptr = NonNull::new(ptr).context("couldn't start the video decoder")?;
        Ok(Self {
            ptr,
            width,
            height,
            #[cfg(test)]
            on_card: node.is_some(),
        })
    }

    /// One compressed picture in; the decoded one, if there is one.
    fn decode(&mut self, data: &[u8]) -> Result<Decoded> {
        let size = self.width as usize * self.height as usize;
        // (A little more than needed: the converter may write a few bytes past
        // the last line.)
        let mut pixels = vec![0u32; size + 32];
        let len = c_int::try_from(data.len()).context("an impossible compressed picture")?;
        // SAFETY: `pixels` holds `height` lines of `width` words, as opened.
        let got = unsafe {
            hp_decode(self.ptr.as_ptr(), data.as_ptr(), len, pixels.as_mut_ptr().cast(), self.width as c_int * 4)
        };
        anyhow::ensure!(got >= 0, "the video decoder failed ({got})");
        pixels.truncate(size);
        Ok(match got {
            0 => Decoded::NoneYet,
            NOT_ON_CARD => Decoded::NotOnCard,
            _ => Decoded::Picture(pixels),
        })
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: opened by hp_open, closed once.
        unsafe { hp_close(self.ptr.as_ptr()) }
    }
}

pub struct Decoder {
    context: Context,
    codec: Codec,
    out: Arc<LatestFrame>,
    woke: Arc<dyn Fn() + Send + Sync>,
    /// Decoding on a graphics card that has not yet given a picture.
    untried_card: bool,
}

impl Decoder {
    /// `woke` is called after each new picture (to redraw the window).
    pub fn start(codec: Codec, width: u32, height: u32, out: Arc<LatestFrame>, woke: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        Self::start_on(hardware_card(), codec, width, height, out, woke)
    }

    /// As `start`, on the graphics card named (`None`: the processor). A card
    /// that doesn't work leaves the processor to do it.
    pub fn start_on(card: Option<&str>, codec: Codec, width: u32, height: u32, out: Arc<LatestFrame>, woke: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        let on_card = card.and_then(|card| match Context::open(codec, Some(card), width, height) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!("{e:#} on the graphics card ({card}); decoding on the processor");
                None
            }
        });
        let untried_card = on_card.is_some();
        let context = match on_card {
            Some(c) => c,
            None => Context::open(codec, None, width, height)?,
        };
        Ok(Self { context, codec, out, woke, untried_card })
    }

    /// Decodes one compressed picture now, on the caller's thread, and puts it
    /// in the `LatestFrame`.
    pub fn feed(&mut self, data: &[u8]) -> Result<()> {
        let arrived = Instant::now();
        let (width, height) = (self.context.width, self.context.height);
        let mut got = self.context.decode(data)?;
        // Only a card that does not take the stream is given up; a picture that
        // cannot be decoded is the caller's error and no more.
        if self.untried_card && matches!(got, Decoded::NotOnCard) {
            tracing::warn!("the graphics card did not take the video; decoding on the processor");
            self.untried_card = false;
            self.context = Context::open(self.codec, None, width, height)?;
            got = self.context.decode(data)?;
        }
        anyhow::ensure!(!matches!(got, Decoded::NotOnCard), "the graphics card stopped taking the video");
        if let Decoded::Picture(pixels) = got {
            self.untried_card = false;
            self.out.put(Frame { width, height, pixels, arrived, decoded: Instant::now() });
            (self.woke)();
        }
        Ok(())
    }
}

/// Whether a graphics card decodes video here.
pub fn hardware_decoding() -> bool {
    hardware_card().is_some()
}

/// The graphics card that decodes video here (found once). A PC may have two,
/// and the first one need not work with the video driver set up, so each is
/// tried in turn.
pub fn hardware_card() -> Option<&'static str> {
    static CARD: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CARD.get_or_init(|| {
        let card = render_cards().into_iter().find(|card| Context::open(Codec::H264, Some(card), 128, 128).is_ok());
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
        let [r, g, b, a] = f.pixels[(f.height / 2 * f.width + f.width / 2) as usize].to_ne_bytes();
        assert_eq!(a, 255);
        [r, g, b]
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
        for (n, au) in aus.iter().enumerate().skip(next).take(5) {
            std::thread::sleep(Duration::from_millis(300));
            while shown.take().is_some() {}
            let t = Instant::now();
            d.feed(au).unwrap();
            let fed = t.elapsed();
            assert!(fed <= Duration::from_millis(200), "{codec:?}: feeding picture {n} took {} ms", fed.as_millis());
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

    const BLUE_H264: &[u8] = include_bytes!("../tests/data/blue.h264");
    const BLUE_HEVC: &[u8] = include_bytes!("../tests/data/blue.hevc");
    /// The middle pixel of `blue.*` (0x3366cc) as the ffmpeg program decoded it,
    /// before decoding moved into the app: on the processor. (On the graphics
    /// card it gave 50, 101, 203.)
    const OLD_BLUE: [u8; 3] = [49, 100, 201];

    fn blue_stays(card: Option<&str>) {
        for (codec, data) in [(Codec::H264, BLUE_H264), (Codec::Hevc, BLUE_HEVC)] {
            let shown = Arc::new(LatestFrame::default());
            let mut d = Decoder::start_on(card, codec, W, H, shown.clone(), Arc::new(|| {})).unwrap();
            for au in pictures(codec, data) {
                d.feed(au).unwrap();
                let got = middle(&shown.take().expect("a picture for each one fed"));
                println!("{codec:?} on {}: 0x3366cc comes out as {got:?}", card.unwrap_or("the processor"));
                assert!(got.iter().zip(OLD_BLUE).all(|(&a, b)| a.abs_diff(b) <= 3), "{codec:?}: {got:?}, was {OLD_BLUE:?}");
            }
        }
    }

    #[test]
    fn colours_stay_as_they_were() {
        blue_stays(None);
    }

    const SCREEN_H264: &[u8] = include_bytes!("../tests/data/screen.h264");
    const SCREEN_HEVC: &[u8] = include_bytes!("../tests/data/screen.hevc");

    /// A real screen's size, which is not a whole number of the compressor's
    /// blocks: the picture out is that size, with no padding in it or squeezed
    /// into it.
    fn screen_size_comes_out_whole(card: Option<&str>) {
        let (w, h) = (1920usize, 1080usize);
        for (codec, data) in [(Codec::H264, SCREEN_H264), (Codec::Hevc, SCREEN_HEVC)] {
            let shown = Arc::new(LatestFrame::default());
            let mut d = Decoder::start_on(card, codec, w as u32, h as u32, shown.clone(), Arc::new(|| {})).unwrap();
            let aus = pictures(codec, data);
            assert_eq!(aus.len(), 3, "the test stream's pictures");
            for au in aus {
                d.feed(au).unwrap();
                let f = shown.take().expect("a picture for each one fed");
                assert_eq!((f.width, f.height, f.pixels.len()), (w as u32, h as u32, w * h));
                let places = [(w / 2, h / 2), (0, 0), (0, h - 1), (w / 2, h - 1), (w - 1, 0), (w - 1, h / 2), (w - 1, h - 1)];
                for (x, y) in places {
                    let [r, g, b, a] = f.pixels[y * w + x].to_ne_bytes();
                    assert_eq!(a, 255);
                    assert!(
                        [r, g, b].iter().zip(OLD_BLUE).all(|(&a, b)| a.abs_diff(b) <= 3),
                        "{codec:?} on {}: pixel {x},{y} is {:?}, not {OLD_BLUE:?}",
                        card.unwrap_or("the processor"),
                        [r, g, b]
                    );
                }
            }
            assert_eq!(d.context.on_card, card.is_some(), "{codec:?}: not decoded where asked");
            println!("{codec:?} on {}: 1920x1080 whole", card.unwrap_or("the processor"));
        }
    }

    #[test]
    fn screen_size_on_the_processor() {
        screen_size_comes_out_whole(None);
    }

    #[test]
    fn screen_size_on_the_card() {
        let Some(card) = hardware_card() else {
            println!("no card, skipped");
            return;
        };
        println!("graphics card: {card}");
        screen_size_comes_out_whole(Some(card));
    }

    /// A picture that cannot be decoded (here: one that needs earlier ones) is
    /// an error and no more: the card goes on decoding.
    #[test]
    fn a_bad_packet_does_not_give_up_the_card() {
        let Some(card) = hardware_card() else {
            println!("no card, skipped");
            return;
        };
        println!("graphics card: {card}");
        for (codec, data) in [(Codec::H264, STEPS_H264), (Codec::Hevc, STEPS_HEVC)] {
            let shown = Arc::new(LatestFrame::default());
            let mut d = Decoder::start_on(Some(card), codec, W, H, shown.clone(), Arc::new(|| {})).unwrap();
            let aus = pictures(codec, data);
            let bad = d.feed(aus[1]);
            println!("{codec:?}: a later picture fed first gave {bad:?}");
            assert!(d.context.on_card, "{codec:?}: a bad packet moved the decoding to the processor");
            while shown.take().is_some() {}
            for (n, au) in aus.iter().enumerate() {
                d.feed(au).unwrap();
                assert_eq!(shown.take().map(|f| step(&f)), Some(n as i32), "{codec:?}");
            }
            assert!(d.context.on_card, "{codec:?}: not on the card any more");
        }
    }

    /// On this PC the card must work; machines without one skip.
    #[test]
    fn hardware_each_picture_comes_out_at_once() {
        let Some(card) = hardware_card() else {
            println!("no card, skipped");
            return;
        };
        println!("graphics card: {card}");
        // (Asked of the card itself: no silent step down to the processor.)
        for (codec, data) in [(Codec::H264, STEPS_H264), (Codec::Hevc, STEPS_HEVC)] {
            let mut c = Context::open(codec, Some(card), W, H).unwrap();
            assert!(matches!(c.decode(pictures(codec, data)[0]).unwrap(), Decoded::Picture(_)), "{codec:?}: no picture from the card");
            each_comes_out_at_once(Some(card), codec, data);
        }
        blue_stays(Some(card));
    }

    #[test]
    fn a_card_that_does_not_work_leaves_the_processor_to_decode() {
        let mut broken = vec!["/dev/dri/renderD999"];
        // An Intel card with the AMD driver asked for (this PC's first card).
        if std::env::var("LIBVA_DRIVER_NAME").as_deref() == Ok("radeonsi")
            && std::fs::read_to_string("/sys/class/drm/renderD128/device/vendor").is_ok_and(|v| v.trim() == "0x8086")
        {
            broken.push("/dev/dri/renderD128");
        }
        for card in broken {
            println!("a card that does not work: {card}");
            for (codec, data) in [(Codec::H264, STEPS_H264), (Codec::Hevc, STEPS_HEVC)] {
                assert!(Context::open(codec, Some(card), W, H).is_err(), "{card} opened");
                each_comes_out_at_once(Some(card), codec, data);
            }
        }
    }

    #[test]
    fn a_picture_too_large_is_refused() {
        for (w, h) in [(0, 1080), (8193, 16), (16, 8193), (8192, 8192), (16384, 16384)] {
            assert!(Context::open(Codec::H264, None, w, h).is_err(), "{w}x{h} taken");
        }
        assert!(Context::open(Codec::H264, None, 7680, 4320).is_ok());
    }

    #[test]
    fn stage_times_make_one_line_every_ten_seconds() {
        let mut times = StageTimes::default();
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut lines = vec![];
        for i in 0..=21u64 {
            let arrived = start + Duration::from_secs(i);
            lines.extend(times.add(arrived, arrived + ms(5), arrived + ms(8)));
        }
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            "viewer: 11 pictures; arrival to decoded middle 5.0 ms, worst 5.0 ms; arrival to handed to the window middle 8.0 ms, worst 8.0 ms"
        );
    }
}
