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
/// QUIC protocol name for sending files to the PC without a remote-control
/// session (the phone's Share menu).
pub const ALPN_FILES: &[u8] = b"homeport/files/1";

/// Largest control message accepted. Video does not use this path.
pub const MAX_CONTROL_MSG: u32 = 64 * 1024;
/// Largest single encoded video frame accepted.
pub const MAX_FRAME: u32 = 16 * 1024 * 1024;

/// Largest clipboard text sent either way (it travels as a control message).
pub const MAX_CLIPBOARD: usize = 60 * 1024;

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
        /// The phone draws the mouse pointer itself from [`HostMsg::Cursor`] and
        /// [`HostMsg::CursorShape`], so the PC leaves it out of the picture.
        /// Added in 0.4: older phones don't send it (see [`decode_client_msg`]),
        /// and older PCs ignore it.
        draws_cursor: bool,
        /// The phone plays the PC's sound ([`HostMsg::AudioStart`], then audio
        /// datagrams, see [`audio_datagram`]). Added in 0.5.
        audio: bool,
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
    /// Where the mouse pointer's tip is, as a fraction of the picture (0–1).
    /// Sent only to phones that draw the pointer, whenever it moves.
    Cursor { x: f32, y: f32, visible: bool },
    /// What the mouse pointer looks like: `width`×`height` RGBA pixels (not
    /// premultiplied), tip at (`hot_x`, `hot_y`). The pointer is drawn at
    /// `width / screen_width` of the picture's width.
    CursorShape {
        width: u16,
        height: u16,
        hot_x: u16,
        hot_y: u16,
        screen_width: u32,
        screen_height: u32,
        rgba: Vec<u8>,
    },
    /// The PC's sound starts: Opus packets of [`AUDIO_FRAME_MS`] each arrive as
    /// QUIC datagrams (see [`audio_datagram`]). Sent only to phones that asked.
    AudioStart { sample_rate: u32, channels: u8 },
}

/// Length of the sound in each audio datagram.
pub const AUDIO_FRAME_MS: u32 = 10;
/// First byte of an audio datagram (other kinds may follow later).
pub const DATAGRAM_AUDIO: u8 = 1;

/// One audio datagram: [`DATAGRAM_AUDIO`], the capture time in µs (u64, little
/// endian, the PC's clock like video frames), then one Opus packet.
pub fn audio_datagram(pts_us: u64, opus: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(9 + opus.len());
    v.push(DATAGRAM_AUDIO);
    v.extend_from_slice(&pts_us.to_le_bytes());
    v.extend_from_slice(opus);
    v
}

/// Reads an audio datagram: (capture time in µs, Opus packet).
pub fn parse_audio_datagram(d: &[u8]) -> Option<(u64, &[u8])> {
    if d.len() < 9 || d[0] != DATAGRAM_AUDIO {
        return None;
    }
    Some((u64::from_le_bytes(d[1..9].try_into().ok()?), &d[9..]))
}

/// The hello from phones before 0.4, which had no `draws_cursor`.
#[derive(Deserialize)]
enum Hello03 {
    Hello { device_name: String, codecs: Vec<Codec>, max_width: u32, max_height: u32, bitrate_kbps: u32, fps: u32 },
}

/// The hello from 0.4 phones, which had no `audio`.
#[derive(Deserialize)]
enum Hello04 {
    Hello {
        device_name: String,
        codecs: Vec<Codec>,
        max_width: u32,
        max_height: u32,
        bitrate_kbps: u32,
        fps: u32,
        draws_cursor: bool,
    },
}

/// Decodes a message from the phone, including the shorter hellos of older phones.
pub fn decode_client_msg(buf: &[u8]) -> anyhow::Result<ClientMsg> {
    let e = match postcard::from_bytes(buf) {
        Ok(m) => return Ok(m),
        Err(e) => e,
    };
    if let Ok(Hello04::Hello { device_name, codecs, max_width, max_height, bitrate_kbps, fps, draws_cursor }) =
        postcard::from_bytes(buf)
    {
        return Ok(ClientMsg::Hello {
            device_name,
            codecs,
            max_width,
            max_height,
            bitrate_kbps,
            fps,
            draws_cursor,
            audio: false,
        });
    }
    if let Ok(Hello03::Hello { device_name, codecs, max_width, max_height, bitrate_kbps, fps }) = postcard::from_bytes(buf) {
        return Ok(ClientMsg::Hello {
            device_name,
            codecs,
            max_width,
            max_height,
            bitrate_kbps,
            fps,
            draws_cursor: false,
            audio: false,
        });
    }
    Err(e.into())
}

