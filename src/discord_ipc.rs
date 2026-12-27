use crate::config::DiscordConfig;
use crate::models::TrackInfo;
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const OP_HANDSHAKE: u32 = 0;
pub const OP_FRAME: u32 = 1;
pub const OP_CLOSE: u32 = 2;
pub const OP_PING: u32 = 3;
pub const OP_PONG: u32 = 4;

pub const ACTIVITY_TYPE_LISTENING: u8 = 2;

fn now_unix_sec() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn clamp_rpc_text(text: &str, max_len: usize) -> String {
    let mut s = text.trim().to_string();
    if s.chars().count() == 1 {
        s.push('\u{200b}');
    }
    if s.chars().count() > max_len {
        let truncated: String = s.chars().take(max_len.saturating_sub(1)).collect();
        s = format!("{}…", truncated.trim_end());
    }
    s
}

pub fn build_listening_activity(
    track: &TrackInfo,
    started_at: Option<f64>,
    cfg: &DiscordConfig,
) -> Value {
    let now = now_unix_sec();
    let details = clamp_rpc_text(
        if track.title.is_empty() {
            "Unknown Track"
        } else {
            &track.title
        },
        128,
    );
    let state = clamp_rpc_text(
        if track.artist.is_empty() {
            "Unknown Artist"
        } else {
            &track.artist
        },
        128,
    );

    let mut activity = serde_json::Map::new();
    activity.insert("type".to_string(), json!(ACTIVITY_TYPE_LISTENING));
    activity.insert("details".to_string(), json!(details));
    activity.insert("state".to_string(), json!(state));
    activity.insert(
        "status_display_type".to_string(),
        json!(cfg.status_display_type),
    );

    let mut timestamps = serde_json::Map::new();
    if let (Some(pos), Some(dur)) = (track.position_sec, track.duration_sec) {
        if dur > 0.0 {
            let clamped = pos.clamp(0.0, dur);
            let start = (now - clamped) as i64;
            let end = (start as f64 + dur) as i64;
            timestamps.insert("start".to_string(), json!(start));
            timestamps.insert("end".to_string(), json!(end));
        }
    } else if let Some(start_f) = started_at {
        timestamps.insert("start".to_string(), json!(start_f as i64));
        if let Some(dur) = track.duration_sec {
            if dur > 0.0 {
                timestamps.insert("end".to_string(), json!((start_f + dur) as i64));
            }
        }
    }
    if !timestamps.is_empty() {
        activity.insert("timestamps".to_string(), Value::Object(timestamps));
    }

    let mut assets = serde_json::Map::new();
    if let Some(ref art) = track.artwork_url {
        assets.insert("large_image".to_string(), json!(art));
    } else if !cfg.fallback_large_image.is_empty() {
        assets.insert("large_image".to_string(), json!(cfg.fallback_large_image));
    }

    let mut large_parts = Vec::new();
    if !track.album.is_empty() {
        large_parts.push(track.album.clone());
    }
    if cfg.show_source_in_large_text && !track.source.is_empty() {
        large_parts.push(format!("via {}", track.source));
    }
    if !large_parts.is_empty() {
        assets.insert(
            "large_text".to_string(),
            json!(clamp_rpc_text(&large_parts.join(" • "), 128)),
        );
    }
    if !track.source.is_empty() {
        assets.insert(
            "small_text".to_string(),
            json!(clamp_rpc_text(&format!("Playing on {}", track.source), 128)),
        );
    }
    if !assets.is_empty() {
        activity.insert("assets".to_string(), Value::Object(assets));
    }

    if cfg.show_buttons {
        if let Some(ref url) = track.track_url {
            if url.starts_with("http://") || url.starts_with("https://") {
                let label = if cfg.button_label.trim().is_empty() {
                    "View Track"
                } else {
                    &cfg.button_label
                };
                activity.insert(
                    "buttons".to_string(),
                    json!([{ "label": clamp_rpc_text(label, 32), "url": url }]),
                );
            }
        }
    }

    Value::Object(activity)
}

#[cfg(unix)]
mod transport {
    use super::*;
    use std::env;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;

    pub struct IpcTransport {
        stream: UnixStream,
        pub endpoint: String,
        read_buf: Vec<u8>,
    }

