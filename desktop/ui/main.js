// Bridgely UI. Everything from the phone is untrusted text: it only ever goes into the DOM
// through textContent / attributes (see h()), never as HTML.
const { invoke, Channel } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "class") el.className = v;
    else if (k === "text") el.textContent = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of kids.flat()) if (c != null) el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  return el;
}
const ico = (code) => h("span", { class: "ico", text: String.fromCodePoint(code) });
const tagged = (p) => (typeof p === "string" ? [p, null] : Object.entries(p)[0]);
const send = (msg) => invoke("send", { msg }).catch(snack);
const when = (ms) => {
  const d = new Date(ms), now = new Date();
  return d.toDateString() === now.toDateString()
    ? d.toLocaleTimeString("id-ID", { hour: "2-digit", minute: "2-digit" })
    : d.toLocaleDateString("id-ID", { day: "numeric", month: "short" });
};
const size = (b) => (b >= 1 << 30 ? (b / 2 ** 30).toFixed(1) + " GB" : b >= 1 << 20 ? (b / 2 ** 20).toFixed(1) + " MB" : Math.ceil(b / 1024) + " KB");

let snackTimer;
function snack(text) {
  const s = $("snack");
  s.textContent = String(text);
  s.hidden = false;
  clearTimeout(snackTimer);
  snackTimer = setTimeout(() => (s.hidden = true), 4500);
}

const st = {
  connected: null, peers: [], settings: {}, notifs: new Map(), icons: new Map(),
  threads: [], thread: null, transfers: new Map(), calls: [],
};

// ---------------------------------------------------------------- navigation
function go(page) {
  document.querySelectorAll(".tab").forEach((t) => {
    t.classList.toggle("active", t.dataset.page === page);
    t.setAttribute("aria-selected", t.dataset.page === page);
  });
  document.querySelectorAll(".page").forEach((p) => p.classList.toggle("active", p.id === "page-" + page));
  if (!st.connected) return;
  if (page === "messages" && !st.threads.length) send("SmsThreadsRequest");
  if (page === "photos" && !$("photos").children.length) send({ PhotosRequest: { limit: 60 } });
  if (page === "calls" && !st.calls.length) send({ CallLogRequest: { limit: 100 } });
}
document.querySelectorAll(".tab").forEach((t) => t.addEventListener("click", () => go(t.dataset.page)));

// ---------------------------------------------------------------- state
async function refresh() {
  const s = await invoke("state");
  st.connected = s.connected;
  st.peers = s.peers;
  st.settings = s.settings;
  $("about-id").textContent = `${s.name} · ID ${s.id.slice(0, 16)}…`;
  for (const n of s.notifications) st.notifs.set(n.key, n);
  renderHeader();
  renderNotifs();
  renderSettings();
  if (!s.peers.length) openPair();
}

function renderHeader() {
  const phone = st.peers.find((p) => p.connected) || st.peers[0];
  $("phone-name").textContent = phone ? phone.name : "Belum ada ponsel";
  $("phone-sub").textContent = st.connected ? "Tersambung" : phone ? "Menunggu ponsel…" : "Tambahkan ponsel di Pengaturan";
  document.querySelectorAll(".qbtn").forEach((b) => (b.disabled = !st.connected));
  if (!st.connected) {
    $("battery").hidden = true;
    $("media").hidden = true;
  }
}

// ---------------------------------------------------------------- notifications
function renderNotifs() {
  const box = $("notifs");
  box.replaceChildren();
  const list = [...st.notifs.values()].sort((a, b) => b.time_ms - a.time_ms);
  if (!list.length) box.append(h("div", { class: "empty caption", text: "Tidak ada notifikasi" }));
  for (const n of list) box.append(notifCard(n));
}

