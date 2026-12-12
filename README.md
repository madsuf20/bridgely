# Bridgely

A peer-to-peer alternative to Phone Link: an Android phone and a Windows PC, connected directly
(LAN, or across networks through iroh hole punching / relay), end-to-end encrypted, no account.

| Part | Path | Stack |
|---|---|---|
| Protocol | `crates/proto` | typed messages (postcard), shared with Kotlin through UniFFI |
| Core | `crates/core` | iroh 1.7 endpoint, pairing (code/QR + OTP), trusted peers, files with BLAKE3-verified resume, screen streams, signed LAN discovery |
| Android bindings | `crates/ffi` | UniFFI (Kotlin), node key sealed by the Android Keystore |
| CLI | `crates/cli` | `bridgely` test tool (pair, send text/files, listen) |
| Windows app | `desktop/` | Tauri 2 + Fluent-style web UI; DPAPI-sealed key, toasts, SendInput, GSMTC media, screen capture |
| Android app | `android/` | Kotlin + Jetpack Compose (Material 3) |

## Features

- Pairing: QR or code, then a 6-digit OTP shown on the other device (3 attempts, 2 minutes).
- Phone notifications on the PC (Windows banners with reply and buttons), app muting.
- Messages (SMS threads, send), Photos (recent, save to PC), Calls (log, answer/reject, dial).
- Phone screen on the PC (H.264 via MediaCodec, decoded with WebCodecs) with mouse/keyboard control (accessibility service).
- PC screen on the phone (remote desktop, JPEG) with touch control; phone as touchpad/keyboard.
- Media control both ways, ring the phone, lock the PC, clipboard sync, battery and wallpaper.
- Files both ways: offer/accept, resume after a dropped connection, BLAKE3 check.

## Build

Windows needs the Rust GNU toolchain (`rust-toolchain.toml`) and MSYS2 gcc in `C:\msys64\mingw64`.

```powershell
.\build-desktop.ps1            # target\debug\Bridgely.exe
.\build-desktop.ps1 -Release   # installer under target\release\bundle\nsis
.\build-android.ps1 -Install   # needs the Android SDK + NDK and cargo-ndk; installs on the adb device
cargo test --workspace --exclude bridgely-desktop --release   # core integration tests
```

## Security model

- Only paired devices can connect; their iroh node ids (ed25519 keys) are pinned. Unknown
  connections are closed unless a pairing code is live.
- Pairing needs both the single-use code (QR) and the OTP from the other screen (constant-time checks).
- The node key is sealed at rest: DPAPI on Windows, Android Keystore AES-GCM on the phone.
- LAN announcements are signed and only fed to the endpoint for already trusted peers.
- Remote control of the PC can be switched off in Settings; phone control needs the user to enable
  the accessibility service. Received files are never opened automatically.
