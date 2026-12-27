$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir
try {
    cargo build --release --no-default-features --features "gui,player-windows-smtc,player-vlc,player-jellyfin,player-listenbrainz"
    New-Item -ItemType Directory -Force -Path "$RootDir\dist" | Out-Null
    Copy-Item "$RootDir\target\release\ember-rpc.exe" "$RootDir\dist\ember-rpc.exe" -Force
    Write-Host "Built zero-terminal Windows executable: $RootDir\dist\ember-rpc.exe"
} finally {
    Pop-Location
}