function notifCard(n) {
  const icon = n.icon_hash && st.icons.get(n.icon_hash);
  const card = h("div", { class: "notif glass", tabindex: 0 },
    h("div", { class: "top" },
      icon ? h("img", { src: icon, alt: "" }) : h("span", { class: "noicon" }),
      h("span", { class: "caption grow ellipsis", text: n.app }),
      h("span", { class: "caption", text: when(n.time_ms) })),
    n.title && h("div", { class: "body-strong ellipsis", text: n.title }),
    n.text && h("div", { class: "text", text: n.text }));
  card.append(
    h("button", { class: "icon-btn more", "aria-label": "Opsi", onclick: (e) => { e.stopPropagation(); notifMenu(card, n); } }, ico(0xe712)),
    h("button", { class: "icon-btn x", "aria-label": "Tutup", onclick: () => dismiss(n.key) }, ico(0xe711)));
  const acts = n.actions.map((a, i) => (i === n.reply_action ? null
    : h("button", { class: "btn", text: a, onclick: () => send({ NotifInvoke: { key: n.key, action: { Button: { index: i } } } }) })))
    .filter(Boolean);
  if (acts.length) card.append(h("div", { class: "acts" }, acts));
  if (n.reply_action != null) {
    const input = h("input", { class: "input grow", placeholder: "Balas", "aria-label": "Balas" });
    const form = h("form", { class: "reply", onsubmit: (e) => {
      e.preventDefault();
      const text = input.value.trim();
      if (!text) return;
      send({ NotifInvoke: { key: n.key, action: { Reply: { index: n.reply_action, text } } } });
      input.value = "";
      snack("Balasan terkirim");
    } }, input, h("button", { class: "btn accent", type: "submit", "aria-label": "Kirim" }, ico(0xe724)));
    card.append(form);
  }
  return card;
}

function notifMenu(card, n) {
  document.querySelectorAll(".menu").forEach((m) => m.remove());
  const menu = h("div", { class: "menu" },
    h("button", { text: `Bisukan ${n.app}`, onclick: () => mute(n.package) }),
    h("button", { text: "Tutup notifikasi", onclick: () => dismiss(n.key) }));
  card.append(menu);
  setTimeout(() => document.addEventListener("click", () => menu.remove(), { once: true }));
}

function dismiss(key) {
  send({ NotifInvoke: { key, action: "Dismiss" } });
  st.notifs.delete(key);
  renderNotifs();
}

async function mute(pkg) {
  const muted = [...new Set([...(st.settings.muted || []), pkg])];
  await saveSettings({ muted });
  for (const [k, n] of st.notifs) if (n.package === pkg) st.notifs.delete(k);
  renderNotifs();
}

$("notif-clear").onclick = () => {
  for (const k of st.notifs.keys()) send({ NotifInvoke: { key: k, action: "Dismiss" } });
  st.notifs.clear();
  renderNotifs();
};

// ---------------------------------------------------------------- quick actions + media
let ringing = false;
$("btn-ring").onclick = () => {
  ringing = !ringing;
  send({ Ring: { on: ringing } });
  $("btn-ring").classList.toggle("on", ringing);
};
$("btn-mirror").onclick = () => { go("screen"); startMirror(); };
$("btn-sendfile").onclick = () => invoke("pick_files").catch(snack);
$("btn-sync").onclick = () => send("Sync");
document.querySelectorAll("[data-media]").forEach((b) => (b.onclick = () => send({ MediaCommand: { cmd: b.dataset.media } })));

function renderMedia(m) {
  $("media").hidden = !m.active;
  $("media-title").textContent = m.title || m.app;
  $("media-sub").textContent = [m.artist, m.app].filter(Boolean).join(" · ");
  $("media-toggle").replaceChildren(ico(m.playing ? 0xe769 : 0xe768));
}

function renderBattery(s) {
  $("battery").hidden = s.battery < 0;
  $("battery-text").textContent = s.battery + "%";
  $("battery").querySelector(".ico").textContent = String.fromCodePoint(s.charging ? 0xe83e : 0xe83f);
}

