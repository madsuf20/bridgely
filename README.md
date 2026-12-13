# Bridgely

A peer-to-peer alternative to Phone Link: an Android phone and a Windows PC, connected directly
over a USB cable, the LAN, or across networks (iroh hole punching, relay as a last resort).
End-to-end encrypted, no account and no cloud service in between.

![Phone control on the PC with the phone's screen live, next to the phone](docs/screenshots/phone-control.png)

| Part | Path | Stack |
|---|---|---|
| Protocol | `crates/proto` | typed messages (postcard), shared with Kotlin through UniFFI |
| Core | `crates/core` | iroh 1.7 endpoint, pairing (code/QR + OTP), trusted peers, files with BLAKE3-verified resume, screen streams, signed LAN discovery, USB tunnel and path selection |
| Android bindings | `crates/ffi` | UniFFI (Kotlin), node key sealed by the Android Keystore |
| CLI | `crates/cli` | `bridgely` test tool (pair, send text/files, listen) |
| Windows app | `desktop/` | native Slint UI (Fluent style, no WebView); DPAPI-sealed key, toasts, SendInput, GSMTC media, DXGI capture, Media Foundation H.264 |
| Android app | `android/` | Kotlin + Jetpack Compose (Material 3) |

## Contents

- [Features](#features)
- [Screenshots](#screenshots)
- [Design](#design)
- [Security model](#security-model)
- [Build](#build)
- [Permissions on the phone](#permissions-on-the-phone)
- [Troubleshooting](#troubleshooting)

## Features

### Connection
- **Pairing** by QR code or typed code, confirmed with a 6-digit OTP shown on the other device
  (3 attempts, 2 minutes). Paired devices reconnect by themselves from then on.
- **Smart connect**: the link always runs on the fastest path available, and moves when that
  changes, without dropping:
  1. **USB cable** (USB debugging on): the PC finds the phone through `adb`, forwards a port and
     tunnels the link through the cable. Preferred over everything else while plugged in.
  2. **LAN**: paired devices on the same network find each other with signed broadcasts, no
     internet needed.
  3. **Direct internet**: iroh hole punching between networks.
  4. **Relay**: an iroh relay when nothing direct works (it carries encrypted bytes only).

  Both apps show the current path ("Connected · USB / LAN / Internet / Relay").
- **Link health**: pings every 15 s; a link that hears nothing for 45 s is dropped and redialed,
  so neither side keeps showing "connected" to a device that is gone.

### Phone on the PC
- **Notifications**: the phone's notifications in a list and as Windows banners, with their
  buttons and inline reply; per-app muting; dismiss one or clear all.
- **Messages** (SMS threads, read and send), **Photos** (recent photos, save to the PC) and
  **Calls** (call log, answer/reject incoming calls, dial a number).
- **Phone control** tab:
  - **Control center**: Wi-Fi, Bluetooth, hotspot, mobile data, flashlight, do not disturb,
    location, auto-rotate, media volume and ringer mode, with the phone's live state.
    Flashlight, DND, rotation, volume and ringer are switched on the phone directly. Android 10+
    keeps Wi-Fi, Bluetooth, hotspot, mobile data and location from apps: Bridgely opens that
    setting on the phone, or, with a USB cable and USB debugging, the PC switches Wi-Fi,
    Bluetooth, mobile data and location itself through `adb`.
  - **Phone screen**: the phone's screen live on the PC (H.264 from MediaCodec, decoded by
    Windows), controlled with mouse and keyboard (through the accessibility service), with
    back/home/recents buttons. Starts only when you press Start and accept on the phone.
- **Media**: what plays on the phone, with cover art and play/pause/next/previous.
- **Ring the phone**, battery and charging state, the phone's wallpaper behind the panel.

### PC on the phone
- **Remote desktop**: the PC's screen full screen on the phone (DXGI capture, hardware H.264
  encoder when the GPU has one, only changed frames), controlled by touch. The top bar (back,
  keyboard, screen toggle) hides itself after 3 s; a pull tab brings it back.
- **Touchpad and keyboard**: the phone as a touchpad (1 finger moves, tap clicks, 2 fingers
  scroll, 2-finger tap right-clicks), left/right/hold buttons, typing and special keys.
- **Media**: what plays on the PC (any app using Windows media controls), with cover art.
- **Lock the PC**, PC battery state and wallpaper.

### Both ways
- **Files**: send from either side (on the PC: drop files anywhere on the window, it opens Share).
  Offer and accept, BLAKE3-verified, resumed after a dropped connection. Progress shows in both
  apps and as notifications (Windows progress toast, Android notification).
- **Chat**: short messages and links between the apps. A message from the phone shows a Windows
  banner with an inline reply when the window is not in front.
- **Clipboard sync** (text), with no echo loop.
- **Language**: Bahasa Indonesia or English in both apps, switched live in Settings.
- **Windows**: theme (follow Windows, light, dark), start with Windows, keep running in the tray.

## Screenshots

PC and phone side by side, taken at the same moment, connected over USB. Notifications from
other people are blurred.

**Share: chat and files.** A message typed on the PC arrives in the phone's activity list; the
phone's replies show up in the PC's chat. Files dropped on the window go to the panel on the right.

![Share tab on the PC and the activity list on the phone](docs/screenshots/share.png)

**Messages.** The phone's SMS threads, newest first, with unread dots, search and a pencil to
start a new message. Opening a thread loads its messages grouped by day; the box at the bottom
sends an SMS through the phone (its SIM, its number). New SMS also arrive as Windows banners with
an inline reply.

![Messages tab: SMS threads and a conversation](docs/screenshots/messages.png)

**Photos.** The phone's most recent photos and screenshots (60 by default) as thumbnails, loaded
over the link on demand with Reload. Clicking one opens it in a viewer: the full-size original
comes over as a regular (verified, resumable) file transfer and stays on the PC, so a second look
is instant. Nothing is uploaded anywhere.

![Photos tab: recent photos from the phone](docs/screenshots/photos.png)

**Calls.** The phone's call log (incoming, outgoing, missed) with contact search, and a dial pad
that makes the phone place the call. An incoming call shows a Windows banner with Answer and
Reject; the conversation itself stays on the phone (Bridgely does not carry call audio). The
list is empty in this shot: the phone sent no call history (no call log permission granted yet,
or no calls).

![Calls tab: call history and dial pad](docs/screenshots/calls.png)

**Remote desktop.** Left: the phone as touchpad and keyboard. Right: the PC's screen full screen
on the phone in landscape; the PC shows its "being viewed" banner with a Stop button the whole
time.

![Touchpad screen and full-screen remote desktop on the phone](docs/screenshots/remote-desktop.png)

**Settings and language.** Smart connect, banners, clipboard, auto-accept, control from the
phone and start-up options on the PC; the language dialog on the phone.

![Settings on the PC and the language dialog on the phone](docs/screenshots/settings-language.png)

## Design

### Overview

```mermaid
flowchart LR
  subgraph PC["Windows: desktop/"]
    UI["Slint UI<br/>ui/app.slint"] <--> View["view.rs<br/>UI state"]
    View <--> Main["main.rs<br/>events, Windows work"]
    Main --> Win["win/*<br/>toast, input, media,<br/>capture, H.264, DPAPI"]
    Main <--> CoreW["bridgely-core"]
  end
  subgraph Phone["Android: android/"]
    Compose["Compose UI<br/>MainActivity, Remote"] <--> Core["Core.kt<br/>state, handlers"]
    Core <--> FFI["bridgely-ffi<br/>UniFFI Kotlin"]
    FFI <--> CoreA["bridgely-core"]
    Core --> Svc["services: notification listener,<br/>accessibility, MediaProjection,<br/>foreground service"]
  end
  CoreW <== "QUIC (iroh)<br/>USB tunnel / LAN / direct / relay" ==> CoreA
```

The same Rust core runs on both devices. It owns the network, the trust store and the
byte-heavy work (files, screen streams). The apps only see typed events and send typed messages:
the PC app does the Windows side, the Android app the phone side, and `crates/proto` is the
contract between them.

### Core (`crates/core`)

- **Endpoint**: one iroh endpoint per device. Its ed25519 key *is* the device identity; it is
  stored sealed (DPAPI / Android Keystore) and never leaves the device.
- **One link at a time**: a single QUIC connection to the paired peer. The device with the
  smaller node id dials (backing off from 1 s to 30 s) and the other accepts, so they never race.
- **Control stream**: one bidirectional stream carries [`Frame`](crates/proto/src/lib.rs)s:
  `Hello`, pairing frames, `Ping`, `App(AppMsg)`, file offers and answers. A writer task owns the
  send half; frames are queued, never interleaved.
- **Data streams**: files and screen video each open their own unidirectional stream, announced
  by a `Frame::Stream` header, so a big transfer never delays a notification or a click.
- **Files** (`files.rs`): offer (name, size, BLAKE3 hash) → answer (accept, offset) → bytes. The
  receiver keeps `partial/<hash>.part`; offering the same content again resumes at its length.
  The finished file must match the hash before it is moved into Downloads.
- **Screen streams**: each frame is length + timestamp + flags + H.264 data. When the link is
  congested the sender drops frames instead of queueing them, so the picture stays live.
- **LAN discovery** (`lan.rs`): every 5 s each node broadcasts its addresses on UDP 47820,
  signed with its node key and timestamped (±2 min, no replays). Only announcements from trusted
  peers are fed to iroh.
- **USB tunnel and path selection** (`usb.rs`): see below.

### Smart connect over USB

```mermaid
sequenceDiagram
  participant PC as PC core
  participant ADB as adb (USB)
  participant HP as Phone core
  PC->>ADB: adb devices, then adb forward tcp:47211 tcp:47210
  PC->>HP: TCP 127.0.0.1:47211 to the phone's 127.0.0.1:47210
  HP->>HP: advertise 127.0.0.1:47212 as one of its addresses
  PC->>HP: QUIC datagrams, length-prefixed, through the tunnel
  Note over PC,HP: iroh opens a path on it and the UsbFirst selector prefers it
  PC-->>HP: cable pulled: tunnel ends, link falls back to LAN / direct / relay
```

- The PC app checks every 4 s (setting **Smart connect**) for a device in `adb devices`, finds
  adb on PATH or in the Android SDK, forwards the port and attaches the tunnel.
- The PC end of the tunnel is a UDP socket on `127.0.0.1:47212`; the phone end relays datagrams
  to its own iroh socket. While a tunnel is attached the phone advertises the PC end as one of its
  addresses, so iroh adds it as a regular path of the existing connection.
- iroh's default choice keeps the path it has and closes the others. `UsbFirst`, a custom
  `PathSelector`, ranks paths as *tunnel → direct (IPv6 gets 3 ms of bias) → relay* and switches
  within a tier only for a 5 ms gain, like iroh's own selector.
- Datagrams stay QUIC-encrypted inside the tunnel; adb only carries ciphertext.

### Protocol (`crates/proto`)

- ALPN `bridgely/2`. Each frame is a `u32` big-endian length and a postcard payload, at most 4 MiB.
- `AppMsg` is the feature surface: notifications, media and cover art, SMS, photos, calls,
  input, touch, screen requests, clipboard, status, phone control and so on. The core routes it
  and the apps act on it.
- Compatibility rule: only append enum variants, never change existing ones. postcard encodes
  variants by index, so older peers keep decoding what they know.
- The same types are exported to Kotlin by UniFFI, so both apps compile against one definition.

### Windows app (`desktop/`)

- `ui/app.slint`: the whole UI in Slint (Fluent style), with a `T` global for translation
  (`T.tr("…")`, looked up in `src/i18n.rs`; a test checks every UI string has an English entry).
- `src/view.rs`: UI state and callbacks. `src/main.rs`: core events, the media watcher, smart
  connect and toasts. Settings live in `%APPDATA%\app.bridgely.desktop\settings.json`.
- `src/win/`: the Windows pieces, through the `windows` crate: toasts with buttons, reply and
  progress (`toast.rs`), SendInput (`input.rs`), GSMTC media and cover art (`media.rs`), DXGI
  desktop capture (`capture.rs`), Media Foundation H.264 encode/decode (`h264.rs`), DPAPI key
  sealing (`dpapi.rs`), clipboard, wallpaper, power, autostart.
- Packaged as a per-user NSIS installer (`desktop/installer.nsi`), no admin rights needed.

### Android app (`android/`)

- `Core.kt`: starts the node in a foreground service, handles every event in order on one
  thread, and holds the state the Compose screens render.
- `NotifListener.kt` (notifications, media, cover art), `Phone.kt` (SMS, photos, calls),
  `PhoneCtl.kt` (control center state and actions), `Control.kt` (accessibility service for
  touch control), `Mirror.kt` (MediaProjection + MediaCodec H.264), `PcVideo.kt` (decoding the
  PC's screen), `Remote.kt` (touchpad, keyboard, full-screen remote desktop), `Lang.kt`
  (Bahasa Indonesia / English strings), `Scanner.kt` (pairing QR scanner).

## Security model

- Only paired devices can connect; their iroh node ids (ed25519 keys) are pinned. Unknown
  connections are closed unless a pairing code is live.
- Pairing needs both the single-use code (QR) and the OTP from the other screen (constant-time checks).
- The node key is sealed at rest: DPAPI on Windows, Android Keystore AES-GCM on the phone.
- LAN announcements are signed and only fed to the endpoint for already trusted peers.
- Remote control of the PC is off until the user allows a phone in the dialog its first use opens
  (per device, revoked by forgetting it); while it runs a banner stays on top with a stop button.
  Phone control needs the user to enable the accessibility service, and the phone accepts touch
  control from the PC only during a screen share the user consented to.
- Received files are never opened automatically and carry the Mark of the Web (SmartScreen warns
  before running them). Files over 2 GiB are always asked for, and offers that would leave less
  than 1 GiB free on the disk are refused (Windows).
- Traffic is end-to-end encrypted (QUIC/TLS 1.3 between pinned keys). When the devices can't
  reach each other directly it goes through an iroh relay, which sees IP addresses and node ids
  but not content. The USB tunnel carries the same encrypted datagrams.

## Build

Windows needs the Rust GNU toolchain (`rust-toolchain.toml`) and MSYS2 gcc in `C:\msys64\mingw64`.

```powershell
.\build-desktop.ps1            # target\debug\Bridgely.exe
.\build-desktop.ps1 -Release   # target\release\Bridgely-<version>-setup.exe (per-user NSIS installer)
.\build-android.ps1 -Install   # needs the Android SDK + NDK and cargo-ndk; installs on the adb device
cargo test --workspace --release   # core integration tests + Windows app tests
cargo test -p bridgely-core --test usb_link -- --ignored   # USB tunnel test (Bridgely closed)
```

Set `BRIDGELY_DEBUG=1` before starting `Bridgely.exe` to log core events (connections, paths,
errors) to stderr.

## Permissions on the phone

| Permission | Used for |
|---|---|
| Notification access | phone notifications and media on the PC |
| SMS, call log, phone, contacts | Messages and Calls tabs |
| Photos | Photos tab |
| Accessibility service | controlling the phone from the PC during a screen share |
| Screen recording (asked each time) | showing the phone's screen on the PC |
| Modify system settings | auto-rotate from the PC |
| Do not disturb access | DND from the PC |
| Camera | scanning the pairing QR code |
| Notifications | the connection service, transfer progress, messages from the PC |
| All files access (optional) | reading the phone's wallpaper (Android gives it only to apps with this access) |
| USB debugging (optional) | smart connect over the cable; Wi-Fi/Bluetooth/data/location from the PC |

## Credits

Bridgely is glue around excellent open-source projects and platform APIs. Per feature:

| Feature | Built on |
|---|---|
| Connection, hole punching, relay, encryption | [iroh](https://github.com/n0-computer/iroh) by n0 (QUIC via [noq](https://github.com/n0-computer/noq)), public relays run by n0 |
| Smart connect over USB | [Android Debug Bridge (adb)](https://developer.android.com/tools/adb) from the Android SDK platform-tools |
| Async runtime, sockets | [Tokio](https://tokio.rs), [socket2](https://github.com/rust-lang/socket2) |
| Protocol encoding | [postcard](https://github.com/jamesmunns/postcard), [serde](https://serde.rs) |
| File integrity and resume | [BLAKE3](https://github.com/BLAKE3-team/BLAKE3) |
| Pairing codes | [data-encoding](https://github.com/ia0/data-encoding) (codes), [qrcode](https://github.com/kennytm/qrcode-rust) (QR on the PC), [ML Kit barcode scanning](https://developers.google.com/ml-kit/vision/barcode-scanning) + [CameraX](https://developer.android.com/media/camera/camerax) (QR scanner on the phone) |
| Rust core in the Android app | [UniFFI](https://github.com/mozilla/uniffi-rs) by Mozilla, [JNA](https://github.com/java-native-access/jna), [cargo-ndk](https://github.com/bbqsrc/cargo-ndk) |
| Windows UI | [Slint](https://slint.dev) (Fluent style), [tray-icon](https://github.com/tauri-apps/tray-icon), [rfd](https://github.com/PolyMeilex/rfd) (file dialogs) |
| Windows integration: toasts, input, media, capture, H.264, DPAPI | [windows-rs](https://github.com/microsoft/windows-rs) by Microsoft over WinRT/Win32 (ToastNotification, SendInput, GlobalSystemMediaTransportControls, DXGI Desktop Duplication, Media Foundation, DPAPI) |
| Clipboard sync (PC) | [arboard](https://github.com/1Password/arboard) by 1Password |
| Images, cover art, wallpaper | [image](https://github.com/image-rs/image) |
| Android UI | [Jetpack Compose](https://developer.android.com/compose) + Material 3, [kotlinx.coroutines](https://github.com/Kotlin/kotlinx.coroutines) |
| Phone notifications, media, cover art | Android `NotificationListenerService` and `MediaSession` |
| Phone screen on the PC | Android `MediaProjection` + `MediaCodec`; Windows Media Foundation H.264 decoder |
| PC screen on the phone, phone control | Windows DXGI + Media Foundation encoder; Android `MediaCodec` decoder and `AccessibilityService` |
| SMS, photos, calls, control center | Android `Telephony`, `MediaStore`, `CallLog`, `TelecomManager`, `CameraManager`, `AudioManager`, `NotificationManager` |
| Installer | [NSIS](https://nsis.sourceforge.io) |
| Error handling | [anyhow](https://github.com/dtolnay/anyhow), [thiserror](https://github.com/dtolnay/thiserror) |

## Troubleshooting

- **The phone does not reconnect while its screen is off.** Some Android skins freeze background
  apps that have little network traffic, even with a foreground service and the battery
  exemption. On Infinix/Tecno/itel (XOS/HiOS) the "Usf_Hiber" freezer does this. Allow Bridgely
  to run in the background / auto-start in the phone's battery or Phone Master settings. To
  check: `adb logcat | findstr Usf_Hiber` shows `freeze uid ... app.bridgely`.
- **No USB path.** USB debugging must be on and the PC authorized (`adb devices` lists the phone
  as `device`), Smart connect must be on in Settings, and adb must be on PATH or in the Android SDK.
- **Wi-Fi/Bluetooth toggles only open the setting.** That is Android 10+ without a USB cable;
  plug in the cable with USB debugging and the PC switches them itself (not hotspot).
