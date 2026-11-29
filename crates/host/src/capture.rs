//! The shared screen, read straight from PipeWire (see `capture.c`): whole
//! pictures for the video compressor, and the mouse pointer on its own, so
//! phones that draw the pointer themselves can show it without video delay.

use anyhow::{Context, Result};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::Write;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// How the screen's pixels are laid out (4 bytes each).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
}

impl PixelFormat {
    fn from_c(v: u32) -> Option<Self> {
        Some(match v {
            0 => Self::Bgrx,
            1 => Self::Bgra,
            2 => Self::Rgbx,
            3 => Self::Rgba,
            _ => return None,
        })
    }

    /// ffmpeg's name for it.
    pub fn ffmpeg(self) -> &'static str {
        match self {
            Self::Bgrx => "bgr0",
            Self::Bgra => "bgra",
            Self::Rgbx => "rgb0",
            Self::Rgba => "rgba",
        }
    }
}

/// Size and layout of the pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
}

struct RawFrame {
    layout: Layout,
    /// Rows packed with no gaps.
    data: Vec<u8>,
}

/// The pointer's picture (RGBA, straight alpha) and its tip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorShape {
    pub width: u32,
    pub height: u32,
    pub hot_x: i32,
    pub hot_y: i32,
    pub rgba: Vec<u8>,
    /// Width and height of the screen picture the pointer is drawn on.
    pub screen_width: u32,
    pub screen_height: u32,
}

/// Where the pointer is (0–1 of the picture), and what it looks like.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CursorState {
    pub x: f32,
    pub y: f32,
    /// The pointer has a picture (some programs hide it).
    pub visible: bool,
    /// The pointer is on the shared screen (not on another one).
    pub on_screen: bool,
    pub shape: Option<Arc<CursorShape>>,
}

#[repr(C)]
struct Callbacks {
    ud: *const c_void,
    frame: extern "C" fn(*const c_void, *const u8, u32, u32, u32, u32),
    cursor: extern "C" fn(*const c_void, i32, i32, c_int),
    shape: extern "C" fn(*const c_void, *const u8, u32, u32, i32, i32),
    size: extern "C" fn(*const c_void, u32, u32, u32),
    failed: extern "C" fn(*const c_void, *const c_char),
}

unsafe extern "C" {
    fn hp_capture_start(fd: c_int, node_id: u32, target: *const std::ffi::c_char, fps: u32, cb: *const Callbacks) -> *mut c_void;
    fn hp_capture_stop(c: *mut c_void);
}

/// How often the last picture is sent again, at the normal picture spacing, once
/// the screen goes still. Without this a still screen sends the newest picture
/// once, and the other side's decoder keeps it back until later ones arrive.
const STILL_REPEATS: u32 = 6;

#[derive(Default)]
struct Slot {
    /// The newest picture the writer hasn't taken yet.
    frame: Option<RawFrame>,
    /// A buffer to reuse for the next picture.
    spare: Vec<u8>,
    /// The first layout seen; the writer is set up for it.
    first: Option<Layout>,
    stopped: bool,
    /// Only for `tools/pc-still-delay.sh`: leave the extra repeats out.
    no_still_repeats: bool,
}

struct Shared {
    slot: Mutex<Slot>,
    ready: Condvar,
    interval: Duration,
    /// Picture size (width << 32 | height), for placing the pointer.
    size: AtomicU64,
    /// Size and format agreed with the screen, known before any picture.
    negotiated: Mutex<Option<Layout>>,
    cursor: watch::Sender<CursorState>,
    failed: Mutex<Option<String>>,
}

/// Locks, also after a panic elsewhere (these locks are taken on PipeWire's
/// thread, where a panic would take the whole program down).
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn fail(&self, why: impl Into<String>) {
        let mut f = lock(&self.failed);
        if f.is_none() {
            let why = why.into();
            tracing::info!("screen capture stopped: {why}");
            *f = Some(why);
        }
        drop(f);
        self.ready.notify_all();
    }
}