    pub fn candidate_endpoints(pipe_index: Option<u8>) -> Vec<String> {
        let mut bases: Vec<String> = Vec::new();
        for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
            if let Ok(val) = env::var(key) {
                let trimmed = val.trim_end_matches('/').to_string();
                if !trimmed.is_empty() && !bases.contains(&trimmed) {
                    bases.push(trimmed);
                }
            }
        }
        if !bases.iter().any(|b| b == "/tmp") {
            bases.push("/tmp".to_string());
        }

        let subs = [
            "",
            "app/com.discordapp.Discord",
            "app/com.discordapp.DiscordCanary",
            "app/com.discordapp.DiscordPTB",
            "snap.discord",
        ];
        let indices: Vec<u8> = match pipe_index {
            Some(i) => vec![i],
            None => (0..10).collect(),
        };

        let mut out = Vec::new();
        for base in &bases {
            for sub in &subs {
                let dir = if sub.is_empty() {
                    PathBuf::from(base)
                } else {
                    PathBuf::from(base).join(sub)
                };
                for idx in &indices {
                    out.push(dir.join(format!("discord-ipc-{idx}")).to_string_lossy().into_owned());
                }
            }
        }
        out
    }

    impl IpcTransport {
        pub fn connect(pipe_index: Option<u8>, timeout: Duration) -> Result<Self, String> {
            let mut last_err = String::from("no Discord IPC socket found");
            for ep in candidate_endpoints(pipe_index) {
                match UnixStream::connect(&ep) {
                    Ok(stream) => {
                        let _ = stream.set_read_timeout(Some(timeout));
                        let _ = stream.set_write_timeout(Some(timeout));
                        return Ok(Self {
                            stream,
                            endpoint: ep,
                            read_buf: Vec::new(),
                        });
                    }
                    Err(e) => last_err = e.to_string(),
                }
            }
            Err(format!("Could not connect to Discord Unix IPC: {last_err}"))
        }

        /// Non-blocking check that catches Discord Phoenix closing its socket immediately.
        pub fn is_peer_closed(&mut self) -> bool {
            if self.stream.set_nonblocking(true).is_err() {
                return false;
            }
            let mut tmp = [0u8; 256];
            let closed = match self.stream.read(&mut tmp) {
                Ok(0) => true,
                Ok(n) => {
                    self.read_buf.extend_from_slice(&tmp[..n]);
                    false
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => false,
                Err(_) => true,
            };
            let _ = self.stream.set_nonblocking(false);
            closed
        }

        pub fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
            self.stream.write_all(data)?;
            self.stream.flush()
        }

        pub fn read_exact(&mut self, n: usize) -> io::Result<Vec<u8>> {
            while self.read_buf.len() < n {
                let mut tmp = vec![0u8; (n - self.read_buf.len()).max(64)];
                let got = self.stream.read(&mut tmp)?;
                if got == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Discord IPC socket closed by peer",
                    ));
                }
                self.read_buf.extend_from_slice(&tmp[..got]);
            }
            Ok(self.read_buf.drain(..n).collect())
        }
    }
}

#[cfg(windows)]
mod transport {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::thread;

    pub struct IpcTransport {
        file: File,
        pub endpoint: String,
    }

    impl IpcTransport {
        /// Opens Windows named pipes directly in one shot (never probes with Path::exists),
        /// avoiding Discord Phoenix's single-instance ERROR_PIPE_BUSY (231) bug.
        pub fn connect(pipe_index: Option<u8>, _timeout: Duration) -> Result<Self, String> {
            let indices: Vec<u8> = match pipe_index {
                Some(i) => vec![i],
                None => (0..10).collect(),
            };
            let mut last_err = String::from("no Discord named pipe found");
            for idx in indices {
                let ep = format!(r"\\.\pipe\discord-ipc-{idx}");
                for attempt in 0..2 {
                    match OpenOptions::new().read(true).write(true).open(&ep) {
                        Ok(file) => return Ok(Self { file, endpoint: ep }),
                        Err(e) => {
                            let is_busy = e.raw_os_error() == Some(231);
                            last_err = e.to_string();
                            if is_busy && attempt == 0 {
                                thread::sleep(Duration::from_millis(250));
                                continue;
                            }
                            break;
                        }
                    }
                }
            }
            Err(format!("Could not connect to Discord named pipe: {last_err}"))
        }

        pub fn is_peer_closed(&mut self) -> bool {
            false
        }

        pub fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
            self.file.write_all(data)?;
            self.file.flush()
        }

        pub fn read_exact(&mut self, n: usize) -> io::Result<Vec<u8>> {
            let mut buf = vec![0u8; n];
            self.file.read_exact(&mut buf)?;
            Ok(buf)
        }
    }
}

