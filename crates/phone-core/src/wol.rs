//! Sending Wake-on-LAN packets on the local network. Used by the phone when it
//! is on the home Wi-Fi, and by the wake helper for phones that are away.

use anyhow::Result;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::Duration;

/// Ports PCs listen on for wake packets (the network card checks every packet,
/// so the port hardly matters; these two are the usual ones).
const PORTS: [u16; 2] = [9, 7];
/// Each packet goes out this many times: Wi-Fi can drop a broadcast now and then.
const ROUNDS: usize = 3;

/// Sends the wake packet for each card to the whole local network
/// (255.255.255.255) and to each extra broadcast address given (the home
/// network's own, like 192.168.1.255, which some routers pass more reliably).
/// Returns how many packets went out; fails only if none could be sent.
pub fn send_wake(macs: &[[u8; 6]], broadcasts: &[Ipv4Addr]) -> Result<u32> {
    let macs: Vec<[u8; 6]> = macs.iter().copied().filter(homeport_proto::wakeable_mac).collect();
    anyhow::ensure!(!macs.is_empty(), "no network card to wake");
    let mut targets = vec![Ipv4Addr::BROADCAST];
    for b in broadcasts {
        if !b.is_unspecified() && !b.is_loopback() && !targets.contains(b) {
            targets.push(*b);
        }
    }
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_broadcast(true)?;
    let (mut sent, mut last_err) = (0u32, None);
    for round in 0..ROUNDS {
        if round > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        for mac in &macs {
            let packet = homeport_proto::magic_packet(*mac);
            for ip in &targets {
                for port in PORTS {
                    match sock.send_to(&packet, SocketAddrV4::new(*ip, port)) {
                        Ok(_) => sent += 1,
                        Err(e) => last_err = Some(e),
                    }
                }
            }
        }
    }
    match (sent, last_err) {
        (0, Some(e)) => Err(anyhow::anyhow!("couldn't send on the local network: {e}")),
        _ => Ok(sent),
    }
}

/// Reads "a,b,c" lists of IPv4 addresses, skipping anything else.
pub fn parse_ipv4_list(s: &str) -> Vec<Ipv4Addr> {
    s.split(',').filter_map(|p| p.trim().parse().ok()).collect()
}

/// Reads "aa:bb:..,cc:dd:.." lists of network card addresses, skipping anything else.
pub fn parse_mac_list(s: &str) -> Vec<[u8; 6]> {
    s.split(',').filter_map(homeport_proto::parse_mac).filter(homeport_proto::wakeable_mac).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists() {
        assert_eq!(parse_ipv4_list("192.168.1.255, x,10.0.0.255,"), vec![
            Ipv4Addr::new(192, 168, 1, 255),
            Ipv4Addr::new(10, 0, 0, 255)
        ]);
        assert_eq!(parse_mac_list("34:5a:60:7c:ca:2e,ff:ff:ff:ff:ff:ff,junk"), vec![[0x34, 0x5a, 0x60, 0x7c, 0xca, 0x2e]]);
        assert!(parse_mac_list("").is_empty());
    }

    #[test]
    fn refuses_nothing_to_wake() {
        assert!(send_wake(&[], &[]).is_err());
        assert!(send_wake(&[[0xff; 6]], &[]).is_err());
    }
}
