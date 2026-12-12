//! LAN address lookup: lets paired devices on the same network find each other without internet.
//!
//! Every few seconds each node broadcasts its direct IP addresses on UDP [`PORT`], signed with its
//! node key. A receiver adds the addresses of *trusted* peers to iroh's [`MemoryLookup`]; iroh then
//! dials them like any other address. The signature keeps others from steering a peer's address,
//! and QUIC still authenticates the key on connect, so a forged packet can at most waste a dial.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iroh::address_lookup::MemoryLookup;
use iroh::{EndpointAddr, EndpointId, PublicKey, SecretKey, TransportAddr};
use iroh::Signature;
use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;

pub const PORT: u16 = 47820;
const MAGIC: &[u8] = b"BRGLY-LAN2";
const INTERVAL: Duration = Duration::from_secs(5);
/// Announcements older than this (or this far in the future) are ignored: no replays.
const MAX_SKEW_MS: u64 = 120_000;

#[derive(Serialize, Deserialize)]
struct Announce {
    id: [u8; 32],
    addrs: Vec<SocketAddr>,
    ts_ms: u64,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn encode(key: &SecretKey, addrs: Vec<SocketAddr>, ts_ms: u64) -> Vec<u8> {
    let body = postcard::to_stdvec(&Announce { id: *key.public().as_bytes(), addrs, ts_ms }).expect("announce serializes");
    let sig = key.sign(&body);
    [MAGIC, &sig.to_bytes(), &body].concat()
}

/// The announced address of a validly signed, fresh packet.
pub fn decode(packet: &[u8], now_ms: u64) -> Option<EndpointAddr> {
    let rest = packet.strip_prefix(MAGIC)?;
    if rest.len() < Signature::LENGTH {
        return None;
    }
    let (sig, body) = rest.split_at(Signature::LENGTH);
    let a: Announce = postcard::from_bytes(body).ok()?;
    if a.ts_ms.abs_diff(now_ms) > MAX_SKEW_MS {
        return None;
    }
    let id = PublicKey::from_bytes(&a.id).ok()?;
    id.verify(body, &Signature::from_bytes(sig.try_into().ok()?)).ok()?;
    Some(EndpointAddr::from_parts(id, a.addrs.into_iter().map(TransportAddr::Ip)))
}

fn socket() -> std::io::Result<UdpSocket> {
    let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None)?;
    // several Bridgely nodes on one machine (tests, two users) must all hear the broadcast
    s.set_reuse_address(true)?;
    s.set_broadcast(true)?;
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT)).into())?;
    UdpSocket::from_std(s.into())
}

/// Runs forever: announces `ep`'s direct addresses and feeds trusted peers' announcements to `lookup`.
pub async fn run(ep: iroh::Endpoint, key: SecretKey, lookup: MemoryLookup, trusted: Arc<dyn Fn(EndpointId) -> bool + Send + Sync>) {
    let sock = match socket() {
        Ok(s) => s,
        Err(_) => return, // no LAN lookup (port blocked): relay and DNS lookup still work
    };
    let me = ep.id();
    let mut buf = vec![0u8; 2048];
    let mut tick = tokio::time::interval(INTERVAL);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let addrs: Vec<SocketAddr> = ep.addr().addrs.iter().filter_map(|a| match a {
                    TransportAddr::Ip(ip) => Some(*ip),
                    _ => None,
                }).collect();
                if addrs.is_empty() { continue; }
                let packet = encode(&key, addrs, now_ms());
                let _ = sock.send_to(&packet, (Ipv4Addr::BROADCAST, PORT)).await;
                // the broadcast does not always loop back to this machine
                let _ = sock.send_to(&packet, (Ipv4Addr::LOCALHOST, PORT)).await;
            }
            got = sock.recv_from(&mut buf) => {
                let Ok((n, _)) = got else { continue };
                if let Some(addr) = decode(&buf[..n], now_ms()) {
                    if addr.id != me && trusted(addr.id) {
                        lookup.set_endpoint_info(addr);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_announce_roundtrip_and_rejects() {
        let key = SecretKey::generate();
        let addrs = vec!["192.168.1.5:1234".parse().unwrap()];
        let p = encode(&key, addrs.clone(), 1_000_000);
        let got = decode(&p, 1_000_000).unwrap();
        assert_eq!(got.id, key.public());
        assert!(got.addrs.contains(&TransportAddr::Ip(addrs[0])));
        // stale
        assert!(decode(&p, 1_000_000 + MAX_SKEW_MS + 1).is_none());
        // tampered address
        let mut bad = p.clone();
        let last = bad.len() - 2;
        bad[last] ^= 1;
        assert!(decode(&bad, 1_000_000).is_none());
        // another key cannot claim this id
        let other = SecretKey::generate();
        let forged = encode(&other, addrs, 1_000_000);
        let mut swapped = forged.clone();
        let off = MAGIC.len() + Signature::LENGTH;
        swapped[off..off + 32].copy_from_slice(key.public().as_bytes());
        assert!(decode(&swapped, 1_000_000).is_none());
    }
}
