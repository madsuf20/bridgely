# Bridgely

A peer-to-peer alternative to Phone Link: an Android phone and a Windows PC, connected directly
(LAN, or across networks through iroh hole punching / relay), end-to-end encrypted, no account.

| Part | Path | Stack |
|---|---|---|
| Protocol | `crates/proto` | typed messages (postcard), shared with Kotlin through UniFFI |
| Core | `crates/core` | iroh 1.7 endpoint, pairing (code/QR + OTP), trusted peers, files with BLAKE3-verified resume, screen streams, signed LAN discovery |
| Android bindings | `crates/ffi` | UniFFI (Kotlin), node key sealed by the Android Keystore |
| CLI | `crates/cli` | `bridgely` test tool (pair, send text/files, listen) |
| Windows app | `desktop/` | native Slint UI (Fluent style, no WebView); DPAPI-sealed key, toasts, SendInput, GSMTC media, DXGI capture, Media Foundation H.264 |
| Android app | `android/` | Kotlin + Jetpack Compose (Material 3) |

## Features

- Pairing: QR or code, then a 6-digit OTP shown on the other device (3 attempts, 2 minutes).
- Phone notifications on the PC (Windows banners with reply and buttons), app muting.
- Messages (SMS threads, send), Photos (recent, save to PC), Calls (log, answer/reject, dial).
- Phone screen on the PC (H.264 via MediaCodec, decoded by Windows' own decoder) with mouse/keyboard control (accessibility service).
- PC screen on the phone (remote desktop: DXGI capture, hardware H.264 encoder when the GPU has one, only changed frames) with touch control; phone as touchpad/keyboard.
- Media control both ways, ring the phone, lock the PC, clipboard sync, battery and wallpaper.
- Files both ways: offer/accept, resume after a dropped connection, BLAKE3 check. Dropping a file on the PC window opens Share; progress shows in both apps and as notifications.
- Phone control (PC): torch, do-not-disturb, rotation, volume and ringer switched on the phone; Wi-Fi,
  Bluetooth, hotspot, mobile data and location open their setting on the phone (Android 10+ keeps
  those from apps), or are switched by the PC itself over USB debugging (not hotspot).
- Media cover art both ways; chat notifications on the PC with inline reply.
- Remote desktop on the phone is full screen; its top bar hides itself after 3 s.
- Smart connect: with USB debugging on, the PC tunnels the link through `adb forward` and it is
  preferred over LAN, direct (hole punching) and relay; the link falls back when the cable is pulled.
- Language: Bahasa Indonesia or English in both apps (Settings).

## Build

Windows needs the Rust GNU toolchain (`rust-toolchain.toml`) and MSYS2 gcc in `C:\msys64\mingw64`.

```powershell
.\build-desktop.ps1            # target\debug\Bridgely.exe
.\build-desktop.ps1 -Release   # target\release\Bridgely-<version>-setup.exe (per-user NSIS installer)
.\build-android.ps1 -Install   # needs the Android SDK + NDK and cargo-ndk; installs on the adb device
cargo test --workspace --release   # core integration tests + Windows app tests
```

## Security model

- Only paired devices can connect; their iroh node ids (ed25519 keys) are pinned. Unknown
  connections are closed unless a pairing code is live.
- Pairing needs both the single-use code (QR) and the OTP from the other screen (constant-time checks).
- The node key is sealed at rest: DPAPI on Windows, Android Keystore AES-GCM on the phone.
- LAN announcements are signed and only fed to the endpoint for already trusted peers.
- Remote control of the PC is off until the user allows a phone in the dialog its first use opens
  (per device, revoked by forgetting it); while it runs a banner stays on top with a stop button.
  Phone control needs the user to enable the accessibility service.
- Received files are never opened automatically and carry the Mark of the Web (SmartScreen warns
  before running them). Files over 2 GiB are always asked for, and offers that would leave less
  than 1 GiB free on the disk are refused (Windows).
- Traffic is end-to-end encrypted (QUIC/TLS 1.3 between pinned keys). When the devices can't reach
  each other directly it goes through an iroh relay, which sees IP addresses and node ids but not
  content.
