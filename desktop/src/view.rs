//! UI side: models behind the Slint window, its callbacks, the tray, the OSD and window chrome.
//! Everything in here runs on the UI thread; other threads reach it through `Shared::ui`.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use bridgely_core::proto::{
    CallCmd, CallEntry, CallInfo, CallKind, CallPhase, ControlAction, ControlState, MediaCmd, MediaInfo, NotifAction, Notification,
    PhoneButton, QuickToggle, RingerMode, SmsMessage, SmsThread, TouchAction, TouchEvent,
};
use bridgely_core::AppMsg;
use slint::{Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};

use crate::{AppWindow, CallItem, ChatItem, ControlTile, MsgItem, NotifItem, Osd, PeerItem, PhotoItem, S, ThreadItem, TransferItem, time};

/// Decoded pixels that may cross threads; turned into a Slint image on the UI thread.
pub struct Rgba(SharedPixelBuffer<Rgba8Pixel>);

impl Rgba {
    pub fn new(rgba: Vec<u8>, w: u32, h: u32) -> Rgba {
        Rgba(SharedPixelBuffer::clone_from_slice(&rgba, w, h))
    }

    pub fn image(self) -> Image {
        Image::from_rgba8(self.0)
    }

    fn size(&self) -> (u32, u32) {
        (self.0.width(), self.0.height())
    }
}