extern "C" fn on_frame(ud: *const c_void, data: *const u8, w: u32, h: u32, stride: u32, format: u32) {
    let sh = unsafe { &*(ud as *const Shared) };
    let Some(format) = PixelFormat::from_c(format) else { return };
    // Every picture is kept (replacing one the writer hasn't taken yet), so the
    // last change on screen is never lost; the writer keeps to the frame rate.
    let mut slot = lock(&sh.slot);
    let row = w as usize * 4;
    let mut buf = match slot.frame.take() {
        Some(f) => f.data,
        None => std::mem::take(&mut slot.spare),
    };
    buf.clear();
    buf.reserve(row * h as usize);
    for y in 0..h as usize {
        let src = unsafe { std::slice::from_raw_parts(data.add(y * stride as usize), row) };
        buf.extend_from_slice(src);
    }
    let layout = Layout { width: w, height: h, format };
    slot.first.get_or_insert(layout);
    slot.frame = Some(RawFrame { layout, data: buf });
    drop(slot);
    sh.ready.notify_all();
}

extern "C" fn on_cursor(ud: *const c_void, x: i32, y: i32, on_screen: c_int) {
    let sh = unsafe { &*(ud as *const Shared) };
    if on_screen == 0 {
        sh.cursor.send_if_modified(|c| std::mem::replace(&mut c.on_screen, false));
        return;
    }
    let size = sh.size.load(Ordering::Relaxed);
    let (w, h) = ((size >> 32) as f32, (size & 0xffff_ffff) as f32);
    if w < 1.0 || h < 1.0 {
        return;
    }
    let (x, y) = ((x as f32 / w).clamp(0.0, 1.0), (y as f32 / h).clamp(0.0, 1.0));
    sh.cursor.send_if_modified(|c| {
        let changed = c.x != x || c.y != y || !c.on_screen;
        c.x = x;
        c.y = y;
        c.on_screen = true;
        changed
    });
}

extern "C" fn on_shape(ud: *const c_void, rgba: *const u8, w: u32, h: u32, hot_x: i32, hot_y: i32) {
    let sh = unsafe { &*(ud as *const Shared) };
    if rgba.is_null() || w == 0 || h == 0 {
        sh.cursor.send_if_modified(|c| std::mem::replace(&mut c.visible, false));
        return;
    }
    let size = sh.size.load(Ordering::Relaxed);
    if size == 0 {
        return;
    }
    let shape = CursorShape {
        width: w,
        height: h,
        hot_x,
        hot_y,
        rgba: unsafe { std::slice::from_raw_parts(rgba, w as usize * h as usize * 4) }.to_vec(),
        screen_width: (size >> 32) as u32,
        screen_height: (size & 0xffff_ffff) as u32,
    };
    sh.cursor.send_if_modified(|c| {
        let same = c.visible && c.shape.as_deref() == Some(&shape);
        if !same {
            c.visible = true;
            c.shape = Some(Arc::new(shape));
        }
        !same
    });
}

extern "C" fn on_size(ud: *const c_void, w: u32, h: u32, format: u32) {
    let sh = unsafe { &*(ud as *const Shared) };
    sh.size.store(((w as u64) << 32) | h as u64, Ordering::Relaxed);
    if let Some(format) = PixelFormat::from_c(format) {
        *lock(&sh.negotiated) = Some(Layout { width: w, height: h, format });
    }
}

extern "C" fn on_failed(ud: *const c_void, why: *const c_char) {
    let sh = unsafe { &*(ud as *const Shared) };
    let why = if why.is_null() {
        "the screen stream stopped".to_string()
    } else {
        unsafe { CStr::from_ptr(why) }.to_string_lossy().into_owned()
    };
    sh.fail(why);
}

/// A running capture. Dropping it stops it.
pub struct Capture {
    handle: *mut c_void,
    shared: Arc<Shared>,
    _callbacks: Box<Callbacks>,
}

// The handle is only used to stop the capture, which PipeWire allows from any thread.
unsafe impl Send for Capture {}
unsafe impl Sync for Capture {}