// ------------------------------------------------------------------ files --
//
// Each file travels on its own two-way stream, opened by the sender:
// sender → receiver: a [`FileOffer`], then exactly `size` bytes, then the end
// of the stream; receiver → sender: one [`FileReply`] once the file is stored.

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileOffer {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum FileReply {
    /// Stored under this name (it may differ if the name was taken).
    Saved { name: String },
    Refused { reason: String },
}

/// Makes a received file name safe to save: no folders, no hidden or empty
/// names, no control characters, at most 120 characters (keeping the extension).
pub fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut n: String = base.chars().filter(|c| !c.is_control()).collect();
    n = n.trim().trim_start_matches('.').trim().to_string();
    if n.is_empty() {
        return "file".into();
    }
    if n.chars().count() > 120 {
        let (stem, ext) = match n.rfind('.') {
            Some(i) if n.len() - i <= 16 => (n[..i].to_string(), n[i..].to_string()),
            _ => (n.clone(), String::new()),
        };
        let keep = 120 - ext.chars().count();
        n = stem.chars().take(keep).collect::<String>() + &ext;
    }
    n
}

/// Copies exactly `len` bytes, calling `progress` with the running total.
pub async fn copy_exact<R, W, F>(r: &mut R, w: &mut W, len: u64, mut progress: F) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    F: FnMut(u64),
{
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    while done < len {
        let want = (len - done).min(buf.len() as u64) as usize;
        let n = r.read(&mut buf[..want]).await?;
        anyhow::ensure!(n > 0, "the file ended early");
        w.write_all(&buf[..n]).await?;
        done += n as u64;
        progress(done);
    }
    w.flush().await?;
    Ok(())
}

/// Sends one file on a fresh stream (offer, bytes, then waits for the reply).
/// `finish` ends the sending side once all bytes are written.
/// Returns the name the other side saved it under.
pub async fn send_file<S, R, D, F, E>(
    send: &mut S,
    recv: &mut R,
    finish: E,
    name: &str,
    size: u64,
    data: &mut D,
    progress: F,
) -> anyhow::Result<String>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    D: AsyncRead + Unpin,
    F: FnMut(u64),
    E: FnOnce(&mut S) -> anyhow::Result<()>,
{
    let sent = async {
        write_msg(send, &FileOffer { name: name.to_string(), size }).await?;
        copy_exact(data, send, size, progress).await?;
        finish(send)
    }
    .await;
    // The reply explains a refusal even when sending was cut short.
    let wait = if sent.is_ok() { 600 } else { 3 };
    let reply = tokio::time::timeout(std::time::Duration::from_secs(wait), read_msg::<_, FileReply>(recv)).await;
    match reply {
        Ok(Ok(Some(FileReply::Saved { name }))) => {
            sent?;
            Ok(name)
        }
        Ok(Ok(Some(FileReply::Refused { reason }))) => anyhow::bail!(reason),
        _ => {
            sent?;
            anyhow::bail!("the other side didn't confirm the file")
        }
    }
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
    match read_raw(r).await? {
        Some(buf) => Ok(Some(postcard::from_bytes(&buf)?)),
        None => Ok(None),
    }
}

/// Reads one message from the phone (see [`decode_client_msg`]).
pub async fn read_client_msg<R: AsyncRead + Unpin>(r: &mut R) -> anyhow::Result<Option<ClientMsg>> {
    match read_raw(r).await? {
        Some(buf) => Ok(Some(decode_client_msg(&buf)?)),
        None => Ok(None),
    }
}

