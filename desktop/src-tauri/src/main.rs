#![windows_subsystem = "windows"]
//! Bridgely for Windows: the Rust side of the Tauri app. It runs the core node, does the
//! Windows work (toasts, input, media, clipboard, screen) and feeds the web UI with events.

mod settings;
mod win;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use bridgely_core::proto::{CallPhase, Codec, FRAME_KEY, MediaInfo, NotifAction, Notification};
use bridgely_core::{AppMsg, Config, Event, Node, Platform, ScreenFormat};
use serde_json::json;
use settings::Settings;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use win::toast::{Button, Toast, Toasts};

struct Shared {
    app: AppHandle,
    node: OnceLock<Node>,
    settings: Mutex<Settings>,
    data_dir: PathBuf,
    toasts: OnceLock<Toasts>,
    clipboard: win::clipboard::Clipboard,
    /// Bumped to stop the running PC-screen capture.
    capture_gen: AtomicU64,
    /// Where the phone's screen frames go (the mirror view), if open.
    mirror: Mutex<Option<Channel<InvokeResponseBody>>>,
    /// Notifications currently shown, for toast actions.
    notifs: Mutex<Vec<Notification>>,
    icons_shown: Mutex<std::collections::HashSet<String>>,
}

type S = Arc<Shared>;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Icon hashes come from the phone: only 64 hex chars may become a file name.
fn icon_path(s: &Shared, hash: &str) -> Option<PathBuf> {
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.data_dir.join("icons").join(format!("{hash}.png")))
}

impl Shared {
    fn node(&self) -> Option<&Node> {
        self.node.get()
    }

    fn send(&self, msg: AppMsg) -> bool {
        self.node().is_some_and(|n| n.send(msg))
    }

    fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    fn show_window(&self) {
        if let Some(w) = self.app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }

    fn ui(&self, name: &str, payload: impl serde::Serialize + Clone) {
        let _ = self.app.emit(name, payload);
    }

    /// Everything the phone wants to know about the PC right after connecting.
    fn send_state(&self) {
        self.send(AppMsg::DeviceStatus { status: win::power::status() });
        self.send(AppMsg::Media { media: win::media::current() });
        if let Ok(jpeg) = win::wallpaper::jpeg(720) {
            self.send(AppMsg::Wallpaper { jpeg });
        }
    }
}

// ---------------------------------------------------------------------------------------------
// core events (handled on one thread, in order, away from the core's locks)

fn on_event(s: &S, e: Event) {
    match e {
        Event::Connected { .. } => {
            s.send(AppMsg::Sync);
            s.send_state();
            s.ui("core", &e);
        }
        Event::Disconnected { .. } => {
            s.capture_gen.fetch_add(1, Ordering::SeqCst);
            s.notifs.lock().unwrap().clear();
            s.ui("core", &e);
        }
        Event::App(msg) => app_msg(s, msg),
        Event::FileOffer { id, ref name, size } => {
            toast(s, &Toast {
                tag: &format!("file{id}"),
                title: "File masuk",
                body: &format!("{name} ({})", human_size(size)),
                attribution: "Bridgely",
                icon: None,
                reply_placeholder: None,
                buttons: &[
                    Button { label: "Terima", arg: &format!("file|accept|{id}"), with_reply: false },
                    Button { label: "Tolak", arg: &format!("file|reject|{id}"), with_reply: false },
                ],
                launch: "open",
                urgent: false,
            });
            s.ui("core", &e);
        }
        Event::FileReceived { id, ref name, ref path } => {
            toast(s, &Toast {
                tag: &format!("file{id}"),
                title: "File diterima",
                body: name,
                attribution: "Bridgely",
                icon: None,
                reply_placeholder: None,
                buttons: &[Button { label: "Tampilkan di folder", arg: &format!("reveal|{path}"), with_reply: false }],
                launch: &format!("reveal|{path}"),
                urgent: false,
            });
            s.ui("core", &e);
        }
        Event::ScreenStarted { format } => s.ui("screen-start", format),
        Event::ScreenFrame { ts_us, flags, data } => {
            if let Some(ch) = s.mirror.lock().unwrap().as_ref() {
                let mut buf = Vec::with_capacity(9 + data.len());
                buf.extend_from_slice(&ts_us.to_le_bytes());
                buf.push(flags);
                buf.extend_from_slice(&data);
                let _ = ch.send(InvokeResponseBody::Raw(buf));
            }
        }
        Event::ScreenEnded => s.ui("screen-end", ()),
        other => s.ui("core", &other),
    }
}

