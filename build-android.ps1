# Builds the Rust core for Android, regenerates the Kotlin bindings and assembles the APK.
# Usage: .\build-android.ps1 [-Install]   (-Install also installs and starts it on the adb device)
param([switch]$Install)
# no ErrorActionPreference=Stop: PS 5.1 turns native stderr (cargo progress) into errors; exit codes are checked instead
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$env:RUSTC = "$env:USERPROFILE\.cargo\bin\rustc.exe"
if (-not $env:JAVA_HOME) { $env:JAVA_HOME = (Get-ChildItem "C:\Program Files\Eclipse Adoptium" -Directory -Filter "jdk-21*" | Select-Object -Last 1).FullName }
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_HOME = (Get-ChildItem "$env:ANDROID_HOME\ndk" -Directory | Sort-Object Name | Select-Object -Last 1).FullName
Set-Location $PSScriptRoot

cargo ndk -t arm64-v8a -t x86_64 -o android\app\src\main\jniLibs build -p bridgely-ffi --release
if ($LASTEXITCODE) { throw 'cargo ndk failed' }
# iroh crates also emit their own cdylibs; only ours is loaded
Get-ChildItem android\app\src\main\jniLibs -Recurse -Filter *.so | Where-Object Name -ne 'libbridgely_ffi.so' | Remove-Item
# Bindings come from the host build of the same crate (UniFFI library mode).
cargo build -p bridgely-ffi
if ($LASTEXITCODE) { throw 'host ffi build failed' }
cargo run -q -p bridgely-ffi --bin uniffi-bindgen -- generate --library target\debug\bridgely_ffi.dll --language kotlin --out-dir android\app\src\main\java --no-format
if ($LASTEXITCODE) { throw 'uniffi-bindgen failed' }

Set-Location android
$sdk = $env:ANDROID_HOME.Replace([string][char]92, "/")
"sdk.dir=$sdk" | Out-File -Encoding ascii local.properties
.\gradlew.bat assembleDebug --console=plain
if ($LASTEXITCODE) { throw 'gradle failed' }
if ($Install) {
    adb install -r app\build\outputs\apk\debug\app-debug.apk
    adb shell am start -n app.bridgely/.MainActivity
}