/// JPEG/PNG/... to RGBA, scaled down to `max` on the long side.
pub fn decode_image(bytes: &[u8], max: u32) -> Option<Rgba> {
    let mut img = image::load_from_memory(bytes).ok()?;
    if img.width() > max || img.height() > max {
        img = img.thumbnail(max, max);
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(Rgba::new(rgba.into_raw(), w, h))
}

const TINTS: [u32; 8] = [0xc239b3, 0xe3008c, 0x8764b8, 0x0078d4, 0xca5010, 0x498205, 0x038387, 0x986f0b];

/// A stable color per contact, like Phone Link's avatars.
fn tint(key: &str) -> Color {
    let h = key.chars().fold(7u32, |a, c| a.wrapping_mul(31).wrapping_add(c as u32));
    let c = TINTS[(h % TINTS.len() as u32) as usize];
    Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

#[derive(Default)]
pub struct View {
    s: Option<S>,
    notifs: Rc<VecModel<NotifItem>>,
    notif_data: Vec<Notification>,
    icons: HashMap<String, Image>,
    threads: Rc<VecModel<ThreadItem>>,
    thread_data: Vec<SmsThread>,
    thread_filter: String,
    thread_shown: Vec<usize>,
    thread: Option<SmsThread>,
    messages: Rc<VecModel<MsgItem>>,
    photos: Rc<VecModel<PhotoItem>>,
    photo_data: Vec<(i64, String)>,
    photo_paths: HashMap<i64, String>,
    viewing: Option<usize>,
    pending_photo: Option<(i64, String)>,
    calls: Rc<VecModel<CallItem>>,
    call_data: Vec<CallEntry>,
    call_filter: String,
    call_shown: Vec<usize>,
    transfers: Rc<VecModel<TransferItem>>,
    transfer_ids: Vec<u64>,
    chats: Rc<VecModel<ChatItem>>,
    peers: Rc<VecModel<PeerItem>>,
    muted: Rc<VecModel<SharedString>>,
    mirror_size: (u32, u32),
    mirror_down: bool,
    snack_timer: Timer,
    pair_code: String,
}

thread_local! {
    static VIEW: RefCell<View> = RefCell::new(View::default());
}

pub fn with<R>(f: impl FnOnce(&mut View) -> R) -> R {
    VIEW.with(|v| f(&mut v.borrow_mut()))
}

impl View {
    fn s(&self) -> &S {
        self.s.as_ref().expect("bound")
    }

    fn send(&self, msg: AppMsg) -> bool {
        self.s().send(msg)
    }

    pub fn snack(&mut self, w: &AppWindow, text: impl AsRef<str>) {
        w.set_snack(ss(text));
        w.set_snack_on(true);
        let weak = w.as_weak();
        self.snack_timer.start(TimerMode::SingleShot, Duration::from_millis(4500), move || {
            if let Some(w) = weak.upgrade() {
                w.set_snack_on(false);
            }
        });
    }

    /// Phone name, connection, devices and settings from the node.
    pub fn refresh(&mut self, w: &AppWindow) {
        let Some(n) = self.s().node() else { return };
        let peers = n.peers();
        let connected = n.connected_peer();
        let phone = connected.clone().or_else(|| peers.first().map(|p| p.name.clone()));
        w.set_phone_name(ss(phone.clone().unwrap_or_else(|| crate::tr("Belum ada ponsel"))));
        w.set_connected(connected.is_some());
        w.set_conn_text(ss(crate::tr(if connected.is_some() {
            "Tersambung"
        } else if phone.is_some() {
            "Menunggu ponsel…"
        } else {
            "Belum dipasangkan"
        })));
        let path = connected.as_ref().and(*self.s().path.lock().unwrap());
        w.set_conn_path(ss(match path {
            Some(bridgely_core::PathKind::Usb) => "USB",
            Some(bridgely_core::PathKind::Lan) => "LAN",
            Some(bridgely_core::PathKind::Direct) => "Internet",
            Some(bridgely_core::PathKind::Relay) => "Relay",
            None => "",
        }));
        self.peers.set_vec(
            peers
                .iter()
                .map(|p| PeerItem { name: ss(&p.name), connected: p.connected, android: p.platform == bridgely_core::Platform::Android })
                .collect::<Vec<_>>(),
        );
        let set = self.s().settings();
        self.muted.set_vec(set.muted.iter().map(ss).collect::<Vec<_>>());
        w.set_about(ss(format!("{} · ID {}…", crate::pc_name(), &n.id()[..16.min(n.id().len())])));
        if peers.is_empty() && !w.get_pair_open() {
            self.pair_show(w);
        }
    }

    pub fn disconnected(&mut self, w: &AppWindow) {
        self.notif_data.clear();
        self.notifs.set_vec(Vec::new());
        w.set_battery(-1);
        w.set_call_active(false);
        w.set_media_active(false);
        w.set_media_has_art(false);
        w.set_ctl_ready(false);
        self.mirror_end(w, &crate::tr("Sambungan terputus."));
    }

    /// Data a page shows, asked for the first time it is opened while connected.
    pub fn page_data(&mut self, w: &AppWindow, page: i32) {
        if !w.get_connected() {
            return;
        }
        match page {
            0 if self.thread_data.is_empty() => {
                self.send(AppMsg::SmsThreadsRequest);
            }
            1 if self.photo_data.is_empty() => {
                self.send(AppMsg::PhotosRequest { limit: 60 });
            }
            2 if self.call_data.is_empty() => {
                self.send(AppMsg::CallLogRequest { limit: 100 });
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ notifications

    fn notif_item(&self, n: &Notification) -> NotifItem {
        let icon = n.icon_hash.as_ref().and_then(|h| self.icons.get(h)).cloned();
        let reply = n.reply_action.map(|i| i as i32).unwrap_or(-1);
        let (labels, ids): (Vec<SharedString>, Vec<i32>) = n
            .actions
            .iter()
            .enumerate()
            .filter(|(i, _)| *i as i32 != reply)
            .map(|(i, a)| (ss(a), i as i32))
            .unzip();
        // very long texts would make a card taller than the panel
        let text: String = n.text.chars().take(600).collect();
        NotifItem {
            key: ss(&n.key),
            package: ss(&n.package),
            app: ss(&n.app),
            title: ss(&n.title),
            text: ss(text),
            when: ss(time::when(n.time_ms)),
            has_icon: icon.is_some(),
            icon: icon.unwrap_or_default(),
            actions: ModelRc::new(VecModel::from(labels)),
            action_ids: ModelRc::new(VecModel::from(ids)),
            reply_index: reply,
        }
    }

    pub fn notif_posted(&mut self, _w: &AppWindow, n: Notification) {
        if let Some(i) = self.notif_data.iter().position(|x| x.key == n.key) {
            // updated in place, so a reply being typed in that card is kept
            let item = self.notif_item(&n);
            self.notif_data[i] = n;
            self.notifs.set_row_data(i, item);
            return;
        }
        let at = self.notif_data.iter().position(|x| x.time_ms <= n.time_ms).unwrap_or(self.notif_data.len());
        let item = self.notif_item(&n);
        self.notif_data.insert(at, n);
        self.notifs.insert(at, item);
    }

    pub fn notif_removed(&mut self, _w: &AppWindow, key: &str) {
        if let Some(i) = self.notif_data.iter().position(|x| x.key == key) {
            self.notif_data.remove(i);
            self.notifs.remove(i);
        }
    }

    pub fn icon(&mut self, _w: &AppWindow, hash: String, img: Rgba) {
        if self.icons.contains_key(&hash) {
            return;
        }
        self.icons.insert(hash.clone(), img.image());
        for i in 0..self.notif_data.len() {
            if self.notif_data[i].icon_hash.as_deref() == Some(&hash) {
                let item = self.notif_item(&self.notif_data[i]);
                self.notifs.set_row_data(i, item);
            }
        }
    }

    fn dismiss(&mut self, key: &str) {
        self.send(AppMsg::NotifInvoke { key: key.into(), action: NotifAction::Dismiss });
        if let Some(i) = self.notif_data.iter().position(|x| x.key == key) {
            self.notif_data.remove(i);
            self.notifs.remove(i);
        }
    }

    // ------------------------------------------------------------------ messages

    pub fn threads(&mut self, _w: &AppWindow, threads: Vec<SmsThread>) {
        self.thread_data = threads;
        self.render_threads();
    }

    fn render_threads(&mut self) {
        let q = self.thread_filter.to_lowercase();
        let sel = self.thread.as_ref().map(|t| t.thread_id);
        self.thread_shown = (0..self.thread_data.len())
            .filter(|&i| {
                let t = &self.thread_data[i];
                q.is_empty() || [t.name.as_deref().unwrap_or(""), &t.address, &t.snippet].iter().any(|x| x.to_lowercase().contains(&q))
            })
            .collect();
        let items: Vec<ThreadItem> = self
            .thread_shown
            .iter()
            .map(|&i| {
                let t = &self.thread_data[i];
                ThreadItem {
                    name: ss(t.name.as_deref().unwrap_or(&t.address)),
                    address: ss(&t.address),
                    snippet: ss(&t.snippet),
                    when: ss(time::when(t.time_ms)),
                    unread: t.unread,
                    color: tint(&t.address),
                    selected: sel == Some(t.thread_id),
                }
            })
            .collect();
        self.threads.set_vec(items);
    }

    fn open_thread(&mut self, w: &AppWindow, t: Option<SmsThread>) {
        self.messages.set_vec(Vec::new());
        w.set_conv_open(true);
        w.set_conv_new(t.is_none());
        match &t {
            Some(t) => {
                w.set_conv_title(ss(t.name.as_deref().unwrap_or(&t.address)));
                w.set_conv_sub(ss(if t.name.is_some() { &t.address } else { "" }));
                w.set_conv_color(tint(&t.address));
                w.set_new_to(ss(&t.address));
                self.send(AppMsg::SmsMessagesRequest { thread_id: t.thread_id });
            }
            None => {
                w.set_conv_title(ss(crate::tr("Pesan baru")));
                w.set_conv_sub(ss(""));
                w.set_new_to(ss(""));
            }
        }
        self.thread = t;
        self.render_threads();
    }

    pub fn messages(&mut self, w: &AppWindow, thread_id: i64, messages: Vec<SmsMessage>) {
        let Some(t) = self.thread.clone().filter(|t| t.thread_id == thread_id) else { return };
        self.render_messages(w, &t, &messages);
    }

    fn render_messages(&mut self, w: &AppWindow, t: &SmsThread, messages: &[SmsMessage]) {
        let who = t.name.clone().unwrap_or_else(|| t.address.clone());
        let mut prev: Option<&SmsMessage> = None;
        let mut items = Vec::with_capacity(messages.len());
        for m in messages {
            let new_day = prev.is_none_or(|p| !time::same_local_day(p.time_ms, m.time_ms));
            // consecutive messages from one side within 5 minutes share a header
            let first = new_day || prev.is_none_or(|p| p.outgoing != m.outgoing || m.time_ms.saturating_sub(p.time_ms) > 300_000);
            items.push(MsgItem {
                body: ss(&m.body),
                time: ss(time::clock(m.time_ms)),
                who: ss(&who),
                outgoing: m.outgoing,
                first,
                day: ss(if new_day { time::day(m.time_ms) } else { String::new() }),
                color: tint(&t.address),
            });
            prev = Some(m);
        }
        self.messages.set_vec(items);
        scroll_later(w, |w| w.invoke_conv_to_bottom());
    }

    fn sms_send(&mut self, w: &AppWindow, to: &str, text: &str) {
        let address = self.thread.as_ref().map(|t| t.address.clone()).unwrap_or_else(|| to.trim().to_string());
        if address.is_empty() || text.trim().is_empty() {
            self.snack(w, "Isi nomor tujuan dulu");
            return;
        }
        self.send(AppMsg::SmsSend { address: address.clone(), text: text.into() });
        let now = time::now_ms();
        let last = (0..self.messages.row_count()).last().and_then(|i| self.messages.row_data(i));
        let first = last.as_ref().is_none_or(|l| !l.outgoing);
        self.messages.push(MsgItem {
            body: ss(text),
            time: ss(time::clock(now)),
            who: ss(""),
            outgoing: true,
            first,
            day: ss(if last.is_none() { time::day(now) } else { String::new() }),
            color: tint(&address),
        });
        scroll_later(w, |w| w.invoke_conv_to_bottom());
    }

    // ------------------------------------------------------------------ photos

    pub fn photos(&mut self, w: &AppWindow, list: Vec<(i64, String, Option<Rgba>)>) {
        self.photo_data = list.iter().map(|(id, name, _)| (*id, name.clone())).collect();
        let items: Vec<PhotoItem> =
            list.into_iter().map(|(_, name, img)| PhotoItem { name: ss(name), thumb: img.map(Rgba::image).unwrap_or_default() }).collect();
        w.set_photos_count(ss(if items.is_empty() { String::new() } else { crate::i18n::trf("{} foto terbaru", &[&items.len().to_string()]) }));
        self.photos.set_vec(items);
    }

    fn open_photo(&mut self, w: &AppWindow, i: usize) {
        let Some((id, name)) = self.photo_data.get(i).cloned() else { return };
        self.viewing = Some(i);
        w.set_viewer_open(true);
        w.set_viewer_prev(i > 0);
        w.set_viewer_next(i + 1 < self.photo_data.len());
        w.set_viewer_image(self.photos.row_data(i).map(|p| p.thumb).unwrap_or_default());
        w.set_viewer_ready(false);
        if let Some(path) = self.photo_paths.get(&id).cloned() {
            self.load_full(w, id, path);
            return;
        }
        self.pending_photo = Some((id, name.clone()));
        self.s().expected.lock().unwrap().insert(name);
        self.send(AppMsg::PhotoGet { id });
    }

    /// A received file that the viewer asked for.
    pub fn photo_arrived(&mut self, _s: &S, w: &AppWindow, name: &str, path: &str) {
        let Some((id, _)) = self.pending_photo.clone().filter(|(_, n)| n == name) else { return };
        self.pending_photo = None;
        self.photo_paths.insert(id, path.to_string());
        self.load_full(w, id, path.to_string());
    }

    fn load_full(&mut self, w: &AppWindow, id: i64, path: String) {
        if self.viewing.and_then(|i| self.photo_data.get(i)).map(|p| p.0) != Some(id) {
            return;
        }
        let s = self.s().clone();
        std::thread::spawn(move || {
            let img = crate::received_image(&s.download_dir, &path).ok().and_then(|p| std::fs::read(p).ok()).and_then(|b| decode_image(&b, 2560));
            s.ui(move |w, v| {
                if v.viewing.and_then(|i| v.photo_data.get(i)).map(|p| p.0) != Some(id) {
                    return;
                }
                match img {
                    Some(img) => w.set_viewer_image(img.image()),
                    None => v.snack(w, crate::tr("Format foto ini tidak bisa ditampilkan; pakai Buka")),
                }
                w.set_viewer_ready(true);
            });
        });
        let _ = w;
    }

    fn photo_tool(&mut self, w: &AppWindow, tool: i32) {
        let Some(path) = self.viewing.and_then(|i| self.photo_data.get(i)).and_then(|(id, _)| self.photo_paths.get(id)).cloned() else {
            return;
        };
        let src = match crate::received_image(&self.s().download_dir, &path) {
            Ok(p) => p,
            Err(e) => return self.snack(w, e),
        };
        match tool {
            // an image file handed to its viewer: never anything executable (checked above)
            0 => {
                let _ = std::process::Command::new("explorer").arg(&src).spawn();
            }
            1 => {
                std::thread::spawn(move || {
                    let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if let Some(dest) = rfd::FileDialog::new().set_title(crate::tr("Simpan foto")).set_file_name(name).save_file() {
                        let _ = std::fs::copy(&src, dest);
                    }
                });
            }
            _ => crate::reveal(&src.to_string_lossy()),
        }
    }

    // ------------------------------------------------------------------ calls

    pub fn call_log(&mut self, _w: &AppWindow, calls: Vec<CallEntry>) {
        self.call_data = calls;
        self.render_calls();
    }

    fn render_calls(&mut self) {
        let q = self.call_filter.to_lowercase();
        self.call_shown = (0..self.call_data.len())
            .filter(|&i| {
                let c = &self.call_data[i];
                q.is_empty() || c.number.to_lowercase().contains(&q) || c.name.as_deref().unwrap_or("").to_lowercase().contains(&q)
            })
            .collect();
        let items: Vec<CallItem> = self
            .call_shown
            .iter()
            .map(|&i| {
                let c = &self.call_data[i];
                let kind = match c.kind {
                    CallKind::Incoming => "Masuk",
                    CallKind::Outgoing => if crate::i18n::english() { "Outgoing" } else { "Keluar" },
                    CallKind::Missed => crate::i18n::en_if("Tak terjawab"),
                    CallKind::Rejected => crate::i18n::en_if("Ditolak"),
                };
                let dur = if c.duration_s > 0 { format!(" · {}:{:02}", c.duration_s / 60, c.duration_s % 60) } else { String::new() };
                CallItem {
                    name: ss(c.name.as_deref().unwrap_or(&c.number)),
                    detail: ss(format!("{kind}{dur}")),
                    when: ss(time::when(c.time_ms)),
                    missed: c.kind == CallKind::Missed,
                    color: tint(&c.number),
                }
            })
            .collect();
        self.calls.set_vec(items);
    }

    pub fn call(&mut self, _s: &S, w: &AppWindow, c: CallInfo) {
        let active = c.phase != CallPhase::Ended;
        w.set_call_active(active);
        w.set_call_who(ss(c.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(if c.number.is_empty() { crate::i18n::en_if("Nomor tidak dikenal") } else { &c.number })));
        w.set_call_ringing(c.phase == CallPhase::Ringing);
        w.set_call_phase(ss(crate::tr(if c.phase == CallPhase::Ringing { "Panggilan masuk…" } else { "Sedang berlangsung" })));
        if c.phase == CallPhase::Ringing {
            w.set_page(2);
        }
        if !active {
            self.send(AppMsg::CallLogRequest { limit: 100 });
        }
    }

    // ------------------------------------------------------------------ phone screen

    pub fn mirror_frame(&mut self, w: &AppWindow, frame: Rgba) {
        self.mirror_size = frame.size();
        w.set_mirror_frame(frame.image());
        if !w.get_mirror_live() {
            w.set_mirror_live(true);
        }
    }

    pub fn mirror_end(&mut self, w: &AppWindow, reason: &str) {
        if !w.get_mirroring() && !w.get_mirror_live() {
            return;
        }
        w.set_mirroring(false);
        w.set_mirror_live(false);
        w.set_mirror_frame(Image::default());
        w.set_mirror_hint(ss(reason));
        self.mirror_down = false;
    }

    /// Window point to 0..1 on the phone screen, through the letterboxed picture.
    fn mirror_frac(&self, x: f32, y: f32, w: f32, h: f32) -> Option<(f32, f32)> {
        let (fw, fh) = (self.mirror_size.0 as f32, self.mirror_size.1 as f32);
        if fw == 0.0 || fh == 0.0 || w <= 0.0 || h <= 0.0 {
            return None;
        }
        let k = (w / fw).min(h / fh);
        let (iw, ih) = (fw * k, fh * k);
        let (left, top) = ((w - iw) / 2.0, (h - ih) / 2.0);
        Some((((x - left) / iw).clamp(0.0, 1.0), ((y - top) / ih).clamp(0.0, 1.0)))
    }

    fn touch(&self, event: TouchEvent) {
        self.send(AppMsg::Touch { event });
    }

    // ------------------------------------------------------------------ files and chat

    pub fn transfer(&mut self, _w: &AppWindow, id: u64, name: &str, progress: f32, incoming: bool, status: String, path: Option<String>) {
        let i = match self.transfer_ids.iter().position(|&x| x == id) {
            Some(i) => i,
            None => {
                self.transfer_ids.insert(0, id);
                self.transfers.insert(0, TransferItem::default());
                0
            }
        };
        let old = self.transfers.row_data(i).unwrap_or_default();
        self.transfers.set_row_data(i, TransferItem {
            name: ss(name),
            status: ss(status),
            progress: progress.clamp(0.0, 1.0),
            incoming,
            path: path.map(ss).unwrap_or(old.path),
        });
    }

    pub fn chat(&mut self, w: &AppWindow, text: String, outgoing: bool) {
        if !outgoing && w.get_page() != 4 {
            let phone = w.get_phone_name();
            self.snack(w, crate::i18n::trf("Pesan dari {}: {}", &[&phone, &text.chars().take(80).collect::<String>()]));
        }
        self.chats.push(ChatItem { text: ss(text), time: ss(time::clock(time::now_ms())), outgoing });
        scroll_later(w, |w| w.invoke_chat_to_bottom());
    }

    // ------------------------------------------------------------------ pairing

    fn pair_show(&mut self, w: &AppWindow) {
        let Some(n) = self.s().node() else { return };
        let code = n.pair_code();
        if let Some(qr) = qr_image(&code) {
            w.set_pair_qr(qr);
        }
        w.set_pair_code(ss(&code));
        self.pair_code = code;
        w.set_pair_open(true);
    }
}

pub fn media(w: &AppWindow, m: &MediaInfo) {
    w.set_media_active(m.active);
    w.set_media_playing(m.playing);
    w.set_media_title(ss(if m.title.is_empty() { &m.app } else { &m.title }));
    let sub: Vec<&str> = [m.artist.as_str(), m.app.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
    w.set_media_sub(ss(sub.join(" · ")));
}

/// Control center tiles, in the order the UI shows them (index = tile id).
const TOGGLES: [(QuickToggle, &str, &str); 8] = [
    (QuickToggle::Wifi, "\u{E701}", "Wi-Fi"),
    (QuickToggle::Bluetooth, "\u{E702}", "Bluetooth"),
    (QuickToggle::Hotspot, "\u{E88A}", "Hotspot"),
    (QuickToggle::MobileData, "\u{EC3B}", "Data seluler"),
    (QuickToggle::Torch, "\u{EA80}", "Senter"),
    (QuickToggle::DoNotDisturb, "\u{E708}", "Jangan ganggu"),
    (QuickToggle::Location, "\u{E81D}", "Lokasi"),
    (QuickToggle::Rotation, "\u{E7AD}", "Putar otomatis"),
];

pub fn controls(w: &AppWindow, st: &ControlState) {
    let tiles: Vec<ControlTile> = TOGGLES
        .iter()
        .enumerate()
        .filter_map(|(i, (what, glyph, label))| {
            let t = st.toggles.iter().find(|t| t.what == *what)?;
            Some(ControlTile { id: i as i32, glyph: ss(glyph), label: ss(crate::tr(label)), on: t.on })
        })
        .collect();
    w.set_controls(ModelRc::new(VecModel::from(tiles)));
    w.set_ctl_volume(st.volume_percent as f32);
    w.set_ctl_ringer(match st.ringer {
        RingerMode::Normal => 0,
        RingerMode::Vibrate => 1,
        RingerMode::Silent => 2,
    });
    w.set_ctl_ready(true);
}

pub fn media_art(w: &AppWindow, art: Option<Rgba>) {
    w.set_media_has_art(art.is_some());
    if let Some(a) = art {
        w.set_media_art(a.image());
    }
}

/// Is the main window in front (not minimized, hidden or behind another app)?
pub fn focused(w: &AppWindow) -> bool {
    use slint::winit_030::WinitWindowAccessor;
    w.window().is_visible() && w.window().with_winit_window(|ww| ww.has_focus()).unwrap_or(false)
}

/// Scrolls after Slint has laid out the rows just added.
fn scroll_later(w: &AppWindow, f: impl Fn(&AppWindow) + 'static) {
    let weak = w.as_weak();
    Timer::single_shot(Duration::from_millis(30), move || {
        if let Some(w) = weak.upgrade() {
            f(&w);
        }
    });
}

/// The pairing QR as crisp black modules on white, with the standard quiet zone.
fn qr_image(code: &str) -> Option<Image> {
    let qr = qrcode::QrCode::with_error_correction_level(code.as_bytes(), qrcode::EcLevel::M).ok()?;
    let n = qr.width();
    let colors = qr.to_colors();
    let quiet = 4;
    let scale = (440 / (n + 2 * quiet)).max(1);
    let size = (n + 2 * quiet) * scale;
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(size as u32, size as u32);
    let px = buf.make_mut_slice();
    for y in 0..size {
        for x in 0..size {
            let (mx, my) = ((x / scale) as isize - quiet as isize, (y / scale) as isize - quiet as isize);
            let dark = mx >= 0 && my >= 0 && (mx as usize) < n && (my as usize) < n && colors[my as usize * n + mx as usize] == qrcode::Color::Dark;
            let v = if dark { 0 } else { 255 };
            px[y * size + x] = Rgba8Pixel { r: v, g: v, b: v, a: 255 };
        }
    }
    Some(Image::from_rgba8(buf))
}

/// Phone screen key presses: Escape is Back, Enter and Backspace keep their meaning, other
/// special keys (arrows, F-keys: private-use characters in Slint) are not sent.
fn mirror_key(text: &str) -> Option<TouchEvent> {
    match text {
        "\u{1b}" => Some(TouchEvent::Button { button: PhoneButton::Back }),
        "\n" | "\r" => Some(TouchEvent::Text { text: "\n".into() }),
        "\u{8}" => Some(TouchEvent::Text { text: "\u{8}".into() }),
        t if !t.is_empty() && t.chars().all(|c| !c.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&c)) => {
            Some(TouchEvent::Text { text: t.into() })
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// window chrome: backend, Mica, single instance

/// Mica, drawn by the app. Slint's OpenGL surface has no alpha on Windows, so DWM's own backdrop
/// never shows through. Like real Mica this is the desktop wallpaper, blurred, fixed to the screen,
/// under a theme tint (in app.slint).
pub fn backdrop() -> Option<Rgba> {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN).max(1) as u32, GetSystemMetrics(SM_CYSCREEN).max(1) as u32) };
    let img = image::open(crate::win::wallpaper::path()?).ok()?;
    // the "fill" wallpaper position: cover the screen, centered
    let (w, h) = (img.width(), img.height());
    let k = (w as f32 / sw as f32).min(h as f32 / sh as f32);
    let (cw, ch) = (((sw as f32 * k) as u32).clamp(1, w), ((sh as f32 * k) as u32).clamp(1, h));
    let small = img.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch).resize_exact(240, (240 * sh / sw).max(1), image::imageops::FilterType::Triangle);
    let blurred = image::imageops::blur(&small.to_rgba8(), 10.0);
    let (bw, bh) = blurred.dimensions();
    Some(Rgba::new(blurred.into_raw(), bw, bh))
}

/// Where the window's client area sits on the screen, for the backdrop.
fn place_backdrop(w: &AppWindow, win: &slint::winit_030::winit::window::Window) {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let k = win.scale_factor() as f32;
    if let Ok(p) = win.inner_position() {
        w.set_win_x(p.x as f32 / k);
        w.set_win_y(p.y as f32 / k);
    }
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    w.set_screen_w(sw as f32 / k);
    w.set_screen_h(sh as f32 / k);
}

pub fn select_backend() -> anyhow::Result<()> {
    use slint::winit_030::winit;
    use winit::platform::windows::WindowAttributesExtWindows;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(move |attrs| {
            if attrs.title == "Bridgely OSD" {
                // never takes focus, no taskbar button, above everything
                attrs
                    .with_active(false)
                    .with_skip_taskbar(true)
                    .with_transparent(true)
                    .with_window_level(winit::window::WindowLevel::AlwaysOnTop)
            } else {
                attrs
            }
        })
        .select()?;
    Ok(())
}

/// One Bridgely per user: a second start asks the first one to show its window and exits.
pub fn single_instance() -> bool {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    use windows::core::w;
    unsafe {
        let Ok(_mutex) = CreateMutexW(None, false, w!(r"Local\Bridgely.Single")) else { return true };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, w!(r"Local\Bridgely.Show")) {
                let _ = SetEvent(e);
            }
            return false;
        }
        // the mutex lives as long as the process; the event wakes `show_requests`
        let _ = CreateEventW(None, false, false, w!(r"Local\Bridgely.Show"));
        true
    }
}

fn show_requests(s: &S) {
    use windows::Win32::System::Threading::{INFINITE, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject};
    use windows::core::w;
    let s = s.clone();
    std::thread::spawn(move || unsafe {
        let Ok(e) = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, w!(r"Local\Bridgely.Show")) else { return };
        loop {
            let _ = WaitForSingleObject(e, INFINITE);
            s.ui(|w, _| show_window(w));
        }
    });
}

pub fn show_window(w: &AppWindow) {
    use slint::winit_030::WinitWindowAccessor;
    let _ = w.show();
    w.window().with_winit_window(|win| {
        win.set_minimized(false);
        win.focus_window();
    });
    hook_window(w);
}

thread_local! {
    static DROPS_HOOKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Files dropped on the window go to the phone; moves keep the backdrop fixed to the screen.
fn hook_window(w: &AppWindow) {
    use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
    if DROPS_HOOKED.get() || !w.window().has_winit_window() {
        return;
    }
    DROPS_HOOKED.set(true);
    w.window().with_winit_window(|win| place_backdrop(w, win));
    let weak = w.as_weak();
    w.window().on_winit_window_event(move |win, ev| {
        match ev {
            // a file dragged over the window: show the Share tab, where its progress will appear
            WindowEvent::HoveredFile(_) => {
                if let Some(w) = weak.upgrade() {
                    if w.get_page() != 4 {
                        w.invoke_go(4);
                    }
                }
            }
            WindowEvent::DroppedFile(path) if path.is_file() => with(|v| {
                if let Some(n) = v.s.as_ref().and_then(|s| s.node()) {
                    n.send_file(path.clone());
                }
            }),
            WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(w) = weak.upgrade() {
                    win.with_winit_window(|ww| place_backdrop(&w, ww));
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

fn hwnd(window: &slint::Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = window.window_handle();
    match h.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// OSD: shown while the phone sees or controls this PC

fn osd_tick(s: &S, osd: &Osd, shown: &std::cell::Cell<bool>) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let capturing = s.is_capturing();
    let last = s.last_input_ms.load(Ordering::SeqCst);
    let controlling = last != 0 && time::now_ms().saturating_sub(last) < 5000;
    let want = (capturing || controlling) && !s.paused.load(Ordering::SeqCst);
    if want {
        let phone = s.peer_name();
        osd.set_text(ss(match (capturing, controlling) {
            (true, true) => crate::i18n::trf("{} melihat dan mengendalikan PC ini", &[&phone]),
            (true, false) => crate::i18n::trf("Layar PC ini sedang dilihat dari {}", &[&phone]),
            _ => crate::i18n::trf("PC ini sedang dikendalikan dari {}", &[&phone]),
        }));
    }
    if want == shown.get() {
        return;
    }
    shown.set(want);
    osd.set_live(want);
    if !want {
        let _ = osd.hide();
        return;
    }
    // Slint draws it; WS_EX_NOACTIVATE (set before it becomes visible) keeps focus where it was
    if let Some(h) = hwnd(osd.window()) {
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) as isize);
            use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size_of_val(&round) as u32);
        }
    }
    let _ = osd.show();
    osd.window().request_redraw();
    let Some(h) = hwnd(osd.window()) else { return };
    unsafe {
        let scale = osd.window().scale_factor();
        let (ow, oh) = ((520.0 * scale) as i32, (56.0 * scale) as i32);
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), (sw - ow) / 2, (12.0 * scale) as i32, ow, oh, SWP_NOACTIVATE);
    }
}

// ---------------------------------------------------------------------------------------------
// tray

fn tray(s: &S) -> anyhow::Result<(tray_icon::TrayIcon, Timer)> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let png = image::load_from_memory(include_bytes!("../icons/32x32.png"))?.to_rgba8();
    let (iw, ih) = png.dimensions();
    let icon = tray_icon::Icon::from_rgba(png.into_raw(), iw, ih)?;
    let show = MenuItem::new(crate::tr("Buka Bridgely"), true, None);
    let quit = MenuItem::new(if crate::i18n::english() { "Quit" } else { "Keluar" }, true, None);
    let menu = Menu::new();
    menu.append(&show)?;
    menu.append(&quit)?;
    let tray = TrayIconBuilder::new().with_icon(icon).with_tooltip("Bridgely").with_menu(Box::new(menu)).with_menu_on_left_click(false).build()?;
    let (show_id, quit_id) = (show.id().clone(), quit.id().clone());
    let s = s.clone();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(150), move || {
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                if let Some(w) = s.ui.upgrade() {
                    show_window(&w);
                }
            }
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if e.id == show_id {
                if let Some(w) = s.ui.upgrade() {
                    show_window(&w);
                }
            } else if e.id == quit_id {
                let _ = slint::quit_event_loop();
            }
        }
    });
    Ok((tray, timer))
}

