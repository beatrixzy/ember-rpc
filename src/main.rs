// Suppresses the Windows console window by default (pass `--features console` to attach one for debugging).
#![cfg_attr(all(windows, not(feature = "console")), windows_subsystem = "windows")]

mod app;
mod artwork;
mod config;
mod discord_ipc;
#[cfg(feature = "gui")]
mod gui;
mod models;
mod players;

use crate::app::{run_tick, RpcCore};
use crate::config::{default_config_path, load_or_create_config};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut config_path = default_config_path();
    let mut force_headless = false;
    let mut force_gui = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--headless" => force_headless = true,
            "--gui" => force_gui = true,
            "--config" => {
                if i + 1 < args.len() {
                    config_path = PathBuf::from(&args[i + 1]);
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }

    let cfg = load_or_create_config(&config_path);
    let poll_ms = ((cfg.poll_interval_sec.max(0.5)) * 1000.0) as u64;

    let gui_compiled = cfg!(feature = "gui");
    // Pure CLI headless only when built without `gui` or explicitly passed `--headless`.
    // When `cfg.headless` ("Start Minimized to Tray") is enabled in GUI builds, launch hidden to the system tray
    // so the user can always open or quit Ember from the menu bar / tray icon.
    let cli_headless = !gui_compiled || (force_headless && cfg.discord.has_valid_client_id());
    #[cfg(feature = "gui")]
    let start_minimized = cfg.headless && !force_gui && cfg.discord.has_valid_client_id();
    #[cfg(not(feature = "gui"))]
    let _ = force_gui;

    let shared = Arc::new(Mutex::new(RpcCore::new(cfg, Some(config_path))));
    let running = Arc::new(AtomicBool::new(true));

    let r_sig = Arc::clone(&running);
    let _ = ctrlc::set_handler(move || {
        r_sig.store(false, Ordering::SeqCst);
    });

    if cli_headless {
        {
            let mut core = shared.lock().unwrap();
            core.log(format!(
                "[RPC] Running headless (poll every {:.1}s).",
                poll_ms as f64 / 1000.0
            ));
        }
        while running.load(Ordering::SeqCst) {
            run_tick(&shared);
            thread::sleep(Duration::from_millis(poll_ms));
        }
        let mut core = shared.lock().unwrap();
        core.ipc.clear_activity();
        core.ipc.close();
        return ExitCode::SUCCESS;
    }

    #[cfg(feature = "gui")]
    {
        let shared_bg = Arc::clone(&shared);
        let running_bg = Arc::clone(&running);
        let bg_handle = thread::spawn(move || {
            while running_bg.load(Ordering::SeqCst) {
                let has_id = {
                    let core = shared_bg.lock().unwrap();
                    core.config.discord.has_valid_client_id()
                };
                if has_id {
                    run_tick(&shared_bg);
                }
                thread::sleep(Duration::from_millis(poll_ms));
            }
        });

        let res = gui::run_native_gui(Arc::clone(&shared), Arc::clone(&running), start_minimized);
        running.store(false, Ordering::SeqCst);
        let _ = bg_handle.join();

        if let Err(e) = res {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::discord_ipc::{build_listening_activity, ACTIVITY_TYPE_LISTENING};
    use crate::models::parse_filename_artist_title;
    use crate::players::{parse_apple_music_output, parse_jellyfin_sessions, parse_vlc_http_status};
    use serde_json::json;

    #[test]
    fn test_filename_and_apple_music_parser() {
        assert_eq!(
            parse_filename_artist_title("Daft Punk - Voyager.flac"),
            ("Daft Punk".into(), "Voyager".into())
        );
        let t = parse_apple_music_output(
            "playing\x1fVeridis Quo\x1fDaft Punk\x1fDiscovery\x1f345.2\x1f42.5",
        )
        .expect("should parse");
        assert_eq!(t.title, "Veridis Quo");
        assert_eq!(t.artist, "Daft Punk");
        assert_eq!(t.source, "Apple Music");
    }

    #[test]
    fn test_vlc_and_jellyfin_parsers() {
        let vlc = json!({
            "state": "playing",
            "time": 40,
            "length": 180,
            "information": { "category": { "meta": { "title": "Nights", "artist": "Frank Ocean", "album": "Blonde" } } }
        });
        let t1 = parse_vlc_http_status(&vlc).expect("vlc track");
        assert_eq!(t1.title, "Nights");

        let jf = vec![json!({
            "UserName": "jackson",
            "Client": "Finamp",
            "PlayState": { "IsPaused": false, "PositionTicks": 200_000_000 },
            "NowPlayingItem": {
                "Type": "Audio", "Id": "1", "AlbumId": "2",
                "Name": "Windowlicker", "Artists": ["Aphex Twin"],
                "Album": "Windowlicker EP", "RunTimeTicks": 3_670_000_000i64
            }
        })];
        let t2 = parse_jellyfin_sessions(&jf, "http://192.168.4.177:8096", "jackson", "")
            .expect("jellyfin track");
        assert_eq!(t2.source, "Jellyfin (Finamp)");
        assert!(t2.artwork_url.is_none());
    }

    #[test]
    fn test_listening_activity_payload() {
        let t = parse_apple_music_output("playing\x1fX\x1fArtist\x1fAlbum\x1f200\x1f50").unwrap();
        let act = build_listening_activity(&t, None, &AppConfig::default().discord);
        assert_eq!(act["type"], json!(ACTIVITY_TYPE_LISTENING));
        assert!(act["details"].as_str().unwrap().chars().count() >= 2);
        assert!(act["timestamps"]["start"].is_i64());
        assert!(act["timestamps"]["end"].is_i64());
    }
}
