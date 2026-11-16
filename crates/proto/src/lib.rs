//! Messages shared by the Homeport PC host and the phone app.
//!
//! Every message on a control stream is a little-endian `u32` length followed by
//! a postcard-encoded value. Video travels on its own one-way stream as
//! [`FrameHeader`] + payload, so a slow frame never delays input.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// QUIC protocol name for a normal remote-control session.
pub const ALPN_SESSION: &[u8] = b"homeport/session/1";
/// QUIC protocol name for first-time pairing.
pub const ALPN_PAIR: &[u8] = b"homeport/pair/1";

/// Largest control message accepted. Video does not use this path.
pub const MAX_CONTROL_MSG: u32 = 64 * 1024;
/// Largest single encoded video frame accepted.
pub const MAX_FRAME: u32 = 16 * 1024 * 1024;

/// Bytes in a one-time pairing secret.
pub const PAIR_SECRET_LEN: usize = 32;

// ---------------------------------------------------------------- pairing --

/// What the QR code on the PC holds: who the PC is and a one-time secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingCode {
    /// The PC's public key (iroh endpoint id), as text.
    pub host_id: String,
    pub secret: [u8; PAIR_SECRET_LEN],
}

impl PairingCode {
    const PREFIX: &'static str = "homeport1:";

    pub fn encode(&self) -> String {
        format!(
            "{}{}:{}",
            Self::PREFIX,
            self.host_id,
            data_encoding::BASE32_NOPAD.encode(&self.secret)
        )
    }

    pub fn decode(s: &str) -> anyhow::Result<Self> {
        let rest = s
            .trim()
            .strip_prefix(Self::PREFIX)
            .ok_or_else(|| anyhow::anyhow!("not a Homeport pairing code"))?;
        let (host_id, secret) = rest
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("pairing code is incomplete"))?;
        if host_id.is_empty() {
            anyhow::bail!("pairing code has no PC id");
        }
        let bytes = data_encoding::BASE32_NOPAD
            .decode(secret.to_ascii_uppercase().as_bytes())
            .map_err(|_| anyhow::anyhow!("pairing code secret is damaged"))?;
        let secret: [u8; PAIR_SECRET_LEN] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("pairing code secret has the wrong length"))?;
        Ok(Self { host_id: host_id.to_string(), secret })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairRequest {
    pub secret: [u8; PAIR_SECRET_LEN],
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PairResponse {
    Accepted { host_name: String },
    Refused { reason: String },
}

// ---------------------------------------------------------------- session --

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
}

/// Phone → PC.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ClientMsg {
    Hello {
        device_name: String,
        /// Codecs the phone can decode in hardware, best first.
        codecs: Vec<Codec>,
        /// Upper bound the phone wants for the picture; the PC scales down to fit.
        max_width: u32,
        max_height: u32,
        bitrate_kbps: u32,
        fps: u32,
    },
    Input(InputEvent),
    /// Ask for a new picture setting (quality slider).
    SetQuality { bitrate_kbps: u32, fps: u32 },
    /// The decoder lost track (e.g. app resumed); restart with a full picture.
    RequestKeyframe,
    Ping { client_time_us: u64 },
    /// Clipboard text copied on the phone.
    Clipboard { text: String },
    Bye,
}

/// PC → phone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum HostMsg {
    Welcome { host_name: String },
    /// A video stream with this format starts on the next video stream the PC opens.
    VideoFormat { codec: Codec, width: u32, height: u32, fps: u32 },
    Pong { client_time_us: u64 },
    Clipboard { text: String },
    /// Something the user should see (plain words).
    Notice { text: String },
    Bye { reason: String },
}

/// Mouse buttons use Linux evdev codes so the PC can pass them straight through.
pub mod button {
    pub const LEFT: u32 = 0x110;
    pub const RIGHT: u32 = 0x111;
    pub const MIDDLE: u32 = 0x112;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum InputEvent {
    /// Trackpad-style movement in PC screen pixels.
    PointerMove { dx: f32, dy: f32 },
    /// Touch-style position, 0.0–1.0 across the shared screen.
    PointerTo { x: f32, y: f32 },
    Button { code: u32, pressed: bool },
    /// Smooth scroll in PC pixels (positive dy = content moves up = scroll down).
    Scroll { dx: f32, dy: f32 },
    /// A key by Linux evdev code (special keys bar, hardware keyboards).
    Key { code: u32, pressed: bool },
    /// Text typed on the phone keyboard; the PC types it character by character.
    Text { text: String },
}

/// Header in front of each video frame on the video stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub len: u32,
    pub pts_us: u64,
    pub keyframe: bool,
}

