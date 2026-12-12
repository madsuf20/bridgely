//! Smart connect over USB. With USB debugging on, the PC forwards a TCP port to the phone
//! (`adb forward`) and both sides tunnel iroh's UDP datagrams through it, each prefixed with its
//! length. The PC end of the tunnel is a UDP socket on 127.0.0.1:[PC_PORT]; while a tunnel is
//! attached the phone advertises that address as one of its own, so the PC's iroh opens a path
//! through it in its NAT traversal round. iroh measures every path and uses the fastest: USB
//! while the cable is in, LAN / direct / relay once it is pulled. Datagrams stay QUIC-encrypted.
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use iroh::endpoint::transports::{FourTuple, PathSelection, PathSelectionContext, PathSelectionData, PathSelector};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

/// The phone's tunnel port (the PC forwards to it).
pub const PORT: u16 = 47_210;
/// The PC end of the tunnel: the phone's address as the PC sees it through the cable.
pub const PC_PORT: u16 = 47_212;

/// Phone: accepts tunnels and relays them to this endpoint's UDP socket; advertises the PC end
/// while at least one tunnel is attached.
pub(crate) async fn serve(ep: iroh::Endpoint, ep_port: u16) {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", PORT)).await else { return };
    let attached = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pc_end = SocketAddr::from(([127, 0, 0, 1], PC_PORT));
    loop {
        let Ok((tcp, _)) = listener.accept().await else { continue };
        let (ep, attached) = (ep.clone(), attached.clone());
        tokio::spawn(async move {
            if attached.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                ep.add_external_addr(pc_end).await;
            }
            let _ = async {
                let udp = UdpSocket::bind("127.0.0.1:0").await?;
                let target = Mutex::new(Some(SocketAddr::from(([127, 0, 0, 1], ep_port))));
                pipe(tcp, Arc::new(udp), target).await
            }
            .await;
            if attached.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                ep.remove_external_addr(&pc_end).await;
            }
        });
    }
}

/// PC: runs the tunnel through `127.0.0.1:fwd` (the adb forward), with its UDP end on
/// `127.0.0.1:udp_port`, until either side closes it.
pub(crate) async fn attach(fwd: u16, udp_port: u16) -> Result<()> {
    let udp = UdpSocket::bind(("127.0.0.1", udp_port)).await?;
    let tcp = TcpStream::connect(("127.0.0.1", fwd)).await?;
    // replies go to whoever (our endpoint) sent the last datagram
    pipe(tcp, Arc::new(udp), Mutex::new(None)).await
}

async fn pipe(tcp: TcpStream, udp: Arc<UdpSocket>, target: Mutex<Option<SocketAddr>>) -> Result<()> {
    tcp.set_nodelay(true)?;
    let (r, w) = tcp.into_split();
    let target = Arc::new(target);
    tokio::select! {
        r = to_udp(r, &udp, &target) => r,
        r = to_tcp(&udp, w, &target) => r,
    }
}

async fn to_udp(mut r: OwnedReadHalf, udp: &UdpSocket, target: &Mutex<Option<SocketAddr>>) -> Result<()> {
    let mut buf = vec![0u8; 65_536];
    loop {
        let len = r.read_u16().await? as usize;
        r.read_exact(&mut buf[..len]).await?;
        let to = *target.lock().unwrap();
        if let Some(to) = to {
            let _ = udp.send_to(&buf[..len], to).await; // a lost datagram is QUIC's to repair
        }
    }
}

async fn to_tcp(udp: &UdpSocket, mut w: OwnedWriteHalf, target: &Mutex<Option<SocketAddr>>) -> Result<()> {
    let mut buf = vec![0u8; 65_536];
    loop {
        let (len, from) = udp.recv_from(&mut buf).await?;
        if from.ip().is_loopback() {
            target.lock().unwrap().get_or_insert(from);
        }
        w.write_u16(len as u16).await?;
        w.write_all(&buf[..len]).await?;
    }
}

/// iroh's default choice (lowest RTT, IPv6 favoured by 3 ms, relay last, switching only for a
/// 5 ms gain) with one rule on top: the USB tunnel, a loopback path, wins whenever it is open.
/// Without it iroh keeps the LAN path it already has, and closes the tunnel's.
#[derive(Debug, Default)]
pub(crate) struct UsbFirst;

impl PathSelector for UsbFirst {
    fn select(&self, ctx: &PathSelectionContext<'_>) -> PathSelection {
        let current = ctx.current();
        let mut best: Option<(PathSelectionData<'_>, (u8, i128))> = None;
        let mut current_key = None;
        for p in ctx.paths() {
            let Some(stats) = p.stats() else { continue };
            let key = rank(p.network_path(), stats.rtt);
            if Some(p.network_path()) == current && current_key.is_none_or(|c| key < c) {
                current_key = Some(key);
            }
            if best.as_ref().is_none_or(|(_, b)| key < *b) {
                best = Some((p, key));
            }
        }
        let mut selection = PathSelection::none();
        if let Some((p, (tier, rtt))) = best {
            match current_key {
                Some((cur_tier, cur_rtt)) if cur_tier == tier && rtt + 5_000_000 > cur_rtt => {} // keep: not worth a switch
                _ => selection.set(&p),
            }
        }
        selection
    }
}

/// (tier, RTT in ns with bias): the tunnel, then direct paths, then relays.
fn rank(path: &FourTuple, rtt: std::time::Duration) -> (u8, i128) {
    let ns = rtt.as_nanos() as i128;
    match path {
        FourTuple::Ip { remote, .. } if remote.ip().is_loopback() => (0, ns),
        FourTuple::Ip { remote, .. } if remote.is_ipv6() => (1, ns - 3_000_000),
        FourTuple::Ip { .. } | FourTuple::Custom { .. } => (1, ns),
        FourTuple::Relay { .. } => (2, ns),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A datagram sent to the PC end comes out at the phone's "endpoint" and the reply goes back.
    #[tokio::test]
    async fn datagrams_cross_the_tunnel() {
        let phone_ep = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let ep_port = phone_ep.local_addr().unwrap().port();
        // the phone side on its own port (PORT may be taken on a dev machine)
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fwd = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            pipe(tcp, Arc::new(udp), Mutex::new(Some(SocketAddr::from(([127, 0, 0, 1], ep_port))))).await
        });
        let probe = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let pc_end = probe.local_addr().unwrap();
        drop(probe);
        tokio::spawn(attach(fwd, pc_end.port()));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let phone_addr = pc_end;
        let pc_ep = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        pc_ep.send_to(b"hello", phone_addr).await.unwrap();
        let mut buf = [0u8; 16];
        let (n, from) = phone_ep.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"hello");
        phone_ep.send_to(b"hi back", from).await.unwrap();
        let (n, from) = pc_ep.recv_from(&mut buf).await.unwrap();
        assert_eq!((&buf[..n], from), (&b"hi back"[..], phone_addr));
    }

    #[test]
    fn tunnel_ranks_before_lan_and_relay() {
        use std::time::Duration;
        let ip = |a: &str| FourTuple::Ip { remote: a.parse().unwrap(), local: None };
        let usb = rank(&ip("127.0.0.1:47212"), Duration::from_millis(9));
        let lan = rank(&ip("192.168.1.5:5000"), Duration::from_millis(2));
        let v6 = rank(&ip("[2404::1]:5000"), Duration::from_millis(4));
        assert!(usb < lan && usb < v6);
        assert!(v6 < lan, "IPv6 keeps its 3 ms head start");
    }
}