pub struct DiscordIPCClient {
    pub client_id: String,
    pub pipe_index: Option<u8>,
    transport: Option<transport::IpcTransport>,
    pub connected_user: Option<String>,
}

impl DiscordIPCClient {
    pub fn new(client_id: String, pipe_index: Option<u8>) -> Self {
        Self {
            client_id: client_id.trim().to_string(),
            pipe_index,
            transport: None,
            connected_user: None,
        }
    }

    pub fn is_connected(&mut self) -> bool {
        let closed = match self.transport.as_mut() {
            Some(t) => t.is_peer_closed(),
            None => return false,
        };
        if closed {
            self.close();
            return false;
        }
        true
    }

    pub fn endpoint(&self) -> Option<String> {
        self.transport.as_ref().map(|t| t.endpoint.clone())
    }

    pub fn connect(&mut self) -> Result<Value, String> {
        self.close();
        let t = transport::IpcTransport::connect(self.pipe_index, Duration::from_secs(5))?;
        self.transport = Some(t);

        let handshake = json!({ "v": 1, "client_id": self.client_id });
        if let Err(e) = self.send_frame(OP_HANDSHAKE, &handshake) {
            self.close();
            return Err(e);
        }
        match self.recv_frame() {
            Ok((op, payload)) => {
                if op == OP_CLOSE || payload.get("evt").and_then(Value::as_str) == Some("ERROR") {
                    self.close();
                    return Err(format!("Discord rejected handshake: {payload}"));
                }
                self.connected_user = payload
                    .pointer("/data/user/username")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                Ok(payload)
            }
            Err(e) => {
                self.close();
                Err(e)
            }
        }
    }

    fn send_frame(&mut self, opcode: u32, payload: &Value) -> Result<(), String> {
        let raw = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
        let mut packet = Vec::with_capacity(8 + raw.len());
        packet.extend_from_slice(&opcode.to_le_bytes());
        packet.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        packet.extend_from_slice(&raw);

        let res = match self.transport.as_mut() {
            Some(t) => t.write_all(&packet),
            None => return Err("Not connected to Discord IPC".to_string()),
        };
        if let Err(e) = res {
            self.close();
            return Err(format!("IPC write failed: {e}"));
        }
        Ok(())
    }

    fn recv_frame(&mut self) -> Result<(u32, Value), String> {
        let res = match self.transport.as_mut() {
            Some(t) => {
                let hdr = t.read_exact(8);
                hdr.and_then(|h| {
                    let op = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
                    let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
                    let body = t.read_exact(len)?;
                    Ok((op, body))
                })
            }
            None => return Err("Not connected to Discord IPC".to_string()),
        };
        match res {
            Ok((op, body)) => {
                let data: Value = if body.is_empty() {
                    json!({})
                } else {
                    serde_json::from_slice(&body).map_err(|e| e.to_string())?
                };
                Ok((op, data))
            }
            Err(e) => {
                self.close();
                Err(format!("IPC read failed: {e}"))
            }
        }
    }

    pub fn set_activity(&mut self, activity: Option<Value>) -> Result<Value, String> {
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity,
            },
            "nonce": Uuid::new_v4().to_string(),
        });
        self.send_frame(OP_FRAME, &payload)?;
        let (mut op, mut resp) = self.recv_frame()?;
        if op == OP_PING {
            let _ = self.send_frame(OP_PONG, &resp);
            let next = self.recv_frame()?;
            op = next.0;
            resp = next.1;
        }
        if op == OP_CLOSE {
            self.close();
            return Err(format!("Discord closed IPC: {resp}"));
        }
        if resp.get("evt").and_then(Value::as_str) == Some("ERROR") {
            return Err(format!("SET_ACTIVITY error: {resp}"));
        }
        Ok(resp)
    }

    pub fn clear_activity(&mut self) {
        if self.transport.is_some() {
            let _ = self.set_activity(None);
        }
    }

    pub fn close(&mut self) {
        if let Some(mut t) = self.transport.take() {
            let mut close_pkt = Vec::with_capacity(10);
            close_pkt.extend_from_slice(&OP_CLOSE.to_le_bytes());
            close_pkt.extend_from_slice(&2u32.to_le_bytes());
            close_pkt.extend_from_slice(b"{}");
            let _ = t.write_all(&close_pkt);
        }
        self.connected_user = None;
    }
}
