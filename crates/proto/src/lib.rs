//! Bridgely wire protocol.
//!
//! One QUIC connection per device pair (ALPN [`ALPN`]). The first bi stream is the control
//! stream carrying [`Frame`]s; every file or screen session is a uni stream that starts with a
//! [`Frame::Stream`] header. Each frame is `u32` big-endian length + postcard payload.
//!
//! Compatibility rule: only append enum variants and never change existing ones. postcard encodes
//! the variant index, and a frame whose index this version does not know is skipped (see [`read`]).

use anyhow::{Context, Result, bail, ensure};
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

pub const ALPN: &[u8] = b"bridgely/2";
pub const PROTO_VERSION: u16 = 2;
/// Largest control frame; big payloads (files, screen) go over their own streams.
pub const MAX_FRAME: usize = 4 << 20;

/// What travels on the control stream (and opens every uni stream). Core-internal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Frame {
    Hello { proto_version: u16, name: String, platform: Platform },
    /// Dialer -> acceptor. All zero for a reconnect between trusted devices.
    Pair { token: [u8; 16] },
    /// Acceptor -> dialer after a valid pairing code: the OTP shown on the acceptor must be typed.
    PairOtpNeeded { attempts_left: u8 },
    PairOtp(String),
    PairOk,
    Ping(u64),
    App(AppMsg),
    FileOffer { id: u64, name: String, size: u64, hash: [u8; 32] },
    /// `offset` > 0 resumes a partial download of the same content.
    FileAnswer { id: u64, accept: bool, offset: u64 },
    /// First frame of a uni stream.
    Stream(StreamKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Platform {
    Android,
    Windows,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StreamKind {
    /// File bytes from `offset` to the end follow.
    File { id: u64, offset: u64 },
    /// Screen frames follow, each as [`write_screen_frame`].
    Screen(ScreenFormat),
}

/// Feature messages between the apps. The core routes them; the apps act on them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AppMsg {
    /// Ask the peer to resend its state (device status, media, notifications...).
    Sync,
    Text { text: String },
    /// `origin_ts` lets a side drop its own clipboard bounced back (no echo loop).
    Clipboard { mime: String, data: Vec<u8>, origin_ts: u64 },
    DeviceStatus { status: DeviceStatus },
    Wallpaper { jpeg: Vec<u8> },

    NotifPosted { notif: Notification },
    NotifRemoved { key: String },
    NotifInvoke { key: String, action: NotifAction },
    /// Icons travel once per hash and are cached.
    IconRequest { hash: String },
    Icon { hash: String, png: Vec<u8> },

    Media { media: MediaInfo },
    MediaCommand { cmd: MediaCmd },
    Ring { on: bool },
    LockScreen,

    /// Phone touchpad / keyboard driving the PC.
    Input { event: InputEvent },
    /// PC driving the mirrored phone screen.
    Touch { event: TouchEvent },
    /// Ask the peer to start or stop sending its screen.
    ScreenRequest { start: bool, max_size: u32, fps: u8 },
    ScreenStopped { reason: String },

    SmsThreadsRequest,
    SmsThreads { threads: Vec<SmsThread> },
    SmsMessagesRequest { thread_id: i64 },
    SmsMessages { thread_id: i64, messages: Vec<SmsMessage> },
    SmsSend { address: String, text: String },

    PhotosRequest { limit: u32 },
    Photos { photos: Vec<Photo> },
    /// The phone answers by sending the file.
    PhotoGet { id: i64 },

    CallLogRequest { limit: u32 },
    CallLog { calls: Vec<CallEntry> },
    Call { call: CallInfo },
    CallCommand { cmd: CallCmd },
    Dial { number: String },

    /// Result of a request the peer could not serve (missing permission...).
    Failed { what: String, reason: String },

    // added in protocol 2; older peers drop these (unknown variant)
    /// Cover of the current track, JPEG (empty: none). Sent when it changes, after `Media`.
    MediaArt { jpeg: Vec<u8> },
    /// PC changing one of the phone's quick settings (control center).
    PhoneControl { action: ControlAction },
    /// The phone's quick settings, sent on `Sync` and whenever one changes.
    PhoneControls { state: ControlState },
}

/// The network path a link uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PathKind {
    Lan,
    Usb,
    /// Directly over the internet (hole punched).
    Direct,
    Relay,
}

