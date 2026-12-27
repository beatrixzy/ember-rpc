<p align="center">
  <img src="assets/icon_256.png" alt="Ember Logo" width="128" height="128" />
</p>

<h1 align="center">Ember</h1>

<p align="center">
  <strong>A lightweight Rust RPC client for Discord Phoenix.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-2021-orange?logo=rust" alt="Rust 2021" />
  <img src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-5865F2" alt="Platforms" />
  <img src="https://img.shields.io/badge/Discord-Phoenix%20Ready-23A55A?logo=discord&logoColor=white" alt="Discord Phoenix Ready" />
  <img src="https://img.shields.io/badge/License-MIT-blue" alt="MIT License" />
</p>

**Ember** (`ember-rpc`) is a self-contained, zero-CLI native desktop app built in Rust (`eframe`/`egui`) that displays your local music playback as a native **"Listening to ..."** Rich Presence on **Discord Phoenix** (and standard Discord)—without needing Spotify, a Last.fm Pro account, or any API keys.

## Features

- **Built for Discord Phoenix**: Custom native IPC transport that opens Windows named pipes directly in one shot (avoiding the `ERROR_PIPE_BUSY` bug affecting `pypresence`-based clients on Discord Phoenix's single-instance pipe) and scans standard, Flatpak, and Snap Unix sockets on macOS and Linux.
- **Automatic Restart Recovery**: Detects Discord Phoenix restarts/reloads immediately via non-blocking peer-close checks plus a 15-second re-sync, restoring the currently playing song without waiting for the next track—and persists `rpc_state.json` across Ember restarts.
- **Zero-CLI Native Desktop App**: Double-click to launch with no terminal window on macOS (`.app`), Windows (`windows_subsystem = "windows"` + `CREATE_NO_WINDOW`), or Linux (`Terminal=false` `.desktop`). On first launch, Ember prompts for your Discord Application ID and includes a one-click button to open the Discord Developer Portal.
- **Multi-Player Detection**:
  - **Apple Music (macOS)** — including local files (only polls when `Music` is running so it never auto-launches the app).
  - **Jellyfin** — polls `/Sessions` across Jellyfin Media Player, Finamp, Feishin, and web clients.
  - **VLC** — macOS AppleScript out of the box, plus cross-platform HTTP Web Interface support.
  - **Windows SMTC** — detects Apple Music for Windows, foobar2000, MusicBee, VLC, browser players, and more.
  - **Linux MPRIS** — detects any MPRIS-compatible player via `playerctl`.
  - **ListenBrainz** — optional keyless `playing-now` fallback.
- **Instant Detection & Keyless Cover Art**: 1-second polling with non-blocking background album art lookup via iTunes Search (600×600), Deezer, and MusicBrainz / Cover Art Archive.
- **Headless Mode**: Toggle **"Start Headless Next Launch"** directly inside Settings, pass `--headless`, or compile a minimal headless-only binary without the `gui` feature.

## Building from Source

Requires [Rust / Cargo](https://rustup.rs/) (1.75+).

### macOS (Zero-Terminal `.app` Bundle)

```bash
chmod +x scripts/build_macos.sh
./scripts/build_macos.sh
```

Outputs **`dist/Ember.app`** with a multi-resolution `AppIcon.icns` and ad-hoc code signature. Drag `Ember.app` into `/Applications` and double-click to launch.

### Windows (Zero-Terminal `.exe`)

```powershell
.\scripts\build_windows.ps1
```

Outputs **`dist\ember-rpc.exe`** with the custom icon embedded and console windows suppressed.

### Linux (Wayland + X11 + `.desktop` Launcher)

Install build dependencies (Debian/Ubuntu):

```bash
sudo apt-get install -y libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgtk-3-dev playerctl
```

Build and install the launcher:

```bash
chmod +x scripts/build_linux.sh
./scripts/build_linux.sh
cp dist/ember-rpc.desktop ~/.local/share/applications/
```

## First-Run Setup

1. Open **Ember**.
2. Paste your numeric **Discord Application ID** into the setup screen (click **"Don't have one? Open Discord Developer Portal"** to create a free application named whatever you want Discord to show after *"Listening to"*).
3. Click **Save & Start**. Ember stores its configuration automatically in your OS app-data folder (`~/Library/Application Support/ember-rpc/`, `%APPDATA%\ember-rpc\`, or `~/.config/ember-rpc/`).

## Cargo Feature Flags

| Feature | Default | Description |
| :--- | :---: | :--- |
| `gui` | Yes | Native `eframe`/`egui` desktop window (Wayland + X11 on Linux) |
| `console` | No | Attaches a debug console window on Windows |
| `player-apple-music` | Yes | macOS Apple Music detector (including local files) |
| `player-vlc` | Yes | VLC detector (HTTP + macOS AppleScript) |
| `player-jellyfin` | Yes | Jellyfin `/Sessions` audio detector |
| `player-windows-smtc` | Yes | Windows 10/11 SMTC media detector |
| `player-linux-mpris` | Yes | Linux MPRIS (`playerctl`) detector |
| `player-listenbrainz` | Yes | Keyless ListenBrainz `playing-now` detector |

Example minimal headless-only build on Linux:

```bash
cargo build --release --no-default-features --features "player-linux-mpris,player-jellyfin"
```

## Automated Releases

A GitHub Actions workflow is included in `.github/workflows/release.yml` to build macOS (`.app`), Windows (`.exe`), and Linux binaries automatically whenever you push a `v*` tag or run it manually from the **Actions** tab.

## License

Released under the [MIT License](LICENSE).