fn app_msg(s: &S, msg: AppMsg) {
    let set = s.settings();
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
            if set.remote_control {
                win::lock_workstation();
            }
        }
        AppMsg::Input { event } => {
            if set.remote_control {
                win::input::send(event);
            }
        }
        AppMsg::ScreenRequest { start, max_size, fps } => {
            if start && !set.remote_control {
                s.send(AppMsg::ScreenStopped { reason: "Kontrol jarak jauh dimatikan di PC".into() });
            } else if start {
                start_capture(s, max_size, fps);
            } else {
                s.capture_gen.fetch_add(1, Ordering::SeqCst);
            }
        }
        AppMsg::Wallpaper { jpeg } => s.ui("wallpaper", data_url("image/jpeg", &jpeg)),
        AppMsg::Icon { hash, png } => {
            // the hash is the content address: a mismatch is a broken or hostile peer
            if blake3::hash(&png).to_hex().as_str() != hash {
                return;
            }
            if let Some(p) = icon_path(s, &hash) {
                let _ = std::fs::create_dir_all(p.parent().unwrap());
                let _ = std::fs::write(&p, &png);
            }
            s.icons_shown.lock().unwrap().insert(hash.clone());
            s.ui("icon", json!({ "hash": hash, "url": data_url("image/png", &png) }));
        }
        AppMsg::Photos { photos } => {
            let list: Vec<_> = photos
                .iter()
                .map(|p| json!({ "id": p.id, "name": p.name, "time_ms": p.time_ms, "size": p.size, "thumb": data_url("image/jpeg", &p.thumb_jpeg) }))
                .collect();
            s.ui("photos", list);
        }
        AppMsg::NotifPosted { notif } => {
            if set.muted.contains(&notif.package) {
                return;
            }
            let icon = notif.icon_hash.as_deref().and_then(|h| icon_path(s, h));
            if let (Some(h), Some(p)) = (&notif.icon_hash, &icon) {
                match std::fs::read(p) {
                    // cached from an earlier run: the UI still needs it once per session
                    Ok(png) => {
                        if s.icons_shown.lock().unwrap().insert(h.clone()) {
                            s.ui("icon", json!({ "hash": h, "url": data_url("image/png", &png) }));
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
            s.ui("msg", AppMsg::NotifPosted { notif });
        }
        AppMsg::NotifRemoved { key } => {
            s.notifs.lock().unwrap().retain(|n| n.key != key);
            if let Some(t) = s.toasts.get() {
                t.remove(&win::toast::tag(&key));
            }
            s.ui("msg", AppMsg::NotifRemoved { key });
        }
        AppMsg::Call { call } => {
            let who = call.name.clone().unwrap_or_else(|| call.number.clone());
            match call.phase {
                CallPhase::Ringing => toast(s, &Toast {
                    tag: "call",
                    title: &who,
                    body: "Panggilan masuk",
                    attribution: "Telepon",
                    icon: None,
                    reply_placeholder: None,
                    buttons: &[
                        Button { label: "Jawab", arg: "call|answer", with_reply: false },
                        Button { label: "Tolak", arg: "call|reject", with_reply: false },
                    ],
                    launch: "open|calls",
                    urgent: true,
                }),
                _ => {
                    if let Some(t) = s.toasts.get() {
                        t.remove("call");
                    }
                }
            }
            s.ui("msg", AppMsg::Call { call });
        }
        other => s.ui("msg", other),
    }
}

fn human_size(b: u64) -> String {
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
    let mut buttons: Vec<Button> = Vec::new();
    if let Some(a) = &reply_arg {
        buttons.push(Button { label: "Kirim", arg: a, with_reply: true });
    }
    buttons.extend(args.iter().map(|(label, arg)| Button { label, arg, with_reply: false }));
    toast(s, &Toast {
        tag: &win::toast::tag(&n.key),
        title: if n.title.is_empty() { &n.app } else { &n.title },
        body: &n.text,
        attribution: &n.app,
        icon,
        reply_placeholder: reply.map(|_| "Ketik balasan"),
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
        (Some("capture"), Some("stop"), _) => {
            s.capture_gen.fetch_add(1, Ordering::SeqCst);
            s.send(AppMsg::ScreenStopped { reason: "Dihentikan di PC".into() });
        }
        (Some("open"), page, _) => {
            s.show_window();
            if let Some(p) = page {
                s.ui("navigate", p.to_string());
            }
        }
        _ => s.show_window(),
    }
}

/// Selects the file in Explorer: never opens (runs) what the phone sent.
fn reveal(path: &str) {
    let _ = std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn();
}

fn start_capture(s: &S, max_size: u32, fps: u8) {
    let generation = s.capture_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let s = s.clone();
    std::thread::spawn(move || {
        let run = || -> anyhow::Result<()> {
            let mut grab = win::capture::Grabber::new(max_size.clamp(320, 1920))?;
            let (width, height) = grab.size();
            let node = s.node().ok_or_else(|| anyhow::anyhow!("node"))?;
            let tx = node.open_screen(ScreenFormat { codec: Codec::Jpeg, width, height })?;
            // whoever is watching, the PC user must know their screen is being shown
            toast(&s, &Toast {
                tag: "capture",
                title: "Layar PC ditampilkan di ponsel",
                body: "Matikan \"Kontrol dari ponsel\" di Pengaturan untuk mencegahnya.",
                attribution: "Bridgely",
                icon: None,
                reply_placeholder: None,
                buttons: &[Button { label: "Hentikan", arg: "capture|stop", with_reply: false }],
                launch: "open|settings",
                urgent: false,
            });
            let frame = Duration::from_secs_f64(1.0 / fps.clamp(1, 30) as f64);
            let t0 = Instant::now();
            while s.capture_gen.load(Ordering::SeqCst) == generation {
                let started = Instant::now();
                let jpeg = grab.jpeg(60)?;
                tx.send(t0.elapsed().as_micros() as u64, FRAME_KEY, jpeg)?;
                std::thread::sleep(frame.saturating_sub(started.elapsed()));
            }
            Ok(())
        };
        if let Err(e) = run() {
            if s.capture_gen.load(Ordering::SeqCst) == generation {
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
        let mut status_at = Instant::now();
        loop {
            std::thread::sleep(Duration::from_secs(2));
            if s1.node().and_then(|n| n.connected_peer()).is_none() {
                last = None;
                continue;
            }
            let m = win::media::current();
            if last.as_ref() != Some(&m) && s1.send(AppMsg::Media { media: m.clone() }) {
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
            s2.send(AppMsg::Clipboard { mime: "text/plain".into(), data: text.into_bytes(), origin_ts: now_ms() });
        }
    });
}

// ---------------------------------------------------------------------------------------------
// commands for the UI

type R<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn node(s: &S) -> R<&Node> {
    s.node().ok_or_else(|| "Bridgely belum siap".to_string())
}

#[tauri::command]
fn state(s: State<S>) -> R<serde_json::Value> {
    let n = node(&s)?;
    Ok(json!({
        "id": n.id(),
        "name": pc_name(),
        "peers": n.peers(),
        "connected": n.connected_peer(),
        "settings": s.settings(),
        "notifications": *s.notifs.lock().unwrap(),
    }))
}

#[tauri::command]
fn pair_code(s: State<S>) -> R<serde_json::Value> {
    let code = node(&s)?.pair_code();
    let qr = qrcode::QrCode::with_error_correction_level(code.as_bytes(), qrcode::EcLevel::M).map_err(err)?;
    let svg = qr.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build();
    Ok(json!({ "code": code, "qr": data_url("image/svg+xml", svg.as_bytes()) }))
}

#[tauri::command]
fn pair_with(s: State<S>, code: String) -> R<()> {
    node(&s)?.pair_with(code.trim()).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn submit_otp(s: State<S>, code: String) -> R<()> {
    node(&s)?.submit_otp(&code).map_err(err)
}

#[tauri::command]
fn forget(s: State<S>, name: String) -> R<()> {
    node(&s)?.forget_peer(&name).map_err(err)
}

#[tauri::command]
fn disconnect(s: State<S>) -> R<()> {
    node(&s)?.disconnect();
    Ok(())
}

#[tauri::command]
fn send(s: State<S>, msg: AppMsg) -> R<bool> {
    if let AppMsg::ScreenRequest { start: false, .. } = msg {
        *s.mirror.lock().unwrap() = None;
    }
    Ok(node(&s)?.send(msg))
}

#[tauri::command]
fn send_files(s: State<S>, paths: Vec<String>) -> R<()> {
    let n = node(&s)?;
    for p in paths {
        n.send_file(p.into());
    }
    Ok(())
}

#[tauri::command]
async fn pick_files(app: AppHandle) -> R<()> {
    use tauri_plugin_dialog::DialogExt;
    let s = app.state::<S>().inner().clone();
    app.dialog().file().set_title("Kirim ke ponsel").pick_files(move |files| {
        if let (Some(files), Some(n)) = (files, s.node()) {
            for f in files.into_iter().filter_map(|f| f.into_path().ok()) {
                n.send_file(f);
            }
        }
    });
    Ok(())
}

#[tauri::command]
fn answer_file(s: State<S>, id: u64, accept: bool) -> R<()> {
    node(&s)?.answer_file(id, accept);
    Ok(())
}

#[tauri::command]
fn reveal_file(path: String) {
    reveal(&path);
}

#[tauri::command]
fn screen_attach(s: State<S>, channel: Channel<InvokeResponseBody>) {
    *s.mirror.lock().unwrap() = Some(channel);
}

#[tauri::command]
fn set_settings(s: State<S>, settings: Settings) -> R<()> {
    let old = s.settings();
    if old.autostart != settings.autostart {
        win::autostart::set(settings.autostart).map_err(err)?;
    }
    if let Some(n) = s.node() {
        n.set_auto_accept_files(settings.auto_accept_files);
    }
    apply_theme(&s.app, &settings.theme);
    settings.save(&s.data_dir).map_err(err)?;
    *s.settings.lock().unwrap() = settings;
    Ok(())
}

fn apply_theme(app: &AppHandle, theme: &str) {
    let t = match theme {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_theme(t);
    }
}

fn pc_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into())
}

// ---------------------------------------------------------------------------------------------

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    win::init_mta();
    let handle = app.handle().clone();
    let data_dir = app.path().app_data_dir()?;
    std::fs::create_dir_all(&data_dir)?;
    let download_dir = app.path().download_dir()?.join("Bridgely");
    let settings = Settings::load(&data_dir);

    let s: S = Arc::new(Shared {
        app: handle.clone(),
        node: OnceLock::new(),
        settings: Mutex::new(settings.clone()),
        data_dir: data_dir.clone(),
        toasts: OnceLock::new(),
        clipboard: Default::default(),
        capture_gen: AtomicU64::new(0),
        mirror: Mutex::new(None),
        notifs: Mutex::new(Vec::new()),
        icons_shown: Mutex::default(),
    });
    app.manage(s.clone());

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
        for e in rx {
            on_event(&s_events, e);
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
        },
        move |e| {
            let _ = tx.send(e);
        },
    )?;
    let _ = s.node.set(node);
    watchers(&s);

    // tray
    let show = MenuItem::with_id(app, "show", "Buka Bridgely", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Keluar", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let s_tray = s.clone();
    let s_click = s.clone();
    TrayIconBuilder::with_id("tray")
        .icon(app.default_window_icon().cloned().ok_or("icon")?)
        .tooltip("Bridgely")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, e| match e.id.as_ref() {
            "show" => s_tray.show_window(),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(move |_, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                s_click.show_window();
            }
        })
        .build(app)?;

    apply_theme(&handle, &settings.theme);
    if !std::env::args().any(|a| a == "--minimized") {
        s.show_window();
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(s) = app.try_state::<S>() {
                s.show_window();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(setup)
        .on_window_event(|w, e| match e {
            WindowEvent::CloseRequested { api, .. } => {
                if w.state::<S>().settings().close_to_tray {
                    api.prevent_close();
                    let _ = w.hide();
                }
            }
            WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) => {
                if let Some(n) = w.state::<S>().node() {
                    for p in paths.iter().filter(|p| p.is_file()) {
                        n.send_file(p.clone());
                    }
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            state,
            pair_code,
            pair_with,
            submit_otp,
            forget,
            disconnect,
            send,
            send_files,
            pick_files,
            answer_file,
            reveal_file,
            screen_attach,
            set_settings
        ])
        .run(tauri::generate_context!())
        .expect("tauri");
}

