//! The PC's sound for the phone: what the speakers play is recorded (the
//! "monitor" of the default output, through PipeWire's PulseAudio service),
//! compressed with Opus in 10 ms packets, and sent as QUIC datagrams, so a
//! late or lost packet never holds up video or input.

use anyhow::{Context, Result};
use homeport_proto as proto;
use iroh::endpoint::Connection;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u8 = 2;
/// Samples per channel in one packet.
const FRAME: usize = (SAMPLE_RATE * proto::AUDIO_FRAME_MS / 1000) as usize;
/// Plenty for music; Opus at this rate is hard to tell from the original.
const BITRATE: i32 = 128_000;

// ---------------------------------------------------------------- libpulse --

#[repr(C)]
pub(crate) struct PaSampleSpec {
    pub(crate) format: c_int,
    pub(crate) rate: u32,
    pub(crate) channels: u8,
}

#[repr(C)]
pub(crate) struct PaBufferAttr {
    pub(crate) maxlength: u32,
    pub(crate) tlength: u32,
    pub(crate) prebuf: u32,
    pub(crate) minreq: u32,
    pub(crate) fragsize: u32,
}

pub(crate) const PA_STREAM_RECORD: c_int = 2;
pub(crate) const PA_SAMPLE_S16LE: c_int = 3;

unsafe extern "C" {
    pub(crate) fn pa_simple_new(
        server: *const c_char,
        name: *const c_char,
        dir: c_int,
        dev: *const c_char,
        stream_name: *const c_char,
        ss: *const PaSampleSpec,
        map: *const c_void,
        attr: *const PaBufferAttr,
        error: *mut c_int,
    ) -> *mut c_void;
    pub(crate) fn pa_simple_read(s: *mut c_void, data: *mut c_void, bytes: usize, error: *mut c_int) -> c_int;
    pub(crate) fn pa_simple_free(s: *mut c_void);
    fn pa_strerror(error: c_int) -> *const c_char;
}

fn pa_error(e: c_int) -> String {
    unsafe { CStr::from_ptr(pa_strerror(e)) }.to_string_lossy().into_owned()
}

