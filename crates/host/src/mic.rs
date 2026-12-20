//! The phone's microphone on the PC: decodes Opus packets from the phone and
//! feeds a virtual PipeWire microphone source ("Phone Microphone (Homeport)"),
//! switching the PC's default input to it while active and restoring the
//! previous default microphone when stopped.

use anyhow::{Result, ensure};
use std::ffi::{CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const SAMPLE_RATE: u32 = 48_000;
/// Maximum Opus packet duration (120 ms at 48 kHz).
const MAX_FRAME_SAMPLES: usize = 5760;
pub const NODE_NAME: &str = "homeport-phone-mic";
const NODE_DESC: &str = "Phone Microphone (Homeport)";

unsafe extern "C" {
    fn hp_mic_start(node_name: *const c_char, description: *const c_char) -> *mut c_void;
    fn hp_mic_write(m: *mut c_void, pcm: *const i16, frames: u32);
    fn hp_mic_stop(m: *mut c_void);

    fn opus_decoder_create(fs: i32, channels: c_int, error: *mut c_int) -> *mut c_void;
    fn opus_decode(
        st: *mut c_void,
        data: *const u8,
        len: i32,
        pcm: *mut i16,
        frame_size: c_int,
        decode_fec: c_int,
    ) -> c_int;
    fn opus_decoder_destroy(st: *mut c_void);
}

struct OpusDecoder {
    raw: *mut c_void,
    channels: u8,
}

unsafe impl Send for OpusDecoder {}

impl OpusDecoder {
    fn new(channels: u8) -> Result<Self> {
        let ch = channels.clamp(1, 2);
        let mut err = 0;
        let raw = unsafe { opus_decoder_create(SAMPLE_RATE as i32, ch as c_int, &mut err) };
        ensure!(!raw.is_null() && err == 0, "couldn't start the microphone Opus decoder (error {err})");
        Ok(Self { raw, channels: ch })
    }

    fn decode_mono<'a>(&mut self, packet: &[u8], scratch: &'a mut [i16]) -> Option<&'a [i16]> {
        if packet.is_empty() || packet.starts_with(b"OpusHead") || packet.starts_with(b"OpusTags") {
            return None;
        }
        let n = unsafe {
            opus_decode(
                self.raw,
                packet.as_ptr(),
                packet.len() as i32,
                scratch.as_mut_ptr(),
                MAX_FRAME_SAMPLES as c_int,
                0,
            )
        };
        if n <= 0 {
            return None;
        }
        let frames = n as usize;
        if self.channels == 2 {
            for i in 0..frames {
                let l = scratch[2 * i] as i32;
                let r = scratch[2 * i + 1] as i32;
                scratch[i] = ((l + r) / 2) as i16;
            }
        }
        Some(&scratch[..frames])
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        unsafe { opus_decoder_destroy(self.raw) };
    }
}

fn note_file(state_dir: &Path) -> PathBuf {
    state_dir.join("default-mic")
}

