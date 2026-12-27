use crate::config::ArtworkConfig;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct EnrichedMeta {
    pub artwork_url: Option<String>,
    pub track_url: Option<String>,
    pub album: Option<String>,
    pub duration_sec: Option<f64>,
    pub art_source: Option<String>,
}

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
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

fn fold_latin_char(ch: char) -> char {
    match ch {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => 'a',
        'é' | 'è' | 'ê' | 'ë' | 'ē' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'ī' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => 'o',
        'ú' | 'ù' | 'û' | 'ü' | 'ū' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        'ý' | 'ÿ' => 'y',
        'ž' => 'z',
        'š' => 's',
        'č' => 'c',
        _ => ch,
    }
}

fn strip_trailing_tags(s: &str) -> &str {
    let low = s.to_lowercase();
    let markers = [
        " - remaster",
        " - 20",
        " - 19",
        " - live",
        " - radio edit",
        " - single",
        " - deluxe",
        " - bonus",
        " - explicit",
        " - mono",
        " - stereo",
        " - acoustic",
        " - instrumental",
        " feat. ",
        " ft. ",
        " featuring ",
    ];
    let mut cut = s.len();
    for m in markers {
        if let Some(idx) = low.find(m) {
            if idx > 0 && idx < cut {
                cut = idx;
            }
        }
    }
    &s[..cut]
}

