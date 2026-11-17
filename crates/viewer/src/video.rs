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
}

impl Decoder {
    /// `woke` is called after each new picture (to redraw the window).
    pub fn start(codec: Codec, width: u32, height: u32, out: Arc<LatestFrame>, woke: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        // Picture out as soon as it's decoded: no reordering, no probing.
        // (Not "-fflags nobuffer": with a pipe, ffmpeg then produces nothing.)
        cmd.args(["-flags", "low_delay", "-probesize", "32", "-analyzeduration", "0"]);
        if hardware_decoding() {
            cmd.args(["-hwaccel", "vaapi"]);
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
        Ok(Self { child, stdin })
    }

    /// Hands one compressed picture to the decoder. Fails once ffmpeg has stopped.
    pub fn feed(&mut self, data: &[u8]) -> Result<()> {
        let w = self.stdin.as_mut().context("decoder closed")?;
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }
}

/// Whether the graphics card decodes video here (checked once: ffmpeg no
/// longer falls back to the CPU by itself when it can't).
pub fn hardware_decoding() -> bool {
    static WORKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WORKS.get_or_init(|| {
        if !std::path::Path::new("/dev/dri/renderD128").exists() {
            return false;
        }
        let ok = Command::new("sh")
            .args([
                "-c",
                "ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=128x128:rate=1 -frames:v 1 -c:v libx264 -f h264 - \
                 | ffmpeg -hide_banner -loglevel error -hwaccel vaapi -f h264 -i - -f null -",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        tracing::info!("video decoding on the {}", if ok { "graphics card" } else { "processor" });
        ok
    })
}

impl Drop for Decoder {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