// ---------------------------------------------------------------- messages
function renderThreads() {
  const box = $("threads");
  box.replaceChildren();
  if (!st.threads.length) box.append(h("div", { class: "empty caption", text: "Belum ada pesan (perlu izin SMS di ponsel)" }));
  for (const t of st.threads) {
    box.append(h("button", { class: `item${t.unread ? " unread" : ""}${st.thread?.thread_id === t.thread_id ? " sel" : ""}`, onclick: () => openThread(t) },
      h("div", { class: "avatar" }, ico(0xe77b)),
      h("div", { class: "meta" }, h("div", { class: "body-strong ellipsis", text: t.name || t.address }), h("div", { class: "caption ellipsis", text: t.snippet })),
      h("span", { class: "when", text: when(t.time_ms) })));
  }
}

function openThread(t) {
  st.thread = t;
  $("conv-title").textContent = t ? t.name || t.address : "Pesan baru";
  $("conv").replaceChildren();
  $("composer").hidden = false;
  $("sms-to").hidden = !!t;
  if (t) send({ SmsMessagesRequest: { thread_id: t.thread_id } });
  renderThreads();
  (t ? $("sms-text") : $("sms-to")).focus();
}

function renderConv(messages) {
  const box = $("conv");
  box.replaceChildren(...messages.map((m) => h("div", { class: `bubble${m.outgoing ? " out" : ""}` }, m.body, h("span", { class: "caption", text: when(m.time_ms) }))));
  box.scrollTop = box.scrollHeight;
}

$("sms-new").onclick = () => openThread(null);
$("composer").onsubmit = (e) => {
  e.preventDefault();
  const text = $("sms-text").value.trim();
  const address = st.thread ? st.thread.address : $("sms-to").value.trim();
  if (!text || !address) return;
  send({ SmsSend: { address, text } });
  $("conv").append(h("div", { class: "bubble out" }, text, h("span", { class: "caption", text: "Mengirim…" })));
  $("conv").scrollTop = $("conv").scrollHeight;
  $("sms-text").value = "";
};

// ---------------------------------------------------------------- photos
function renderPhotos(list) {
  const box = $("photos");
  box.replaceChildren();
  if (!list.length) box.append(h("div", { class: "empty caption", text: "Tidak ada foto (perlu izin foto di ponsel)" }));
  for (const p of list) {
    box.append(h("button", { title: `${p.name} · ${size(p.size)} — klik untuk menyimpan ke PC`, onclick: () => { send({ PhotoGet: { id: p.id } }); snack(`Mengambil ${p.name}…`); go("files"); } },
      h("img", { src: p.thumb, alt: p.name, loading: "lazy" })));
  }
}
$("photos-refresh").onclick = () => send({ PhotosRequest: { limit: 60 } });

