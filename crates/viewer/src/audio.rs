//! Plays the other PC's sound: Opus packets decoded and played through
//! PulseAudio (PipeWire), with a short buffer so sound stays in step.

use anyhow::Result;
use std::ffi::{CString, c_char, c_int, c_void};

const SAMPLE_RATE: i32 = 48_000;
const CHANNELS: c_int = 2;
/// Largest Opus packet: 120 ms.
const MAX_FRAME: usize = 5760;

#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct PaBufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

const PA_STREAM_PLAYBACK: c_int = 1;
const PA_SAMPLE_S16LE: c_int = 3;

unsafe extern "C" {
    fn pa_simple_new(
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
    fn pa_simple_write(s: *mut c_void, data: *const c_void, bytes: usize, error: *mut c_int) -> c_int;
    fn pa_simple_free(s: *mut c_void);
    fn opus_decoder_create(fs: i32, channels: c_int, error: *mut c_int) -> *mut c_void;
    fn opus_decode(st: *mut c_void, data: *const u8, len: i32, pcm: *mut i16, frame_size: c_int, fec: c_int) -> c_int;
    fn opus_decoder_destroy(st: *mut c_void);
}

pub struct Player {
    pa: *mut c_void,
    opus: *mut c_void,
    pcm: Vec<i16>,
}

// Used from one thread.
unsafe impl Send for Player {}

impl Player {
    pub fn open() -> Result<Self> {
        let name = CString::new("Homeport")?;
        let what = CString::new("Sound from the other PC")?;
        let spec = PaSampleSpec { format: PA_SAMPLE_S16LE, rate: SAMPLE_RATE as u32, channels: CHANNELS as u8 };
        // About 40 ms queued at most: enough to ride out jitter, little delay.
        let ms = |n: u32| n * SAMPLE_RATE as u32 / 1000 * CHANNELS as u32 * 2;
        let attr = PaBufferAttr { maxlength: ms(120), tlength: ms(40), prebuf: ms(20), minreq: ms(10), fragsize: u32::MAX };
        let mut err = 0;
        let pa = unsafe {
            pa_simple_new(std::ptr::null(), name.as_ptr(), PA_STREAM_PLAYBACK, std::ptr::null(), what.as_ptr(), &spec, std::ptr::null(), &attr, &mut err)
        };
        anyhow::ensure!(!pa.is_null(), "couldn't play sound (PulseAudio error {err})");
        let opus = unsafe { opus_decoder_create(SAMPLE_RATE, CHANNELS, &mut err) };
        if opus.is_null() || err != 0 {
            unsafe { pa_simple_free(pa) };
            anyhow::bail!("couldn't start the sound decoder (Opus error {err})");
        }
        Ok(Self { pa, opus, pcm: vec![0; MAX_FRAME * CHANNELS as usize] })
    }

    /// Decodes and plays one packet.
    pub fn play(&mut self, packet: &[u8]) -> Result<()> {
        let n = unsafe { opus_decode(self.opus, packet.as_ptr(), packet.len() as i32, self.pcm.as_mut_ptr(), MAX_FRAME as c_int, 0) };
        anyhow::ensure!(n >= 0, "bad sound packet (Opus error {n})");
        let bytes = n as usize * CHANNELS as usize * 2;
        let mut err = 0;
        let r = unsafe { pa_simple_write(self.pa, self.pcm.as_ptr().cast(), bytes, &mut err) };
        anyhow::ensure!(r >= 0, "sound playback stopped (PulseAudio error {err})");
        Ok(())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            opus_decoder_destroy(self.opus);
            pa_simple_free(self.pa);
        }
    }
}
