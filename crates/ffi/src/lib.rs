//! UniFFI surface of the core for Kotlin. The feature message types (AppMsg & co.) come straight
//! from `bridgely-proto`, so Kotlin and Rust share one definition.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bridgely_core::{Config, Event, KeyProtector, Node, ScreenSender};
use bridgely_proto::{AppMsg, PathKind, Platform, ScreenFormat};

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum BridgeError {
    #[error("{0}")]
    Failed(String),
}

impl From<anyhow::Error> for BridgeError {
    fn from(e: anyhow::Error) -> Self {
        BridgeError::Failed(format!("{e:#}"))
    }
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum BridgeEvent {
    Online,
    Paired { peer: String },
    PairOtp { peer: String, code: String },
    PairOtpEnd,
    OtpRequired { peer: String, attempts_left: u8 },
    Connected { peer: String, platform: Platform },
    Disconnected { peer: String, reason: String },
    App { msg: AppMsg },
    FileOffer { id: u64, name: String, size: u64 },
    FileProgress { id: u64, name: String, done: u64, total: u64, incoming: bool },
    FileReceived { id: u64, name: String, path: String },
    FileSent { id: u64, name: String },
    FileFailed { id: u64, name: String, reason: String, incoming: bool },
    ScreenStarted { format: ScreenFormat },
    ScreenFrame { ts_us: u64, flags: u8, data: Vec<u8> },
    ScreenEnded,
    Path { kind: PathKind },
    Error { message: String },
}

impl From<Event> for BridgeEvent {
    fn from(e: Event) -> Self {
        match e {
            Event::Online => Self::Online,
            Event::Paired { peer } => Self::Paired { peer },
            Event::PairOtp { peer, code } => Self::PairOtp { peer, code },
            Event::PairOtpEnd => Self::PairOtpEnd,
            Event::OtpRequired { peer, attempts_left } => Self::OtpRequired { peer, attempts_left },
            Event::Connected { peer, platform } => Self::Connected { peer, platform },
            Event::Disconnected { peer, reason } => Self::Disconnected { peer, reason },
            Event::App(msg) => Self::App { msg },
            Event::FileOffer { id, name, size } => Self::FileOffer { id, name, size },
            Event::FileProgress { id, name, done, total, incoming } => Self::FileProgress { id, name, done, total, incoming },
            Event::FileReceived { id, name, path } => Self::FileReceived { id, name, path },
            Event::FileSent { id, name } => Self::FileSent { id, name },
            Event::FileFailed { id, name, reason, incoming } => Self::FileFailed { id, name, reason, incoming },
            Event::ScreenStarted { format } => Self::ScreenStarted { format },
            Event::ScreenFrame { ts_us, flags, data } => Self::ScreenFrame { ts_us, flags, data },
            Event::ScreenEnded => Self::ScreenEnded,
            Event::Path { kind } => Self::Path { kind },
            Event::Error(message) => Self::Error { message },
        }
    }
}

#[uniffi::export(with_foreign)]
pub trait Listener: Send + Sync {
    fn on_event(&self, event: BridgeEvent);
}

/// Android Keystore wrapping of the node key, implemented in Kotlin.
#[uniffi::export(with_foreign)]
pub trait KeyStore: Send + Sync {
    fn protect(&self, data: Vec<u8>) -> Result<Vec<u8>, BridgeError>;
    fn unprotect(&self, data: Vec<u8>) -> Result<Vec<u8>, BridgeError>;
}

struct ForeignKeys(Arc<dyn KeyStore>);

impl KeyProtector for ForeignKeys {
    fn protect(&self, data: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.0.protect(data.to_vec()).map_err(|e| anyhow::anyhow!("{e}"))
    }
    fn unprotect(&self, data: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.0.unprotect(data.to_vec()).map_err(|e| anyhow::anyhow!("{e}"))
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PeerRecord {
    pub name: String,
    pub id: String,
    pub platform: Platform,
    pub connected: bool,
}

#[derive(uniffi::Object)]
pub struct Bridge {
    node: Node,
}

#[uniffi::export]
impl Bridge {
    #[uniffi::constructor]
    pub fn new(
        data_dir: String,
        download_dir: String,
        name: String,
        auto_accept_files: bool,
        keys: Arc<dyn KeyStore>,
        listener: Arc<dyn Listener>,
    ) -> Result<Arc<Self>, BridgeError> {
        let cfg = Config {
            data_dir: data_dir.into(),
            download_dir: download_dir.into(),
            name,
            platform: Platform::Android,
            key_protector: Some(Arc::new(ForeignKeys(keys))),
            auto_accept_files,
            // shortcut: no disk-space check on Android yet (Rust side would need statvfs), add if phones run full
            free_space: None,
        };
        let node = Node::start(cfg, move |e| listener.on_event(e.into()))?;
        Ok(Arc::new(Bridge { node }))
    }

    pub fn id(&self) -> String {
        self.node.id()
    }

    pub fn peers(&self) -> Vec<PeerRecord> {
        self.node
            .peers()
            .into_iter()
            .map(|p| PeerRecord { name: p.name, id: p.id, platform: p.platform, connected: p.connected })
            .collect()
    }

    pub fn connected_peer(&self) -> Option<String> {
        self.node.connected_peer()
    }

    pub fn pair_code(&self) -> String {
        self.node.pair_code()
    }

    pub fn pair_with(&self, code: String) -> Result<(), BridgeError> {
        Ok(self.node.pair_with(&code)?)
    }

    pub fn submit_otp(&self, code: String) -> Result<(), BridgeError> {
        Ok(self.node.submit_otp(&code)?)
    }

    pub fn forget(&self, name: String) -> Result<(), BridgeError> {
        Ok(self.node.forget_peer(&name)?)
    }

    /// false when not connected (the message is dropped).
    pub fn send(&self, msg: AppMsg) -> bool {
        self.node.send(msg)
    }

    pub fn send_file(&self, path: String) -> u64 {
        self.node.send_file(PathBuf::from(path))
    }

    pub fn answer_file(&self, id: u64, accept: bool) {
        self.node.answer_file(id, accept)
    }

    pub fn set_auto_accept_files(&self, on: bool) {
        self.node.set_auto_accept_files(on)
    }

    pub fn open_screen(&self, format: ScreenFormat) -> Result<Arc<ScreenTx>, BridgeError> {
        Ok(Arc::new(ScreenTx { inner: Mutex::new(Some(self.node.open_screen(format)?)) }))
    }

    pub fn disconnect(&self) {
        self.node.disconnect()
    }
}

/// One outgoing screen session.
#[derive(uniffi::Object)]
pub struct ScreenTx {
    inner: Mutex<Option<ScreenSender>>,
}

#[uniffi::export]
impl ScreenTx {
    /// false: congested, frame dropped — request a keyframe. Error: the session ended.
    pub fn send(&self, ts_us: u64, flags: u8, data: Vec<u8>) -> Result<bool, BridgeError> {
        let guard = self.inner.lock().unwrap();
        let s = guard.as_ref().ok_or_else(|| BridgeError::Failed("sesi layar ditutup".into()))?;
        Ok(s.send(ts_us, flags, data)?)
    }

    /// Ends the session (named so it does not clash with Kotlin's AutoCloseable.close).
    pub fn finish(&self) {
        self.inner.lock().unwrap().take();
    }
}

/// Content address of icons and other cached blobs (the PC checks it).
#[uniffi::export]
pub fn blake3_hex(data: Vec<u8>) -> String {
    blake3::hash(&data).to_hex().to_string()
}

/// UniFFI loads this library through JNA, which never calls JNI_OnLoad, so the Android
/// context that netdev (used by iroh) needs must be handed over explicitly before `Bridge::new`.
/// Kotlin: `external fun initAndroid(context: Context)` in object `app.bridgely.NativeInit`.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_bridgely_NativeInit_initAndroid(
    env: *mut jni_sys::JNIEnv,
    _this: jni_sys::jobject,
    context: jni_sys::jobject,
) {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| unsafe {
        let fns = &**env;
        let mut vm: *mut jni_sys::JavaVM = std::ptr::null_mut();
        if (fns.GetJavaVM.unwrap())(env, &mut vm) != 0 {
            return;
        }
        let global = (fns.NewGlobalRef.unwrap())(env, context);
        ndk_context::initialize_android_context(vm.cast(), global.cast());
    });
}