impl FrameHeader {
    pub const SIZE: usize = 13;

    pub fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut b = [0u8; Self::SIZE];
        b[0..4].copy_from_slice(&self.len.to_le_bytes());
        b[4..12].copy_from_slice(&self.pts_us.to_le_bytes());
        b[12] = self.keyframe as u8;
        b
    }

    pub fn from_bytes(b: &[u8; Self::SIZE]) -> Self {
        Self {
            len: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            pts_us: u64::from_le_bytes(b[4..12].try_into().unwrap()),
            keyframe: b[12] != 0,
        }
    }
}

// ---------------------------------------------------------------- framing --

pub async fn write_msg<W, T>(w: &mut W, msg: &T) -> anyhow::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = postcard::to_stdvec(msg)?;
    let len = u32::try_from(bytes.len())?;
    anyhow::ensure!(len <= MAX_CONTROL_MSG, "message too large");
    let mut buf = Vec::with_capacity(4 + bytes.len());
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(&bytes);
    w.write_all(&buf).await?;
    Ok(())
}

/// Reads one message. `Ok(None)` means the other side closed the stream cleanly.
pub async fn read_msg<R, T>(r: &mut R) -> anyhow::Result<Option<T>>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len);
    anyhow::ensure!(len <= MAX_CONTROL_MSG, "message too large ({len} bytes)");
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).await?;
    Ok(Some(postcard::from_bytes(&buf)?))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    pts_us: u64,
    keyframe: bool,
    data: &[u8],
) -> anyhow::Result<()> {
    let len = u32::try_from(data.len())?;
    anyhow::ensure!(len <= MAX_FRAME, "frame too large");
    w.write_all(&FrameHeader { len, pts_us, keyframe }.to_bytes()).await?;
    w.write_all(data).await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
) -> anyhow::Result<Option<(FrameHeader, Vec<u8>)>> {
    let mut hb = [0u8; FrameHeader::SIZE];
    match r.read_exact(&mut hb).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let h = FrameHeader::from_bytes(&hb);
    anyhow::ensure!(h.len <= MAX_FRAME, "frame too large ({} bytes)", h.len);
    let mut data = vec![0u8; h.len as usize];
    r.read_exact(&mut data).await?;
    Ok(Some((h, data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_code_round_trip() {
        let code = PairingCode { host_id: "abc123".into(), secret: [7u8; PAIR_SECRET_LEN] };
        let s = code.encode();
        assert!(s.starts_with("homeport1:abc123:"));
        assert_eq!(PairingCode::decode(&s).unwrap(), code);
        // Lowercase secrets (some QR readers) still work.
        assert_eq!(PairingCode::decode(&s.to_lowercase()).unwrap().secret, code.secret);
    }

    #[test]
    fn pairing_code_rejects_junk() {
        assert!(PairingCode::decode("hello").is_err());
        assert!(PairingCode::decode("homeport1:").is_err());
        assert!(PairingCode::decode("homeport1::AAAA").is_err());
        assert!(PairingCode::decode("homeport1:abc:AAAA").is_err());
    }

    #[test]
    fn frame_header_round_trip() {
        let h = FrameHeader { len: 1234, pts_us: 99_000_000, keyframe: true };
        assert_eq!(FrameHeader::from_bytes(&h.to_bytes()), h);
    }

    #[tokio::test]
    async fn messages_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        let m = ClientMsg::Input(InputEvent::Scroll { dx: 0.0, dy: -12.5 });
        write_msg(&mut a, &m).await.unwrap();
        write_frame(&mut a, 5, false, b"abc").await.unwrap();
        drop(a);
        let got: ClientMsg = read_msg(&mut b).await.unwrap().unwrap();
        assert_eq!(got, m);
        let (h, d) = read_frame(&mut b).await.unwrap().unwrap();
        assert_eq!((h.pts_us, h.keyframe, d.as_slice()), (5, false, &b"abc"[..]));
        assert!(read_frame(&mut b).await.unwrap().is_none());
    }
}