// ---------------------------------------------------------------------------------------------
// wiring

/// Things that must outlive `run_event_loop`.
pub struct Keep {
    _tray: Option<(tray_icon::TrayIcon, Timer)>,
    _osd_timer: Timer,
    _osd: Osd,
}

fn theme_index(t: &str) -> i32 {
    match t {
        "light" => 1,
        "dark" => 2,
        _ => 0,
    }
}

pub fn bind(s: &S, w: &AppWindow, osd: &Osd, set: &crate::settings::Settings) -> anyhow::Result<Keep> {
    with(|v| {
        v.s = Some(s.clone());
        w.set_notifs(ModelRc::from(v.notifs.clone()));
        w.set_threads(ModelRc::from(v.threads.clone()));
        w.set_messages(ModelRc::from(v.messages.clone()));
        w.set_photos(ModelRc::from(v.photos.clone()));
        w.set_calls(ModelRc::from(v.calls.clone()));
        w.set_transfers(ModelRc::from(v.transfers.clone()));
        w.set_chats(ModelRc::from(v.chats.clone()));
        w.set_peers(ModelRc::from(v.peers.clone()));
        w.set_muted(ModelRc::from(v.muted.clone()));
        v.refresh(w);
    });
    {
        let s = s.clone();
        std::thread::spawn(move || {
            if let Some(img) = backdrop() {
                s.ui(move |w, _| {
                    w.set_backdrop(img.image());
                    w.set_mica(true);
                });
            }
        });
    }
    w.set_theme(theme_index(&set.theme));
    w.set_s_banners(set.banners);
    w.set_s_clipboard(set.clipboard_sync);
    w.set_s_autoaccept(set.auto_accept_files);
    w.set_s_remote(set.remote_control);
    w.set_s_autostart(set.autostart);
    w.set_s_tray(set.close_to_tray);
    w.set_s_lang(if set.lang == "en" { 1 } else { 0 });
    w.set_s_usb(set.smart_connect);

    // ---- phone panel
    w.on_ring(cb(s, |s, _, _, on| {
        s.send(AppMsg::Ring { on });
    }));
    w.on_sync(cb0(s, |s, w, v| {
        s.send(AppMsg::Sync);
        v.thread_data.clear();
        v.call_data.clear();
        v.photo_data.clear();
        v.page_data(w, w.get_page());
    }));
    w.on_send_files(cb0(s, |s, _, _| pick_files(s)));
    w.on_ctl_toggle(cb2(s, |s, _, _, id: i32, on: bool| {
        if let Some(what) = TOGGLES.get(id as usize).map(|t| t.0) {
            // with a USB cable the PC switches it itself; otherwise the phone does what it may
            let s = s.clone();
            std::thread::spawn(move || {
                if !crate::adb_toggle(what, on) {
                    s.send(AppMsg::PhoneControl { action: ControlAction::Toggle { what, on } });
                }
            });
        }
    }));
    w.on_ctl_volume_set(cb(s, |s, _, _, v: f32| {
        s.send(AppMsg::PhoneControl { action: ControlAction::Volume { percent: v.round().clamp(0.0, 100.0) as u8 } });
    }));
    w.on_ctl_ringer_set(cb(s, |s, _, _, i: i32| {
        let mode = [RingerMode::Normal, RingerMode::Vibrate, RingerMode::Silent][i.clamp(0, 2) as usize];
        s.send(AppMsg::PhoneControl { action: ControlAction::Ringer { mode } });
    }));
    w.on_media_cmd(cb(s, |s, _, _, i: i32| {
        let cmd = match i {
            1 => MediaCmd::Next,
            2 => MediaCmd::Previous,
            _ => MediaCmd::Toggle,
        };
        s.send(AppMsg::MediaCommand { cmd });
    }));
    w.on_notif_dismiss(cb(s, |_, _, v, key: SharedString| v.dismiss(&key)));
    w.on_notif_action(cb2(s, |s, _, _, key: SharedString, index: i32| {
        s.send(AppMsg::NotifInvoke { key: key.into(), action: NotifAction::Button { index: index as u32 } });
    }));
    {
        let s = s.clone();
        let weak = w.as_weak();
        w.on_notif_reply(move |key, index, text| {
            s.send(AppMsg::NotifInvoke { key: key.into(), action: NotifAction::Reply { index: index as u32, text: text.into() } });
            if let Some(w) = weak.upgrade() {
                with(|v| v.snack(&w, crate::tr("Balasan terkirim")));
            }
        });
    }
    w.on_notif_mute(cb(s, |s, w, v, package: SharedString| {
        let mut set = s.settings();
        set.muted.insert(package.to_string());
        save_settings(s, w, v, set);
        while let Some(i) = v.notif_data.iter().position(|n| n.package == package.as_str()) {
            v.notif_data.remove(i);
            v.notifs.remove(i);
        }
    }));
    w.on_notif_clear(cb0(s, |s, _, v| {
        for n in v.notif_data.drain(..) {
            s.send(AppMsg::NotifInvoke { key: n.key, action: NotifAction::Dismiss });
        }
        v.notifs.set_vec(Vec::new());
    }));

    // ---- navigation and pages
    w.on_page_changed(cb(s, |_, w, v, page: i32| v.page_data(w, page)));
    w.on_thread_search(cb(s, |_, _, v, q: SharedString| {
        v.thread_filter = q.into();
        v.render_threads();
    }));
    w.on_thread_open(cb(s, |_, w, v, i: i32| {
        let t = v.thread_shown.get(i as usize).and_then(|&i| v.thread_data.get(i)).cloned();
        if t.is_some() {
            v.open_thread(w, t);
        }
    }));
    w.on_thread_new(cb0(s, |_, w, v| v.open_thread(w, None)));
    w.on_sms_send(cb2(s, |_, w, v, to: SharedString, text: SharedString| v.sms_send(w, &to, &text)));
    w.on_photos_refresh(cb0(s, |s, _, _| {
        s.send(AppMsg::PhotosRequest { limit: 60 });
    }));
    w.on_photo_open(cb(s, |_, w, v, i: i32| v.open_photo(w, i as usize)));
    w.on_photo_step(cb(s, |_, w, v, d: i32| {
        if let Some(i) = v.viewing {
            let j = i as i64 + d as i64;
            if j >= 0 && (j as usize) < v.photo_data.len() {
                v.open_photo(w, j as usize);
            }
        }
    }));
    w.on_photo_back(cb0(s, |_, w, v| {
        v.viewing = None;
        w.set_viewer_open(false);
    }));
    w.on_photo_tool(cb(s, |_, w, v, t: i32| v.photo_tool(w, t)));
    w.on_call_search(cb(s, |_, _, v, q: SharedString| {
        v.call_filter = q.into();
        v.render_calls();
    }));
    w.on_call_pick(cb(s, |_, w, v, i: i32| {
        if let Some(c) = v.call_shown.get(i as usize).and_then(|&i| v.call_data.get(i)) {
            w.set_dial_number(ss(&c.number));
        }
    }));
    w.on_call_cmd(cb(s, |s, _, _, i: i32| {
        let cmd = match i {
            0 => CallCmd::Answer,
            1 => CallCmd::Reject,
            _ => CallCmd::End,
        };
        s.send(AppMsg::CallCommand { cmd });
    }));
    w.on_dial(cb0(s, |s, w, v| {
        let number: String = w.get_dial_number().chars().filter(|c| c.is_ascii_digit() || "+*#".contains(*c)).collect();
        if number.is_empty() {
            return;
        }
        s.send(AppMsg::Dial { number: number.clone() });
        v.snack(w, crate::i18n::trf("Memanggil {} lewat ponsel…", &[&number]));
    }));

    // ---- phone screen
    w.on_mirror_start(cb0(s, |s, w, _| {
        if s.send(AppMsg::ScreenRequest { start: true, max_size: 1280, fps: 30 }) {
            w.set_mirroring(true);
            w.set_mirror_hint(ss(crate::tr("Menunggu ponsel… setujui izin rekam layar di ponsel.")));
        }
    }));
    w.on_mirror_stop(cb0(s, |s, w, v| {
        s.send(AppMsg::ScreenRequest { start: false, max_size: 0, fps: 0 });
        v.mirror_end(w, &crate::tr("Layar ponsel berhenti."));
    }));
    {
        let s = s.clone();
        w.on_mirror_pointer(move |kind, x, y, ww, hh| {
            with(|v| {
                let Some((fx, fy)) = v.mirror_frac(x, y, ww, hh) else { return };
                let action = match kind {
                    0 => {
                        v.mirror_down = true;
                        TouchAction::Down
                    }
                    2 if v.mirror_down => {
                        v.mirror_down = false;
                        TouchAction::Up
                    }
                    1 if v.mirror_down => TouchAction::Move,
                    _ => return,
                };
                let _ = &s;
                v.touch(TouchEvent::Pointer { action, x: fx, y: fy });
            })
        });
    }
    w.on_mirror_scroll(move |x, y, ww, hh, dy| {
        with(|v| {
            if let Some((fx, fy)) = v.mirror_frac(x, y, ww, hh) {
                v.touch(TouchEvent::Scroll { x: fx, y: fy, dy: dy.signum() });
            }
        })
    });
    w.on_mirror_key(|text| {
        with(|v| match mirror_key(&text) {
            Some(e) => {
                v.touch(e);
                true
            }
            None => false,
        })
    });
    w.on_mirror_button(cb(s, |_, _, v, b: i32| {
        let button = match b {
            1 => PhoneButton::Home,
            2 => PhoneButton::Recents,
            _ => PhoneButton::Back,
        };
        v.touch(TouchEvent::Button { button });
    }));

    // ---- sharing
    w.on_chat_send(cb(s, |s, w, v, text: SharedString| {
        if s.send(AppMsg::Text { text: text.to_string() }) {
            v.chat(w, text.into(), true);
        } else {
            v.snack(w, crate::tr("Ponsel belum tersambung"));
        }
    }));
    w.on_reveal(|path| crate::reveal(&path));

    // ---- settings
    w.on_settings_changed(cb0(s, |s, w, v| {
        let mut set = s.settings();
        set.banners = w.get_s_banners();
        set.clipboard_sync = w.get_s_clipboard();
        set.auto_accept_files = w.get_s_autoaccept();
        set.remote_control = w.get_s_remote();
        set.autostart = w.get_s_autostart();
        set.close_to_tray = w.get_s_tray();
        set.lang = if w.get_s_lang() == 1 { "en" } else { "id" }.into();
        set.smart_connect = w.get_s_usb();
        set.theme = ["system", "light", "dark"][w.get_theme().clamp(0, 2) as usize].into();
        save_settings(s, w, v, set);
    }));
    w.on_forget(cb(s, |s, w, v, name: SharedString| {
        if let Some(n) = s.node() {
            if let Err(e) = n.forget_peer(&name) {
                v.snack(w, format!("{e:#}"));
            }
        }
        let mut set = s.settings();
        if set.remote_allowed.remove(name.as_str()) {
            save_settings(s, w, v, set);
        }
        v.refresh(w);
    }));
    w.on_unmute(cb(s, |s, w, v, package: SharedString| {
        let mut set = s.settings();
        set.muted.remove(package.as_str());
        save_settings(s, w, v, set);
    }));

    // ---- pairing
    w.on_pair_show(cb0(s, |_, w, v| v.pair_show(w)));
    w.on_pair_copy(cb0(s, |_, w, v| {
        let ok = arboard::Clipboard::new().and_then(|mut c| c.set_text(v.pair_code.clone())).is_ok();
        v.snack(w, crate::tr(if ok { "Kode disalin" } else { "Gagal menyalin kode" }));
    }));
    w.on_pair_join(cb(s, |s, w, v, code: SharedString| {
        let Some(n) = s.node() else { return };
        match n.pair_with(code.trim()) {
            Ok(()) => v.snack(w, crate::tr("Menghubungi ponsel…")),
            Err(e) => v.snack(w, format!("{e:#}")),
        }
    }));
    w.on_ask_answer(cb(s, |s, w, v, allow: bool| {
        w.set_ask_open(false);
        s.asking.store(false, Ordering::SeqCst);
        let screen = s.pending_screen.lock().unwrap().take();
        if !allow {
            s.stop_remote(&crate::tr("Ditolak di PC"));
            if screen.is_some() {
                s.send(AppMsg::ScreenStopped { reason: crate::tr("Ditolak di PC") });
            }
            return;
        }
        // the phone the dialog named, even if it has disconnected meanwhile
        let mut set = s.settings();
        set.remote_control = true;
        set.remote_allowed.insert(w.get_ask_phone().into());
        w.set_s_remote(true);
        save_settings(s, w, v, set);
        if let Some((max, fps)) = screen {
            crate::start_capture(s, max, fps);
        }
    }));
    w.on_otp_submit(cb(s, |s, w, v, code: SharedString| {
        if let Some(Err(e)) = s.node().map(|n| n.submit_otp(code.trim())) {
            v.snack(w, format!("{e:#}"));
        }
    }));

    // ---- window: close to tray, drops, second start
    {
        let s = s.clone();
        w.window().on_close_requested(move || {
            if !s.settings().close_to_tray {
                let _ = slint::quit_event_loop();
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
    {
        let weak = w.as_weak();
        Timer::single_shot(Duration::from_millis(200), move || {
            if let Some(w) = weak.upgrade() {
                hook_window(&w);
            }
        });
    }
    show_requests(s);

    // ---- language
    for t in [w.global::<crate::T>(), osd.global::<crate::T>()] {
        t.on_lookup(|id| ss(crate::i18n::en(&id)));
        t.set_en(crate::i18n::english());
    }
    let osd_weak = osd.as_weak();
    LANG_OSD.with(|o| *o.borrow_mut() = Some(osd_weak));

    // ---- OSD
    {
        let s = s.clone();
        osd.on_stop(move || s.stop_remote(&crate::tr("Dihentikan di PC")));
    }
    let osd_timer = Timer::default();
    {
        let s = s.clone();
        let weak = osd.as_weak();
        let shown = std::cell::Cell::new(false);
        osd_timer.start(TimerMode::Repeated, Duration::from_millis(400), move || {
            if let Some(osd) = weak.upgrade() {
                osd_tick(&s, &osd, &shown);
            }
        });
    }

    let tray = match tray(s) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("tray: {e:#}");
            None
        }
    };
    Ok(Keep { _tray: tray, _osd_timer: osd_timer, _osd: osd.clone_strong() })
}

thread_local! {
    static LANG_OSD: RefCell<Option<slint::Weak<Osd>>> = const { RefCell::new(None) };
}

fn save_settings(s: &S, w: &AppWindow, v: &mut View, set: crate::settings::Settings) {
    let old = s.settings();
    if old.autostart != set.autostart {
        if let Err(e) = crate::win::autostart::set(set.autostart) {
            v.snack(w, crate::i18n::trf("Mulai bersama Windows: {}", &[&format!("{e:#}")]));
        }
    }
    if let Some(n) = s.node() {
        n.set_auto_accept_files(set.auto_accept_files);
    }
    if old.lang != set.lang {
        let en = set.lang == "en";
        crate::i18n::set_english(en);
        w.global::<crate::T>().set_en(en);
        if let Some(osd) = LANG_OSD.with(|o| o.borrow().as_ref().and_then(|o| o.upgrade())) {
            osd.global::<crate::T>().set_en(en);
        }
        *s.settings.lock().unwrap() = set.clone();
        v.refresh(w);
    }
    if let Err(e) = set.save(&s.data_dir) {
        v.snack(w, crate::i18n::trf("Pengaturan tidak tersimpan: {}", &[&format!("{e:#}")]));
    }
    v.muted.set_vec(set.muted.iter().map(ss).collect::<Vec<_>>());
    *s.settings.lock().unwrap() = set;
}

fn pick_files(s: &S) {
    let s = s.clone();
    std::thread::spawn(move || {
        if let Some(files) = rfd::FileDialog::new().set_title(crate::tr("Kirim ke ponsel")).pick_files() {
            if let Some(n) = s.node() {
                for f in files {
                    n.send_file(f);
                }
            }
        }
    });
}

/// A UI callback with the shared state, the window and the view.
fn cb<A: 'static>(s: &S, f: impl Fn(&S, &AppWindow, &mut View, A) + 'static) -> impl Fn(A) + 'static {
    let s = s.clone();
    let weak = s.ui.clone();
    move |a| {
        if let Some(w) = weak.upgrade() {
            with(|v| f(&s, &w, v, a));
        }
    }
}

