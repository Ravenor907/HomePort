//! Homeport phone core: networking and security for the Android app.

pub mod client;
pub mod helper;
mod jni_api;
mod jni_helper;
pub mod wol;

pub use client::{Client, ConnectOptions, Event, Paired, Session, generate_key};

/// Encodes an event for the app: one type byte, then the fields
/// (little-endian numbers, UTF-8 text).
pub fn encode_event(ev: &Event) -> Vec<u8> {
    let mut b = Vec::new();
    match ev {
        Event::Frame { pts_us, keyframe, data } => {
            b.reserve(10 + data.len());
            b.push(1);
            b.push(*keyframe as u8);
            b.extend_from_slice(&pts_us.to_le_bytes());
            b.extend_from_slice(data);
        }
        Event::VideoFormat { codec, width, height, fps } => {
            b.push(2);
            b.push(match codec {
                homeport_proto::Codec::H264 => 0,
                homeport_proto::Codec::Hevc => 1,
            });
            b.extend_from_slice(&width.to_le_bytes());
            b.extend_from_slice(&height.to_le_bytes());
            b.extend_from_slice(&fps.to_le_bytes());
        }
        Event::Notice(t) => {
            b.push(3);
            b.extend_from_slice(t.as_bytes());
        }
        Event::Closed(t, lost) => {
            // The flag byte says the connection itself broke (the app may try
            // again); 0 when the PC ended the session on purpose.
            b.push(4);
            b.push(*lost as u8);
            b.extend_from_slice(t.as_bytes());
        }
        Event::Latency { rtt_ms } => {
            b.push(5);
            b.extend_from_slice(&rtt_ms.to_le_bytes());
        }
        Event::Connected { host_name } => {
            b.push(6);
            b.extend_from_slice(host_name.as_bytes());
        }
        Event::Clipboard(t) => {
            b.push(7);
            b.extend_from_slice(t.as_bytes());
        }
        Event::Transfer { id, incoming, name, done, total } => {
            b.push(8);
            b.extend_from_slice(&id.to_le_bytes());
            b.push(*incoming as u8);
            b.extend_from_slice(&done.to_le_bytes());
            b.extend_from_slice(&total.to_le_bytes());
            b.extend_from_slice(name.as_bytes());
        }
        Event::TransferDone { id, incoming, name, ok, detail } => {
            b.push(9);
            b.extend_from_slice(&id.to_le_bytes());
            b.push(*incoming as u8);
            b.push(*ok as u8);
            b.extend_from_slice(&(name.len() as u32).to_le_bytes());
            b.extend_from_slice(name.as_bytes());
            b.extend_from_slice(detail.as_bytes());
        }
        Event::Cursor { x, y, visible } => {
            b.push(10);
            b.extend_from_slice(&x.to_le_bytes());
            b.extend_from_slice(&y.to_le_bytes());
            b.push(*visible as u8);
        }
        Event::CursorShape { width, height, hot_x, hot_y, screen_width, screen_height, rgba } => {
            b.reserve(17 + rgba.len());
            b.push(11);
            for v in [width, height, hot_x, hot_y] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&screen_width.to_le_bytes());
            b.extend_from_slice(&screen_height.to_le_bytes());
            b.extend_from_slice(rgba);
        }
        Event::AudioStart { sample_rate, channels } => {
            b.push(12);
            b.extend_from_slice(&sample_rate.to_le_bytes());
            b.push(*channels);
        }
        Event::WakeInfo { macs } => {
            // The addresses as text, comma-separated (stored as-is by the app).
            b.push(13);
            let text = macs.iter().map(homeport_proto::mac_to_string).collect::<Vec<_>>().join(",");
            b.extend_from_slice(text.as_bytes());
        }
        Event::Features { bits, shortcuts, game_mode } => {
            // Bits, Game Mode, then one byte per shortcut (its number).
            b.push(14);
            b.extend_from_slice(&bits.to_le_bytes());
            b.push(*game_mode as u8);
            b.extend(shortcuts.iter().map(|s| s.number()));
        }
        Event::Screens { screens, current } => {
            // The current one, then one line per screen: "name\twidth\theight".
            b.push(15);
            b.extend_from_slice(&current.to_le_bytes());
            let text = screens
                .iter()
                .map(|s| format!("{}\t{}\t{}", s.name.replace(['\t', '\n'], " "), s.width, s.height))
                .collect::<Vec<_>>()
                .join("\n");
            b.extend_from_slice(text.as_bytes());
        }
        Event::TextFocus { active } => {
            // One byte: 1 when a text box on the PC has keyboard focus (the phone can open
            // its keyboard), 0 when none has (it can close it).
            b.push(16);
            b.push(*active as u8);
        }
        Event::ClipboardState { on } => {
            // One byte: 1 when the PC's clipboard works, 0 when it does not.
            b.push(17);
            b.push(*on as u8);
        }
        Event::FilesWaiting { count } => {
            // How many files wait on the PC, as a fixed four bytes (the same
            // layout the transfer numbers above use, so the app reads them the
            // same way).
            b.push(18);
            b.extend_from_slice(&count.to_le_bytes());
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_encoding() {
        let f = encode_event(&Event::Frame { pts_us: 258, keyframe: true, data: vec![9, 8] });
        assert_eq!(f, vec![1, 1, 2, 1, 0, 0, 0, 0, 0, 0, 9, 8]);
        let v = encode_event(&Event::VideoFormat {
            codec: homeport_proto::Codec::Hevc,
            width: 1920,
            height: 1080,
            fps: 60,
        });
        assert_eq!(v[0..2], [2, 1]);
        assert_eq!(u32::from_le_bytes(v[2..6].try_into().unwrap()), 1920);
        assert_eq!(encode_event(&Event::Closed("x".into(), false)), vec![4, 0, b'x']);
        assert_eq!(encode_event(&Event::Closed("x".into(), true)), vec![4, 1, b'x']);
        assert_eq!(encode_event(&Event::Clipboard("hi".into())), vec![7, b'h', b'i']);
        let t = encode_event(&Event::Transfer { id: 3, incoming: true, name: "a".into(), done: 5, total: 9 });
        assert_eq!(t, vec![8, 3, 0, 0, 0, 1, 5, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, b'a']);
        let d = encode_event(&Event::TransferDone {
            id: 3,
            incoming: false,
            name: "ab".into(),
            ok: true,
            detail: "x".into(),
        });
        assert_eq!(d, vec![9, 3, 0, 0, 0, 0, 1, 2, 0, 0, 0, b'a', b'b', b'x']);
        assert_eq!(
            encode_event(&Event::AudioStart { sample_rate: 48000, channels: 2 }),
            vec![12, 0x80, 0xbb, 0, 0, 2]
        );
        let w = encode_event(&Event::WakeInfo { macs: vec![[0x34, 0x5a, 0x60, 0x7c, 0xca, 0x2e], [1, 2, 3, 4, 5, 6]] });
        assert_eq!(w[0], 13);
        assert_eq!(&w[1..], b"34:5a:60:7c:ca:2e,01:02:03:04:05:06");
        let c = encode_event(&Event::Cursor { x: 0.5, y: 1.0, visible: true });
        assert_eq!(c[0], 10);
        assert_eq!(f32::from_le_bytes(c[1..5].try_into().unwrap()), 0.5);
        assert_eq!(f32::from_le_bytes(c[5..9].try_into().unwrap()), 1.0);
        assert_eq!(c[9..], [1]);
        let s = encode_event(&Event::CursorShape {
            width: 1,
            height: 2,
            hot_x: 3,
            hot_y: 4,
            screen_width: 2560,
            screen_height: 1440,
            rgba: vec![7; 8],
        });
        assert_eq!(s[..9], [11, 1, 0, 2, 0, 3, 0, 4, 0]);
        assert_eq!(u32::from_le_bytes(s[9..13].try_into().unwrap()), 2560);
        assert_eq!(u32::from_le_bytes(s[13..17].try_into().unwrap()), 1440);
        assert_eq!(s[17..], [7; 8]);
        let f = encode_event(&Event::Features {
            bits: 3,
            shortcuts: vec![homeport_proto::Shortcut::SwitchWindow, homeport_proto::Shortcut::Lock],
            game_mode: true,
        });
        assert_eq!(f, vec![14, 3, 0, 0, 0, 1, 0, 4]);
        let sc = encode_event(&Event::Screens {
            screens: vec![
                homeport_proto::ScreenInfo { name: "DP-1".into(), width: 2560, height: 1440 },
                homeport_proto::ScreenInfo { name: "HDMI\t2".into(), width: 1920, height: 1080 },
            ],
            current: 1,
        });
        assert_eq!(sc[..5], [15, 1, 0, 0, 0]);
        assert_eq!(&sc[5..], b"DP-1\t2560\t1440\nHDMI 2\t1920\t1080");
        assert_eq!(encode_event(&Event::TextFocus { active: true }), vec![16, 1]);
        assert_eq!(encode_event(&Event::TextFocus { active: false }), vec![16, 0]);
        assert_eq!(encode_event(&Event::ClipboardState { on: true }), vec![17, 1]);
        assert_eq!(encode_event(&Event::ClipboardState { on: false }), vec![17, 0]);
        // FilesWaiting is the newest number (18) and carries the count as four
        // little-endian bytes, like the transfer numbers above.
        assert_eq!(encode_event(&Event::FilesWaiting { count: 2 }), vec![18, 2, 0, 0, 0]);
        assert_eq!(encode_event(&Event::FilesWaiting { count: 0 }), vec![18, 0, 0, 0, 0]);
    }
}
