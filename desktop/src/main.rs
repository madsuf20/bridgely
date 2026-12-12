#![windows_subsystem = "windows"]
//! Bridgely for Windows with a native Slint UI (no WebView). It runs the core node, does the
//! Windows work (toasts, input, media, clipboard, screen) and drives the UI on its event loop.

mod i18n;
mod settings;
mod win;
mod time;
mod view;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use bridgely_core::proto::{CallPhase, Codec, FRAME_CONFIG, FRAME_KEY, MediaInfo, NotifAction, Notification};
use bridgely_core::{AppMsg, Config, Event, Node, PathKind, Platform, ScreenFormat};
pub use i18n::tr;
use settings::Settings;
use slint::ComponentHandle;
use win::toast::{Button, Toast, Toasts};

slint::include_modules!();

pub struct Shared {
    pub ui: slint::Weak<AppWindow>,
    pub download_dir: PathBuf,
    pub data_dir: PathBuf,
    pub node: OnceLock<Node>,
    pub settings: Mutex<Settings>,
    toasts: OnceLock<Toasts>,
    clipboard: win::clipboard::Clipboard,
    /// Bumped to stop the running PC-screen capture.
    capture_gen: AtomicU64,
    /// Generation of the capture that is sending frames (for the OSD); stale once `capture_gen` moves on.
    capture_live: AtomicU64,
    /// For the OSD: when the phone last moved the mouse or typed.
    pub last_input_ms: AtomicU64,
    /// "Hentikan" on the OSD: remote control stays off until the phone reconnects.
    pub paused: AtomicBool,
    /// The remote-control permission dialog is open; the screen request it will start if allowed.
    pub asking: AtomicBool,
    pub pending_screen: Mutex<Option<(u32, u8)>>,
    /// Notifications currently shown, for toast actions.
    notifs: Mutex<Vec<Notification>>,
    /// Photos the viewer asked the phone for: their offers are taken without a banner.
    pub expected: Mutex<HashSet<String>>,
    /// How the link runs now.
    pub path: Mutex<Option<PathKind>>,
    /// Transfers with a progress toast, and when it was last updated.
    xfer_toasts: Mutex<HashMap<u64, Instant>>,
}

pub type S = Arc<Shared>;

impl Shared {
    pub fn node(&self) -> Option<&Node> {
        self.node.get()
    }

    pub fn send(&self, msg: AppMsg) -> bool {
        self.node().is_some_and(|n| n.send(msg))
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn peer_name(&self) -> String {
        self.node().and_then(|n| n.connected_peer()).unwrap_or_else(|| "ponsel".into())
    }

    /// Runs `f` on the UI thread with the window and the UI-side state.
    pub fn ui(&self, f: impl FnOnce(&AppWindow, &mut view::View) + Send + 'static) {
        let w = self.ui.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(w) = w.upgrade() {
                view::with(|v| f(&w, v));
            }
        });
    }

    /// Everything the phone wants to know about the PC right after connecting.
    fn send_state(&self) {
        self.send(AppMsg::DeviceStatus { status: win::power::status() });
        self.send(AppMsg::Media { media: win::media::current() });
        self.send(AppMsg::MediaArt { jpeg: win::media::art().unwrap_or_default() });
        if let Ok(jpeg) = win::wallpaper::jpeg(720) {
            self.send(AppMsg::Wallpaper { jpeg });
        }
    }

    pub fn is_capturing(&self) -> bool {
        let live = self.capture_live.load(Ordering::SeqCst);
        live != 0 && live == self.capture_gen.load(Ordering::SeqCst)
    }

    /// Stops the screen capture and ignores remote input until the phone reconnects.
    pub fn stop_remote(&self, reason: &str) {
        self.paused.store(true, Ordering::SeqCst);
        self.last_input_ms.store(0, Ordering::SeqCst);
        if self.is_capturing() {
            self.capture_gen.fetch_add(1, Ordering::SeqCst);
            self.send(AppMsg::ScreenStopped { reason: reason.into() });
        }
        self.send(AppMsg::Failed { what: "Kontrol PC".into(), reason: reason.into() });
    }
}

/// Icon hashes come from the phone: only 64 hex chars may become a file name.
fn icon_path(s: &Shared, hash: &str) -> Option<PathBuf> {
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.data_dir.join("icons").join(format!("{hash}.png")))
}

// ---------------------------------------------------------------------------------------------
// the phone's screen: H.264 (or JPEG) frames decoded off the UI thread

#[derive(Default)]
struct Mirror {
    decoder: Option<win::h264::Decoder>,
    config: Vec<u8>,
    wait_key: bool,
    jpeg: bool,
}