// ---------------------------------------------------------------- calls
const callIco = { Incoming: 0xe77e, Outgoing: 0xe77f, Missed: 0xe778, Rejected: 0xe778 };
const callTxt = { Incoming: "Masuk", Outgoing: "Keluar", Missed: "Tak terjawab", Rejected: "Ditolak" };
function renderCalls() {
  const box = $("calllog");
  box.replaceChildren();
  if (!st.calls.length) box.append(h("div", { class: "empty caption", text: "Riwayat kosong (perlu izin panggilan di ponsel)" }));
  for (const c of st.calls) {
    box.append(h("button", { class: "item", title: "Isi ke kolom panggil", onclick: () => ($("dial-number").value = c.number) },
      h("div", { class: `avatar ${c.kind === "Missed" ? "missed" : ""}` }, ico(callIco[c.kind])),
      h("div", { class: "meta" }, h("div", { class: "body-strong ellipsis", text: c.name || c.number }),
        h("div", { class: `caption ${c.kind === "Missed" ? "missed" : ""}`, text: callTxt[c.kind] + (c.duration_s ? ` · ${Math.floor(c.duration_s / 60)}:${String(c.duration_s % 60).padStart(2, "0")}` : "") })),
      h("span", { class: "when", text: when(c.time_ms) })));
  }
}
function renderCall(c) {
  const active = c.phase !== "Ended";
  $("call-active").hidden = !active;
  $("call-who").textContent = c.name || c.number;
  $("call-phase").textContent = c.phase === "Ringing" ? "Panggilan masuk…" : "Sedang berlangsung";
  $("call-answer").hidden = c.phase !== "Ringing";
  if (active && c.phase === "Ringing") go("calls");
  if (!active) send({ CallLogRequest: { limit: 100 } });
}
$("call-answer").onclick = () => send({ CallCommand: { cmd: "Answer" } });
$("call-end").onclick = () => send({ CallCommand: { cmd: $("call-answer").hidden ? "End" : "Reject" } });
$("calls-refresh").onclick = () => send({ CallLogRequest: { limit: 100 } });
$("dialer").onsubmit = (e) => {
  e.preventDefault();
  const number = $("dial-number").value.replace(/[^\d+*#]/g, "");
  if (number) send({ Dial: { number } });
};

// ---------------------------------------------------------------- phone screen (mirror)
const canvas = $("mirror");
const ctx = canvas.getContext("2d");
let mirror = null; // { format, decoder, config, waitKey }

function startMirror() {
  if (!st.connected) return;
  const ch = new Channel();
  ch.onmessage = onFrame;
  invoke("screen_attach", { channel: ch }).then(() => send({ ScreenRequest: { start: true, max_size: 1280, fps: 30 } }));
  $("mirror-hint").textContent = "Menunggu ponsel… setujui izin rekam layar di ponsel.";
  $("mirror-start").hidden = true;
  $("mirror-stop").hidden = false;
}
function stopMirror(reason) {
  send({ ScreenRequest: { start: false, max_size: 0, fps: 0 } });
  endMirror(reason);
}
function endMirror(reason) {
  if (mirror?.decoder && mirror.decoder.state !== "closed") mirror.decoder.close();
  mirror = null;
  canvas.hidden = true;
  $("mirror-nav").hidden = true;
  $("mirror-hint").hidden = false;
  $("mirror-hint").textContent = reason || "Layar ponsel berhenti.";
  $("mirror-start").hidden = false;
  $("mirror-stop").hidden = true;
}
$("mirror-start").onclick = startMirror;
$("mirror-stop").onclick = () => stopMirror();

function onScreenStart(format) {
  canvas.width = format.width;
  canvas.height = format.height;
  canvas.hidden = false;
  $("mirror-nav").hidden = false;
  $("mirror-hint").hidden = true;
  mirror = { format, decoder: null, config: null, waitKey: true };
  if (format.codec === "H264") {
    mirror.decoder = new VideoDecoder({
      output: (frame) => { ctx.drawImage(frame, 0, 0, canvas.width, canvas.height); frame.close(); },
      error: (e) => { console.error(e); if (mirror) { mirror.waitKey = true; mirror.config = null; } },
    });
  }
}

// H.264 codec string from the SPS (NAL type 7) in an Annex-B buffer.
function avcCodec(buf) {
  for (let i = 0; i + 4 < buf.length; i++) {
    if (buf[i] === 0 && buf[i + 1] === 0 && buf[i + 2] === 1 && (buf[i + 3] & 0x1f) === 7) {
      const hex = (b) => b.toString(16).padStart(2, "0");
      return "avc1." + hex(buf[i + 4]) + hex(buf[i + 5]) + hex(buf[i + 6]);
    }
  }
  return null;
}

async function onFrame(buf) {
  if (!mirror) return;
  const v = new DataView(buf);
  const ts = Number(v.getBigUint64(0, true));
  const flags = v.getUint8(8);
  const data = new Uint8Array(buf, 9);
  if (mirror.format.codec === "Jpeg") {
    const bmp = await createImageBitmap(new Blob([data], { type: "image/jpeg" }));
    if (bmp.width !== canvas.width) { canvas.width = bmp.width; canvas.height = bmp.height; }
    ctx.drawImage(bmp, 0, 0);
    bmp.close();
    return;
  }
  const d = mirror.decoder;
  if (flags & 2) { // codec config
    const codec = avcCodec(data);
    if (!codec) return;
    mirror.config = data.slice();
    d.configure({ codec, optimizeForLatency: true, hardwareAcceleration: "prefer-hardware" });
    mirror.waitKey = true;
    return;
  }
  const key = (flags & 1) !== 0;
  if (!mirror.config || d.state !== "configured" || (mirror.waitKey && !key)) return;
  if (d.decodeQueueSize > 6 && !key) return; // falling behind: drop until a keyframe
  let payload = data;
  if (key) { // Annex-B: SPS/PPS go in-band before each keyframe
    payload = new Uint8Array(mirror.config.length + data.length);
    payload.set(mirror.config);
    payload.set(data, mirror.config.length);
    mirror.waitKey = false;
  }
  d.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: ts, data: payload }));
}

