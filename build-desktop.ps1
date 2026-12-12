# Builds Bridgely for Windows. Usage: .\build-desktop.ps1 [-Release]   (-Release also makes the installer)
param([switch]$Release)
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\mingw64\bin;$env:PATH"
$env:RUSTC = "$env:USERPROFILE\.cargo\bin\rustc.exe"
Set-Location $PSScriptRoot
# a running copy keeps the exe locked
Get-Process Bridgely -ErrorAction SilentlyContinue | ForEach-Object { $_.Kill(); $_.WaitForExit(5000) | Out-Null }
if ($Release) { cargo build -p bridgely-windows --release } else { cargo build -p bridgely-windows }
if ($LASTEXITCODE) { throw 'build failed' }
if ($Release) {
    $version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
    makensis /V2 /DVERSION=$version desktop\installer.nsi
    if ($LASTEXITCODE) { throw 'installer failed' }
    Get-Item "target\release\Bridgely-$version-setup.exe"
}