fn cb0(s: &S, f: impl Fn(&S, &AppWindow, &mut View) + 'static) -> impl Fn() + 'static {
    let s = s.clone();
    let weak = s.ui.clone();
    move || {
        if let Some(w) = weak.upgrade() {
            with(|v| f(&s, &w, v));
        }
    }
}

fn cb2<A: 'static, B: 'static>(s: &S, f: impl Fn(&S, &AppWindow, &mut View, A, B) + 'static) -> impl Fn(A, B) + 'static {
    let s = s.clone();
    let weak = s.ui.clone();
    move |a, b| {
        if let Some(w) = weak.upgrade() {
            with(|v| f(&s, &w, v, a, b));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_phone_input() {
        assert!(matches!(mirror_key("\u{1b}"), Some(TouchEvent::Button { button: PhoneButton::Back })));
        assert!(matches!(mirror_key("a"), Some(TouchEvent::Text { .. })));
        assert!(mirror_key("\u{F700}").is_none()); // arrow key
        assert!(mirror_key("").is_none());
    }

    #[test]
    fn letterbox_maps_through_the_picture() {
        let v = View { mirror_size: (100, 200), ..Default::default() };
        // 400x400 area: picture is 200x400 centered, from x=100 to 300
        assert_eq!(v.mirror_frac(100.0, 0.0, 400.0, 400.0), Some((0.0, 0.0)));
        assert_eq!(v.mirror_frac(200.0, 200.0, 400.0, 400.0), Some((0.5, 0.5)));
        assert_eq!(v.mirror_frac(390.0, 400.0, 400.0, 400.0), Some((1.0, 1.0)));
    }

    #[test]
    fn qr_renders() {
        assert!(qr_image("bridgely-test-code").is_some());
    }
}