// pointer -> touch, as fractions of the phone screen
// object-fit: contain letterboxes the picture inside the element; map through the picture itself
const frac = (e) => {
  const r = canvas.getBoundingClientRect();
  const k = Math.min(r.width / canvas.width, r.height / canvas.height);
  const w = canvas.width * k, h = canvas.height * k;
  const left = r.left + (r.width - w) / 2, top = r.top + (r.height - h) / 2;
  return { x: Math.min(1, Math.max(0, (e.clientX - left) / w)), y: Math.min(1, Math.max(0, (e.clientY - top) / h)) };
};
const touch = (event) => send({ Touch: { event } });
let down = false, pendingMove = null;
canvas.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  canvas.setPointerCapture(e.pointerId);
  canvas.focus();
  down = true;
  touch({ Pointer: { action: "Down", ...frac(e) } });
});
canvas.addEventListener("pointermove", (e) => {
  if (!down) return;
  const first = !pendingMove;
  pendingMove = frac(e);
  if (first) requestAnimationFrame(() => { if (pendingMove && down) touch({ Pointer: { action: "Move", ...pendingMove } }); pendingMove = null; });
});
canvas.addEventListener("pointerup", (e) => {
  if (!down) return;
  down = false;
  pendingMove = null;
  touch({ Pointer: { action: "Up", ...frac(e) } });
});
canvas.addEventListener("contextmenu", (e) => { e.preventDefault(); touch({ Button: { button: "Back" } }); });
canvas.addEventListener("wheel", (e) => { e.preventDefault(); touch({ Scroll: { ...frac(e), dy: -Math.sign(e.deltaY) } }); }, { passive: false });
canvas.addEventListener("keydown", (e) => {
  if (e.ctrlKey || e.altKey || e.metaKey) return;
  e.preventDefault();
  if (e.key === "Escape") touch({ Button: { button: "Back" } });
  else if (e.key === "Enter") touch({ Text: { text: "\n" } });
  else if (e.key === "Backspace") touch({ Text: { text: "\b" } });
  else if (e.key.length === 1) touch({ Text: { text: e.key } });
});
canvas.addEventListener("paste", (e) => { const t = e.clipboardData.getData("text"); if (t) touch({ Text: { text: t } }); });
document.querySelectorAll("[data-btn]").forEach((b) => (b.onclick = () => touch({ Button: { button: b.dataset.btn } })));

