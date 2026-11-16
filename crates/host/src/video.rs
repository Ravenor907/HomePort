//! Screen video: PipeWire frames → hardware compression → H.264/HEVC frames.
//!
//! Two helper programs that ship with SteamOS do the heavy lifting:
//! `gst-launch-1.0` reads the shared screen from PipeWire and converts it to
//! NV12, and `ffmpeg` compresses it on the best chip that works (Radeon, then
//! Intel, then the CPU). Homeport reads the compressed stream and cuts it into
//! frames.

use anyhow::{Context, Result};
use homeport_proto::Codec;
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoder {
    /// Plain-words name for logs and `homeport doctor`.
    pub label: String,
    pub codec: Codec,
    kind: EncoderKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EncoderKind {
    Vaapi { device: String, driver: String },
    X264,
}

impl Encoder {
    fn ffmpeg_codec(&self) -> &'static str {
        match (&self.kind, self.codec) {
            (EncoderKind::Vaapi { .. }, Codec::H264) => "h264_vaapi",
            (EncoderKind::Vaapi { .. }, Codec::Hevc) => "hevc_vaapi",
            (EncoderKind::X264, _) => "libx264",
        }
    }

    /// ffmpeg arguments placed before `-i`.
    fn input_args(&self) -> Vec<String> {
        match &self.kind {
            EncoderKind::Vaapi { device, .. } => vec!["-vaapi_device".into(), device.clone()],
            EncoderKind::X264 => vec![],
        }
    }

    /// ffmpeg arguments for the compressor, tuned for low delay.
    fn output_args(&self, bitrate_kbps: u32) -> Vec<String> {
        let b = format!("{bitrate_kbps}k");
        let mut a: Vec<String> = vec![];
        match &self.kind {
            EncoderKind::Vaapi { .. } => {
                a.extend(["-vf", "format=nv12,hwupload"].map(String::from));
                a.extend(["-c:v", self.ffmpeg_codec()].map(String::from));
                a.extend(["-bf", "0", "-async_depth", "1", "-rc_mode", "VBR"].map(String::from));
            }
            EncoderKind::X264 => {
                a.extend(["-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency"].map(String::from));
                a.extend(["-x264-params", "sliced-threads=0:threads=4:bframes=0"].map(String::from));
            }
        }
        a.extend(["-b:v".into(), b.clone(), "-maxrate".into(), b.clone()]);
        a.extend(["-bufsize".into(), format!("{}k", bitrate_kbps / 2)]);
        // A full picture at least every 2 seconds of real time, so a dropped
        // frame never leaves the phone broken for long.
        a.extend(["-g", "600", "-force_key_frames", "expr:gte(t,n_forced*2)"].map(String::from));
        let bsf = match self.codec {
            Codec::H264 => "dump_extra=freq=keyframe,h264_metadata=aud=insert",
            Codec::Hevc => "dump_extra=freq=keyframe,hevc_metadata=aud=insert",
        };
        a.extend(["-bsf:v", bsf].map(String::from));
        a.extend(["-fps_mode", "passthrough", "-flush_packets", "1"].map(String::from));
        let fmt = match self.codec {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
        };
        a.extend(["-f", fmt, "pipe:1"].map(String::from));
        a
    }

    fn env(&self) -> Vec<(String, String)> {
        match &self.kind {
            EncoderKind::Vaapi { driver, .. } => vec![("LIBVA_DRIVER_NAME".into(), driver.clone())],
            EncoderKind::X264 => vec![],
        }
    }
}

/// Every encoder that might work here, best first. Not yet tested.
fn candidates() -> Vec<Encoder> {
    let mut v = vec![];
    let mut nodes: Vec<_> = std::fs::read_dir("/dev/dri")
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with("renderD"))
                .collect()
        })
        .unwrap_or_default();
    nodes.sort();
    // AMD first (dedicated card), then Intel.
    for (vendor, driver, name) in [("0x1002", "radeonsi", "AMD Radeon"), ("0x8086", "iHD", "Intel graphics")] {
        for n in &nodes {
            let v_id = std::fs::read_to_string(format!("/sys/class/drm/{n}/device/vendor")).unwrap_or_default();
            if v_id.trim() != vendor {
                continue;
            }
            for codec in [Codec::Hevc, Codec::H264] {
                v.push(Encoder {
                    label: format!("{name} ({}, /dev/dri/{n})", codec_name(codec)),
                    codec,
                    kind: EncoderKind::Vaapi { device: format!("/dev/dri/{n}"), driver: driver.into() },
                });
            }
        }
    }
    v.push(Encoder { label: "CPU (H.264, x264)".into(), codec: Codec::H264, kind: EncoderKind::X264 });
    v
}

