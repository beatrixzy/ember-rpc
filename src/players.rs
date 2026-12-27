use crate::config::PlayersConfig;
use crate::models::{parse_filename_artist_title, TrackInfo};
use serde_json::Value;
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Creates a Command that NEVER flashes a console window on Windows.
fn silent_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn parse_apple_music_output(stdout: &str) -> Option<TrackInfo> {
    let raw = stdout.trim();
    if raw.is_empty() || raw == "paused" {
        return None;
    }
    let parts: Vec<&str> = raw.split('\x1f').collect();
    if parts.len() < 6 || parts[0] != "playing" {
        return None;
    }
    let mut title = parts[1].trim().to_string();
    let mut artist = parts[2].trim().to_string();
    let album = parts[3].trim().to_string();
    let duration = parts[4].trim().parse::<f64>().ok().filter(|v| *v > 0.0);
    let position = parts[5].trim().parse::<f64>().ok().filter(|v| *v >= 0.0);

    if title.is_empty() {
        return None;
    }
    if artist.is_empty() {
        let (a, t) = parse_filename_artist_title(&title);
        if !a.is_empty() {
            artist = a;
            title = t;
        }
    }
    Some(TrackInfo {
        title,
        artist: if artist.is_empty() {
            "Unknown Artist".to_string()
        } else {
            artist
        },
        album,
        duration_sec: duration,
        position_sec: position,
        is_playing: true,
        source: "Apple Music".to_string(),
        artwork_url: None,
        track_url: None,
    })
}