// ---------------------------------------------------------------- files
function transfer(id, name, done, total, incoming, status) {
  let t = st.transfers.get(id);
  if (!t) {
    t = { el: h("div", { class: "card transfer" }), id };
    st.transfers.set(id, t);
    $("transfers").prepend(t.el);
  }
  Object.assign(t, { name, done, total, incoming, status });
  const pct = total ? Math.round((done / total) * 100) : 0;
  t.el.replaceChildren(
    h("div", { class: "row" }, ico(incoming ? 0xe896 : 0xe898), h("span", { class: "body-strong grow ellipsis", text: name }),
      h("span", { class: "caption", text: status || `${size(done)} / ${size(total)}` })),
    h("div", { class: "progress" }, h("div", { style: `width:${status ? 100 : pct}%` })));
  return t;
}
$("files-pick").onclick = () => invoke("pick_files").catch(snack);

// ---------------------------------------------------------------- settings + devices
function renderSettings() {
  const s = st.settings;
  $("set-theme").value = s.theme;
  $("set-banners").checked = s.banners;
  $("set-clipboard").checked = s.clipboard_sync;
  $("set-autoaccept").checked = s.auto_accept_files;
  $("set-remote").checked = s.remote_control;
  $("set-autostart").checked = s.autostart;
  $("set-tray").checked = s.close_to_tray;
  const dev = $("devices");
  dev.replaceChildren();
  if (!st.peers.length) dev.append(h("div", { class: "caption", text: "Belum ada perangkat tepercaya." }));
  for (const p of st.peers) {
    dev.append(h("div", { class: "card setting" },
      h("div", { class: "row" }, h("div", { class: "avatar" }, ico(p.platform === "Android" ? 0xe8ea : 0xe7f8)),
        h("div", {}, h("div", { class: "body-strong", text: p.name }), h("div", { class: "caption", text: p.connected ? "Tersambung" : "Tidak tersambung" }))),
      h("button", { class: "btn", text: "Lupakan", onclick: async () => {
        try { await invoke("forget", { name: p.name }); await refresh(); } catch (e) { snack(e); }
      } })));
  }
  const muted = $("muted");
  muted.replaceChildren();
  if (!(s.muted || []).length) muted.append("Tidak ada");
  for (const pkg of s.muted || []) {
    muted.append(h("button", { class: "btn", title: "Bunyikan lagi", onclick: () => saveSettings({ muted: s.muted.filter((m) => m !== pkg) }) }, pkg, ico(0xe711)));
  }
}
async function saveSettings(patch) {
  const next = { ...st.settings, ...patch };
  try {
    await invoke("set_settings", { settings: next });
    st.settings = next;
  } catch (e) { snack(e); }
  renderSettings();
}
const bind = (id, key, prop = "checked") => ($(id).onchange = () => saveSettings({ [key]: $(id)[prop] }));
bind("set-theme", "theme", "value");
bind("set-banners", "banners");
bind("set-clipboard", "clipboard_sync");
bind("set-autoaccept", "auto_accept_files");
bind("set-remote", "remote_control");
bind("set-autostart", "autostart");
bind("set-tray", "close_to_tray");

// ---------------------------------------------------------------- pairing
async function openPair() {
  $("pair").hidden = false;
  try {
    const { code, qr } = await invoke("pair_code");
    $("pair-code").value = code;
    $("pair-qr").src = qr;
  } catch (e) { snack(e); }
}
$("add-device").onclick = openPair;
$("pair-close").onclick = () => ($("pair").hidden = true);
$("pair-copy").onclick = () => navigator.clipboard.writeText($("pair-code").value).then(() => snack("Kode disalin"));
$("pair-join").onsubmit = (e) => {
  e.preventDefault();
  invoke("pair_with", { code: $("pair-input").value }).then(() => snack("Menghubungi ponsel…")).catch(snack);
};
function showOtp(code, peer) {
  $("otp").hidden = false;
  $("otp-title").textContent = "Kode verifikasi";
  $("otp-text").textContent = `Ketik kode ini di ${peer} untuk menyelesaikan pairing.`;
  $("otp-show").hidden = false;
  $("otp-show").textContent = code.replace(/(\d{3})(\d{3})/, "$1 $2");
  $("otp-form").hidden = true;
}
function askOtp(peer, left) {
  $("otp").hidden = false;
  $("otp-title").textContent = "Masukkan kode verifikasi";
  $("otp-text").textContent = `Ketik kode 6 digit yang tampil di ${peer}. Sisa percobaan: ${left}.`;
  $("otp-show").hidden = true;
  $("otp-form").hidden = false;
  $("otp-input").value = "";
  $("otp-input").focus();
}
$("otp-form").onsubmit = (e) => { e.preventDefault(); invoke("submit_otp", { code: $("otp-input").value }).catch(snack); };
$("otp-close").onclick = () => ($("otp").hidden = true);