pub fn codec_name(c: Codec) -> &'static str {
    match c {
        Codec::H264 => "H.264",
        Codec::Hevc => "HEVC",
    }
}

/// Encodes one second of test pattern with each candidate and keeps those that work.
pub async fn probe_encoders() -> Vec<(Encoder, Result<()>)> {
    let mut out = vec![];
    for enc in candidates() {
        let r = probe_one(&enc).await;
        out.push((enc, r));
    }
    out
}

async fn probe_one(enc: &Encoder) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    cmd.args(enc.input_args());
    cmd.args(["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30", "-t", "1"]);
    let mut out = enc.output_args(4000);
    out.truncate(out.len() - 1);
    out.push("-".into());
    cmd.args(out);
    for (k, v) in enc.env() {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let o = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .context("test encode took too long")??;
    anyhow::ensure!(
        o.status.success() && o.stdout.len() > 1000,
        "{}",
        String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("failed")
    );
    Ok(())
}

/// Picks the first working encoder for a codec the phone accepts.
pub fn choose(working: &[Encoder], phone_codecs: &[Codec]) -> Option<Encoder> {
    // Prefer hardware with any accepted codec over CPU; within hardware, the
    // phone's order of codecs decides.
    let hw: Vec<&Encoder> = working.iter().filter(|e| e.kind != EncoderKind::X264).collect();
    for c in phone_codecs {
        if let Some(e) = hw.iter().find(|e| e.codec == *c) {
            return Some((*e).clone());
        }
    }
    working.iter().find(|e| e.kind == EncoderKind::X264 && phone_codecs.contains(&e.codec)).cloned()
}

/// One compressed video frame.
#[derive(Debug, Clone)]
pub struct Frame {
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub pts_us: u64,
}

pub struct Pipeline {
    capture: Child,
    encode: Child,
    reader: tokio::task::JoinHandle<()>,
}

/// Where frames come from.
pub enum Source<'a> {
    /// The shared screen, from the portal's PipeWire connection.
    PipeWire { fd: &'a OwnedFd, node_id: u32 },
    /// A moving test picture (for `homeport selftest`).
    TestPattern,
}

pub struct PipelineConfig<'a> {
    pub source: Source<'a>,
    pub width: u32,
    pub height: u32,
    pub bitrate_kbps: u32,
    pub fps: u32,
    pub encoder: &'a Encoder,
}

/// Fits `w`×`h` inside `max_w`×`max_h`, keeping the shape, with even sizes.
pub fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (max_w, max_h) = (max_w.max(16), max_h.max(16));
    let scale = f64::min(1.0, f64::min(max_w as f64 / w as f64, max_h as f64 / h as f64));
    let even = |x: f64| ((x.round() as u32) & !1).max(16);
    (even(w as f64 * scale), even(h as f64 * scale))
}

