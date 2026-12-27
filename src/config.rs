use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub headless: bool,
    pub discord: DiscordConfig,
    pub artwork: ArtworkConfig,
    pub players: PlayersConfig,
    pub poll_interval_sec: f64,
    pub resync_interval_sec: f64,
    pub clear_after_idle_sec: f64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            headless: false,
            discord: DiscordConfig::default(),
            artwork: ArtworkConfig::default(),
            players: PlayersConfig::default(),
            poll_interval_sec: 1.0,
            resync_interval_sec: 15.0,
            clear_after_idle_sec: 10.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordConfig {
    pub client_id: String,
    pub status_display_type: u8,
    pub fallback_large_image: String,
    pub show_source_in_large_text: bool,
    pub show_buttons: bool,
    pub button_label: String,
    pub pipe_index: Option<u8>,
}

impl Default for DiscordConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            status_display_type: 1,
            fallback_large_image: String::new(),
            show_source_in_large_text: true,
            show_buttons: true,
            button_label: "View Track".to_string(),
            pipe_index: None,
        }
    }
}

impl DiscordConfig {
    pub fn has_valid_client_id(&self) -> bool {
        let id = self.client_id.trim();
        !id.is_empty() && !id.contains("YOUR_DISCORD") && id.chars().all(|c| c.is_ascii_digit())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtworkConfig {
    pub prefer_local_artwork: bool,
    pub use_itunes: bool,
    pub use_deezer: bool,
    pub use_musicbrainz: bool,
}

impl Default for ArtworkConfig {
    fn default() -> Self {
        Self {
            prefer_local_artwork: true,
            use_itunes: true,
            use_deezer: true,
            use_musicbrainz: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayersConfig {
    pub priority: Vec<String>,
    pub apple_music: SimpleToggle,
    pub vlc: VlcConfig,
    pub jellyfin: JellyfinConfig,
    pub windows_smtc: WindowsSmtcConfig,
    pub linux_mpris: LinuxMprisConfig,
    pub listenbrainz: UsernameSourceConfig,
}

impl Default for PlayersConfig {
    fn default() -> Self {
        Self {
            priority: vec![
                "apple_music".to_string(),
                "jellyfin".to_string(),
                "vlc".to_string(),
                "windows_smtc".to_string(),
                "linux_mpris".to_string(),
                "listenbrainz".to_string(),
            ],
            apple_music: SimpleToggle { enabled: true },
            vlc: VlcConfig::default(),
            jellyfin: JellyfinConfig::default(),
            windows_smtc: WindowsSmtcConfig::default(),
            linux_mpris: LinuxMprisConfig::default(),
            listenbrainz: UsernameSourceConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SimpleToggle {
    pub enabled: bool,
}

impl Default for SimpleToggle {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VlcConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub password: String,
}

impl Default for VlcConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            host: "127.0.0.1".to_string(),
            port: 8080,
            password: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct JellyfinConfig {
    pub enabled: bool,
    pub server_url: String,
    pub api_key: String,
    pub username: String,
    pub device_name: String,
}

impl Default for JellyfinConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: "http://192.168.1.100:8096".to_string(),
            api_key: String::new(),
            username: String::new(),
            device_name: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsSmtcConfig {
    pub enabled: bool,
    pub ignored_apps: Vec<String>,
}

impl Default for WindowsSmtcConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ignored_apps: vec!["spotify".to_string()],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LinuxMprisConfig {
    pub enabled: bool,
    pub ignored_players: Vec<String>,
}

impl Default for LinuxMprisConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ignored_players: vec!["spotify".to_string()],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UsernameSourceConfig {
    pub enabled: bool,
    pub username: String,
}

/// Resolves config.json automatically with zero CLI usage:
/// 1) Portable `config.json` next to the executable if present
/// 2) Standard OS app config dir (`~/Library/Application Support/ember-rpc/config.json`, `%APPDATA%\ember-rpc\config.json`, etc.)
pub fn default_config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let portable = dir.join("config.json");
            if portable.exists() {
                return portable;
            }
        }
    }
    if let Some(base) = dirs::config_dir() {
        return base.join("ember-rpc").join("config.json");
    }
    PathBuf::from("config.json")
}

pub fn load_or_create_config(path: &Path) -> AppConfig {
    if path.exists() {
        if let Ok(text) = fs::read_to_string(path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&text) {
                return cfg;
            }
        }
    }
    // Seamless one-time migration from earlier phoenix-music-rpc config if present
    if let Some(base) = dirs::config_dir() {
        let legacy = base.join("phoenix-music-rpc").join("config.json");
        if legacy.exists() {
            if let Ok(text) = fs::read_to_string(&legacy) {
                if let Ok(cfg) = serde_json::from_str::<AppConfig>(&text) {
                    let _ = save_config(path, &cfg);
                    return cfg;
                }
            }
        }
    }
    let cfg = AppConfig::default();
    let _ = save_config(path, &cfg);
    cfg
}

pub fn save_config(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
        }
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Failed to serialize config: {e}"))?;
    fs::write(path, format!("{json}\n")).map_err(|e| format!("Failed to write config: {e}"))
}
