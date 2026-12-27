use crate::config::ArtworkConfig;
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct EnrichedMeta {
    pub artwork_url: Option<String>,
    pub track_url: Option<String>,
    pub album: Option<String>,
    pub duration_sec: Option<f64>,
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn query_itunes(term: &str) -> Option<EnrichedMeta> {
    let url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit=1",
        percent_encode(term)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "ember-rpc/1.0")
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?;
    let json = resp.into_json::<Value>().ok()?;
    let top = json.pointer("/results/0")?;
    let mut meta = EnrichedMeta::default();
    if let Some(art) = top.get("artworkUrl100").and_then(Value::as_str) {
        meta.artwork_url = Some(art.replace("100x100bb", "600x600bb"));
    }
    meta.track_url = top
        .get("trackViewUrl")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    meta.album = top
        .get("collectionName")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    meta.duration_sec = top
        .get("trackTimeMillis")
        .and_then(Value::as_f64)
        .map(|ms| ms / 1000.0);
    Some(meta)
}

pub fn fetch_free_metadata(
    artist: &str,
    title: &str,
    album: &str,
    cfg: &ArtworkConfig,
) -> EnrichedMeta {
    let mut meta = EnrichedMeta::default();

    if cfg.use_itunes {
        let with_album = [artist, title, album]
            .iter()
            .filter(|s| !s.trim().is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        let artist_title = [artist, title]
            .iter()
            .filter(|s| !s.trim().is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ");

        if let Some(found) = query_itunes(&with_album).or_else(|| {
            if artist_title != with_album {
                query_itunes(&artist_title)
            } else {
                None
            }
        }) {
            meta = found;
        }
    }

    if meta.artwork_url.is_none() && cfg.use_deezer {
        let q = format!("{artist} {title}");
        let url = format!(
            "https://api.deezer.com/search?q={}&limit=1",
            percent_encode(&q)
        );
        if let Ok(resp) = ureq::get(&url)
            .set("User-Agent", "ember-rpc/1.0")
            .timeout(Duration::from_secs(3))
            .call()
        {
            if let Ok(json) = resp.into_json::<Value>() {
                if let Some(top) = json.pointer("/data/0") {
                    meta.artwork_url = top
                        .pointer("/album/cover_xl")
                        .or_else(|| top.pointer("/album/cover_big"))
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    if meta.track_url.is_none() {
                        meta.track_url = top
                            .get("link")
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                    }
                }
            }
        }
    }

    if meta.artwork_url.is_none() && cfg.use_musicbrainz {
        let q = format!("recording:\"{title}\" AND artist:\"{artist}\"");
        let url = format!(
            "https://musicbrainz.org/ws/2/recording/?query={}&fmt=json&limit=1",
            percent_encode(&q)
        );
        if let Ok(resp) = ureq::get(&url)
            .set("User-Agent", "ember-rpc/1.0 (https://github.com/local/ember-rpc)")
            .timeout(Duration::from_secs(3))
            .call()
        {
            if let Ok(json) = resp.into_json::<Value>() {
                if let Some(rel_id) = json
                    .pointer("/recordings/0/releases/0/id")
                    .and_then(Value::as_str)
                {
                    meta.artwork_url = Some(format!(
                        "https://coverartarchive.org/release/{rel_id}/front-500"
                    ));
                }
            }
        }
    }

    meta
}