impl Pipeline {
    pub fn start(cfg: &PipelineConfig<'_>, out: mpsc::Sender<Frame>) -> Result<Self> {
        let caps = format!("video/x-raw,format=NV12,width={},height={}", cfg.width, cfg.height);
        let mut capture = Command::new("gst-launch-1.0");
        capture.arg("-q");
        let mut restore_flags = None;
        match &cfg.source {
            Source::PipeWire { fd, node_id } => {
                // Let the capture helper inherit the PipeWire connection.
                let flags = rustix::io::fcntl_getfd(fd)?;
                rustix::io::fcntl_setfd(fd, flags - rustix::io::FdFlags::CLOEXEC)?;
                restore_flags = Some((*fd, flags));
                capture.args([
                    "pipewiresrc".to_string(),
                    format!("fd={}", fd.as_raw_fd()),
                    format!("path={node_id}"),
                    "do-timestamp=true".into(),
                    "keepalive-time=1000".into(),
                    "always-copy=true".into(),
                ]);
            }
            Source::TestPattern => {
                capture.args(["videotestsrc", "is-live=true", "pattern=ball", "background-color=0xff2f6fed"]);
            }
        }
        capture
            .args(["!", "videorate", "drop-only=true", &format!("max-rate={}", cfg.fps)])
            .args(["!", "videoconvert", "n-threads=4"])
            .args(["!", "videoscale", "n-threads=4"])
            .args(["!", caps.as_str()])
            .args(["!", "fdsink", "fd=1", "sync=false"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        let spawned = capture.spawn();
        if let Some((fd, flags)) = restore_flags {
            rustix::io::fcntl_setfd(fd, flags)?;
        }
        let mut capture = spawned.context("couldn't start gst-launch-1.0 (screen capture)")?;
        let raw: Stdio = capture.stdout.take().context("no capture output")?.try_into()?;

        let mut encode = Command::new("ffmpeg");
        encode.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        encode.args(cfg.encoder.input_args());
        encode.args(["-use_wallclock_as_timestamps", "1", "-f", "rawvideo", "-pix_fmt", "nv12"]);
        encode.args(["-s".into(), format!("{}x{}", cfg.width, cfg.height)]);
        encode.args(["-r".into(), cfg.fps.to_string(), "-i".into(), "pipe:0".into()]);
        encode.args(cfg.encoder.output_args(cfg.bitrate_kbps));
        for (k, v) in cfg.encoder.env() {
            encode.env(k, v);
        }
        encode.stdin(raw).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true);
        let mut encode = encode.spawn().context("couldn't start ffmpeg (video compression)")?;
        let stdout = encode.stdout.take().context("no encoder output")?;
        let codec = cfg.encoder.codec;
        let reader = tokio::spawn(async move {
            if let Err(e) = read_access_units(stdout, codec, out).await {
                tracing::warn!("video reader stopped: {e:#}");
            }
        });
        Ok(Self { capture, encode, reader })
    }

    /// True while both helpers are still running.
    pub fn is_running(&mut self) -> bool {
        matches!(self.capture.try_wait(), Ok(None)) && matches!(self.encode.try_wait(), Ok(None))
    }

    pub async fn stop(mut self) {
        let _ = self.capture.start_kill();
        let _ = self.encode.start_kill();
        let _ = self.capture.wait().await;
        let _ = self.encode.wait().await;
        self.reader.abort();
    }
}

/// Cuts an Annex-B byte stream into frames. A frame ends at the next access
/// unit delimiter, or when the stream goes quiet for 2 ms (ffmpeg writes each
/// frame in one go, so a pause means the frame is complete).
async fn read_access_units(
    mut r: impl tokio::io::AsyncRead + Unpin,
    codec: Codec,
    out: mpsc::Sender<Frame>,
) -> Result<()> {
    let start = std::time::Instant::now();
    let mut splitter = AuSplitter::new(codec);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = if splitter.has_pending() {
            match tokio::time::timeout(Duration::from_millis(2), r.read(&mut buf)).await {
                Ok(n) => n?,
                Err(_) => {
                    if let Some(f) = splitter.flush() {
                        send(&out, f, start)?;
                    }
                    continue;
                }
            }
        } else {
            r.read(&mut buf).await?
        };
        if n == 0 {
            if let Some(f) = splitter.flush() {
                send(&out, f, start)?;
            }
            return Ok(());
        }
        for f in splitter.push(&buf[..n]) {
            send(&out, f, start)?;
        }
    }
}

fn send(out: &mpsc::Sender<Frame>, (data, keyframe): (Vec<u8>, bool), start: std::time::Instant) -> Result<()> {
    let f = Frame { data, keyframe, pts_us: start.elapsed().as_micros() as u64 };
    match out.try_send(f) {
        Ok(()) => Ok(()),
        // The network side is behind; it decides what to drop.
        Err(mpsc::error::TrySendError::Full(_)) => {
            tracing::debug!("video queue full, frame dropped");
            Ok(())
        }
        Err(mpsc::error::TrySendError::Closed(_)) => anyhow::bail!("video receiver gone"),
    }
}

/// Splits Annex-B data into access units at access unit delimiters.
pub struct AuSplitter {
    codec: Codec,
    pending: Vec<u8>,
    /// Where scanning for the next start code resumes.
    scan_from: usize,
}