/// Quick settings the PC can switch on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum QuickToggle {
    Wifi,
    Bluetooth,
    Hotspot,
    MobileData,
    Torch,
    DoNotDisturb,
    Location,
    Rotation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RingerMode {
    Normal,
    Vibrate,
    Silent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ControlAction {
    Toggle { what: QuickToggle, on: bool },
    /// Media volume, 0..=100.
    Volume { percent: u8 },
    Ringer { mode: RingerMode },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ControlState {
    /// Toggles the phone can report, with their state; one missing is not available there.
    pub toggles: Vec<ToggleState>,
    pub volume_percent: u8,
    pub ringer: RingerMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ToggleState {
    pub what: QuickToggle,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DeviceStatus {
    /// -1 when unknown.
    pub battery: i32,
    pub charging: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Notification {
    pub key: String,
    pub package: String,
    pub app: String,
    pub title: String,
    pub text: String,
    pub time_ms: u64,
    /// blake3 hex of the icon PNG; request it with [`AppMsg::IconRequest`] if not cached.
    pub icon_hash: Option<String>,
    pub actions: Vec<String>,
    /// Index into `actions` of the reply action, if any.
    pub reply_action: Option<u32>,
    /// Messaging notification (chat / SMS): shown in the Messages tab too.
    pub conversation: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum NotifAction {
    Button { index: u32 },
    Reply { index: u32, text: String },
    Dismiss,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MediaInfo {
    pub active: bool,
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MediaCmd {
    Toggle,
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Key {
    Enter,
    Backspace,
    Escape,
    Tab,
    Left,
    Up,
    Right,
    Down,
    Windows,
    AltTab,
    Copy,
    Paste,
    VolumeUp,
    VolumeDown,
    Mute,
    Delete,
    Home,
    End,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum InputEvent {
    /// Relative pointer move.
    Move { dx: i32, dy: i32 },
    /// Absolute pointer position, 0..=65535 on each axis of the primary screen.
    MoveTo { x: u16, y: u16 },
    Click { button: MouseButton },
    Button { button: MouseButton, down: bool },
    /// Wheel units: 120 per notch.
    Scroll { dx: i32, dy: i32 },
    Text { text: String },
    Key { key: Key },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TouchAction {
    Down,
    Move,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PhoneButton {
    Back,
    Home,
    Recents,
    Power,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TouchEvent {
    /// Position as a fraction (0..=1) of the mirrored screen.
    Pointer { action: TouchAction, x: f32, y: f32 },
    Button { button: PhoneButton },
    Text { text: String },
    Scroll { x: f32, y: f32, dy: f32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SmsThread {
    pub thread_id: i64,
    pub address: String,
    pub name: Option<String>,
    pub snippet: String,
    pub time_ms: u64,
    pub unread: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SmsMessage {
    pub id: i64,
    pub body: String,
    pub time_ms: u64,
    pub outgoing: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Photo {
    pub id: i64,
    pub name: String,
    pub time_ms: u64,
    pub size: u64,
    pub thumb_jpeg: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CallKind {
    Incoming,
    Outgoing,
    Missed,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallEntry {
    pub number: String,
    pub name: Option<String>,
    pub kind: CallKind,
    pub time_ms: u64,
    pub duration_s: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CallPhase {
    Ringing,
    Active,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallInfo {
    pub number: String,
    pub name: Option<String>,
    pub phase: CallPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CallCmd {
    Answer,
    Reject,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Codec {
    /// Annex-B H.264; codec config (SPS/PPS) frames carry [`FRAME_CONFIG`].
    H264,
    /// Every frame is a standalone JPEG.
    Jpeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ScreenFormat {
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
}

pub const FRAME_KEY: u8 = 1;
pub const FRAME_CONFIG: u8 = 2;

pub async fn write<W: AsyncWrite + Unpin>(w: &mut W, frame: &Frame) -> Result<()> {
    let buf = postcard::to_stdvec(frame)?;
    ensure!(buf.len() <= MAX_FRAME, "pesan terlalu besar ({} byte)", buf.len());
    w.write_all(&(buf.len() as u32).to_be_bytes()).await?;
    w.write_all(&buf).await?;
    Ok(())
}

/// `Ok(None)`: a well-formed frame this version does not understand (newer peer); skip it.
pub async fn read<R: AsyncRead + Unpin>(r: &mut R) -> Result<Option<Frame>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    ensure!(len <= MAX_FRAME, "frame terlalu besar ({len} byte)");
    let mut buf = vec![0; len];
    r.read_exact(&mut buf).await?;
    Ok(postcard::from_bytes(&buf).ok())
}

/// Largest single screen frame (a 4K keyframe fits comfortably).
pub const MAX_SCREEN_FRAME: usize = 8 << 20;

/// Screen stream frame: `u32` length, `u64` timestamp (µs), `u8` flags, then the encoded data.
pub async fn write_screen_frame<W: AsyncWrite + Unpin>(w: &mut W, ts_us: u64, flags: u8, data: &[u8]) -> Result<()> {
    ensure!(data.len() <= MAX_SCREEN_FRAME, "frame layar terlalu besar");
    let mut head = [0u8; 13];
    head[..4].copy_from_slice(&(data.len() as u32).to_be_bytes());
    head[4..12].copy_from_slice(&ts_us.to_be_bytes());
    head[12] = flags;
    w.write_all(&head).await?;
    w.write_all(data).await?;
    Ok(())
}

pub async fn read_screen_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<(u64, u8, Vec<u8>)> {
    let mut head = [0u8; 13];
    r.read_exact(&mut head).await?;
    let len = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
    ensure!(len <= MAX_SCREEN_FRAME, "frame layar terlalu besar ({len} byte)");
    let mut data = vec![0; len];
    r.read_exact(&mut data).await?;
    Ok((u64::from_be_bytes(head[4..12].try_into().unwrap()), head[12], data))
}

/// What the pairing QR / code carries: where to reach the host and a one-time token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub addr: EndpointAddr,
    pub token: [u8; 16],
}

impl Ticket {
    pub fn encode(&self) -> String {
        data_encoding::BASE32_NOPAD.encode(&postcard::to_stdvec(self).expect("ticket serializes"))
    }

    pub fn decode(s: &str) -> Result<Self> {
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = data_encoding::BASE32_NOPAD
            .decode(clean.to_uppercase().as_bytes())
            .context("kode pairing tidak valid")?;
        postcard::from_bytes(&bytes).context("kode pairing tidak valid")
    }
}

/// A file name from the peer, reduced to one safe component: no paths, no reserved characters
/// or device names, bounded length.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let mut clean = clean.trim_matches([' ', '.']).to_string();
    let stem = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        clean.insert(0, '_');
    }
    if clean.chars().count() > 200 {
        let ext: String = clean.rsplit_once('.').map(|(_, e)| e.chars().take(16).collect()).unwrap_or_default();
        let head: String = clean.chars().take(180).collect();
        clean = if ext.is_empty() { head } else { format!("{head}.{ext}") };
    }
    if clean.is_empty() { "file".into() } else { clean }
}

pub fn expect_hello(frame: Option<Frame>) -> Result<(String, Platform)> {
    match frame {
        Some(Frame::Hello { proto_version, name, platform }) => {
            ensure!(proto_version == PROTO_VERSION, "versi protokol berbeda ({proto_version}); perbarui Bridgely di kedua perangkat");
            Ok((name, platform))
        }
        other => bail!("handshake tidak dikenal: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_roundtrip_and_limits() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        let f = Frame::App(AppMsg::Text { text: "halo".into() });
        write(&mut a, &f).await.unwrap();
        assert_eq!(read(&mut b).await.unwrap(), Some(f));

        // unknown variant index from a newer peer is skipped, not fatal
        a.write_all(&[0, 0, 0, 1, 200]).await.unwrap();
        assert_eq!(read(&mut b).await.unwrap(), None);

        // oversized length is rejected before allocating
        a.write_all(&(MAX_FRAME as u32 + 1).to_be_bytes()).await.unwrap();
        assert!(read(&mut b).await.is_err());
    }

    #[tokio::test]
    async fn screen_frames_roundtrip() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        write_screen_frame(&mut a, 42, FRAME_KEY, b"abc").await.unwrap();
        assert_eq!(read_screen_frame(&mut b).await.unwrap(), (42, FRAME_KEY, b"abc".to_vec()));
    }

    #[test]
    fn ticket_roundtrip() {
        let id = iroh::SecretKey::generate().public();
        let t = Ticket { addr: EndpointAddr::new(id), token: [7; 16] };
        let code = t.encode();
        assert_eq!(Ticket::decode(&format!(" {} ", code.to_lowercase())).unwrap(), t);
        assert!(Ticket::decode("bukan-kode").is_err());
    }

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("C:\\Windows\\x.dll"), "x.dll");
        assert_eq!(safe_file_name(".."), "file");
        assert_eq!(safe_file_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_file_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_file_name("foto liburan.jpg"), "foto liburan.jpg");
        assert_eq!(safe_file_name(&format!("{}.pdf", "a".repeat(500))).len(), 184);
    }
}
