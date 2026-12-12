//! Bridgely core: iroh endpoint, pairing (code + OTP), trusted peers, one live link per peer,
//! typed app messages, files (offer / accept / BLAKE3-verified resume) and screen streams.
//!
//! The API is sync + an event callback, so it maps directly onto UniFFI (Android) and onto
//! Tauri commands/events (Windows).

mod files;
pub mod lan;
pub mod usb;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use iroh::address_lookup::MemoryLookup;
use iroh::endpoint::{Connection, Incoming, RecvStream, SendStream, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

pub use bridgely_proto as proto;
use proto::{ALPN, Frame, PROTO_VERSION, Ticket, expect_hello};
pub use proto::{AppMsg, PathKind, Platform, ScreenFormat};

const PAIR_TOKEN_TTL: Duration = Duration::from_secs(300);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// A link that hears nothing (not even the 15 s pings) for this long is dropped and redialed.
const LINK_SILENCE: Duration = Duration::from_secs(45);
/// Time for the user to type the OTP, and how many tries they get.
const OTP_TIMEOUT: Duration = Duration::from_secs(120);
const OTP_ATTEMPTS: u8 = 3;
/// Sent as the Pair token on reconnects between already trusted devices.
const NO_TOKEN: [u8; 16] = [0; 16];
const KEY_FILE: &str = "node.key";
/// Prefix of a key file whose content went through a [`KeyProtector`].
const PROTECTED_KEY: &[u8] = b"BRK2";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", content = "data")]
pub enum Event {
    Online,
    Paired { peer: String },
    /// Host side of a pairing: show this OTP; the other device must type it.
    PairOtp { peer: String, code: String },
    /// The OTP shown for [Event::PairOtp] is no longer needed (paired, failed or cancelled).
    PairOtpEnd,
    /// Joiner side: ask the user for the OTP shown on `peer`, then call [Node::submit_otp].
    OtpRequired { peer: String, attempts_left: u8 },
    Connected { peer: String, platform: Platform },
    Disconnected { peer: String, reason: String },
    App(AppMsg),
    /// A file the peer wants to send; answer with [Node::answer_file] (unless auto-accepted).
    FileOffer { id: u64, name: String, size: u64 },
    FileProgress { id: u64, name: String, done: u64, total: u64, incoming: bool },
    FileReceived { id: u64, name: String, path: String },
    FileSent { id: u64, name: String },
    FileFailed { id: u64, name: String, reason: String, incoming: bool },
    /// The peer started sending its screen; frames follow as [Event::ScreenFrame].
    ScreenStarted { format: ScreenFormat },
    ScreenFrame { ts_us: u64, flags: u8, data: Vec<u8> },
    ScreenEnded,
    /// How the link runs now (LAN, USB, direct over the internet, or relayed); sent when it changes.
    Path { kind: PathKind },
    Error(String),
}

/// Encrypts the node key at rest (DPAPI on Windows, Android Keystore on the phone).
pub trait KeyProtector: Send + Sync {
    fn protect(&self, data: &[u8]) -> Result<Vec<u8>>;
    fn unprotect(&self, data: &[u8]) -> Result<Vec<u8>>;
}

pub struct Config {
    pub data_dir: PathBuf,
    pub download_dir: PathBuf,
    pub name: String,
    pub platform: Platform,
    pub key_protector: Option<Arc<dyn KeyProtector>>,
    /// Accept files from trusted devices without asking.
    pub auto_accept_files: bool,
    /// Free bytes on the volume of a directory, where the platform can tell; offers that would
    /// fill the disk are refused.
    pub free_space: Option<fn(&Path) -> Option<u64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Peer {
    name: String,
    addr: EndpointAddr,
    #[serde(default = "other_platform")]
    platform: Platform,
}

fn other_platform() -> Platform {
    Platform::Other
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PeerInfo {
    pub name: String,
    pub id: String,
    pub platform: Platform,
    pub connected: bool,
}

struct Link {
    conn: Connection,
    peer: String,
    /// Ordered writes to the control stream go through one writer task.
    tx: mpsc::UnboundedSender<Frame>,
}

pub(crate) struct Inner {
    ep: Endpoint,
    cfg: Config,
    peers: Mutex<Vec<Peer>>,
    /// Live pairing codes (each "pair code" adds one); a pairing burns them all.
    tokens: Mutex<Vec<([u8; 16], Instant)>>,
    /// Only one pairing (OTP dialog) at a time.
    pairing: AtomicBool,
    /// Where [Node::submit_otp] delivers the OTP while a pairing waits for it.
    otp_input: Mutex<Option<mpsc::Sender<String>>>,
    link: Mutex<Option<Link>>,
    auto_accept: AtomicBool,
    files: files::Files,
    /// A USB tunnel to the phone is up (PC side).
    usb: AtomicBool,
    on_event: Box<dyn Fn(Event) + Send + Sync>,
}

pub struct Node {
    inner: Arc<Inner>,
    rt: tokio::runtime::Runtime,
}

impl Node {
    pub fn start(cfg: Config, on_event: impl Fn(Event) + Send + Sync + 'static) -> Result<Node> {
        std::fs::create_dir_all(&cfg.data_dir)?;
        let key = load_or_create_key(&cfg.data_dir.join(KEY_FILE), cfg.key_protector.as_deref())?;
        let peers = load_peers(&cfg.data_dir);
        let rt = tokio::runtime::Runtime::new()?;
        let lookup = MemoryLookup::new();
        let ep = rt.block_on(
            Endpoint::builder(presets::N0)
                .address_lookup(lookup.clone())
                .path_selector(Arc::new(usb::UsbFirst))
                .secret_key(key.clone())
                .alpns(vec![ALPN.to_vec()])
                .bind(),
        )?;
        let inner = Arc::new(Inner {
            ep,
            auto_accept: AtomicBool::new(cfg.auto_accept_files),
            files: files::Files::new(&cfg.data_dir),
            usb: AtomicBool::new(false),
            cfg,
            peers: Mutex::new(peers),
            tokens: Mutex::new(Vec::new()),
            pairing: AtomicBool::new(false),
            otp_input: Mutex::new(None),
            link: Mutex::new(None),
            on_event: Box::new(on_event),
        });
        rt.spawn(accept_loop(inner.clone()));
        rt.spawn(dial_loop(inner.clone()));
        let weak = Arc::downgrade(&inner);
        let trusted = Arc::new(move |id| weak.upgrade().is_some_and(|i| i.is_trusted(id)));
        rt.spawn(lan::run(inner.ep.clone(), key, lookup, trusted));
        let i = inner.clone();
        rt.spawn(async move {
            i.ep.online().await;
            i.emit(Event::Online);
        });
        if inner.cfg.platform == Platform::Android {
            // the phone end of the USB tunnel; idle unless a PC forwards to it over adb
            if let Some(port) = inner.ep.bound_sockets().iter().find(|a| a.is_ipv4()).map(|a| a.port()) {
                rt.spawn(usb::serve(inner.ep.clone(), port));
            }
        }
        Ok(Node { inner, rt })
    }

    pub fn id(&self) -> String {
        self.inner.ep.id().to_string()
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        let live = self.inner.link.lock().unwrap().as_ref().map(|l| l.conn.remote_id());
        self.inner
            .peers
            .lock()
            .unwrap()
            .iter()
            .map(|p| PeerInfo {
                name: p.name.clone(),
                id: p.addr.id.to_string(),
                platform: p.platform,
                connected: live == Some(p.addr.id),
            })
            .collect()
    }

    pub fn connected_peer(&self) -> Option<String> {
        self.inner.link.lock().unwrap().as_ref().map(|l| l.peer.clone())
    }

    /// New single-use pairing code (valid 5 minutes); show it as QR or text.
    pub fn pair_code(&self) -> String {
        let token: [u8; 16] = rand::random();
        self.inner.add_token(token);
        Ticket { addr: self.inner.ep.addr(), token }.encode()
    }

    /// Pairs using a code or QR from the other device; it then asks for its OTP ([Event::OtpRequired]).
    pub fn pair_with(&self, code: &str) -> Result<()> {
        let ticket = Ticket::decode(code)?;
        if ticket.addr.id == self.inner.ep.id() {
            bail!("itu kode perangkat ini sendiri");
        }
        let inner = self.inner.clone();
        self.rt.spawn(async move {
            if let Err(e) = dial(inner.clone(), ticket.addr, Some(ticket.token)).await {
                inner.emit(Event::Error(format!("pairing gagal: {e:#}")));
            }
        });
        Ok(())
    }

    /// The OTP the user typed for the pairing that raised [Event::OtpRequired].
    pub fn submit_otp(&self, code: &str) -> Result<()> {
        let tx = self.inner.otp_input.lock().unwrap().clone().ok_or_else(|| anyhow!("tidak ada pairing yang menunggu OTP"))?;
        tx.try_send(code.chars().filter(|c| !c.is_whitespace()).collect()).map_err(|_| anyhow!("OTP sudah dikirim"))
    }

    /// Removes a trusted device: it can no longer reconnect without pairing again.
    pub fn forget_peer(&self, name: &str) -> Result<()> {
        let mut peers = self.inner.peers.lock().unwrap();
        let gone: Vec<EndpointId> = peers.iter().filter(|p| p.name == name).map(|p| p.addr.id).collect();
        if gone.is_empty() {
            bail!("perangkat {name} tidak ditemukan");
        }
        peers.retain(|p| p.name != name);
        save_peers(&self.inner.cfg.data_dir, &peers)?;
        drop(peers);
        if let Some(link) = self.inner.link.lock().unwrap().as_ref() {
            if gone.contains(&link.conn.remote_id()) {
                link.conn.close(0u32.into(), b"forgotten");
            }
        }
        Ok(())
    }

    /// Sends a feature message; false (dropped) when not connected — state is resent on connect.
    pub fn send(&self, msg: AppMsg) -> bool {
        self.inner.send(Frame::App(msg))
    }

    /// Offers a file to the connected peer; resent (and resumed) after a reconnect until done.
    pub fn send_file(&self, path: PathBuf) -> u64 {
        let id = rand::random();
        self.rt.spawn(files::offer(self.inner.clone(), id, path));
        id
    }

    pub fn answer_file(&self, id: u64, accept: bool) {
        self.rt.spawn(files::answer(self.inner.clone(), id, accept));
    }

    pub fn set_auto_accept_files(&self, on: bool) {
        self.inner.auto_accept.store(on, Ordering::Relaxed);
    }

    /// Starts sending this device's screen; frames go through the returned sender.
    pub fn open_screen(&self, format: ScreenFormat) -> Result<ScreenSender> {
        let conn = self.inner.conn()?;
        let (tx, mut rx) = mpsc::channel::<(u64, u8, Vec<u8>)>(6);
        let inner = self.inner.clone();
        self.rt.spawn(async move {
            let res: Result<()> = async {
                let mut s = conn.open_uni().await?;
                proto::write(&mut s, &Frame::Stream(proto::StreamKind::Screen(format))).await?;
                while let Some((ts, flags, data)) = rx.recv().await {
                    proto::write_screen_frame(&mut s, ts, flags, &data).await?;
                }
                s.finish()?;
                Ok(())
            }
            .await;
            if let Err(e) = res {
                if conn.close_reason().is_none() {
                    inner.emit(Event::Error(format!("kirim layar: {e:#}")));
                }
            }
        });
        Ok(ScreenSender { tx })
    }

    /// PC: runs the USB tunnel to the phone through `127.0.0.1:fwd` (an `adb forward` to
    /// [usb::PORT]); the link adds it as a path and prefers it while it is fastest. No-op while
    /// a tunnel runs.
    pub fn usb_attach(&self, fwd: u16) {
        if self.inner.usb.swap(true, Ordering::SeqCst) {
            return;
        }
        let inner = self.inner.clone();
        self.rt.spawn(async move {
            let _ = usb::attach(fwd, usb::PC_PORT).await; // ends when the cable or the app goes
            inner.usb.store(false, Ordering::SeqCst);
        });
    }

    pub fn usb_active(&self) -> bool {
        self.inner.usb.load(Ordering::SeqCst)
    }

    /// Drops the current link (it reconnects by itself).
    pub fn disconnect(&self) {
        if let Some(l) = self.inner.link.lock().unwrap().as_ref() {
            l.conn.close(0u32.into(), b"disconnect");
        }
    }
}

impl Drop for Node {
    /// Close cleanly so the peer sees the disconnect now instead of after the idle timeout.
    fn drop(&mut self) {
        self.rt.block_on(self.inner.ep.close());
    }
}

/// Frames for one outgoing screen session; dropping it ends the session.
pub struct ScreenSender {
    tx: mpsc::Sender<(u64, u8, Vec<u8>)>,
}

impl ScreenSender {
    /// Queues a frame. false: the link is congested and the frame was dropped — the encoder
    /// should send a keyframe next. Fails when the session ended.
    pub fn send(&self, ts_us: u64, flags: u8, data: Vec<u8>) -> Result<bool> {
        match self.tx.try_send((ts_us, flags, data)) {
            Ok(()) => Ok(true),
            Err(mpsc::error::TrySendError::Full(f)) if f.1 & proto::FRAME_CONFIG != 0 => {
                // codec config must never be lost: wait for room
                self.tx.blocking_send(f).map_err(|_| anyhow!("sesi layar berakhir"))?;
                Ok(true)
            }
            Err(mpsc::error::TrySendError::Full(_)) => Ok(false),
            Err(mpsc::error::TrySendError::Closed(_)) => bail!("sesi layar berakhir"),
        }
    }
}

impl Inner {
    pub(crate) fn emit(&self, e: Event) {
        (self.on_event)(e);
    }

    pub(crate) fn conn(&self) -> Result<Connection> {
        self.link.lock().unwrap().as_ref().map(|l| l.conn.clone()).ok_or_else(|| anyhow!("belum tersambung"))
    }

    pub(crate) fn send(&self, frame: Frame) -> bool {
        self.link.lock().unwrap().as_ref().is_some_and(|l| l.tx.send(frame).is_ok())
    }

    fn is_trusted(&self, id: EndpointId) -> bool {
        self.peers.lock().unwrap().iter().any(|p| p.addr.id == id)
    }

    fn add_token(&self, token: [u8; 16]) {
        let mut tokens = self.tokens.lock().unwrap();
        tokens.retain(|(_, at)| at.elapsed() < PAIR_TOKEN_TTL);
        tokens.push((token, Instant::now()));
    }

    fn has_live_token(&self) -> bool {
        self.tokens.lock().unwrap().iter().any(|(_, at)| at.elapsed() < PAIR_TOKEN_TTL)
    }

    /// A pairing code works once: using any live code burns them all.
    fn take_token(&self, token: &[u8; 16]) -> bool {
        let mut tokens = self.tokens.lock().unwrap();
        let ok = tokens.iter().any(|(t, at)| ct_eq(t, token) && at.elapsed() < PAIR_TOKEN_TTL);
        if ok {
            tokens.clear();
        }
        ok
    }

    fn add_peer(&self, name: String, addr: EndpointAddr, platform: Platform) -> Result<()> {
        let mut peers = self.peers.lock().unwrap();
        peers.retain(|p| p.addr.id != addr.id);
        peers.push(Peer { name: name.clone(), addr, platform });
        save_peers(&self.cfg.data_dir, &peers)?;
        drop(peers);
        self.emit(Event::Paired { peer: name });
        Ok(())
    }
}

/// Comparison whose time does not depend on where the inputs differ.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn load_or_create_key(path: &Path, protector: Option<&dyn KeyProtector>) -> Result<SecretKey> {
    let store = |key: &SecretKey| -> Result<()> {
        let bytes = match protector {
            Some(p) => [PROTECTED_KEY, &p.protect(&key.to_bytes())?].concat(),
            None => key.to_bytes().to_vec(),
        };
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    };
    let Ok(raw) = std::fs::read(path) else {
        let key = SecretKey::generate();
        store(&key)?;
        return Ok(key);
    };
    let (plain, was_protected) = match raw.strip_prefix(PROTECTED_KEY) {
        Some(blob) => {
            let p = protector.ok_or_else(|| anyhow!("kunci perangkat terenkripsi tapi pelindung kunci tidak tersedia"))?;
            (p.unprotect(blob).context("membuka kunci perangkat")?, true)
        }
        None => (raw, false),
    };
    let bytes: [u8; 32] = plain.try_into().map_err(|_| anyhow!("{} rusak", path.display()))?;
    let key = SecretKey::from_bytes(&bytes);
    if !was_protected && protector.is_some() {
        store(&key)?; // migrate a plain key file to a protected one
    }
    Ok(key)
}

fn load_peers(dir: &Path) -> Vec<Peer> {
    std::fs::read(dir.join("peers.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_peers(dir: &Path, peers: &[Peer]) -> Result<()> {
    let tmp = dir.join("peers.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(peers)?)?;
    std::fs::rename(tmp, dir.join("peers.json"))?;
    Ok(())
}

fn hello(inner: &Inner) -> Frame {
    Frame::Hello { proto_version: PROTO_VERSION, name: inner.cfg.name.clone(), platform: inner.cfg.platform }
}

/// Outgoing side: pairing (with token) or reconnect to a trusted peer (without).
async fn dial(inner: Arc<Inner>, addr: EndpointAddr, token: Option<[u8; 16]>) -> Result<()> {
    let conn = timeout(HANDSHAKE_TIMEOUT, inner.ep.connect(addr.clone(), ALPN))
        .await
        .context("timeout menyambung")??;
    let (mut send, mut recv) = conn.open_bi().await?;
    // Handshake is always Hello + Pair one way and Hello + PairOk back; a reconnect sends the zero token.
    proto::write(&mut send, &hello(&inner)).await?;
    proto::write(&mut send, &Frame::Pair { token: token.unwrap_or(NO_TOKEN) }).await?;
    let (name, platform) = timeout(HANDSHAKE_TIMEOUT, async { expect_hello(proto::read(&mut recv).await?) })
        .await
        .context("timeout handshake")?
        .context("ditolak perangkat lawan")?;
    loop {
        match timeout(OTP_TIMEOUT + HANDSHAKE_TIMEOUT, proto::read(&mut recv)).await.context("timeout handshake")? {
            Ok(Some(Frame::PairOk)) => break,
            Ok(Some(Frame::PairOtpNeeded { attempts_left })) if token.is_some() => {
                let code = ask_otp(&inner, &mut send, &name, attempts_left).await?;
                proto::write(&mut send, &Frame::PairOtp(code)).await?;
            }
            Err(_) if token.is_some() => bail!("pairing ditolak (OTP salah atau kode sudah tidak berlaku)"),
            other => bail!("pairing ditolak: {other:?}"),
        }
    }
    if token.is_some() {
        inner.add_peer(name.clone(), addr, platform)?;
    }
    run_link(inner, conn, send, recv, name, platform).await
}

/// Waits for [Node::submit_otp], pinging meanwhile so the waiting connection is not idle-closed.
async fn ask_otp(inner: &Inner, send: &mut SendStream, peer: &str, attempts_left: u8) -> Result<String> {
    let (tx, mut rx) = mpsc::channel(1);
    *inner.otp_input.lock().unwrap() = Some(tx);
    inner.emit(Event::OtpRequired { peer: peer.to_string(), attempts_left });
    let deadline = tokio::time::Instant::now() + OTP_TIMEOUT;
    let res = loop {
        tokio::select! {
            code = rx.recv() => break code.ok_or_else(|| anyhow!("OTP dibatalkan")),
            _ = sleep(Duration::from_secs(5)) => {
                if tokio::time::Instant::now() > deadline {
                    break Err(anyhow!("OTP tidak dimasukkan dalam {} detik", OTP_TIMEOUT.as_secs()));
                }
                proto::write(send, &Frame::Ping(0)).await?;
            }
        }
    };
    *inner.otp_input.lock().unwrap() = None;
    res
}

/// Host side of a pairing: shows an OTP and waits until the joiner types it.
async fn confirm_otp(inner: &Inner, send: &mut SendStream, recv: &mut RecvStream, peer: &str) -> Result<()> {
    let code = format!("{:06}", rand::random::<u32>() % 1_000_000);
    inner.emit(Event::PairOtp { peer: peer.to_string(), code: code.clone() });
    for left in (1..=OTP_ATTEMPTS).rev() {
        proto::write(send, &Frame::PairOtpNeeded { attempts_left: left }).await?;
        let typed = timeout(OTP_TIMEOUT + HANDSHAKE_TIMEOUT, async {
            loop {
                match proto::read(recv).await? {
                    Some(Frame::PairOtp(c)) => return anyhow::Ok(c),
                    Some(Frame::Ping(_)) => continue,
                    other => bail!("pairing dibatalkan oleh {peer}: {other:?}"),
                }
            }
        })
        .await
        .context("OTP tidak dimasukkan tepat waktu")??;
        if ct_eq(typed.as_bytes(), code.as_bytes()) {
            return Ok(());
        }
    }
    bail!("OTP salah {OTP_ATTEMPTS} kali, pairing dengan {peer} ditolak")
}

async fn accept_loop(inner: Arc<Inner>) {
    while let Some(incoming) = inner.ep.accept().await {
        let inner = inner.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_incoming(inner.clone(), incoming).await {
                inner.emit(Event::Error(format!("koneksi masuk: {e:#}")));
            }
        });
    }
}

async fn handle_incoming(inner: Arc<Inner>, incoming: Incoming) -> Result<()> {
    let conn = incoming.await?;
    let remote = conn.remote_id();
    let trusted = inner.is_trusted(remote);
    if !trusted && (!inner.has_live_token() || inner.pairing.swap(true, Ordering::SeqCst)) {
        // no pairing code is showing, or another pairing is in progress: strangers get nothing
        conn.close(1u32.into(), b"not paired");
        return Ok(());
    }
    let res = accept_peer(&inner, &conn, trusted).await;
    if !trusted {
        inner.pairing.store(false, Ordering::SeqCst);
    }
    let (send, recv, name, platform) = match res {
        Ok(v) => v,
        Err(e) => {
            conn.close(1u32.into(), b"rejected");
            return Err(e);
        }
    };
    run_link(inner, conn, send, recv, name, platform).await
}

async fn accept_peer(inner: &Inner, conn: &Connection, trusted: bool) -> Result<(SendStream, RecvStream, String, Platform)> {
    let remote = conn.remote_id();
    let (mut send, mut recv, name, platform) = timeout(HANDSHAKE_TIMEOUT, async {
        let (send, mut recv) = conn.accept_bi().await?;
        let (name, platform) = expect_hello(proto::read(&mut recv).await?)?;
        let Some(Frame::Pair { token }) = proto::read(&mut recv).await? else {
            bail!("handshake tanpa Pair dari {}", remote.fmt_short());
        };
        if !trusted && (token == NO_TOKEN || !inner.take_token(&token)) {
            bail!("perangkat tak dikenal ditolak ({})", remote.fmt_short());
        }
        anyhow::Ok((send, recv, name, platform))
    })
    .await
    .context("timeout handshake")??;
    proto::write(&mut send, &hello(inner)).await?;
    if !trusted {
        let otp = confirm_otp(inner, &mut send, &mut recv, &name).await;
        inner.emit(Event::PairOtpEnd);
        otp?;
        inner.add_peer(name.clone(), EndpointAddr::new(remote), platform)?;
    }
    proto::write(&mut send, &Frame::PairOk).await?;
    Ok((send, recv, name, platform))
}

/// Owns one live connection until it drops. A newer connection replaces an older one.
async fn run_link(
    inner: Arc<Inner>,
    conn: Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    peer: String,
    platform: Platform,
) -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Frame>();
    let w_inner = inner.clone();
    let writer = tokio::spawn(async move {
        while let Some(f) = rx.recv().await {
            match proto::write(&mut send, &f).await {
                Ok(()) => {}
                // too big / not encodable: nothing was written, drop just this message
                Err(e) if e.downcast_ref::<std::io::Error>().is_none() && e.downcast_ref::<iroh::endpoint::WriteError>().is_none() => {
                    w_inner.emit(Event::Error(format!("pesan tidak terkirim: {e:#}")));
                }
                Err(_) => break,
            }
        }
    });
    let old = inner.link.lock().unwrap().replace(Link { conn: conn.clone(), peer: peer.clone(), tx: tx.clone() });
    if let Some(old) = old {
        old.conn.close(0u32.into(), b"replaced");
    }
    inner.emit(Event::Connected { peer: peer.clone(), platform });
    files::resume_outgoing(&inner);

    let streams = tokio::spawn(accept_streams(inner.clone(), conn.clone()));
    let p_inner = inner.clone();
    let p_conn = conn.clone();
    let path_watch = tokio::spawn(async move {
        let mut last = None;
        loop {
            let kind = p_conn.paths().iter().find(|p| p.is_selected()).map(|p| path_kind(p.remote_addr()));
            if kind.is_some() && kind != last {
                last = kind;
                p_inner.emit(Event::Path { kind: kind.unwrap() });
            }
            sleep(Duration::from_secs(2)).await;
        }
    });
    let keepalive = tokio::spawn(async move {
        for n in 0u64.. {
            sleep(Duration::from_secs(15)).await;
            if tx.send(Frame::Ping(n)).is_err() {
                break;
            }
        }
    });
    let res: Result<()> = async {
        loop {
            // the peer pings every 15 s: silence means a dead link that QUIC has not noticed
            // (seen after the PC restarted while the phone's path ran through the USB tunnel)
            let frame = timeout(LINK_SILENCE, proto::read(&mut recv)).await.map_err(|_| anyhow!("tidak ada kabar dari perangkat selama {}s", LINK_SILENCE.as_secs()))?;
            match frame? {
                Some(Frame::App(m)) => inner.emit(Event::App(m)),
                Some(Frame::FileOffer { id, name, size, hash }) => files::offered(&inner, id, name, size, hash),
                Some(Frame::FileAnswer { id, accept, offset }) => files::answered(&inner, id, accept, offset),
                _ => {} // Ping and frames from newer peers
            }
        }
    }
    .await;
    if res.is_err() {
        conn.close(0u32.into(), b"link lost"); // tells the peer now, if it still hears us
    }
    streams.abort();
    path_watch.abort();
    keepalive.abort();
    writer.abort();

    let mut link = inner.link.lock().unwrap();
    if link.as_ref().is_some_and(|l| l.conn.stable_id() == conn.stable_id()) {
        *link = None;
        drop(link);
        let reason = res.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
        inner.emit(Event::Disconnected { peer, reason });
    }
    Ok(())
}

/// Uni streams from the peer: files and screen sessions.
async fn accept_streams(inner: Arc<Inner>, conn: Connection) -> Result<()> {
    loop {
        let mut recv = conn.accept_uni().await?;
        let inner = inner.clone();
        tokio::spawn(async move {
            match proto::read(&mut recv).await {
                Ok(Some(Frame::Stream(proto::StreamKind::File { id, offset }))) => files::receive(&inner, id, offset, recv).await,
                Ok(Some(Frame::Stream(proto::StreamKind::Screen(format)))) => {
                    inner.emit(Event::ScreenStarted { format });
                    while let Ok((ts_us, flags, data)) = proto::read_screen_frame(&mut recv).await {
                        inner.emit(Event::ScreenFrame { ts_us, flags, data });
                    }
                    inner.emit(Event::ScreenEnded);
                }
                _ => {} // unknown stream kind from a newer peer
            }
        });
    }
}

/// LAN for private / link-local addresses, USB for the tunnel's loopback, else direct over the internet.
fn path_kind(addr: &iroh::TransportAddr) -> PathKind {
    match addr {
        iroh::TransportAddr::Relay(_) => PathKind::Relay,
        iroh::TransportAddr::Ip(a) if a.ip().is_loopback() => PathKind::Usb,
        iroh::TransportAddr::Ip(std::net::SocketAddr::V4(a)) if a.ip().is_private() || a.ip().is_link_local() => PathKind::Lan,
        iroh::TransportAddr::Ip(std::net::SocketAddr::V6(a)) if (a.ip().segments()[0] & 0xfe00) == 0xfc00 || a.ip().is_unicast_link_local() => PathKind::Lan,
        _ => PathKind::Direct,
    }
}

/// Reconnect: of two paired devices only the one with the smaller id dials, so they never race.
async fn dial_loop(inner: Arc<Inner>) {
    let mut delay = Duration::from_secs(1);
    loop {
        sleep(delay).await;
        if inner.link.lock().unwrap().is_some() {
            delay = Duration::from_secs(1);
            continue;
        }
        let me = inner.ep.id();
        let peers: Vec<Peer> = inner.peers.lock().unwrap().iter().filter(|p| me < p.addr.id).cloned().collect();
        for p in peers {
            let _ = dial(inner.clone(), p.addr, None).await;
        }
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Xor;
    impl KeyProtector for Xor {
        fn protect(&self, d: &[u8]) -> Result<Vec<u8>> {
            Ok(d.iter().map(|b| b ^ 0x5a).collect())
        }
        fn unprotect(&self, d: &[u8]) -> Result<Vec<u8>> {
            self.protect(d)
        }
    }

    #[test]
    fn key_file_is_protected_and_migrated() {
        let dir = std::env::temp_dir().join(format!("bridgely-key-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(KEY_FILE);
        let plain = load_or_create_key(&path, None).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), plain.to_bytes());
        // a plain key is migrated to the protected form, same identity
        let migrated = load_or_create_key(&path, Some(&Xor)).unwrap();
        assert_eq!(migrated.public(), plain.public());
        let raw = std::fs::read(&path).unwrap();
        assert!(raw.starts_with(PROTECTED_KEY));
        assert!(!raw.windows(32).any(|w| w == plain.to_bytes()));
        assert_eq!(load_or_create_key(&path, Some(&Xor)).unwrap().public(), plain.public());
        assert!(load_or_create_key(&path, None).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn constant_time_eq() {
        assert!(ct_eq(b"123456", b"123456"));
        assert!(!ct_eq(b"123456", b"123457"));
        assert!(!ct_eq(b"12345", b"123456"));
    }
}