pub fn poll_apple_music() -> Option<TrackInfo> {
    if !cfg!(all(target_os = "macos", feature = "player-apple-music")) {
        return None;
    }
    let running = silent_command("pgrep")
        .args(["-x", "Music"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !running {
        return None;
    }
    let script = r#"
tell application "Music"
    if player state is playing then
        set t to current track
        set tName to ""
        set tArtist to ""
        set tAlbum to ""
        set tDur to 0
        set tPos to 0
        try
            set tName to name of t
        end try
        try
            set tArtist to artist of t
        end try
        try
            set tAlbum to album of t
        end try
        try
            set tDur to duration of t
        end try
        try
            set tPos to player position
        end try
        set sep to character id 31
        return "playing" & sep & tName & sep & tArtist & sep & tAlbum & sep & (tDur as text) & sep & (tPos as text)
    else
        return "paused"
    end if
end tell
"#;
    let out = silent_command("osascript").args(["-e", script]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_apple_music_output(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_vlc_http_status(data: &Value) -> Option<TrackInfo> {
    if data.get("state").and_then(Value::as_str) != Some("playing") {
        return None;
    }
    let meta = data.pointer("/information/category/meta");
    let mut title = meta
        .and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut artist = meta
        .and_then(|m| m.get("artist"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let album = meta
        .and_then(|m| m.get("album"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let filename = meta
        .and_then(|m| m.get("filename"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();

    if title.is_empty() && !filename.is_empty() {
        let (a, t) = parse_filename_artist_title(filename);
        if artist.is_empty() {
            artist = a;
        }
        title = t;
    } else if !title.is_empty() && artist.is_empty() {
        let (a, t) = parse_filename_artist_title(&title);
        if !a.is_empty() {
            artist = a;
            title = t;
        }
    }
    if title.is_empty() {
        return None;
    }
    let duration = data.get("length").and_then(Value::as_f64).filter(|v| *v > 0.0);
    let position = data.get("time").and_then(Value::as_f64).filter(|v| *v >= 0.0);
    Some(TrackInfo {
        title,
        artist: if artist.is_empty() {
            "Unknown Artist".to_string()
        } else {
            artist
        },
        album,
        duration_sec: duration,
        position_sec: position,
        is_playing: true,
        source: "VLC".to_string(),
        artwork_url: None,
        track_url: None,
    })
}

pub fn poll_vlc(host: &str, port: u16, password: &str) -> Option<TrackInfo> {
    if !cfg!(feature = "player-vlc") {
        return None;
    }
    if !password.is_empty() {
        let url = format!("http://{host}:{port}/requests/status.json");
        let auth = format!("Basic {}", base64_encode(format!(":{password}").as_bytes()));
        if let Ok(resp) = ureq::get(&url)
            .set("Authorization", &auth)
            .timeout(Duration::from_millis(1200))
            .call()
        {
            if let Ok(data) = resp.into_json::<Value>() {
                if let Some(track) = parse_vlc_http_status(&data) {
                    return Some(track);
                }
            }
        }
    }
    if cfg!(target_os = "macos") {
        let running = silent_command("pgrep")
            .args(["-x", "VLC"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !running {
            return None;
        }
        let script = r#"
tell application "VLC"
    if playing then
        set sep to character id 31
        return "playing" & sep & (name of current item) & sep & ((duration of current item) as text) & sep & ((current time) as text)
    else
        return "paused"
    end if
end tell
"#;
        let out = silent_command("osascript").args(["-e", script]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        let parts: Vec<&str> = raw.trim().split('\x1f').collect();
        if parts.len() >= 4 && parts[0] == "playing" {
            let (a, t) = parse_filename_artist_title(parts[1]);
            let title = if t.is_empty() {
                parts[1].trim().to_string()
            } else {
                t
            };
            if !title.is_empty() {
                return Some(TrackInfo {
                    title,
                    artist: if a.is_empty() {
                        "Unknown Artist".to_string()
                    } else {
                        a
                    },
                    album: String::new(),
                    duration_sec: parts[2].trim().parse::<f64>().ok().filter(|v| *v > 0.0),
                    position_sec: parts[3].trim().parse::<f64>().ok().filter(|v| *v >= 0.0),
                    is_playing: true,
                    source: "VLC".to_string(),
                    artwork_url: None,
                    track_url: None,
                });
            }
        }
    }
    None
}

pub fn parse_jellyfin_sessions(
    sessions: &[Value],
    _server_url: &str,
    username: &str,
    device_name: &str,
) -> Option<TrackInfo> {
    let want_user = username.trim().to_lowercase();
    let want_dev = device_name.trim().to_lowercase();

    for session in sessions {
        if !want_user.is_empty() {
            let u = session
                .get("UserName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if u != want_user {
                continue;
            }
        }
        if !want_dev.is_empty() {
            let d = session
                .get("DeviceName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if !d.contains(&want_dev) {
                continue;
            }
        }
        let item = match session.get("NowPlayingItem") {
            Some(i) if i.get("Type").and_then(Value::as_str) == Some("Audio") => i,
            _ => continue,
        };
        if session
            .pointer("/PlayState/IsPaused")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let title = item
            .get("Name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let artists: Vec<&str> = item
            .get("Artists")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let artist = if !artists.is_empty() {
            artists.join(", ")
        } else {
            item.get("AlbumArtist")
                .and_then(Value::as_str)
                .unwrap_or("Unknown Artist")
                .trim()
                .to_string()
        };
        let album = item
            .get("Album")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let duration = item
            .get("RunTimeTicks")
            .and_then(Value::as_f64)
            .filter(|v| *v > 0.0)
            .map(|t| t / 10_000_000.0);
        let position = session
            .pointer("/PlayState/PositionTicks")
            .and_then(Value::as_f64)
            .filter(|v| *v >= 0.0)
            .map(|t| t / 10_000_000.0);

        // Always resolve Jellyfin artwork in the background pipeline so LAN, Tailscale,
        // reverse-proxied, or missing-image tracks cleanly upload or fall back to metadata servers.
        let artwork_url = None;

        let client = session
            .get("Client")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let source = if !client.is_empty() && !client.to_lowercase().contains("jellyfin") {
            format!("Jellyfin ({client})")
        } else {
            "Jellyfin".to_string()
        };

        return Some(TrackInfo {
            title,
            artist,
            album,
            duration_sec: duration,
            position_sec: position,
            is_playing: true,
            source,
            artwork_url,
            track_url: None,
        });
    }
    None
}

pub fn normalize_jellyfin_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

pub fn jellyfin_sign_in(
    server_url: &str,
    username: &str,
    password: &str,
) -> Result<(String, String), String> {
    let base = normalize_jellyfin_url(server_url);
    if base.is_empty() {
        return Err("Enter your Jellyfin server URL first.".to_string());
    }
    let user = username.trim();
    if user.is_empty() {
        return Err("Enter your Jellyfin username.".to_string());
    }
    let url = format!("{base}/Users/AuthenticateByName");
    let auth_header =
        "MediaBrowser Client=\"Ember\", Device=\"Desktop\", DeviceId=\"ember-rpc-client\", Version=\"1.0.0\"";
    let resp = ureq::post(&url)
        .set("Authorization", auth_header)
        .timeout(Duration::from_secs(6))
        .send_json(serde_json::json!({
            "Username": user,
            "Pw": password,
        }))
        .map_err(|e| match e {
            ureq::Error::Status(401, _) => "Invalid username or password (HTTP 401).".to_string(),
            ureq::Error::Status(code, _) => format!("Jellyfin returned HTTP {code}."),
            ureq::Error::Transport(t) => format!("Could not reach server: {t}"),
        })?;
    let data: Value = resp
        .into_json()
        .map_err(|e| format!("Invalid response from Jellyfin: {e}"))?;
    let token = data
        .get("AccessToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Jellyfin did not return an AccessToken.".to_string())?
        .to_string();
    let resolved_user = data
        .pointer("/User/Name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(user)
        .to_string();
    Ok((token, resolved_user))
}

pub fn jellyfin_verify_api_key(server_url: &str, api_key: &str) -> Result<String, String> {
    let base = normalize_jellyfin_url(server_url);
    let key = api_key.trim();
    if base.is_empty() {
        return Err("Enter your Jellyfin server URL first.".to_string());
    }
    if key.is_empty() {
        return Err("Enter your Jellyfin API key.".to_string());
    }
    let url = format!("{base}/Sessions");
    ureq::get(&url)
        .set("Authorization", &format!("MediaBrowser Token=\"{key}\""))
        .set("X-Emby-Token", key)
        .timeout(Duration::from_secs(6))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(401 | 403, _) => {
                "Invalid API key or insufficient permissions.".to_string()
            }
            ureq::Error::Status(code, _) => format!("Jellyfin returned HTTP {code}."),
            ureq::Error::Transport(t) => format!("Could not reach server: {t}"),
        })?;
    Ok("Connected to Jellyfin!".to_string())
}

pub fn poll_jellyfin(
    server_url: &str,
    api_key: &str,
    username: &str,
    device_name: &str,
) -> Option<TrackInfo> {
    if !cfg!(feature = "player-jellyfin")
        || server_url.trim().is_empty()
        || api_key.trim().is_empty()
    {
        return None;
    }
    let base = normalize_jellyfin_url(server_url);
    let url = format!("{base}/Sessions");
    let resp = ureq::get(&url)
        .set("Authorization", &format!("MediaBrowser Token=\"{api_key}\""))
        .set("X-Emby-Token", api_key)
        .timeout(Duration::from_secs(2))
        .call()
        .ok()?;
    let data: Value = resp.into_json().ok()?;
    parse_jellyfin_sessions(data.as_array()?, &base, username, device_name)
}

pub fn poll_windows_smtc(ignored_apps: &[String]) -> Option<TrackInfo> {
    if !cfg!(all(target_os = "windows", feature = "player-windows-smtc")) {
        return None;
    }
    let ps = r#"
$ErrorActionPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]
function Await($WinRtTask, $ResultType) {
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
    $netTask.Result
}
[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType=WindowsRuntime] | Out-Null
$mgr = Await ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])
$session = $mgr.GetCurrentSession()
if ($null -eq $session) { exit 0 }
$info = $session.GetPlaybackInfo()
$media = Await ($session.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties])
$tl = $session.GetTimelineProperties()
[PSCustomObject]@{
    status = $info.PlaybackStatus.ToString()
    app_id = $session.SourceAppUserModelId
    title = $media.Title
    artist = $media.Artist
    album = $media.AlbumTitle
    duration_sec = if ($tl.EndTime.TotalSeconds -gt 0) { [math]::Round($tl.EndTime.TotalSeconds, 2) } else { $null }
    position_sec = if ($tl.Position.TotalSeconds -ge 0) { [math]::Round($tl.Position.TotalSeconds, 2) } else { $null }
} | ConvertTo-Json -Compress
"#;
    // Uses CREATE_NO_WINDOW via silent_command so no PowerShell console ever flashes!
    let out = silent_command("pwsh")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .output()
        .or_else(|_| {
            silent_command("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", ps])
                .output()
        })
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let data: Value = serde_json::from_slice(&out.stdout).ok()?;
    if data.get("status").and_then(Value::as_str) != Some("Playing") {
        return None;
    }
    let app_id = data.get("app_id").and_then(Value::as_str).unwrap_or("");
    let low = app_id.to_lowercase();
    if ignored_apps.iter().any(|ign| low.contains(&ign.to_lowercase())) {
        return None;
    }
    let title = data.get("title").and_then(Value::as_str)?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let source = if low.contains("applemusic") {
        "Apple Music"
    } else if low.contains("vlc") {
        "VLC"
    } else if low.contains("jellyfin") || low.contains("feishin") {
        "Jellyfin"
    } else if low.contains("foobar") {
        "foobar2000"
    } else if low.contains("musicbee") {
        "MusicBee"
    } else {
        "Windows Media"
    };
    Some(TrackInfo {
        title,
        artist: data
            .get("artist")
            .and_then(Value::as_str)
            .unwrap_or("Unknown Artist")
            .trim()
            .to_string(),
        album: data
            .get("album")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        duration_sec: data.get("duration_sec").and_then(Value::as_f64),
        position_sec: data.get("position_sec").and_then(Value::as_f64),
        is_playing: true,
        source: source.to_string(),
        artwork_url: None,
        track_url: None,
    })
}

pub fn poll_linux_mpris(ignored_players: &[String]) -> Option<TrackInfo> {
    if !cfg!(all(target_os = "linux", feature = "player-linux-mpris")) {
        return None;
    }
    let mut cmd = silent_command("playerctl");
    if !ignored_players.is_empty() {
        cmd.arg(format!("--ignore-player={}", ignored_players.join(",")));
    }
    cmd.args([
        "metadata",
        "--format",
        "{{status}}\x1f{{playerName}}\x1f{{title}}\x1f{{artist}}\x1f{{album}}\x1f{{mpris:length}}\x1f{{position}}",
    ]);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = raw.trim().split('\x1f').collect();
    if parts.len() < 7 || !parts[0].eq_ignore_ascii_case("playing") {
        return None;
    }
    let title = parts[2].trim().to_string();
    if title.is_empty() {
        return None;
    }
    Some(TrackInfo {
        title,
        artist: if parts[3].trim().is_empty() {
            "Unknown Artist".to_string()
        } else {
            parts[3].trim().to_string()
        },
        album: parts[4].trim().to_string(),
        duration_sec: parts[5].trim().parse::<f64>().ok().map(|v| v / 1_000_000.0),
        position_sec: parts[6].trim().parse::<f64>().ok().map(|v| v / 1_000_000.0),
        is_playing: true,
        source: parts[1].trim().to_string(),
        artwork_url: None,
        track_url: None,
    })
}

pub fn poll_listenbrainz(username: &str) -> Option<TrackInfo> {
    if !cfg!(feature = "player-listenbrainz") {
        return None;
    }
    let u = username.trim();
    if u.is_empty() {
        return None;
    }
    let url = format!("https://api.listenbrainz.org/1/user/{u}/playing-now");
    let resp = ureq::get(&url).timeout(Duration::from_secs(3)).call().ok()?;
    let data: Value = resp.into_json().ok()?;
    let meta = data.pointer("/payload/listens/0/track_metadata")?;
    let title = meta.get("track_name").and_then(Value::as_str)?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    Some(TrackInfo {
        title,
        artist: meta
            .get("artist_name")
            .and_then(Value::as_str)
            .unwrap_or("Unknown Artist")
            .trim()
            .to_string(),
        album: meta
            .get("release_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        duration_sec: meta
            .pointer("/additional_info/duration_ms")
            .and_then(Value::as_f64)
            .map(|ms| ms / 1000.0),
        position_sec: None,
        is_playing: true,
        source: "ListenBrainz".to_string(),
        artwork_url: None,
        track_url: None,
    })
}

pub fn poll_source(name: &str, cfg: &PlayersConfig) -> Option<TrackInfo> {
    match name {
        "apple_music" if cfg.apple_music.enabled => poll_apple_music(),
        "vlc" if cfg.vlc.enabled => poll_vlc(&cfg.vlc.host, cfg.vlc.port, &cfg.vlc.password),
        "jellyfin" if cfg.jellyfin.enabled => poll_jellyfin(
            &cfg.jellyfin.server_url,
            &cfg.jellyfin.api_key,
            &cfg.jellyfin.username,
            &cfg.jellyfin.device_name,
        ),
        "windows_smtc" if cfg.windows_smtc.enabled => {
            poll_windows_smtc(&cfg.windows_smtc.ignored_apps)
        }
        "linux_mpris" if cfg.linux_mpris.enabled => {
            poll_linux_mpris(&cfg.linux_mpris.ignored_players)
        }
        "listenbrainz" if cfg.listenbrainz.enabled => {
            poll_listenbrainz(&cfg.listenbrainz.username)
        }
        _ => None,
    }
}

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_response_capped(resp: ureq::Response, max_bytes: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(max_bytes as u64)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() >= 128 {
        Some(buf)
    } else {
        None
    }
}

fn extract_apple_music_artwork() -> Option<Vec<u8>> {
    if !cfg!(all(target_os = "macos", feature = "player-apple-music")) {
        return None;
    }
    let tmp = std::env::temp_dir().join("ember_local_art.dat");
    let _ = std::fs::remove_file(&tmp);
    let tmp_str = tmp.to_string_lossy().replace('"', "\\\"");
    // Keep file I/O outside `tell application "Music"` to avoid macOS -10004 privilege errors.
    let script = format!(
        r#"
set imgData to missing value
tell application "Music"
    if player state is playing then
        set t to current track
        if exists artworks of t then
            try
                set imgData to raw data of artwork 1 of t
            end try
        end if
    end if
end tell
if imgData is missing value then
    return "none"
end if
try
    set fRef to open for access (POSIX file "{tmp_str}") with write permission
    set eof fRef to 0
    write imgData to fRef
    close access fRef
    return "ok"
on error
    try
        close access (POSIX file "{tmp_str}")
    end try
    return "err"
end try
"#
    );
    let out = silent_command("osascript").args(["-e", &script]).output().ok()?;
    let ok = out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "ok";
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    let mut bytes = std::fs::read(&tmp).ok();
    // Convert TIFF/HEIC/PICT or other macOS formats to JPEG via built-in `sips`.
    let needs_sips = bytes
        .as_ref()
        .map(|b| {
            b.len() >= 128
                && !b.starts_with(&[0xFF, 0xD8, 0xFF])
                && !b.starts_with(&[0x89, b'P', b'N', b'G'])
                && !(b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP")
        })
        .unwrap_or(false);
    if needs_sips {
        let jpg_tmp = std::env::temp_dir().join("ember_local_art.jpg");
        let _ = std::fs::remove_file(&jpg_tmp);
        let sips_ok = silent_command("sips")
            .args([
                "-s",
                "format",
                "jpeg",
                "-Z",
                "512",
                tmp.to_string_lossy().as_ref(),
                "--out",
                jpg_tmp.to_string_lossy().as_ref(),
            ])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if sips_ok {
            if let Ok(converted) = std::fs::read(&jpg_tmp) {
                if converted.len() >= 128 {
                    bytes = Some(converted);
                }
            }
        }
        let _ = std::fs::remove_file(&jpg_tmp);
    }
    let _ = std::fs::remove_file(&tmp);
    bytes.filter(|b| b.len() >= 128)
}

fn extract_vlc_artwork(host: &str, port: u16, password: &str) -> Option<Vec<u8>> {
    if !cfg!(feature = "player-vlc") || password.is_empty() {
        return None;
    }
    let url = format!("http://{host}:{port}/art");
    let auth = format!("Basic {}", base64_encode(format!(":{password}").as_bytes()));
    let resp = ureq::get(&url)
        .set("Authorization", &auth)
        .timeout(Duration::from_secs(2))
        .call()
        .ok()?;
    read_response_capped(resp, 4 * 1024 * 1024)
}

fn extract_jellyfin_lan_artwork(cfg: &PlayersConfig) -> Option<Vec<u8>> {
    if !cfg!(feature = "player-jellyfin")
        || cfg.jellyfin.server_url.trim().is_empty()
        || cfg.jellyfin.api_key.trim().is_empty()
    {
        return None;
    }
    let base = normalize_jellyfin_url(&cfg.jellyfin.server_url);
    let url = format!("{base}/Sessions");
    let resp = ureq::get(&url)
        .set(
            "Authorization",
            &format!("MediaBrowser Token=\"{}\"", cfg.jellyfin.api_key),
        )
        .set("X-Emby-Token", &cfg.jellyfin.api_key)
        .timeout(Duration::from_secs(2))
        .call()
        .ok()?;
    let data: Value = resp.into_json().ok()?;
    let sessions = data.as_array()?;
    let want_user = cfg.jellyfin.username.trim().to_lowercase();
    let want_dev = cfg.jellyfin.device_name.trim().to_lowercase();

    for session in sessions {
        if !want_user.is_empty() {
            let u = session
                .get("UserName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if u != want_user {
                continue;
            }
        }
        if !want_dev.is_empty() {
            let d = session
                .get("DeviceName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if !d.contains(&want_dev) {
                continue;
            }
        }
        let item = match session.get("NowPlayingItem") {
            Some(i) if i.get("Type").and_then(Value::as_str) == Some("Audio") => i,
            _ => continue,
        };
        if session
            .pointer("/PlayState/IsPaused")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let mut candidate_ids = Vec::new();
        if let Some(aid) = item.get("AlbumId").and_then(Value::as_str) {
            candidate_ids.push(aid);
        }
        if let Some(id) = item.get("Id").and_then(Value::as_str) {
            if !candidate_ids.contains(&id) {
                candidate_ids.push(id);
            }
        }
        for item_id in candidate_ids {
            let img_url = format!("{base}/Items/{item_id}/Images/Primary?maxWidth=512&format=jpg");
            if let Ok(img_resp) = ureq::get(&img_url)
                .set(
                    "Authorization",
                    &format!("MediaBrowser Token=\"{}\"", cfg.jellyfin.api_key),
                )
                .set("X-Emby-Token", &cfg.jellyfin.api_key)
                .timeout(Duration::from_secs(3))
                .call()
            {
                if let Some(bytes) = read_response_capped(img_resp, 4 * 1024 * 1024) {
                    return Some(bytes);
                }
            }
        }
        return None;
    }
    None
}

fn extract_linux_mpris_artwork(ignored_players: &[String]) -> Option<Vec<u8>> {
    if !cfg!(all(target_os = "linux", feature = "player-linux-mpris")) {
        return None;
    }
    let mut cmd = silent_command("playerctl");
    if !ignored_players.is_empty() {
        cmd.arg(format!("--ignore-player={}", ignored_players.join(",")));
    }
    cmd.args(["metadata", "mpris:artUrl"]);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let art_url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if let Some(rest) = art_url.strip_prefix("file://") {
        let path = percent_decode_path(rest);
        return std::fs::read(path).ok().filter(|b| b.len() >= 128);
    }
    if art_url.starts_with("http://") || art_url.starts_with("https://") {
        let resp = ureq::get(&art_url).timeout(Duration::from_secs(3)).call().ok()?;
        return read_response_capped(resp, 4 * 1024 * 1024);
    }
    None
}

fn extract_windows_smtc_artwork() -> Option<Vec<u8>> {
    if !cfg!(all(target_os = "windows", feature = "player-windows-smtc")) {
        return None;
    }
    let tmp = std::env::temp_dir().join("ember_local_art.dat");
    let _ = std::fs::remove_file(&tmp);
    let tmp_str = tmp.to_string_lossy().replace('\'', "''");
    let ps = format!(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
}})[0]
function Await($WinRtTask, $ResultType) {{
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
    $netTask.Result
}}
[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType=WindowsRuntime] | Out-Null
$mgr = Await ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])
$session = $mgr.GetCurrentSession()
if ($null -eq $session) {{ exit 1 }}
$media = Await ($session.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties])
if ($null -eq $media.Thumbnail) {{ exit 1 }}
$stream = Await ($media.Thumbnail.OpenReadAsync()) ([Windows.Storage.Streams.IRandomAccessStreamWithContentType])
$size = [uint32]$stream.Size
if ($size -lt 128) {{ exit 1 }}
$reader = New-Object Windows.Storage.Streams.DataReader($stream.GetInputStreamAt(0))
$loadOp = $reader.LoadAsync($size)
$asTaskLoad = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
}})[0].MakeGenericMethod([uint32])
$t = $asTaskLoad.Invoke($null, @($loadOp))
$t.Wait(-1) | Out-Null
$bytes = New-Object byte[] $size
$reader.ReadBytes($bytes)
[System.IO.File]::WriteAllBytes('{tmp_str}', $bytes)
"#
    );
    let out = silent_command("pwsh")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .output()
        .or_else(|_| {
            silent_command("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
                .output()
        })
        .ok()?;
    let bytes = if out.status.success() {
        std::fs::read(&tmp).ok()
    } else {
        None
    };
    let _ = std::fs::remove_file(&tmp);
    bytes.filter(|b| b.len() >= 128)
}

/// Attempts to pull embedded/local album art directly from the active player or file.
/// Runs on the background artwork thread so track polling stays instant.
pub fn extract_local_artwork(source: &str, cfg: &PlayersConfig) -> Option<Vec<u8>> {
    if source == "Apple Music" {
        if let Some(bytes) = extract_apple_music_artwork() {
            return Some(bytes);
        }
    }
    if source == "VLC" {
        if let Some(bytes) = extract_vlc_artwork(&cfg.vlc.host, cfg.vlc.port, &cfg.vlc.password) {
            return Some(bytes);
        }
    }
    if source.starts_with("Jellyfin") {
        if let Some(bytes) = extract_jellyfin_lan_artwork(cfg) {
            return Some(bytes);
        }
    }
    if cfg!(target_os = "windows") && source != "ListenBrainz" {
        if let Some(bytes) = extract_windows_smtc_artwork() {
            return Some(bytes);
        }
    }
    if cfg!(target_os = "linux") && source != "ListenBrainz" && !source.starts_with("Jellyfin") {
        if let Some(bytes) = extract_linux_mpris_artwork(&cfg.linux_mpris.ignored_players) {
            return Some(bytes);
        }
    }
    None
}
