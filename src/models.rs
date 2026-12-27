use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: Option<f64>,
    pub position_sec: Option<f64>,
    pub is_playing: bool,
    pub source: String,
    pub artwork_url: Option<String>,
    pub track_url: Option<String>,
}

impl TrackInfo {
    pub fn identity_key(&self) -> (String, String, String) {
        (
            self.artist.trim().to_lowercase(),
            self.title.trim().to_lowercase(),
            self.album.trim().to_lowercase(),
        )
    }

    pub fn with_enrichment(
        &self,
        artwork_url: Option<String>,
        track_url: Option<String>,
        album: Option<String>,
        duration_sec: Option<f64>,
    ) -> Self {
        let mut next = self.clone();
        if next.artwork_url.is_none() {
            next.artwork_url = artwork_url;
        }
        if next.track_url.is_none() {
            next.track_url = track_url;
        }
        if next.album.is_empty() {
            if let Some(a) = album {
                next.album = a;
            }
        }
        if next.duration_sec.is_none() {
            next.duration_sec = duration_sec;
        }
        next
    }
}

pub fn parse_filename_artist_title(raw_name: &str) -> (String, String) {
    let mut name = raw_name.trim().to_string();
    let lower = name.to_lowercase();
    for ext in [
        ".mp3", ".flac", ".m4a", ".aac", ".ogg", ".opus", ".wav", ".alac", ".aiff",
    ] {
        if lower.ends_with(ext) {
            name.truncate(name.len() - ext.len());
            break;
        }
    }
    if let Some((artist, title)) = name.split_once(" - ") {
        let a = artist.trim();
        let t = title.trim();
        if !a.is_empty() && !t.is_empty() {
            return (a.to_string(), t.to_string());
        }
    }
    (String::new(), name)
}
