# Builds Bridgely for Windows. Usage: .\build-desktop.ps1 [-Release]   (-Release also makes the NSIS installer)
param([switch]$Release)
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\mingw64\bin;$env:PATH"
$env:RUSTC = "$env:USERPROFILE\.cargo\bin\rustc.exe"
Set-Location "$PSScriptRoot\desktop"
if (-not (Test-Path node_modules)) { npm install; if ($LASTEXITCODE) { throw 'npm install failed' } }
if ($Release) {
    npx tauri build --no-bundle
    if ($LASTEXITCODE) { throw 'build failed' }
    # MSYS2 ships a makensis without stubs: keep it off PATH so Tauri uses its own NSIS
    $env:PATH = ($env:PATH -split ';' | Where-Object { $_ -notlike '*msys64*' }) -join ';'
    npx tauri bundle --bundles nsis
} else { cargo build -p bridgely-desktop }
if ($LASTEXITCODE) { throw 'build failed' }