// ---------------------------------------------------------------- events from the backend
listen("core", ({ payload: { type, data } }) => {
  switch (type) {
    case "Connected": refresh(); snack(`${data.peer} tersambung`); go(document.querySelector(".tab.active").dataset.page); break;
    case "Disconnected": st.notifs.clear(); renderNotifs(); refresh(); if (mirror) endMirror("Sambungan terputus."); break;
    case "Paired": $("otp").hidden = true; $("pair").hidden = true; snack(`Terpasang dengan ${data.peer}`); refresh(); break;
    case "PairOtp": $("pair").hidden = true; showOtp(data.code, data.peer); break;
    case "PairOtpEnd": $("otp").hidden = true; break;
    case "OtpRequired": askOtp(data.peer, data.attempts_left); break;
    case "FileOffer": transfer(data.id, data.name, 0, data.size, true, "Menunggu jawaban (lihat banner)"); break;
    case "FileProgress": transfer(data.id, data.name, data.done, data.total, data.incoming); break;
    case "FileReceived": {
      const t = transfer(data.id, data.name, 1, 1, true, "Diterima");
      t.el.append(h("button", { class: "btn", text: "Tampilkan di folder", onclick: () => invoke("reveal_file", { path: data.path }) }));
      break;
    }
    case "FileSent": transfer(data.id, data.name, 1, 1, false, "Terkirim"); break;
    case "FileFailed": transfer(data.id, data.name, 0, 1, data.incoming, "Gagal: " + data.reason); break;
    case "Error": snack(data); break;
  }
});

listen("msg", ({ payload }) => {
  const [k, v] = tagged(payload);
  switch (k) {
    case "DeviceStatus": renderBattery(v.status); break;
    case "Media": renderMedia(v.media); break;
    case "NotifPosted": st.notifs.set(v.notif.key, v.notif); renderNotifs(); break;
    case "NotifRemoved": st.notifs.delete(v.key); renderNotifs(); break;
    case "SmsThreads": st.threads = v.threads; renderThreads(); break;
    case "SmsMessages": if (st.thread?.thread_id === v.thread_id) renderConv(v.messages); break;
    case "CallLog": st.calls = v.calls; renderCalls(); break;
    case "Call": renderCall(v.call); break;
    case "Text": snack(v.text); break;
    case "ScreenStopped": endMirror(v.reason); break;
    case "Ring": ringing = v.on; $("btn-ring").classList.toggle("on", ringing); break;
    case "Failed": snack(`${v.what}: ${v.reason}`); break;
  }
});

listen("wallpaper", ({ payload }) => {
  $("wall").style.backgroundImage = `url("${payload}")`;
  $("wall").classList.add("has");
});
listen("icon", ({ payload }) => { st.icons.set(payload.hash, payload.url); renderNotifs(); });
listen("photos", ({ payload }) => renderPhotos(payload));
listen("screen-start", ({ payload }) => onScreenStart(payload));
listen("screen-end", () => mirror && endMirror());
listen("navigate", ({ payload }) => go(payload));

// stop the WebView's own drop handling (Tauri delivers the paths to the backend)
window.addEventListener("dragover", (e) => e.preventDefault());
window.addEventListener("drop", (e) => { e.preventDefault(); go("files"); });

refresh().catch(snack);