fn pactl(args: &[&str]) -> Option<String> {
    let out = Command::new("pactl")
        .env("PULSE_PROP", "media.category=Manager")
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Restores the PC's default microphone if Homeport stopped mid-session while
/// the phone microphone was selected.
pub fn recover(state_dir: &Path) {
    let file = note_file(state_dir);
    if let Ok(prev) = std::fs::read_to_string(&file) {
        let prev = prev.trim();
        if !prev.is_empty() && prev != NODE_NAME {
            let _ = pactl(&["set-default-source", prev]);
        }
        let _ = std::fs::remove_file(&file);
    }
}

/// Virtual PipeWire microphone fed by Opus packets from the phone.
pub struct Mic {
    pw: *mut c_void,
    dec: OpusDecoder,
    scratch: Vec<i16>,
    state_dir: Option<PathBuf>,
    prev_source: Arc<std::sync::Mutex<Option<String>>>,
    cancelled: Arc<AtomicBool>,
}

unsafe impl Send for Mic {}

impl Mic {
    /// Opens the virtual microphone on PipeWire (`switch_default` selects it as
    /// the PC's default input once PipeWire lists it).
    pub fn start(channels: u8, state_dir: Option<&Path>) -> Result<Self> {
        Self::start_named(NODE_NAME, NODE_DESC, channels, state_dir)
    }

    fn start_named(node_name: &str, desc: &str, channels: u8, state_dir: Option<&Path>) -> Result<Self> {
        let dec = OpusDecoder::new(channels)?;
        let c_name = CString::new(node_name)?;
        let c_desc = CString::new(desc)?;
        let pw = unsafe { hp_mic_start(c_name.as_ptr(), c_desc.as_ptr()) };
        ensure!(!pw.is_null(), "couldn't create the virtual microphone on PipeWire");

        let prev_source = Arc::new(std::sync::Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let dir_owned = state_dir.map(Path::to_path_buf);

        if let Some(dir) = dir_owned.clone() {
            let prev_slot = prev_source.clone();
            let stop_flag = cancelled.clone();
            let target = node_name.to_string();
            let _ = std::thread::Builder::new().name("homeport-mic-default".into()).spawn(move || {
                for _ in 0..20 {
                    if stop_flag.load(Ordering::Relaxed) {
                        return;
                    }
                    if pactl(&["list", "short", "sources"]).is_some_and(|s| s.contains(&target)) {
                        if let Some(cur) = pactl(&["get-default-source"])
                            && !cur.is_empty()
                            && cur != target
                            && !cur.ends_with(".monitor")
                        {
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = std::fs::write(note_file(&dir), &cur);
                            *prev_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(cur);
                        }
                        if !stop_flag.load(Ordering::Relaxed) {
                            let _ = pactl(&["set-default-source", &target]);
                        }
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            });
        }

        Ok(Self {
            pw,
            dec,
            scratch: vec![0i16; MAX_FRAME_SAMPLES * 2],
            state_dir: dir_owned,
            prev_source,
            cancelled,
        })
    }

    /// Decodes one Opus packet and queues its PCM frames for PipeWire.
    pub fn feed(&mut self, opus: &[u8]) {
        if let Some(mono) = self.dec.decode_mono(opus, &mut self.scratch) {
            unsafe { hp_mic_write(self.pw, mono.as_ptr(), mono.len() as u32) };
        }
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        unsafe { hp_mic_stop(self.pw) };
        if let Some(prev) = self.prev_source.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = pactl(&["set-default-source", &prev]);
        }
        if let Some(dir) = &self.state_dir {
            let _ = std::fs::remove_file(note_file(dir));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{
        PA_SAMPLE_S16LE, PA_STREAM_RECORD, PaBufferAttr, PaSampleSpec, opus_encode, opus_encoder_create, opus_encoder_destroy,
        pa_simple_free, pa_simple_new, pa_simple_read,
    };

    #[test]
    fn opus_round_trip_mono_and_headers_ignored() {
        let mut err = 0;
        let enc = unsafe { opus_encoder_create(48_000, 1, 2048, &mut err) };
        assert!(!enc.is_null() && err == 0);
        let mut dec = OpusDecoder::new(1).unwrap();
        let mut scratch = vec![0i16; MAX_FRAME_SAMPLES * 2];

        // Header and garbage packets must not crash or drop the decoder.
        assert!(dec.decode_mono(b"OpusHead\x01\x01\x00\x00\x80\xbb\x00\x00\x00\x00\x00", &mut scratch).is_none());
        assert!(dec.decode_mono(&[], &mut scratch).is_none());

        // Encode 5 packets of a 440 Hz tone (20 ms = 960 samples each, like Android MediaCodec).
        let mut peak = 0i16;
        let mut pkt = [0u8; 512];
        for k in 0..5 {
            let pcm: Vec<i16> = (0..960)
                .map(|i| {
                    let t = (k * 960 + i) as f32 / 48_000.0;
                    ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 16_000.0) as i16
                })
                .collect();
            let n = unsafe { opus_encode(enc, pcm.as_ptr(), 960, pkt.as_mut_ptr(), pkt.len() as i32) };
            assert!(n > 2);
            let out = dec.decode_mono(&pkt[..n as usize], &mut scratch).unwrap();
            assert_eq!(out.len(), 960);
            for &s in out {
                peak = peak.max(s.saturating_abs());
            }
        }
        unsafe { opus_encoder_destroy(enc) };
        assert!(peak > 8_000, "decoded tone peak too quiet: {peak}");
    }

    #[test]
    fn pipewire_virtual_mic_streams_audio_when_available() {
        // Inside a headless container with no PipeWire socket, skip cleanly; on the PC, test end to end.
        let node = format!("homeport-mic-test-{}", std::process::id());
        let Ok(mut mic) = Mic::start_named(&node, "Homeport Mic Test", 1, None) else {
            return;
        };

        let mut err = 0;
        let enc = unsafe { opus_encoder_create(48_000, 1, 2048, &mut err) };
        assert!(!enc.is_null() && err == 0);

        // Wait briefly for PipeWire-Pulse to expose the source, then record from it while feeding Opus.
        let mut ready = false;
        for _ in 0..20 {
            if pactl(&["list", "short", "sources"]).is_some_and(|s| s.contains(&node)) {
                ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if ready {
            let app = CString::new("homeport-mic-test").unwrap();
            let dev = CString::new(node.as_str()).unwrap();
            let spec = PaSampleSpec { format: PA_SAMPLE_S16LE, rate: 48_000, channels: 1 };
            // Same buffer attrs the PC-sound recorder uses: small pieces, no prebuf, so
            // pa_simple_read returns as soon as audio exists instead of waiting for a full buffer.
            let attr = PaBufferAttr { maxlength: u32::MAX, tlength: u32::MAX, prebuf: u32::MAX, minreq: u32::MAX, fragsize: 960 * 2 };
            let mut pa_err = 0;
            let rec = unsafe {
                pa_simple_new(
                    std::ptr::null(),
                    app.as_ptr(),
                    PA_STREAM_RECORD,
                    dev.as_ptr(),
                    app.as_ptr(),
                    &spec,
                    std::ptr::null(),
                    &attr,
                    &mut pa_err,
                )
            };
            if !rec.is_null() {
                let rec_addr = rec as usize;
                let stop = Arc::new(AtomicBool::new(false));
                let stop_r = stop.clone();
                // Read while the tone is fed. `fragsize` above makes pa_simple_read return
                // as soon as audio exists, so a handful of reads is plenty.
                let reader = std::thread::spawn(move || {
                    let rec = rec_addr as *mut c_void;
                    let mut buf = vec![0i16; 960];
                    let mut max_amp = 0i16;
                    let mut e = 0;
                    for _ in 0..12 {
                        if stop_r.load(Ordering::Relaxed) {
                            break;
                        }
                        if unsafe { pa_simple_read(rec, buf.as_mut_ptr().cast(), buf.len() * 2, &mut e) } >= 0 {
                            for &s in &buf {
                                max_amp = max_amp.max(s.saturating_abs());
                            }
                            if max_amp > 4_000 {
                                break;
                            }
                        }
                    }
                    unsafe { pa_simple_free(rec) };
                    max_amp
                });

                let mut pkt = [0u8; 512];
                for k in 0..15 {
                    let pcm: Vec<i16> = (0..960)
                        .map(|i| {
                            let t = (k * 960 + i) as f32 / 48_000.0;
                            ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 18_000.0) as i16
                        })
                        .collect();
                    let n = unsafe { opus_encode(enc, pcm.as_ptr(), 960, pkt.as_mut_ptr(), pkt.len() as i32) };
                    mic.feed(&pkt[..n as usize]);
                    std::thread::sleep(Duration::from_millis(15));
                }
                stop.store(true, Ordering::Relaxed);
                let max_amp = reader.join().unwrap();
                assert!(max_amp > 4_000, "virtual mic audio did not arrive through PipeWire (max {max_amp})");
            }
        }
        unsafe { opus_encoder_destroy(enc) };
        drop(mic);
    }
}