impl Capture {
    /// Starts reading `node_id` over the portal's PipeWire connection `fd`,
    /// or, without `fd`, the node named `target` (gamescope in Game Mode).
    pub fn start(fd: Option<&OwnedFd>, node_id: u32, target: Option<&str>, fps: u32) -> Result<Self> {
        let target = target.map(std::ffi::CString::new).transpose()?;
        let (cursor, _) = watch::channel(CursorState::default());
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot::default()),
            ready: Condvar::new(),
            interval: Duration::from_secs_f64(1.0 / fps.max(1) as f64),
            size: AtomicU64::new(0),
            negotiated: Mutex::new(None),
            cursor,
            failed: Mutex::new(None),
        });
        let callbacks = Box::new(Callbacks {
            ud: Arc::as_ptr(&shared) as *const c_void,
            frame: on_frame,
            cursor: on_cursor,
            shape: on_shape,
            size: on_size,
            failed: on_failed,
        });
        let handle = unsafe {
            hp_capture_start(
                fd.map_or(-1, |f| f.as_raw_fd()),
                node_id,
                target.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()),
                fps,
                &*callbacks,
            )
        };
        anyhow::ensure!(!handle.is_null(), "couldn't connect to the shared screen (PipeWire)");
        Ok(Self { handle, shared, _callbacks: callbacks })
    }

    /// A capture with no screen behind it, fed through
    /// `feeder` (for `tools/pc-still-delay.sh`).
    #[allow(dead_code)]
    pub fn without_screen(fps: u32, still_repeats: bool) -> Self {
        let (cursor, _) = watch::channel(CursorState::default());
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot { no_still_repeats: !still_repeats, ..Slot::default() }),
            ready: Condvar::new(),
            interval: Duration::from_secs_f64(1.0 / fps.max(1) as f64),
            size: AtomicU64::new(0),
            negotiated: Mutex::new(None),
            cursor,
            failed: Mutex::new(None),
        });
        let callbacks = Box::new(Callbacks {
            ud: Arc::as_ptr(&shared) as *const c_void,
            frame: on_frame,
            cursor: on_cursor,
            shape: on_shape,
            size: on_size,
            failed: on_failed,
        });
        Self { handle: std::ptr::null_mut(), shared, _callbacks: callbacks }
    }

    /// A way to hand over pictures as the screen does (BGRx, rows with no gaps),
    /// for as long as this capture lives.
    #[allow(dead_code)]
    pub fn feeder(&self) -> impl Fn(&[u8], u32, u32) + Send + use<> {
        let shared = self.shared.clone();
        move |data, width, height| {
            assert_eq!(data.len(), width as usize * height as usize * 4);
            on_frame(Arc::as_ptr(&shared) as *const c_void, data.as_ptr(), width, height, width * 4, 0);
        }
    }

    /// Tells the writer the end is deliberate (so a closed compressor isn't an error).
    pub fn mark_stopped(&self) {
        lock(&self.shared.slot).stopped = true;
        self.shared.ready.notify_all();
    }

    /// Why it stopped, once it has.
    pub fn failed(&self) -> Option<String> {
        lock(&self.shared.failed).clone()
    }

    /// The pointer as it changes.
    pub fn cursor(&self) -> watch::Receiver<CursorState> {
        self.shared.cursor.subscribe()
    }

    /// Waits for the first picture and returns its layout.
    pub async fn first_layout(&self, timeout: Duration) -> Result<Layout> {
        let until = Instant::now() + timeout;
        loop {
            if let Some(l) = lock(&self.shared.slot).first {
                return Ok(l);
            }
            if let Some(why) = self.failed() {
                anyhow::bail!(why);
            }
            // A still screen may send nothing (gamescope paints only on change):
            // start with a black picture of the agreed size; the real one follows.
            if Instant::now() + timeout > until + Duration::from_millis(1500)
                && let Some(l) = *lock(&self.shared.negotiated)
            {
                let mut slot = lock(&self.shared.slot);
                if slot.first.is_none() {
                    slot.frame = Some(RawFrame { layout: l, data: vec![0; l.width as usize * l.height as usize * 4] });
                    slot.first = Some(l);
                    drop(slot);
                    self.shared.ready.notify_all();
                    tracing::info!("the screen is still; starting with a black picture");
                }
                return Ok(l);
            }
            anyhow::ensure!(Instant::now() < until, "the shared screen sent no picture");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Writes each new picture to `out` (the compressor's input) on a thread of
    /// its own. When the screen goes still after a change, the last picture is
    /// sent `STILL_REPEATS` more times at the picture spacing, then every second.
    /// Stops when the capture stops, the picture size changes, or `out` closes.
    pub fn spawn_writer(&self, mut out: std::fs::File, layout: Layout) -> Result<std::thread::JoinHandle<()>> {
        let sh = self.shared.clone();
        std::thread::Builder::new()
            .name("homeport-frames".into())
            .spawn(move || {
                let mut last: Option<RawFrame> = None;
                // When the next picture may go, to keep to the frame rate (2 ms early
                // is fine, so a screen running at exactly the frame rate isn't halved).
                let mut next_due = Instant::now();
                // Extra repeats still owed for the newest picture, and when the
                // next one goes. The first waits one and a half spacings, so a
                // screen that is only a little late isn't taken for still.
                let mut repeats = 0;
                let mut repeat_at = Instant::now();
                loop {
                    let mut slot = lock(&sh.slot);
                    let idle_since = Instant::now();
                    loop {
                        if slot.stopped || lock(&sh.failed).is_some() {
                            return;
                        }
                        let now = Instant::now();
                        if slot.frame.is_some() && now + Duration::from_millis(2) >= next_due {
                            break;
                        }
                        // A still screen: send the last picture again, a few times
                        // right after a change, then every second.
                        let again = if repeats > 0 { repeat_at } else { idle_since + Duration::from_secs(1) };
                        if slot.frame.is_none() && last.is_some() && now >= again {
                            break;
                        }
                        let until = if slot.frame.is_some() { next_due } else { again };
                        let wait = until.saturating_duration_since(now).max(Duration::from_millis(1));
                        slot = sh.ready.wait_timeout(slot, wait).unwrap_or_else(|e| e.into_inner()).0;
                    }
                    let now = Instant::now();
                    next_due = if now < next_due + sh.interval { next_due + sh.interval } else { now + sh.interval };
                    if let Some(f) = slot.frame.take() {
                        if f.layout != layout {
                            drop(slot);
                            sh.fail("the screen's size changed");
                            return;
                        }
                        if let Some(old) = last.replace(f) {
                            slot.spare = old.data;
                        }
                        repeats = if slot.no_still_repeats { 0 } else { STILL_REPEATS };
                        repeat_at = now + sh.interval * 3 / 2;
                    } else if repeats > 0 {
                        repeats -= 1;
                        repeat_at = now + sh.interval;
                    }
                    drop(slot);
                    let Some(f) = last.as_ref() else { continue };
                    if let Err(e) = out.write_all(&f.data) {
                        if !lock(&sh.slot).stopped {
                            sh.fail(format!("the video compressor stopped taking pictures: {e}"));
                        }
                        return;
                    }
                }
            })
            .context("couldn't start the picture writer")
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe { hp_capture_stop(self.handle) };
        lock(&self.shared.slot).stopped = true;
        self.shared.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// The other side's decoder keeps the newest pictures back until later ones
    /// arrive, so a change on a still screen has to be followed by repeats at once.
    #[test]
    fn a_change_on_a_still_screen_is_repeated_at_once() {
        const N: u32 = 6;
        let interval = Duration::from_secs_f64(1.0 / 60.0);
        let (cursor, _) = watch::channel(CursorState::default());
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot::default()),
            ready: Condvar::new(),
            interval,
            size: AtomicU64::new(0),
            negotiated: Mutex::new(None),
            cursor,
            failed: Mutex::new(None),
        });
        let callbacks = Box::new(Callbacks {
            ud: Arc::as_ptr(&shared) as *const c_void,
            frame: on_frame,
            cursor: on_cursor,
            shape: on_shape,
            size: on_size,
            failed: on_failed,
        });
        let capture = Capture { handle: std::ptr::null_mut(), shared: shared.clone(), _callbacks: callbacks };
        let put = |v: u8| {
            let data = [v; 64];
            on_frame(Arc::as_ptr(&shared) as *const c_void, data.as_ptr(), 4, 4, 16, 0);
        };

        let (mut read, write) = std::io::pipe().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut picture = [0u8; 64];
            while read.read_exact(&mut picture).is_ok() {
                let _ = tx.send((picture[0], Instant::now()));
            }
        });
        put(1);
        let layout = Layout { width: 4, height: 4, format: PixelFormat::Bgrx };
        let writer = capture.spawn_writer(std::fs::File::from(OwnedFd::from(write)), layout).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        while rx.try_recv().is_ok() {}

        let changed = Instant::now();
        put(2);
        // The first repeat waits 1.5 spacings; 60 ms of room for a busy machine.
        let until = changed + interval * N + interval / 2 + Duration::from_millis(60);
        let mut copies = 0;
        while let Ok((v, at)) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            if v == 2 && at <= until {
                copies += 1;
            }
        }
        capture.mark_stopped();
        writer.join().unwrap();
        reader.join().unwrap();
        // The picture itself and N repeats of it.
        assert!(copies > N, "the changed picture was written {copies} times in {:?}, wanted {}", until - changed, N + 1);
    }
}
