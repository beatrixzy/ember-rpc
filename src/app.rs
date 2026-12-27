use crate::artwork::{fetch_free_metadata, fnv1a_64, upload_local_artwork, EnrichedMeta};
use crate::config::AppConfig;
use crate::discord_ipc::{build_listening_activity, DiscordIPCClient};
use crate::models::TrackInfo;
use crate::players::{extract_local_artwork, poll_source};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_sec() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[derive(Serialize, Deserialize)]
struct PersistedState {
    identity_key: (String, String, String),
    started_at: f64,
    saved_at: f64,
}

pub struct RpcCore {
    pub config: AppConfig,
    pub config_path: Option<PathBuf>,
    state_path: Option<PathBuf>,
    pub ipc: DiscordIPCClient,
    pub current_track: Option<TrackInfo>,
    last_track_key: Option<(String, String, String)>,
    last_source: Option<String>,
    track_started_at: Option<f64>,
    last_pos_sent: Option<f64>,
    last_update_time: f64,
    idle_since: Option<f64>,
    pub presence_active: bool,
    pub force_resync: bool,
    pub logs: VecDeque<String>,
    art_cache: HashMap<(String, String, String), EnrichedMeta>,
    art_failures: HashMap<(String, String, String), (u8, f64)>,
    local_art_url_cache: HashMap<u64, String>,
    enrich_inflight: HashSet<(String, String, String)>,
}

impl RpcCore {
    pub fn new(config: AppConfig, config_path: Option<PathBuf>) -> Self {
        let state_path = config_path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.join("rpc_state.json")));
        let ipc = DiscordIPCClient::new(config.discord.client_id.clone(), config.discord.pipe_index);
        let mut core = Self {
            config,
            config_path,
            state_path,
            ipc,
            current_track: None,
            last_track_key: None,
            last_source: None,
            track_started_at: None,
            last_pos_sent: None,
            last_update_time: 0.0,
            idle_since: None,
            presence_active: false,
            force_resync: true,
            logs: VecDeque::with_capacity(120),
            art_cache: HashMap::new(),
            art_failures: HashMap::new(),
            local_art_url_cache: HashMap::new(),
            enrich_inflight: HashSet::new(),
        };
        core.load_persisted_state();
        core
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        let line = msg.into();
        eprintln!("{line}");
        if self.logs.len() >= 100 {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }

    fn load_persisted_state(&mut self) {
        let Some(ref path) = self.state_path else {
            return;
        };
        if let Ok(text) = fs::read_to_string(path) {
            if let Ok(st) = serde_json::from_str::<PersistedState>(&text) {
                if now_sec() - st.saved_at <= 3600.0 {
                    self.last_track_key = Some(st.identity_key);
                    self.track_started_at = Some(st.started_at);
                }
            }
        }
    }

    fn save_persisted_state(&self, track: Option<&TrackInfo>) {
        let Some(ref path) = self.state_path else {
            return;
        };
        match track {
            None => {
                let _ = fs::remove_file(path);
            }
            Some(t) => {
                let st = PersistedState {
                    identity_key: t.identity_key(),
                    started_at: self.track_started_at.unwrap_or_else(now_sec),
                    saved_at: now_sec(),
                };
                if let Ok(json) = serde_json::to_string(&st) {
                    let _ = fs::write(path, json);
                }
            }
        }
    }

    pub fn force_reconnect(&mut self) {
        self.ipc.close();
        self.presence_active = false;
        self.force_resync = true;
        self.log("[Phoenix] Manual reconnect requested — re-syncing IPC.");
    }

    fn needs_rpc_update(&self, track: &TrackInfo, now: f64) -> bool {
        if self.force_resync || !self.presence_active {
            return true;
        }
        if self.last_track_key.as_ref() != Some(&track.identity_key())
            || self.last_source.as_deref() != Some(track.source.as_str())
        {
            return true;
        }
        if self.config.resync_interval_sec > 0.0
            && (now - self.last_update_time) >= self.config.resync_interval_sec
        {
            return true;
        }
        if let (Some(pos), Some(last_pos)) = (track.position_sec, self.last_pos_sent) {
            if self.last_update_time > 0.0 {
                let expected = last_pos + (now - self.last_update_time);
                if (pos - expected).abs() > 3.0 {
                    return true;
                }
            }
        }
        false
    }

    fn push_activity(&mut self, track: &TrackInfo, now: f64) -> Result<(), String> {
        let activity = build_listening_activity(track, self.track_started_at, &self.config.discord);
        let was_same = self.presence_active
            && self.last_track_key.as_ref() == Some(&track.identity_key())
            && self.last_source.as_deref() == Some(track.source.as_str());

        self.ipc.set_activity(Some(activity))?;
        self.presence_active = true;
        self.force_resync = false;
        self.last_track_key = Some(track.identity_key());
        self.last_source = Some(track.source.clone());
        self.last_pos_sent = track.position_sec;
        self.last_update_time = now;
        self.save_persisted_state(Some(track));

        if !was_same {
            let alb = if track.album.is_empty() {
                String::new()
            } else {
                format!(" ({})", track.album)
            };
            self.log(format!("[{}] {} — {}{}", track.source, track.artist, track.title, alb));
        }
        Ok(())
    }
}