/// Runs `pactl` with the manager media category (Flatpak only lets "managers"
/// change outputs) and returns trimmed stdout, or None on failure.
pub(crate) fn pactl(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("pactl")
        .env("PULSE_PROP", "media.category=Manager")
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        tracing::info!("pactl {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Records what the PC plays.
struct Recorder(*mut c_void);

// Used from one thread at a time.
unsafe impl Send for Recorder {}

impl Recorder {
    fn open() -> Result<Self> {
        let name = CString::new("Homeport")?;
        let what = CString::new("PC sound for the phone")?;
        let dev = CString::new("@DEFAULT_MONITOR@")?;
        let spec = PaSampleSpec { format: PA_SAMPLE_S16LE, rate: SAMPLE_RATE, channels: CHANNELS };
        // Small pieces, so sound leaves the PC within about 10 ms.
        let bytes = (FRAME * CHANNELS as usize * 2) as u32;
        let attr = PaBufferAttr { maxlength: u32::MAX, tlength: u32::MAX, prebuf: u32::MAX, minreq: u32::MAX, fragsize: bytes };
        let mut err = 0;
        let s = unsafe {
            pa_simple_new(
                std::ptr::null(),
                name.as_ptr(),
                PA_STREAM_RECORD,
                dev.as_ptr(),
                what.as_ptr(),
                &spec,
                std::ptr::null(),
                &attr,
                &mut err,
            )
        };
        anyhow::ensure!(!s.is_null(), "couldn't record the PC's sound: {}", pa_error(err));
        Ok(Self(s))
    }

    fn read(&mut self, pcm: &mut [i16]) -> Result<()> {
        let mut err = 0;
        let r = unsafe { pa_simple_read(self.0, pcm.as_mut_ptr().cast(), std::mem::size_of_val(pcm), &mut err) };
        anyhow::ensure!(r >= 0, "recording the PC's sound stopped: {}", pa_error(err));
        Ok(())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        unsafe { pa_simple_free(self.0) };
    }
}

// -------------------------------------------------------------------- opus --

const OPUS_APPLICATION_RESTRICTED_LOWDELAY: c_int = 2051;
const OPUS_SET_BITRATE_REQUEST: c_int = 4002;
const OPUS_SET_DTX_REQUEST: c_int = 4016;

unsafe extern "C" {
    pub(crate) fn opus_encoder_create(fs: i32, channels: c_int, application: c_int, error: *mut c_int) -> *mut c_void;
    fn opus_encoder_ctl(st: *mut c_void, request: c_int, ...) -> c_int;
    pub(crate) fn opus_encode(st: *mut c_void, pcm: *const i16, frame_size: c_int, data: *mut u8, max_data_bytes: i32) -> i32;
    pub(crate) fn opus_encoder_destroy(st: *mut c_void);
}

struct Encoder(*mut c_void);

unsafe impl Send for Encoder {}

impl Encoder {
    fn new() -> Result<Self> {
        let mut err = 0;
        let e = unsafe {
            opus_encoder_create(SAMPLE_RATE as i32, CHANNELS as c_int, OPUS_APPLICATION_RESTRICTED_LOWDELAY, &mut err)
        };
        anyhow::ensure!(!e.is_null() && err == 0, "couldn't start the sound compressor (Opus error {err})");
        unsafe {
            opus_encoder_ctl(e, OPUS_SET_BITRATE_REQUEST, BITRATE as c_int);
            // Silence takes almost nothing.
            opus_encoder_ctl(e, OPUS_SET_DTX_REQUEST, 1 as c_int);
        }
        Ok(Self(e))
    }

    /// Compresses one packet; an empty result means nothing needs sending (silence).
    fn encode<'a>(&mut self, pcm: &[i16], out: &'a mut [u8]) -> Result<&'a [u8]> {
        let n = unsafe { opus_encode(self.0, pcm.as_ptr(), FRAME as c_int, out.as_mut_ptr(), out.len() as i32) };
        anyhow::ensure!(n >= 0, "sound compression failed (Opus error {n})");
        // With DTX, 1–2 byte packets mean "still silent"; they needn't travel.
        Ok(if n <= 2 { &out[..0] } else { &out[..n as usize] })
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { opus_encoder_destroy(self.0) };
    }
}

// ------------------------------------------------------------------ sender --

/// Sends the PC's sound to the phone until dropped.
pub struct Audio {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Audio {
    /// Starts recording and sending. Fails if the phone can't take datagrams or
    /// the PC's sound can't be recorded.
    pub fn start(conn: Connection) -> Result<Self> {
        conn.max_datagram_size().context("this connection can't carry sound")?;
        let mut rec = Recorder::open()?;
        let mut enc = Encoder::new()?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("homeport-sound".into())
            .spawn(move || {
                let start = Instant::now();
                let mut pcm = vec![0i16; FRAME * CHANNELS as usize];
                let mut out = vec![0u8; 1500];
                while !flag.load(Ordering::Relaxed) {
                    if let Err(e) = rec.read(&mut pcm) {
                        tracing::info!("{e:#}");
                        return;
                    }
                    let packet = match enc.encode(&pcm, &mut out) {
                        Ok(p) => p,
                        Err(e) => {
                            tracing::info!("{e:#}");
                            return;
                        }
                    };
                    if packet.is_empty() {
                        continue;
                    }
                    let d = proto::audio_datagram(start.elapsed().as_micros() as u64, packet);
                    // When the network is behind, QUIC drops the oldest waiting packets,
                    // so sound never lags. A packet too big for the path is skipped.
                    match conn.send_datagram(d.into()) {
                        Ok(()) | Err(iroh::endpoint::SendDatagramError::TooLarge) => {}
                        Err(e) => {
                            tracing::debug!("sound stopped: {e}");
                            return;
                        }
                    }
                }
            })
            .context("couldn't start sending sound")?;
        Ok(Self { stop, thread: Some(thread) })
    }

    /// False once sending stopped by itself (recording failed, phone gone).
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The thread wakes every 10 ms; let it finish on its own rather than block here.
        drop(self.thread.take());
    }
}