/// Normalizes a music title/artist/album string for accurate fuzzy comparison and clean API queries:
/// strips parenthetical/bracketed tags and edition suffixes, folds accents,
/// lowercases, and keeps only alphanumeric tokens.
fn normalize_meta(s: &str) -> String {
    let trimmed = strip_trailing_tags(s);
    let mut cleaned = String::with_capacity(trimmed.len());
    let mut depth_paren = 0u32;
    let mut depth_bracket = 0u32;
    for ch in trimmed.chars() {
        match ch {
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            '[' => depth_bracket += 1,
            ']' => depth_bracket = depth_bracket.saturating_sub(1),
            _ if depth_paren == 0 && depth_bracket == 0 => {
                if ch.is_alphanumeric() {
                    for lc in ch.to_lowercase() {
                        cleaned.push(fold_latin_char(lc));
                    }
                } else {
                    cleaned.push(' ');
                }
            }
            _ => {}
        }
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extracts the primary artist for clean search queries (e.g. "Nujabes/Cise Starr" -> "nujabes").
fn primary_artist_query(artist: &str) -> String {
    let mut head = artist;
    for sep in ["/", ",", "&", ";"] {
        if let Some((first, _)) = head.split_once(sep) {
            if first.trim().len() >= 2 {
                head = first;
            }
        }
    }
    normalize_meta(head)
}

fn token_overlap_ratio(a: &str, b: &str) -> f32 {
    let sa: HashSet<&str> = a.split_whitespace().collect();
    let sb: HashSet<&str> = b.split_whitespace().collect();
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let common = sa.intersection(&sb).count() as f32;
    common / (sa.len().min(sb.len()) as f32)
}

fn field_score(want: &str, got: &str) -> i32 {
    let w = normalize_meta(want);
    let g = normalize_meta(got);
    if w.is_empty() || g.is_empty() {
        return 0;
    }
    if w == g {
        return 50;
    }
    let wc: String = w.chars().filter(|c| !c.is_whitespace()).collect();
    let gc: String = g.chars().filter(|c| !c.is_whitespace()).collect();
    if !wc.is_empty() && wc == gc {
        return 45;
    }
    if g.contains(&w)
        || w.contains(&g)
        || (!wc.is_empty() && !gc.is_empty() && (gc.contains(&wc) || wc.contains(&gc)))
    {
        return 35;
    }
    let ratio = token_overlap_ratio(&w, &g);
    if ratio >= 0.75 {
        25
    } else if ratio >= 0.5 {
        12
    } else {
        -100
    }
}

fn is_generic_artist(artist: &str) -> bool {
    let a = artist.trim().to_lowercase();
    a.is_empty()
        || a == "unknown artist"
        || a == "various artists"
        || a == "various"
        || a.contains("soundtrack")
}

fn artist_field_score(want_artist: &str, got_artist: &str) -> i32 {
    if is_generic_artist(want_artist) {
        return 15;
    }
    let mut best = field_score(want_artist, got_artist);
    for sep in [",", "&", "/", ";"] {
        if want_artist.contains(sep) {
            for part in want_artist.split(sep) {
                let p = part.trim();
                if p.len() >= 2 {
                    best = best.max(field_score(p, got_artist));
                }
            }
        }
    }
    best
}

/// Scores a candidate track result against the playing track.
/// Returns `None` if either title or artist fails to match, preventing wrong cover art.
fn score_candidate(
    want_artist: &str,
    want_title: &str,
    want_album: &str,
    got_artist: &str,
    got_title: &str,
    got_album: &str,
) -> Option<i32> {
    let title_s = field_score(want_title, got_title);
    if title_s <= 0 {
        return None;
    }
    let artist_s = artist_field_score(want_artist, got_artist);
    if artist_s <= 0 {
        return None;
    }
    let album_s = if want_album.trim().is_empty() {
        0
    } else {
        field_score(want_album, got_album).max(0)
    };
    Some(title_s + artist_s + album_s)
}

fn score_album_candidate(
    want_artist: &str,
    want_album: &str,
    got_artist: &str,
    got_album: &str,
) -> Option<i32> {
    let album_s = field_score(want_album, got_album);
    if album_s <= 0 {
        return None;
    }
    let artist_s = artist_field_score(want_artist, got_artist);
    if artist_s > 0 {
        Some(album_s + artist_s)
    } else if album_s >= 45 && is_generic_artist(got_artist) {
        Some(album_s + 10)
    } else {
        None
    }
}

fn query_itunes(
    term: &str,
    want_artist: &str,
    want_title: &str,
    want_album: &str,
) -> Option<EnrichedMeta> {
    let url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit=10",
        percent_encode(term)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "ember-rpc/1.0")
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?;
    let json = resp.into_json::<Value>().ok()?;
    let results = json.get("results")?.as_array()?;

    let mut best: Option<(i32, &Value)> = None;
    for item in results {
        let got_artist = item.get("artistName").and_then(Value::as_str).unwrap_or("");
        let got_title = item.get("trackName").and_then(Value::as_str).unwrap_or("");
        let got_album = item
            .get("collectionName")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(score) = score_candidate(
            want_artist,
            want_title,
            want_album,
            got_artist,
            got_title,
            got_album,
        ) {
            if best.map(|(s, _)| score > s).unwrap_or(true) {
                best = Some((score, item));
            }
        }
    }

    let (_, top) = best?;
    let mut meta = EnrichedMeta::default();
    if let Some(art) = top.get("artworkUrl100").and_then(Value::as_str) {
        meta.artwork_url = Some(art.replace("100x100bb", "600x600bb"));
        meta.art_source = Some("iTunes".to_string());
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

fn query_itunes_album(want_artist: &str, want_album: &str) -> Option<EnrichedMeta> {
    let clean_album = normalize_meta(want_album);
    if clean_album.is_empty() {
        return None;
    }
    let clean_artist = primary_artist_query(want_artist);
    let term = if is_generic_artist(want_artist) || clean_artist.is_empty() {
        clean_album
    } else {
        format!("{clean_artist} {clean_album}")
    };
    let url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=album&limit=8",
        percent_encode(&term)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "ember-rpc/1.0")
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?;
    let json = resp.into_json::<Value>().ok()?;
    let results = json.get("results")?.as_array()?;

    let mut best: Option<(i32, &Value)> = None;
    for item in results {
        let got_artist = item.get("artistName").and_then(Value::as_str).unwrap_or("");
        let got_album = item
            .get("collectionName")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(score) = score_album_candidate(want_artist, want_album, got_artist, got_album) {
            if best.map(|(s, _)| score > s).unwrap_or(true) {
                best = Some((score, item));
            }
        }
    }

    let (_, top) = best?;
    let mut meta = EnrichedMeta::default();
    if let Some(art) = top.get("artworkUrl100").and_then(Value::as_str) {
        meta.artwork_url = Some(art.replace("100x100bb", "600x600bb"));
        meta.art_source = Some("iTunes (album)".to_string());
    }
    meta.track_url = top
        .get("collectionViewUrl")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    Some(meta)
}

fn query_deezer(want_artist: &str, want_title: &str, want_album: &str) -> Option<EnrichedMeta> {
    let clean_title = normalize_meta(want_title);
    let clean_artist = primary_artist_query(want_artist);
    let q = if is_generic_artist(want_artist) || clean_artist.is_empty() {
        clean_title
    } else {
        format!("{clean_artist} {clean_title}")
    };
    let url = format!(
        "https://api.deezer.com/search?q={}&limit=10",
        percent_encode(&q)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "ember-rpc/1.0")
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?;
    let json = resp.into_json::<Value>().ok()?;
    let items = json.get("data")?.as_array()?;

    let mut best: Option<(i32, &Value)> = None;
    for item in items {
        let got_artist = item
            .pointer("/artist/name")
            .and_then(Value::as_str)
            .unwrap_or("");
        let got_title = item.get("title").and_then(Value::as_str).unwrap_or("");
        let got_album = item
            .pointer("/album/title")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(score) = score_candidate(
            want_artist,
            want_title,
            want_album,
            got_artist,
            got_title,
            got_album,
        ) {
            if best.map(|(s, _)| score > s).unwrap_or(true) {
                best = Some((score, item));
            }
        }
    }

    let (_, top) = best?;
    let mut meta = EnrichedMeta::default();
    meta.artwork_url = top
        .pointer("/album/cover_xl")
        .or_else(|| top.pointer("/album/cover_big"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    if meta.artwork_url.is_some() {
        meta.art_source = Some("Deezer".to_string());
    }
    meta.track_url = top.get("link").and_then(Value::as_str).map(ToString::to_string);
    Some(meta)
}

fn query_deezer_album(want_artist: &str, want_album: &str) -> Option<EnrichedMeta> {
    let clean_album = normalize_meta(want_album);
    if clean_album.is_empty() {
        return None;
    }
    let clean_artist = primary_artist_query(want_artist);
    let q = if is_generic_artist(want_artist) || clean_artist.is_empty() {
        clean_album
    } else {
        format!("{clean_artist} {clean_album}")
    };
    let url = format!(
        "https://api.deezer.com/search/album?q={}&limit=8",
        percent_encode(&q)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "ember-rpc/1.0")
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?;
    let json = resp.into_json::<Value>().ok()?;
    let items = json.get("data")?.as_array()?;

    let mut best: Option<(i32, &Value)> = None;
    for item in items {
        let got_artist = item
            .pointer("/artist/name")
            .and_then(Value::as_str)
            .unwrap_or("");
        let got_album = item.get("title").and_then(Value::as_str).unwrap_or("");
        if let Some(score) = score_album_candidate(want_artist, want_album, got_artist, got_album) {
            if best.map(|(s, _)| score > s).unwrap_or(true) {
                best = Some((score, item));
            }
        }
    }

    let (_, top) = best?;
    let mut meta = EnrichedMeta::default();
    meta.artwork_url = top
        .get("cover_xl")
        .or_else(|| top.get("cover_big"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    if meta.artwork_url.is_some() {
        meta.art_source = Some("Deezer (album)".to_string());
    }
    meta.track_url = top.get("link").and_then(Value::as_str).map(ToString::to_string);
    Some(meta)
}

fn query_musicbrainz(want_artist: &str, want_title: &str, want_album: &str) -> Option<EnrichedMeta> {
    let clean_title = normalize_meta(want_title);
    let clean_artist = primary_artist_query(want_artist);
    if clean_title.is_empty() {
        return None;
    }
    let q = if clean_artist.is_empty() || is_generic_artist(want_artist) {
        format!("recording:\"{clean_title}\"")
    } else {
        format!("recording:\"{clean_title}\" AND artist:\"{clean_artist}\"")
    };
    let url = format!(
        "https://musicbrainz.org/ws/2/recording/?query={}&fmt=json&limit=5",
        percent_encode(&q)
    );
    let resp = ureq::get(&url)
        .set("User-Agent", "ember-rpc/1.0 (https://github.com/local/ember-rpc)")
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?;
    let json = resp.into_json::<Value>().ok()?;
    let recs = json.get("recordings")?.as_array()?;

    let mut candidates: Vec<(i32, String)> = Vec::new();
    for rec in recs {
        let got_title = rec.get("title").and_then(Value::as_str).unwrap_or("");
        let got_artist = rec
            .pointer("/artist-credit/0/name")
            .and_then(Value::as_str)
            .unwrap_or("");
        let Some(releases) = rec.get("releases").and_then(Value::as_array) else {
            continue;
        };
        for rel in releases {
            let Some(rel_id) = rel.get("id").and_then(Value::as_str) else {
                continue;
            };
            let got_album = rel.get("title").and_then(Value::as_str).unwrap_or("");
            if let Some(score) = score_candidate(
                want_artist,
                want_title,
                want_album,
                got_artist,
                got_title,
                got_album,
            ) {
                candidates.push((score, rel_id.to_string()));
            }
        }
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = HashSet::new();
    for (_, rel_id) in candidates {
        if !seen.insert(rel_id.clone()) {
            continue;
        }
        if seen.len() > 3 {
            break;
        }
        let cover_url = format!("https://coverartarchive.org/release/{rel_id}/front-500");
        if ureq::head(&cover_url)
            .set("User-Agent", "ember-rpc/1.0")
            .timeout(Duration::from_secs(2))
            .call()
            .is_ok()
        {
            let mut meta = EnrichedMeta::default();
            meta.artwork_url = Some(cover_url);
            meta.art_source = Some("MusicBrainz".to_string());
            return Some(meta);
        }
    }

    None
}

pub fn fetch_free_metadata(
    artist: &str,
    title: &str,
    album: &str,
    cfg: &ArtworkConfig,
) -> EnrichedMeta {
    let mut meta = EnrichedMeta::default();

    let clean_artist = primary_artist_query(artist);
    let clean_title = normalize_meta(title);
    let clean_album = normalize_meta(album);

    if cfg.use_itunes {
        let with_album = [&clean_artist, &clean_title, &clean_album]
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let artist_title = [&clean_artist, &clean_title]
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" ");

        if let Some(found) = query_itunes(&with_album, artist, title, album).or_else(|| {
            if artist_title != with_album {
                query_itunes(&artist_title, artist, title, album)
            } else {
                None
            }
        }) {
            meta = found;
        }
    }

    if meta.artwork_url.is_none() && cfg.use_deezer {
        if let Some(found) = query_deezer(artist, title, album) {
            meta.artwork_url = found.artwork_url;
            meta.art_source = found.art_source;
            if meta.track_url.is_none() {
                meta.track_url = found.track_url;
            }
        }
    }

    // Album-level fallback if the exact track title wasn't found
    if meta.artwork_url.is_none() && cfg.use_itunes && !clean_album.is_empty() {
        if let Some(found) = query_itunes_album(artist, album) {
            meta.artwork_url = found.artwork_url;
            meta.art_source = found.art_source;
            if meta.track_url.is_none() {
                meta.track_url = found.track_url;
            }
        }
    }

    if meta.artwork_url.is_none() && cfg.use_deezer && !clean_album.is_empty() {
        if let Some(found) = query_deezer_album(artist, album) {
            meta.artwork_url = found.artwork_url;
            meta.art_source = found.art_source;
            if meta.track_url.is_none() {
                meta.track_url = found.track_url;
            }
        }
    }

    if meta.artwork_url.is_none() && cfg.use_musicbrainz {
        if let Some(found) = query_musicbrainz(artist, title, album) {
            meta.artwork_url = found.artwork_url;
            meta.art_source = found.art_source;
        }
    }

    meta
}

/// Prepares local/embedded image bytes for Discord (resizes to <= 512px JPEG when `image` is enabled,
/// or keeps raw JPEG/PNG/WebP bytes in headless builds).
fn prepare_upload_image(raw: &[u8]) -> Result<(Vec<u8>, &'static str, &'static str), String> {
    if raw.len() < 128 {
        return Err(format!("image too small ({} B)", raw.len()));
    }

    #[cfg(feature = "gui")]
    {
        if let Ok(img) = image::load_from_memory(raw) {
            let resized = if img.width() > 512 || img.height() > 512 {
                img.thumbnail(512, 512)
            } else {
                img
            };
            let mut out = Vec::new();
            let mut cursor = std::io::Cursor::new(&mut out);
            if resized
                .to_rgb8()
                .write_to(&mut cursor, image::ImageFormat::Jpeg)
                .is_ok()
                && out.len() >= 128
            {
                return Ok((out, "cover.jpg", "image/jpeg"));
            }
        }
    }

    if raw.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Ok((raw.to_vec(), "cover.jpg", "image/jpeg"))
    } else if raw.starts_with(&[0x89, b'P', b'N', b'G']) {
        Ok((raw.to_vec(), "cover.png", "image/png"))
    } else if raw.len() > 12 && &raw[0..4] == b"RIFF" && &raw[8..12] == b"WEBP" {
        Ok((raw.to_vec(), "cover.webp", "image/webp"))
    } else {
        let head: String = raw
            .iter()
            .take(4)
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        Err(format!("unsupported image format ({head})"))
    }
}

fn upload_to_litterbox(data: &[u8], filename: &str, mime: &str) -> Result<String, String> {
    let boundary = format!("----EmberArtBoundary{}", fnv1a_64(data));
    let mut body = Vec::with_capacity(data.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"reqtype\"\r\n\r\nfileupload\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"time\"\r\n\r\n24h\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"fileToUpload\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let resp = ureq::post("https://litterbox.catbox.moe/resources/internals/api.php")
        .set("User-Agent", "curl/8.7.1")
        .set("Accept", "*/*")
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .timeout(Duration::from_secs(8))
        .send_bytes(&body)
        .map_err(|e| format!("litterbox: {e}"))?;
    let url = resp
        .into_string()
        .map_err(|e| format!("litterbox read: {e}"))?
        .trim()
        .to_string();
    if url.starts_with("https://") {
        Ok(url)
    } else {
        Err(format!("litterbox bad resp: {url}"))
    }
}

fn upload_to_tmpfiles(data: &[u8], filename: &str, mime: &str) -> Result<String, String> {
    let boundary = format!("----EmberTmpBoundary{}", fnv1a_64(data));
    let mut body = Vec::with_capacity(data.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let resp = ureq::post("https://tmpfiles.org/api/v1/upload")
        .set("User-Agent", "curl/8.7.1")
        .set("Accept", "application/json")
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .timeout(Duration::from_secs(8))
        .send_bytes(&body)
        .map_err(|e| format!("tmpfiles: {e}"))?;
    let json = resp
        .into_json::<Value>()
        .map_err(|e| format!("tmpfiles json: {e}"))?;
    let raw_url = json
        .pointer("/data/url")
        .and_then(Value::as_str)
        .ok_or_else(|| "tmpfiles: missing data.url".to_string())?;
    let direct = raw_url
        .replace("http://tmpfiles.org/", "https://tmpfiles.org/dl/")
        .replace("https://tmpfiles.org/", "https://tmpfiles.org/dl/");
    if direct.starts_with("https://tmpfiles.org/dl/") {
        Ok(direct)
    } else {
        Err(format!("tmpfiles bad url: {raw_url}"))
    }
}

fn upload_to_uguu(data: &[u8], filename: &str, mime: &str) -> Result<String, String> {
    let boundary = format!("----EmberUguuBoundary{}", fnv1a_64(data));
    let mut body = Vec::with_capacity(data.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"files[]\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let resp = ureq::post("https://uguu.se/upload?output=text")
        .set("User-Agent", "curl/8.7.1")
        .set("Accept", "*/*")
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .timeout(Duration::from_secs(8))
        .send_bytes(&body)
        .map_err(|e| format!("uguu: {e}"))?;
    let url = resp
        .into_string()
        .map_err(|e| format!("uguu read: {e}"))?
        .trim()
        .to_string();
    if url.starts_with("https://") {
        Ok(url)
    } else {
        Err(format!("uguu bad resp: {url}"))
    }
}

fn upload_to_0x0(data: &[u8], filename: &str, mime: &str) -> Result<String, String> {
    let boundary = format!("----Ember0x0Boundary{}", fnv1a_64(data));
    let mut body = Vec::with_capacity(data.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let resp = ureq::post("https://0x0.st")
        .set("User-Agent", "curl/8.7.1")
        .set("Accept", "*/*")
        .set(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .timeout(Duration::from_secs(8))
        .send_bytes(&body)
        .map_err(|e| format!("0x0: {e}"))?;
    let url = resp
        .into_string()
        .map_err(|e| format!("0x0 read: {e}"))?
        .trim()
        .to_string();
    if url.starts_with("https://") {
        Ok(url)
    } else {
        Err(format!("0x0 bad resp: {url}"))
    }
}

/// Uploads local/embedded album art to a temporary anonymous HTTPS host
/// (Litterbox -> tmpfiles.org -> uguu.se -> 0x0.st) so Discord Rich Presence can display it.
pub fn upload_local_artwork(raw_bytes: &[u8]) -> Result<String, String> {
    let (data, filename, mime) = prepare_upload_image(raw_bytes)?;
    let mut errs = Vec::new();
    match upload_to_litterbox(&data, filename, mime) {
        Ok(u) => return Ok(u),
        Err(e) => errs.push(e),
    }
    match upload_to_tmpfiles(&data, filename, mime) {
        Ok(u) => return Ok(u),
        Err(e) => errs.push(e),
    }
    match upload_to_uguu(&data, filename, mime) {
        Ok(u) => return Ok(u),
        Err(e) => errs.push(e),
    }
    match upload_to_0x0(&data, filename, mime) {
        Ok(u) => return Ok(u),
        Err(e) => errs.push(e),
    }
    Err(errs.join(" | "))
}