/// Reads one message's bytes.
async fn read_raw<R: AsyncRead + Unpin>(r: &mut R) -> anyhow::Result<Option<Vec<u8>>> {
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
    Ok(Some(buf))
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

    #[test]
    fn file_names_are_cleaned() {
        assert_eq!(clean_file_name("photo.jpg"), "photo.jpg");
        assert_eq!(clean_file_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_file_name("C:\\Users\\x\\a b.txt"), "a b.txt");
        assert_eq!(clean_file_name(".bashrc"), "bashrc");
        assert_eq!(clean_file_name("  \u{7}  "), "file");
        assert_eq!(clean_file_name("dir/"), "file");
        let long = format!("{}.tar.gz", "a".repeat(300));
        let c = clean_file_name(&long);
        assert_eq!(c.chars().count(), 120);
        assert!(c.ends_with(".gz"));
    }

    #[tokio::test]
    async fn file_round_trip() {
        // Two pipes stand in for the two directions of a stream.
        let (mut to_rx, mut rx_in) = tokio::io::duplex(1 << 16);
        let (mut rx_out, mut from_rx) = tokio::io::duplex(1 << 16);
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let expect = body.clone();
        let receiver = tokio::spawn(async move {
            let offer: FileOffer = read_msg(&mut rx_in).await.unwrap().unwrap();
            let mut got = Vec::new();
            copy_exact(&mut rx_in, &mut got, offer.size, |_| {}).await.unwrap();
            write_msg(&mut rx_out, &FileReply::Saved { name: format!("{} (1)", offer.name) }).await.unwrap();
            got
        });
        let mut last = 0;
        let saved = send_file(
            &mut to_rx,
            &mut from_rx,
            |_| Ok(()),
            "a.bin",
            body.len() as u64,
            &mut body.as_slice(),
            |d| last = d,
        )
        .await
        .unwrap();
        assert_eq!(saved, "a.bin (1)");
        assert_eq!(last, expect.len() as u64);
        assert_eq!(receiver.await.unwrap(), expect);
    }

    #[tokio::test]
    async fn refused_file_reports_the_reason() {
        let (mut to_rx, _rx_in) = tokio::io::duplex(1 << 16);
        let (mut rx_out, mut from_rx) = tokio::io::duplex(1 << 16);
        write_msg(&mut rx_out, &FileReply::Refused { reason: "paused".into() }).await.unwrap();
        let e = send_file(&mut to_rx, &mut from_rx, |_| Ok(()), "a", 3, &mut &b"abc"[..], |_| {}).await.unwrap_err();
        assert_eq!(e.to_string(), "paused");
    }

    #[tokio::test]
    async fn short_file_is_an_error() {
        let mut out = Vec::new();
        assert!(copy_exact(&mut &b"ab"[..], &mut out, 5, |_| {}).await.is_err());
    }

    #[test]
    fn old_and_new_hellos() {
        #[derive(Serialize)]
        enum Old {
            Hello { device_name: String, codecs: Vec<Codec>, max_width: u32, max_height: u32, bitrate_kbps: u32, fps: u32 },
        }
        let old = postcard::to_stdvec(&Old::Hello {
            device_name: "p".into(),
            codecs: vec![Codec::Hevc],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 4,
        })
        .unwrap();
        let ClientMsg::Hello { draws_cursor, fps, audio, .. } = decode_client_msg(&old).unwrap() else { panic!() };
        assert!(!draws_cursor && !audio);
        assert_eq!(fps, 4);
        #[derive(Serialize)]
        enum V04 {
            Hello {
                device_name: String,
                codecs: Vec<Codec>,
                max_width: u32,
                max_height: u32,
                bitrate_kbps: u32,
                fps: u32,
                draws_cursor: bool,
            },
        }
        let v04 = postcard::to_stdvec(&V04::Hello {
            device_name: "p".into(),
            codecs: vec![],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 5,
            draws_cursor: true,
        })
        .unwrap();
        let ClientMsg::Hello { draws_cursor, fps, audio, .. } = decode_client_msg(&v04).unwrap() else { panic!() };
        assert!(draws_cursor && !audio);
        assert_eq!(fps, 5);
        let new = ClientMsg::Hello {
            device_name: "p".into(),
            codecs: vec![Codec::H264],
            max_width: 1,
            max_height: 2,
            bitrate_kbps: 3,
            fps: 4,
            draws_cursor: true,
            audio: true,
        };
        let bytes = postcard::to_stdvec(&new).unwrap();
        assert_eq!(decode_client_msg(&bytes).unwrap(), new);
        // A PC before 0.4 reads the new hello as the old one (the extra byte is ignored).
        #[derive(Deserialize)]
        #[allow(dead_code)]
        enum OldReader {
            Hello { device_name: String, codecs: Vec<Codec>, max_width: u32, max_height: u32, bitrate_kbps: u32, fps: u32 },
        }
        let OldReader::Hello { fps, .. } = postcard::from_bytes::<OldReader>(&bytes).unwrap();
        assert_eq!(fps, 4);
    }

    #[test]
    fn audio_datagrams() {
        let d = audio_datagram(123_456, b"opus");
        assert_eq!(parse_audio_datagram(&d), Some((123_456, &b"opus"[..])));
        assert_eq!(parse_audio_datagram(&d[..5]), None);
        assert_eq!(parse_audio_datagram(&[9, 0, 0, 0, 0, 0, 0, 0, 0, 1]), None);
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