impl Mirror {
    fn start(&mut self, format: ScreenFormat) {
        *self = Mirror { decoder: None, config: Vec::new(), wait_key: true, jpeg: format.codec == Codec::Jpeg };
        if !self.jpeg {
            self.decoder = win::h264::Decoder::new().map_err(|e| eprintln!("h264: {e:#}")).ok();
        }
    }

    /// Decodes one frame to RGBA, if it completes a picture.
    fn frame(&mut self, flags: u8, data: &[u8]) -> Option<view::Rgba> {
        if self.jpeg {
            return view::decode_image(data, 1920);
        }
        if flags & FRAME_CONFIG != 0 {
            self.config = data.to_vec();
            self.wait_key = true;
            return None;
        }
        let key = flags & FRAME_KEY != 0;
        if self.wait_key && !key {
            return None;
        }
        let decoder = self.decoder.as_mut()?;
        let mut packet = Vec::with_capacity(self.config.len() + data.len());
        if key {
            // Annex-B: SPS/PPS go in-band before each keyframe
            packet.extend_from_slice(&self.config);
            self.wait_key = false;
        }
        packet.extend_from_slice(data);
        match decoder.decode(&packet) {
            Ok(frame) => frame.map(|(rgba, w, h)| view::Rgba::new(rgba, w, h)),
            Err(_) => {
                self.wait_key = true; // resync on the next keyframe
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// core events (handled on one thread, in order, away from the core's locks)

fn on_event(s: &S, mirror: &mut Mirror, e: Event) {
    // BRIDGELY_DEBUG=1 logs core events (not the screen frames) to stderr
    if std::env::var_os("BRIDGELY_DEBUG").is_some() && !matches!(e, Event::ScreenFrame { .. } | Event::App(_)) {
        eprintln!("{e:?}");
    }
    match e {
        Event::Connected { peer, .. } => {
            s.paused.store(false, Ordering::SeqCst);
            s.send(AppMsg::Sync);
            s.send_state();
            s.ui(move |w, v| {
                v.refresh(w);
                v.snack(w, i18n::trf("{} tersambung", &[&peer]));
                v.page_data(w, w.get_page());
            });
        }
        Event::Path { kind } => {
            *s.path.lock().unwrap() = Some(kind);
            s.ui(|w, v| v.refresh(w));
        }
        Event::Disconnected { .. } => {
            *s.path.lock().unwrap() = None;
            s.xfer_toasts.lock().unwrap().clear();
            s.capture_gen.fetch_add(1, Ordering::SeqCst);
            s.last_input_ms.store(0, Ordering::SeqCst);
            s.paused.store(false, Ordering::SeqCst);
            s.notifs.lock().unwrap().clear();
            s.ui(|w, v| {
                v.disconnected(w);
                v.refresh(w);
            });
        }
        Event::Paired { peer } => s.ui(move |w, v| {
            w.set_otp_open(false);
            w.set_pair_open(false);
            v.snack(w, i18n::trf("Terpasang dengan {}", &[&peer]));
            v.refresh(w);
        }),
        Event::PairOtp { peer, code } => s.ui(move |w, _| {
            w.set_pair_open(false);
            w.set_otp_title(tr("Kode verifikasi").into());
            w.set_otp_text(i18n::trf("Ketik kode ini di {} untuk menyelesaikan pairing.", &[&peer]).into());
            let spaced = if code.len() == 6 { format!("{} {}", &code[..3], &code[3..]) } else { code };
            w.set_otp_code(spaced.into());
            w.set_otp_ask(false);
            w.set_otp_open(true);
        }),
        Event::PairOtpEnd => s.ui(|w, _| w.set_otp_open(false)),
        Event::OtpRequired { peer, attempts_left } => s.ui(move |w, _| {
            w.set_otp_title(tr("Masukkan kode verifikasi").into());
            w.set_otp_text(i18n::trf("Ketik kode 6 digit yang tampil di {}. Sisa percobaan: {}.", &[&peer, &attempts_left.to_string()]).into());
            w.set_otp_ask(true);
            w.set_otp_open(true);
        }),
        Event::App(msg) => app_msg(s, msg),
        Event::FileOffer { id, name, size } => {
            if s.expected.lock().unwrap().remove(&name) {
                if !s.settings().auto_accept_files {
                    if let Some(n) = s.node() {
                        n.answer_file(id, true);
                    }
                }
            } else {
                let (title, accept, reject) = (tr("File masuk"), tr("Terima"), tr("Tolak"));
                toast(s, &Toast {
                    tag: &format!("file{id}"),
                    title: &title,
                    body: &format!("{name} ({})", human_size(size)),
                    attribution: "Bridgely",
                    icon: None,
                    reply_placeholder: None,
                    buttons: &[
                        Button { label: &accept, arg: &format!("file|accept|{id}"), with_reply: false },
                        Button { label: &reject, arg: &format!("file|reject|{id}"), with_reply: false },
                    ],
                    launch: "open|4",
                    urgent: false,
                });
            }
            s.ui(move |w, v| v.transfer(w, id, &name, 0.0, true, tr("Menunggu jawaban"), None));
        }
        Event::FileProgress { id, name, done, total, incoming } => {
            let p = if total == 0 { 0.0 } else { done as f32 / total as f32 };
            let status = format!("{} / {}", human_size(done), human_size(total));
            xfer_toast(s, id, &name, incoming, p as f64, &status, false);
            s.ui(move |w, v| v.transfer(w, id, &name, p, incoming, status, None))
        }
        Event::FileReceived { id, name, path } => {
            s.xfer_toasts.lock().unwrap().remove(&id);
            // replaces the progress toast (same tag)
            let (title, reveal_label) = (tr("File diterima"), tr("Tampilkan di folder"));
            toast(s, &Toast {
                tag: &format!("file{id}"),
                title: &title,
                body: &name,
                attribution: "Bridgely",
                icon: None,
                reply_placeholder: None,
                buttons: &[Button { label: &reveal_label, arg: &format!("reveal|{path}"), with_reply: false }],
                launch: &format!("reveal|{path}"),
                urgent: false,
            });
            let s2 = s.clone();
            s.ui(move |w, v| {
                v.transfer(w, id, &name, 1.0, true, tr("Diterima"), Some(path.clone()));
                v.photo_arrived(&s2, w, &name, &path);
            });
        }
        Event::FileSent { id, name } => {
            xfer_toast(s, id, &name, false, 1.0, &tr("Terkirim"), true);
            s.ui(move |w, v| v.transfer(w, id, &name, 1.0, false, tr("Terkirim"), None))
        }
        Event::FileFailed { id, name, reason, incoming } => {
            let status = format!("{}: {reason}", tr("Gagal"));
            xfer_toast(s, id, &name, incoming, 0.0, &status, true);
            s.ui(move |w, v| v.transfer(w, id, &name, 0.0, incoming, status, None))
        }
        Event::ScreenStarted { format } => {
            mirror.start(format);
            s.ui(|w, _| {
                w.set_mirroring(true);
                w.set_mirror_hint(tr("Menunggu gambar dari ponsel…").into());
            });
        }
        Event::ScreenFrame { flags, data, .. } => {
            if let Some(rgba) = mirror.frame(flags, &data) {
                s.ui(move |w, v| v.mirror_frame(w, rgba));
            }
        }
        Event::ScreenEnded => {
            *mirror = Mirror::default();
            s.ui(|w, v| v.mirror_end(w, &tr("Layar ponsel berhenti.")));
        }
        Event::Error(e) => s.ui(move |w, v| v.snack(w, e)),
        Event::Online => {}
    }
}

fn app_msg(s: &S, msg: AppMsg) {
    let set = s.settings();
    let paused = s.paused.load(Ordering::SeqCst);
    let peer = s.peer_name();
    let remote_ok = set.remote_control && set.remote_allowed.contains(&peer) && !paused;
    // control from a phone not allowed yet: ask on the PC (once; "Tolak" pauses it until reconnect)
    let ask = |screen: Option<(u32, u8)>| {
        if !paused {
            ask_remote(s, &peer, screen);
        }
    };
    match msg {
        AppMsg::Sync => s.send_state(),
        AppMsg::Clipboard { mime, data, .. } if mime == "text/plain" => {
            if set.clipboard_sync {
                let _ = s.clipboard.set(&String::from_utf8_lossy(&data));
            }
        }
        AppMsg::Clipboard { .. } => {}
        AppMsg::MediaCommand { cmd } => {
            win::media::command(cmd);
            std::thread::sleep(Duration::from_millis(300));
            s.send(AppMsg::Media { media: win::media::current() });
        }
        AppMsg::LockScreen => {
            if remote_ok {
                win::lock_workstation();
            } else {
                ask(None);
            }
        }
        AppMsg::Input { event } => {
            if remote_ok {
                s.last_input_ms.store(time::now_ms(), Ordering::SeqCst);
                win::input::send(event);
            } else {
                ask(None);
            }
        }
        AppMsg::ScreenRequest { start, max_size, fps } => {
            if start && paused {
                s.send(AppMsg::ScreenStopped { reason: tr("Dihentikan di PC") });
            } else if start && !remote_ok {
                s.send(AppMsg::ScreenStopped { reason: tr("Menunggu izin di PC…") });
                ask(Some((max_size, fps)));
            } else if start {
                start_capture(s, max_size, fps);
            } else {
                s.capture_gen.fetch_add(1, Ordering::SeqCst);
            }
        }
        AppMsg::Wallpaper { jpeg } => {
            if let Some(img) = view::decode_image(&jpeg, 1280) {
                s.ui(move |w, _| {
                    w.set_wallpaper(img.image());
                    w.set_has_wallpaper(true);
                });
            }
        }
        AppMsg::Icon { hash, png } => {
            // the hash is the content address: a mismatch is a broken or hostile peer
            if blake3::hash(&png).to_hex().as_str() != hash {
                return;
            }
            if let Some(p) = icon_path(s, &hash) {
                let _ = std::fs::create_dir_all(p.parent().unwrap());
                let _ = std::fs::write(&p, &png);
            }
            if let Some(img) = view::decode_image(&png, 64) {
                s.ui(move |w, v| v.icon(w, hash, img));
            }
        }
        AppMsg::Photos { photos } => {
            let list: Vec<(i64, String, Option<view::Rgba>)> =
                photos.into_iter().map(|p| (p.id, p.name, view::decode_image(&p.thumb_jpeg, 256))).collect();
            s.ui(move |w, v| v.photos(w, list));
        }
        AppMsg::NotifPosted { notif } => {
            if set.muted.contains(&notif.package) {
                return;
            }
            let icon = notif.icon_hash.as_deref().and_then(|h| icon_path(s, h));
            if let (Some(h), Some(p)) = (&notif.icon_hash, &icon) {
                match std::fs::read(p) {
                    Ok(png) => {
                        // cached from an earlier run
                        if let Some(img) = view::decode_image(&png, 64) {
                            let h = h.clone();
                            s.ui(move |w, v| v.icon(w, h, img));
                        }
                    }
                    Err(_) => {
                        s.send(AppMsg::IconRequest { hash: h.clone() });
                    }
                }
            }
            if set.banners {
                notif_toast(s, &notif, icon.as_deref().filter(|p| p.exists()));
            }
            {
                let mut list = s.notifs.lock().unwrap();
                list.retain(|n| n.key != notif.key);
                list.push(notif.clone());
            }
            s.ui(move |w, v| v.notif_posted(w, notif));
        }
        AppMsg::NotifRemoved { key } => {
            s.notifs.lock().unwrap().retain(|n| n.key != key);
            if let Some(t) = s.toasts.get() {
                t.remove(&win::toast::tag(&key));
            }
            s.ui(move |w, v| v.notif_removed(w, &key));
        }
        AppMsg::Call { call } => {
            let who = call.name.clone().unwrap_or_else(|| call.number.clone());
            match call.phase {
                CallPhase::Ringing => {
                    let (body, answer, reject) = (tr("Panggilan masuk"), tr("Jawab"), tr("Tolak"));
                    toast(s, &Toast {
                        tag: "call",
                        title: &who,
                        body: &body,
                        attribution: "Bridgely",
                        icon: None,
                        reply_placeholder: None,
                        buttons: &[
                            Button { label: &answer, arg: "call|answer", with_reply: false },
                            Button { label: &reject, arg: "call|reject", with_reply: false },
                        ],
                        launch: "open|2",
                        urgent: true,
                    })
                }
                _ => {
                    if let Some(t) = s.toasts.get() {
                        t.remove("call");
                    }
                }
            }
            let s2 = s.clone();
            s.ui(move |w, v| v.call(&s2, w, call));
        }
        AppMsg::DeviceStatus { status } => s.ui(move |w, _| {
            w.set_battery(status.battery);
            w.set_charging(status.charging);
        }),
        AppMsg::Media { media } => s.ui(move |w, _| view::media(w, &media)),
        AppMsg::MediaArt { jpeg } => {
            let art = view::decode_image(&jpeg, 160);
            s.ui(move |w, _| view::media_art(w, art))
        }
        AppMsg::PhoneControls { state } => s.ui(move |w, _| view::controls(w, &state)),
        AppMsg::PhoneControl { .. } => {}
        AppMsg::SmsThreads { threads } => s.ui(move |w, v| v.threads(w, threads)),
        AppMsg::SmsMessages { thread_id, messages } => s.ui(move |w, v| v.messages(w, thread_id, messages)),
        AppMsg::CallLog { calls } => s.ui(move |w, v| v.call_log(w, calls)),
        AppMsg::Text { text } => {
            let s2 = s.clone();
            s.ui(move |w, v| {
                if !view::focused(w) {
                    let (s3, text, phone) = (s2.clone(), text.clone(), w.get_phone_name().to_string());
                    std::thread::spawn(move || chat_toast(&s3, &phone, &text));
                }
                v.chat(w, text, false)
            })
        }
        AppMsg::ScreenStopped { reason } => s.ui(move |w, v| v.mirror_end(w, &reason)),
        AppMsg::Ring { on } => s.ui(move |w, _| w.set_ringing(on)),
        AppMsg::Failed { what, reason } => s.ui(move |w, v| v.snack(w, format!("{what}: {reason}"))),
        _ => {}
    }
}

pub fn human_size(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b => format!("{} KB", b.div_ceil(1024)),
    }
}

fn toast(s: &S, t: &Toast) {
    let Some(toasts) = s.toasts.get() else { return };
    let s2 = s.clone();
    if let Err(e) = toasts.show(t, Arc::new(move |arg, reply| on_toast(&s2, &arg, reply))) {
        eprintln!("toast: {e:#}");
    }
}

/// A message from the Bridgely app on the phone, answerable from the banner.
fn chat_toast(s: &S, phone: &str, text: &str) {
    win::init_mta();
    let title = format!("{} {phone}", tr("Pesan dari"));
    let send = tr("Kirim");
    let reply = tr("Balas");
    toast(s, &Toast {
        tag: "chat",
        title: &title,
        body: text,
        attribution: "Bridgely",
        icon: None,
        reply_placeholder: Some(&reply),
        buttons: &[Button { label: &send, arg: "chat", with_reply: true }],
        launch: "open|4",
        urgent: false,
    });
}

/// Progress banner of a file transfer: at most one update a second, `last` always goes through.
fn xfer_toast(s: &S, id: u64, name: &str, incoming: bool, value: f64, status: &str, last: bool) {
    let Some(toasts) = s.toasts.get() else { return };
    let fresh = {
        let mut map = s.xfer_toasts.lock().unwrap();
        let fresh = !map.contains_key(&id);
        if !last && map.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        if last {
            map.remove(&id);
        } else {
            map.insert(id, Instant::now());
        }
        fresh
    };
    if fresh && last {
        return; // too quick to need a progress banner
    }
    let title = tr(if incoming { "Menerima dari ponsel" } else { "Mengirim ke ponsel" });
    let s2 = s.clone();
    if let Err(e) = toasts.progress(&format!("file{id}"), fresh, &title, name, value, status, Arc::new(move |arg, reply| on_toast(&s2, &arg, reply))) {
        eprintln!("toast: {e:#}");
    }
}

fn notif_toast(s: &S, n: &Notification, icon: Option<&Path>) {
    let reply = n.reply_action;
    let args: Vec<(String, String)> = n
        .actions
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i as u32) != reply)
        .take(3)
        .map(|(i, a)| (a.clone(), format!("btn|{i}|{}", n.key)))
        .collect();
    let reply_arg = reply.map(|i| format!("reply|{i}|{}", n.key));
    let (send, reply_hint) = (tr("Kirim"), tr("Ketik balasan"));
    let mut buttons: Vec<Button> = Vec::new();
    if let Some(a) = &reply_arg {
        buttons.push(Button { label: &send, arg: a, with_reply: true });
    }
    buttons.extend(args.iter().map(|(label, arg)| Button { label, arg, with_reply: false }));
    toast(s, &Toast {
        tag: &win::toast::tag(&n.key),
        title: if n.title.is_empty() { &n.app } else { &n.title },
        body: &n.text,
        attribution: &n.app,
        icon,
        reply_placeholder: reply.map(|_| reply_hint.as_str()),
        buttons: &buttons,
        launch: "open",
        urgent: false,
    });
}

fn on_toast(s: &S, arg: &str, reply: Option<String>) {
    let mut it = arg.splitn(3, '|');
    match (it.next(), it.next(), it.next()) {
        (Some("btn"), Some(i), Some(key)) => {
            if let Ok(index) = i.parse() {
                s.send(AppMsg::NotifInvoke { key: key.into(), action: NotifAction::Button { index } });
            }
        }
        (Some("reply"), Some(i), Some(key)) => {
            if let (Ok(index), Some(text)) = (i.parse(), reply.filter(|t| !t.trim().is_empty())) {
                s.send(AppMsg::NotifInvoke { key: key.into(), action: NotifAction::Reply { index, text } });
            }
        }
        (Some("call"), Some(c), _) => {
            let cmd = if c == "answer" { bridgely_core::proto::CallCmd::Answer } else { bridgely_core::proto::CallCmd::Reject };
            s.send(AppMsg::CallCommand { cmd });
        }
        (Some("file"), Some(a), Some(id)) => {
            if let (Some(n), Ok(id)) = (s.node(), id.parse()) {
                n.answer_file(id, a == "accept");
            }
        }
        (Some("reveal"), Some(path), rest) => {
            let path = match rest {
                Some(r) => format!("{path}|{r}"),
                None => path.to_string(),
            };
            reveal(&path);
        }
        (Some("capture"), Some("stop"), _) => s.stop_remote(&tr("Dihentikan di PC")),
        (Some("chat"), _, _) => {
            if let Some(text) = reply.filter(|t| !t.trim().is_empty()) {
                if s.send(AppMsg::Text { text: text.clone() }) {
                    s.ui(move |w, v| v.chat(w, text, true));
                }
            }
        }
        (Some("open"), page, _) => {
            let page = page.and_then(|p| p.parse::<i32>().ok());
            s.ui(move |w, v| {
                view::show_window(w);
                if let Some(p) = page {
                    w.set_page(p);
                    v.page_data(w, p);
                }
            });
        }
        _ => s.ui(|w, _| view::show_window(w)),
    }
}

/// Selects the file in Explorer: never opens (runs) what the phone sent.
pub fn reveal(path: &str) {
    let _ = std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn();
}

/// Opens the permission dialog for `peer` (unless it is already open) and brings the window up.
fn ask_remote(s: &S, peer: &str, screen: Option<(u32, u8)>) {
    if screen.is_some() {
        *s.pending_screen.lock().unwrap() = screen;
    }
    if s.asking.swap(true, Ordering::SeqCst) {
        return;
    }
    let peer = peer.to_string();
    s.ui(move |w, _| {
        w.set_ask_phone(peer.into());
        w.set_ask_open(true);
        view::show_window(w);
    });
}

fn start_capture(s: &S, max_size: u32, fps: u8) {
    let generation = s.capture_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let s = s.clone();
    std::thread::spawn(move || {
        win::init_mta(); // the H.264 encoder is a COM object
        let run = || -> anyhow::Result<()> {
            let mut grab = win::capture::Grabber::new(max_size.clamp(320, 1920))?;
            let (width, height) = grab.size();
            let node = s.node().ok_or_else(|| anyhow::anyhow!("node"))?;
            let fps = fps.clamp(1, 30) as u32;
            // H.264 is a fraction of JPEG's size and CPU on the phone; JPEG if Windows has no encoder
            let mut enc = win::h264::Encoder::new(width, height, fps, (width * height * 3).clamp(1_000_000, 8_000_000))
                .map_err(|e| eprintln!("h264 encoder: {e:#}"))
                .ok();
            let codec = if enc.is_some() { Codec::H264 } else { Codec::Jpeg };
            if let Some(e) = &enc {
                eprintln!("PC screen {width}x{height}: {} encoder, {} capture", if e.hardware { "hardware" } else { "software" }, if grab.uses_gpu() { "GPU" } else { "GDI" });
            }
            let tx = node.open_screen(ScreenFormat { codec, width, height })?;
            // the OSD stays on screen for as long as this runs
            s.capture_live.store(generation, Ordering::SeqCst);
            let frame = Duration::from_secs_f64(1.0 / fps as f64);
            let t0 = Instant::now();
            let mut want_key = true;
            let mut last = Vec::new();
            let mut idle = 0u32;
            while s.capture_gen.load(Ordering::SeqCst) == generation {
                let started = Instant::now();
                let ts = t0.elapsed().as_micros() as u64;
                match enc.as_mut() {
                    Some(enc) => {
                        // duplication waits here for the screen to change (up to one frame)
                        let fresh = grab.grab(frame.as_millis() as u32)?;
                        let bgra = grab.pixels();
                        // a still screen costs nothing: skip unchanged frames (one per second still
                        // goes out, so a picture lost on the way is repaired)
                        if !want_key && (!fresh || bgra == last.as_slice()) && idle < fps {
                            idle += 1;
                            std::thread::sleep(frame.saturating_sub(started.elapsed()));
                            continue;
                        }
                        idle = 0;
                        last.clear();
                        last.extend_from_slice(bgra);
                        for (flags, data) in enc.encode(bgra, want_key)? {
                            want_key = false;
                            // a dropped frame breaks the chain: the next one must be a keyframe
                            if !tx.send(ts, flags, data)? {
                                want_key = true;
                            }
                        }
                    }
                    None => {
                        tx.send(ts, FRAME_KEY, grab.jpeg(60)?)?;
                    }
                }
                std::thread::sleep(frame.saturating_sub(started.elapsed()));
            }
            Ok(())
        };
        let result = run();
        // still the current capture: it ended on its own (an error), so take the OSD down too
        if s.capture_gen.compare_exchange(generation, generation + 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            if let Err(e) = result {
                s.send(AppMsg::ScreenStopped { reason: format!("{e:#}") });
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------
// background watchers

fn watchers(s: &S) {
    let s1 = s.clone();
    std::thread::spawn(move || {
        win::init_mta();
        let mut last: Option<MediaInfo> = None;
        let mut usb_check = Instant::now();
        let mut status_at = Instant::now();
        loop {
            std::thread::sleep(Duration::from_secs(2));
            if usb_check.elapsed() > Duration::from_secs(4) {
                usb_check = Instant::now();
                if s1.settings().smart_connect {
                    smart_usb(&s1);
                }
            }
            if s1.node().and_then(|n| n.connected_peer()).is_none() {
                last = None;
                continue;
            }
            let m = win::media::current();
            if last.as_ref() != Some(&m) && s1.send(AppMsg::Media { media: m.clone() }) {
                if last.as_ref().is_none_or(|l| (&l.title, &l.artist, &l.app) != (&m.title, &m.artist, &m.app)) {
                    s1.send(AppMsg::MediaArt { jpeg: win::media::art().unwrap_or_default() });
                }
                last = Some(m);
            }
            if status_at.elapsed() > Duration::from_secs(60) {
                status_at = Instant::now();
                s1.send(AppMsg::DeviceStatus { status: win::power::status() });
            }
        }
    });
    let s2 = s.clone();
    s.clipboard.watch(move |text| {
        if s2.settings().clipboard_sync {
            s2.send(AppMsg::Clipboard { mime: "text/plain".into(), data: text.into_bytes(), origin_ts: time::now_ms() });
        }
    });
}

/// Smart connect over USB: with a phone on the cable (USB debugging on), forwards the tunnel
/// port through adb and lets the node add that path; iroh then prefers it while it is fastest.
fn smart_usb(s: &S) {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    const FWD: u16 = 47_211;
    let Some(node) = s.node() else { return };
    if node.usb_active() || !node.peers().iter().any(|p| p.platform == Platform::Android) {
        return;
    }
    let Some(adb) = adb_path() else { return };
    let run = |args: &[&str]| std::process::Command::new(&adb).args(args).creation_flags(NO_WINDOW).output().ok().filter(|o| o.status.success());
    let Some(out) = run(&["devices"]) else { return };
    let list = String::from_utf8_lossy(&out.stdout).into_owned();
    let Some(serial) = list.lines().skip(1).find_map(|l| l.strip_suffix("\tdevice")) else { return };
    if run(&["-s", serial, "forward", &format!("tcp:{FWD}"), &format!("tcp:{}", bridgely_core::usb::PORT)]).is_some() {
        node.usb_attach(FWD);
    }
}

/// Over USB debugging the PC may switch what Android keeps from apps since Android 10 (Wi-Fi,
/// Bluetooth, mobile data, location). False when there is no adb device or the command failed.
pub fn adb_toggle(what: bridgely_core::proto::QuickToggle, on: bool) -> bool {
    use bridgely_core::proto::QuickToggle as Q;
    use std::os::windows::process::CommandExt;
    let state = if on { "enable" } else { "disable" };
    let args: &[&str] = match what {
        Q::Wifi => &["svc", "wifi", state],
        Q::Bluetooth => &["svc", "bluetooth", state],
        Q::MobileData => &["svc", "data", state],
        Q::Location => &["cmd", "location", "set-location-enabled", if on { "true" } else { "false" }],
        _ => return false,
    };
    let Some(adb) = adb_path() else { return false };
    let run = |a: &[&str]| std::process::Command::new(&adb).args(a).creation_flags(0x0800_0000).output().ok().filter(|o| o.status.success());
    let Some(out) = run(&["devices"]) else { return false };
    let list = String::from_utf8_lossy(&out.stdout).into_owned();
    let Some(serial) = list.lines().skip(1).find_map(|l| l.strip_suffix("\tdevice")) else { return false };
    let mut cmd = vec!["-s", serial, "shell"];
    cmd.extend_from_slice(args);
    run(&cmd).is_some_and(|o| o.stdout.is_empty() || !String::from_utf8_lossy(&o.stdout).to_lowercase().contains("error"))
}

/// adb from PATH or the Android SDK's usual places.
fn adb_path() -> Option<PathBuf> {
    static ADB: OnceLock<Option<PathBuf>> = OnceLock::new();
    ADB.get_or_init(|| {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
            if let Some(d) = std::env::var_os(var) {
                dirs.push(PathBuf::from(d).join("platform-tools"));
            }
        }
        if let Some(d) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(d).join("Android").join("Sdk").join("platform-tools"));
        }
        dirs.into_iter().map(|d| d.join("adb.exe")).find(|p| p.is_file())
    })
    .clone()
}

pub fn pc_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into())
}

const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif"];

/// A received picture: inside the download folder and with an image extension, nothing else.
pub fn received_image(download_dir: &Path, path: &str) -> Result<PathBuf, String> {
    let p = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    let dir = std::fs::canonicalize(download_dir).map_err(|e| e.to_string())?;
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !p.starts_with(&dir) || !IMAGE_EXT.contains(&ext.as_str()) {
        return Err("bukan foto dari ponsel".into());
    }
    Ok(p)
}

// ---------------------------------------------------------------------------------------------

fn main() -> anyhow::Result<()> {
    if !view::single_instance() {
        return Ok(());
    }
    win::init_mta();
    let data_dir = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("app.bridgely.desktop");
    std::fs::create_dir_all(&data_dir)?;
    let download_dir = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Downloads").join("Bridgely");
    let settings = Settings::load(&data_dir);

    view::select_backend()?;
    let w = AppWindow::new()?;
    let osd = Osd::new()?;
    let s: S = Arc::new(Shared {
        ui: w.as_weak(),
        download_dir: download_dir.clone(),
        data_dir: data_dir.clone(),
        node: OnceLock::new(),
        settings: Mutex::new(settings.clone()),
        toasts: OnceLock::new(),
        clipboard: Default::default(),
        capture_gen: AtomicU64::new(0),
        capture_live: AtomicU64::new(0),
        last_input_ms: AtomicU64::new(0),
        paused: AtomicBool::new(false),
        asking: AtomicBool::new(false),
        pending_screen: Mutex::new(None),
        notifs: Mutex::new(Vec::new()),
        expected: Mutex::default(),
        path: Mutex::new(None),
        xfer_toasts: Mutex::default(),
    });
    i18n::set_english(settings.lang == "en");

    let icon = data_dir.join("app.png");
    let _ = std::fs::write(&icon, include_bytes!("../icons/128x128.png"));
    match Toasts::new(&icon) {
        Ok(t) => {
            let _ = s.toasts.set(t);
        }
        Err(e) => eprintln!("toasts: {e:#}"),
    }

    let (tx, rx) = mpsc::channel::<Event>();
    let s_events = s.clone();
    std::thread::Builder::new().name("core events".into()).spawn(move || {
        win::init_mta();
        let mut mirror = Mirror::default();
        for e in rx {
            on_event(&s_events, &mut mirror, e);
        }
    })?;
    let node = Node::start(
        Config {
            data_dir: data_dir.join("node"),
            download_dir,
            name: pc_name(),
            platform: Platform::Windows,
            key_protector: Some(Arc::new(win::dpapi::Dpapi)),
            auto_accept_files: settings.auto_accept_files,
            free_space: Some(win::disk_free),
        },
        move |e| {
            let _ = tx.send(e);
        },
    )?;
    let _ = s.node.set(node);
    watchers(&s);

    let _keep = view::bind(&s, &w, &osd, &settings)?;
    if !std::env::args().any(|a| a == "--minimized") {
        w.show()?;
    }
    slint::run_event_loop_until_quit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::received_image;

    #[test]
    fn photo_viewer_reads_only_received_images() {
        let base = std::env::temp_dir().join(format!("bridgely-native-img-{}", std::process::id()));
        let dl = base.join("dl");
        std::fs::create_dir_all(&dl).unwrap();
        for f in ["a.jpg", "b.exe"] {
            std::fs::write(dl.join(f), b"x").unwrap();
        }
        std::fs::write(base.join("c.jpg"), b"x").unwrap();
        let p = |f: &str| dl.join(f).to_string_lossy().to_string();
        assert!(received_image(&dl, &p("a.jpg")).is_ok());
        assert!(received_image(&dl, &p("b.exe")).is_err());
        assert!(received_image(&dl, &p("../c.jpg")).is_err());
        assert!(received_image(&dl, &p("missing.jpg")).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