impl AuSplitter {
    pub fn new(codec: Codec) -> Self {
        Self { codec, pending: Vec::new(), scan_from: 0 }
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn nal_type(&self, first_byte: u8) -> u8 {
        match self.codec {
            Codec::H264 => first_byte & 0x1f,
            Codec::Hevc => (first_byte >> 1) & 0x3f,
        }
    }

    fn is_aud(&self, t: u8) -> bool {
        match self.codec {
            Codec::H264 => t == 9,
            Codec::Hevc => t == 35,
        }
    }

    fn is_key(&self, t: u8) -> bool {
        match self.codec {
            Codec::H264 => t == 5 || t == 7,
            Codec::Hevc => (16..=21).contains(&t) || t == 32 || t == 33,
        }
    }

    /// Adds bytes and returns every access unit that is now complete.
    pub fn push(&mut self, data: &[u8]) -> Vec<(Vec<u8>, bool)> {
        self.pending.extend_from_slice(data);
        let mut out = vec![];
        let mut i = self.scan_from.max(1);
        while i + 3 < self.pending.len() {
            if self.pending[i] == 0 && self.pending[i + 1] == 0 && self.pending[i + 2] == 1 {
                let t = self.nal_type(self.pending[i + 3]);
                if self.is_aud(t) {
                    // Include a 4-byte start code's leading zero in the next unit.
                    let cut = if self.pending[i - 1] == 0 { i - 1 } else { i };
                    if cut > 0 {
                        let rest = self.pending.split_off(cut);
                        let au = std::mem::replace(&mut self.pending, rest);
                        let key = self.contains_key(&au);
                        out.push((au, key));
                        i = 1;
                        continue;
                    }
                }
                i += 3;
            } else {
                i += 1;
            }
        }
        self.scan_from = i;
        out
    }

    pub fn flush(&mut self) -> Option<(Vec<u8>, bool)> {
        self.scan_from = 0;
        if self.pending.is_empty() {
            return None;
        }
        let au = std::mem::take(&mut self.pending);
        let key = self.contains_key(&au);
        Some((au, key))
    }

    fn contains_key(&self, au: &[u8]) -> bool {
        au.windows(4)
            .any(|w| w[0] == 0 && w[1] == 0 && w[2] == 1 && self.is_key(self.nal_type(w[3])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h264_au(key: bool) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 1, 0x09, 0xf0];
        if key {
            v.extend([0, 0, 0, 1, 0x67, 1, 2, 3]); // SPS
            v.extend([0, 0, 1, 0x65, 9, 9, 9]); // IDR slice
        } else {
            v.extend([0, 0, 1, 0x41, 7, 7, 7]); // non-IDR slice
        }
        v
    }

    #[test]
    fn splits_at_delimiters_and_finds_keyframes() {
        let mut s = AuSplitter::new(Codec::H264);
        let mut stream = h264_au(true);
        stream.extend(h264_au(false));
        stream.extend(h264_au(false));
        // Feed in awkward pieces.
        let mut got = vec![];
        for chunk in stream.chunks(5) {
            got.extend(s.push(chunk));
        }
        got.extend(s.flush());
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].0, h264_au(true));
        assert!(got[0].1);
        assert_eq!(got[1].0, h264_au(false));
        assert!(!got[1].1);
        assert!(!got[2].1);
    }

    #[test]
    fn fit_keeps_shape_and_even_sizes() {
        assert_eq!(fit(2560, 1440, 1920, 1080), (1920, 1080));
        assert_eq!(fit(2560, 1440, 4000, 4000), (2560, 1440));
        assert_eq!(fit(2560, 1080, 1280, 1280), (1280, 540));
        let (w, h) = fit(1366, 768, 1001, 1001);
        assert!(w % 2 == 0 && h % 2 == 0 && w <= 1001);
    }

    #[test]
    fn choose_prefers_hardware_and_phone_order() {
        let all = candidates();
        let x264 = all.iter().find(|e| e.kind == EncoderKind::X264).unwrap().clone();
        let hw = Encoder {
            label: "hw".into(),
            codec: Codec::H264,
            kind: EncoderKind::Vaapi { device: "/dev/dri/renderD128".into(), driver: "iHD".into() },
        };
        let hw_hevc = Encoder { codec: Codec::Hevc, ..hw.clone() };
        let working = vec![hw_hevc.clone(), hw.clone(), x264.clone()];
        assert_eq!(choose(&working, &[Codec::H264]).unwrap(), hw);
        assert_eq!(choose(&working, &[Codec::Hevc, Codec::H264]).unwrap(), hw_hevc);
        assert_eq!(choose(&[x264.clone()], &[Codec::Hevc, Codec::H264]).unwrap(), x264);
        assert!(choose(&[x264], &[Codec::Hevc]).is_none());
    }
}