/// Runs one poll + non-blocking artwork (local-first, strict metadata fallback) + Discord Phoenix sync tick.
pub fn run_tick(shared: &Arc<Mutex<RpcCore>>) -> Option<TrackInfo> {
    let players_cfg = {
        let g = shared.lock().unwrap();
        g.config.players.clone()
    };

    // Poll outside the mutex so the GUI stays 100% responsive
    let mut detected: Option<TrackInfo> = None;
    for name in &players_cfg.priority {
        if let Some(t) = poll_source(name, &players_cfg) {
            if t.is_playing {
                detected = Some(t);
                break;
            }
        }
    }

    let now = now_sec();
    let mut core = shared.lock().unwrap();

    let Some(mut track) = detected else {
        core.current_track = None;
        if core.presence_active {
            let idle_start = *core.idle_since.get_or_insert(now);
            if now - idle_start >= core.config.clear_after_idle_sec {
                core.log("[RPC] Playback stopped — clearing Discord Rich Presence.");
                core.ipc.clear_activity();
                core.presence_active = false;
                core.last_track_key = None;
                core.last_source = None;
                core.track_started_at = None;
                core.save_persisted_state(None);
            }
        }
        return None;
    };

    core.idle_since = None;

    // Apply cached cover art immediately, or resolve in a background thread (0ms lag!)
    let key = track.identity_key();
    let can_retry = match core.art_failures.get(&key) {
        None => true,
        Some(&(attempts, last_try)) => attempts < 2 && (now - last_try) >= 10.0,
    };

    if let Some(meta) = core.art_cache.get(&key).cloned() {
        track = track.with_enrichment(meta.artwork_url, meta.track_url, meta.album, meta.duration_sec);
    } else if track.artwork_url.is_none()
        && can_retry
        && (core.config.artwork.prefer_local_artwork
            || core.config.artwork.use_itunes
            || core.config.artwork.use_deezer
            || core.config.artwork.use_musicbrainz)
        && !core.enrich_inflight.contains(&key)
    {
        core.enrich_inflight.insert(key.clone());
        let shared_bg = Arc::clone(shared);
        let art_cfg = core.config.artwork.clone();
        let players_bg = core.config.players.clone();
        let source = track.source.clone();
        let artist = track.artist.clone();
        let title = track.title.clone();
        let album = track.album.clone();
        let key_bg = key.clone();

        thread::spawn(move || {
            let mut meta = EnrichedMeta::default();

            // Priority 1: Pull embedded/local artwork directly from the playing file/player.
            if art_cfg.prefer_local_artwork {
                if let Some(raw_bytes) = extract_local_artwork(&source, &players_bg) {
                    let hash = fnv1a_64(&raw_bytes);
                    let cached_url = {
                        let g = shared_bg.lock().unwrap();
                        g.local_art_url_cache.get(&hash).cloned()
                    };
                    if let Some(url) = cached_url {
                        meta.artwork_url = Some(url);
                        meta.art_source = Some("local (cached)".to_string());
                    } else {
                        match upload_local_artwork(&raw_bytes) {
                            Ok(url) => {
                                let mut g = shared_bg.lock().unwrap();
                                if g.local_art_url_cache.len() > 256 {
                                    g.local_art_url_cache.clear();
                                }
                                g.local_art_url_cache.insert(hash, url.clone());
                                meta.artwork_url = Some(url);
                                meta.art_source = Some("local".to_string());
                            }
                            Err(err) => {
                                let mut g = shared_bg.lock().unwrap();
                                g.log(format!("[Art] Local cover ({} B) upload failed ({err}) — trying metadata", raw_bytes.len()));
                            }
                        }
                    }
                }
            }

            // Priority 2: Fallback to strict-matched metadata servers (iTunes / Deezer / MusicBrainz).
            if meta.artwork_url.is_none() {
                meta = fetch_free_metadata(&artist, &title, &album, &art_cfg);
            }

            let mut g = shared_bg.lock().unwrap();
            g.enrich_inflight.remove(&key_bg);

            if meta.artwork_url.is_some() {
                if g.art_cache.len() > 512 {
                    g.art_cache.clear();
                }
                let src_label = meta
                    .art_source
                    .clone()
                    .unwrap_or_else(|| "metadata".to_string());
                g.art_failures.remove(&key_bg);
                let url_dbg = meta.artwork_url.clone().unwrap_or_default();
                g.art_cache.insert(key_bg.clone(), meta);
                g.log(format!("[Art] Using {src_label} cover for {artist} — {title} ({url_dbg})"));
                if let Some(ref cur) = g.current_track {
                    if cur.identity_key() == key_bg {
                        g.force_resync = true;
                    }
                }
            } else {
                let attempts = g
                    .art_failures
                    .get(&key_bg)
                    .map(|(a, _)| a.saturating_add(1))
                    .unwrap_or(1);
                if g.art_failures.len() > 256 {
                    g.art_failures.clear();
                }
                g.art_failures.insert(key_bg.clone(), (attempts, now_sec()));
                if attempts == 1 {
                    g.log(format!("[Art] No cover found yet for {artist} — {title} (will retry once)"));
                } else {
                    g.log(format!("[Art] No cover found for {artist} — {title}"));
                }
            }
        });
    }

    core.current_track = Some(track.clone());
    if core.last_track_key.as_ref() != Some(&key) || core.track_started_at.is_none() {
        core.track_started_at = Some(now - track.position_sec.unwrap_or(0.0));
    }

    if !core.ipc.is_connected() {
        if core.presence_active {
            core.log("[Phoenix] Connection lost — reconnecting to restore current song.");
            core.presence_active = false;
        }
        match core.ipc.connect() {
            Ok(_) => {
                core.force_resync = true;
                let user = core.ipc.connected_user.clone().unwrap_or_else(|| "unknown".into());
                let ep = core.ipc.endpoint().unwrap_or_default();
                core.log(format!("[Phoenix] Connected as {user} ({ep})"));
            }
            Err(_) => return Some(track),
        }
    }

    if core.needs_rpc_update(&track, now) {
        if let Err(err) = core.push_activity(&track, now) {
            core.log(format!("[Phoenix] IPC dropped ({err}) — attempting immediate recovery."));
            core.ipc.close();
            core.presence_active = false;
            core.force_resync = true;
            if core.ipc.connect().is_ok() && core.push_activity(&track, now).is_ok() {
                core.log("[Phoenix] Recovered presence for current song.");
            }
        }
    }

    Some(track)
}
