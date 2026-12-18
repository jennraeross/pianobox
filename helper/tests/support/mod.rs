//! Shared fake Pandora server for integration tests.
//!
//! Serves partner/user login, station list, playlist and any method a test
//! adds to `rpc_response`, over TLS (RPC) and plain HTTP (audio, and RPC for
//! the PIANOBOX_RPC_HTTP_PORT test hook).

use std::fs;
use std::io::{BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "windows"))]
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

pub const INKEY: &str = "R=U!LH$O2B#";
pub const OUTKEY: &str = "6#26FRL$ZWD";
pub const STATION_ROCK: &str = "2001";
pub const STATION_JAZZ: &str = "2002";

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub struct Fixture {
    pub rpc_port: u16,
    pub audio_port: u16,
    pub sync_time_hex: String,
    pub audio_m4a: Vec<u8>,
    pub audio_mp3: Vec<u8>,
}

pub struct FakePandora {
    pub fixture: Arc<Fixture>,
    stop: Arc<AtomicBool>,
}

impl FakePandora {
    #[allow(deprecated)]
    pub fn start() -> Self {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let _ = rustls::crypto::ring::default_provider().install_default();
        });

        let base = fixtures_dir();
        let cert_file = fs::File::open(base.join("tls/server.pem")).unwrap();
        let certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(cert_file))
            .collect::<Result<_, _>>()
            .unwrap();
        let key_file = fs::File::open(base.join("tls/key.pem")).unwrap();
        let key = rustls_pemfile::private_key(&mut BufReader::new(key_file))
            .unwrap()
            .unwrap();
        let tls = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .unwrap(),
        );

        let audio_m4a = fs::read(base.join("audio/sample.m4a")).unwrap();
        let audio_mp3 = fs::read(base.join("audio/sample.mp3")).unwrap();
        let sync_time_hex = pianobox_helper::crypto::BlowfishEcb::new(INKEY)
            .unwrap()
            .encrypt_hex("XXXX1700000000");

        let rpc_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        rpc_listener.set_nonblocking(true).unwrap();
        let rpc_port = rpc_listener.local_addr().unwrap().port();
        let audio_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        audio_listener.set_nonblocking(true).unwrap();
        let audio_port = audio_listener.local_addr().unwrap().port();

        let fixture = Arc::new(Fixture {
            rpc_port,
            audio_port,
            sync_time_hex,
            audio_m4a,
            audio_mp3,
        });
        let stop = Arc::new(AtomicBool::new(false));

        for (listener, use_tls) in [(rpc_listener, true), (audio_listener, false)] {
            let fixture = fixture.clone();
            let stop = stop.clone();
            let tls = if use_tls { Some(tls.clone()) } else { None };
            thread::spawn(move || accept_loop(listener, tls, fixture, stop));
        }

        Self { fixture, stop }
    }
}

impl Drop for FakePandora {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn accept_loop(
    listener: TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    fixture: Arc<Fixture>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let fixture = fixture.clone();
                let tls = tls.clone();
                thread::spawn(move || {
                    // On macOS an accepted socket inherits non-blocking mode.
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    match tls {
                        Some(cfg) => match rustls::ServerConnection::new(cfg) {
                            Ok(conn) => {
                                let mut s = rustls::StreamOwned::new(conn, stream);
                                handle_http(&mut s, &fixture);
                            }
                            Err(e) => eprintln!("fake server: tls init: {e}"),
                        },
                        None => {
                            let mut s = stream;
                            handle_http(&mut s, &fixture);
                        }
                    }
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break,
        }
    }
}

fn handle_http<S: Read + Write>(stream: &mut S, fx: &Fixture) {
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_bytes(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        match stream.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) => {
                eprintln!("fake server: read error: {e}");
                return;
            }
        }

        if buf.len() > (1 << 20) {
            return;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split(' ');
    let _method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let content_len = lines
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_len {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => break,
        }
    }
    let body = &buf[header_end..buf.len().min(header_end + content_len)];

    // The plain listener serves both audio files and (for the C helper test
    // hook) non-TLS RPC requests.
    if !target.starts_with("/services/json") {
        let (status, ctype, data): (&str, &str, Vec<u8>) = if target.starts_with("/audio/sample.m4a") {
            ("200 OK", "audio/mp4", fx.audio_m4a.clone())
        } else if target.starts_with("/audio/sample.mp3") {
            ("200 OK", "audio/mpeg", fx.audio_mp3.clone())
        } else {
            ("404 Not Found", "text/plain", b"not found".to_vec())
        };
        respond(stream, status, ctype, &data);
        return;
    }

    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    let method = query_param(query, "method").unwrap_or_default();
    let json_body = decode_request_body(body);
    let result = rpc_response(&method, &json_body, fx);
    let text = serde_json::to_vec(&result).unwrap();
    respond(stream, "200 OK", "application/json", &text);
}

fn respond<S: Write>(stream: &mut S, status: &str, ctype: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_request_body(body: &[u8]) -> Value {
    if body.starts_with(b"{") {
        return serde_json::from_slice(body).unwrap_or(Value::Null);
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return Value::Null;
    };
    let cipher = pianobox_helper::crypto::BlowfishEcb::new(OUTKEY).unwrap();
    match cipher.decrypt_hex(text.trim()) {
        Ok(bytes) => {
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            serde_json::from_slice(&bytes[..end]).unwrap_or(Value::Null)
        }
        Err(_) => Value::Null,
    }
}

fn rpc_response(method: &str, body: &Value, fx: &Fixture) -> Value {
    match method {
        "auth.partnerLogin" => json!({
            "stat": "ok",
            "result": {
                "partnerAuthToken": "FAKE_PARTNER_TOKEN",
                "partnerId": 42,
                "syncTime": fx.sync_time_hex,
                "deviceModel": "android-generic"
            }
        }),
        "auth.userLogin" => {
            let username = body.get("username").and_then(Value::as_str).unwrap_or("");
            if username == "bad@example.test" {
                json!({ "stat": "fail", "code": 1002, "message": "bad password" })
            } else {
                json!({
                    "stat": "ok",
                    "result": {
                        "userId": "777",
                        "userAuthToken": "FAKE_USER_TOKEN"
                    }
                })
            }
        }
        "music.search" => json!({
            "stat": "ok",
            "result": {
                "artists": [{ "artistName": "The Fixtures", "musicToken": "artist-token-1" }],
                "songs": [{ "songName": "Test Signal One", "artistName": "The Fixtures", "musicToken": "song-token-1" }]
            }
        }),
        "track.explainTrack" => json!({
            "stat": "ok",
            "result": { "explanations": [
                { "focusTraitName": "guitar" },
                { "focusTraitName": "drums" }
            ] }
        }),
        "user.getSettings" => json!({
            "stat": "ok",
            "result": { "username": "test@example.com", "isExplicitContentFilterEnabled": false }
        }),
        "station.getGenreStations" => json!({
            "stat": "ok",
            "result": { "categories": [
                { "categoryName": "Rock", "stations": [
                    { "stationName": "Classic Rock", "stationToken": "genre-1" }
                ] }
            ] }
        }),
        "station.getStation" => json!({
            "stat": "ok",
            "result": {
                "music": {
                    "songs": [{ "songName": "Test Signal One", "artistName": "The Fixtures", "seedId": "seed-song-1" }],
                    "artists": [{ "artistName": "The Fixtures", "seedId": "seed-artist-1" }]
                },
                "feedback": {
                    "thumbsUp": [{ "songName": "Test Signal One", "artistName": "The Fixtures", "feedbackId": "fb-up-1", "isPositive": true, "trackLength": 8 }],
                    "thumbsDown": []
                }
            }
        }),
        "interactiveradio.v1.getAvailableModesSimple"
        | "interactiveradio.v1.setAndGetAvailableModes" => {
            let requested = body.get("modeId").and_then(Value::as_i64).unwrap_or(1);
            json!({
                "stat": "ok",
                "result": {
                    "currentModeId": if method.ends_with("setAndGetAvailableModes") { requested } else { 1 },
                    "availableModes": [
                        { "modeId": 1, "modeName": "Discovery", "modeDescription": "Play a mix", "isAlgorithmicMode": true },
                        { "modeId": 2, "modeName": "My Station", "modeDescription": "Only seeds", "isTakeoverMode": true }
                    ]
                }
            })
        }
        "station.createStation" => json!({
            "stat": "ok",
            "result": {
                "stationToken": "3001",
                "stationName": "New Station",
                "isQuickMix": false,
                "isShared": false
            }
        }),
        "user.getStationList" => json!({
            "stat": "ok",
            "result": { "stations": stations() }
        }),
        "station.getPlaylist" => {
            let station = body
                .get("stationToken")
                .and_then(Value::as_str)
                .unwrap_or(STATION_ROCK);
            json!({
                "stat": "ok",
                "result": { "items": playlist(station, fx.audio_port) }
            })
        }
        "station.addFeedback"
        | "user.sleepSong"
        | "bookmark.addSongBookmark"
        | "bookmark.addArtistBookmark"
        | "user.setQuickMix"
        | "station.renameStation"
        | "station.deleteStation"
        | "station.addMusic"
        | "station.deleteMusic"
        | "station.deleteFeedback"
        | "user.changeSettings"
        | "station.transformSharedStation" => json!({ "stat": "ok", "result": {} }),
        _ => json!({
            "stat": "fail",
            "code": 5,
            "message": format!("fake server: unsupported method {method}")
        }),
    }
}

fn stations() -> Value {
    json!([
        {
            "stationToken": "1001",
            "stationName": "QuickMix",
            "isQuickMix": true,
            "isShared": false,
            "quickMixStationIds": [STATION_ROCK, STATION_JAZZ]
        },
        {
            "stationToken": STATION_ROCK,
            "stationName": "Mock Rock",
            "isQuickMix": false,
            "isShared": false
        },
        {
            "stationToken": STATION_JAZZ,
            "stationName": "Mock Jazz",
            "isQuickMix": false,
            "isShared": false
        }
    ])
}

fn playlist(station: &str, audio_port: u16) -> Value {
    let names: [&str; 3] = if station == STATION_JAZZ {
        ["Jazz Signal One", "Jazz Signal Two", "Jazz Signal Three"]
    } else {
        ["Test Signal One", "Test Signal Two", "Test Signal Three"]
    };
    let aac = format!("http://127.0.0.1:{audio_port}/audio/sample.m4a");
    let mp3 = format!("http://127.0.0.1:{audio_port}/audio/sample.mp3");
    let items: Vec<Value> = (0..3)
        .map(|i| {
            json!({
                "artistName": "The Fixtures",
                "albumName": "Test Album",
                "songName": names[i],
                "trackToken": format!("tok-{station}-{}", i + 1),
                "stationId": station,
                "albumArtUrl": "",
                "songDetailUrl": format!("https://example.test/song/{station}/{}", i + 1),
                "trackGain": 0.0,
                "trackLength": 8,
                "songRating": 0,
                "audioUrlMap": {
                    "lowQuality": { "encoding": "aacplus", "audioUrl": aac },
                    "mediumQuality": { "encoding": "aacplus", "audioUrl": aac },
                    "highQuality": { "encoding": "mp3", "audioUrl": mp3 }
                }
            })
        })
        .collect();
    Value::Array(items)
}

pub fn write_config(dir: &Path, fx: &Fixture) -> PathBuf {
    let cfg = dir.join("config");
    #[cfg(not(target_os = "windows"))]
    let audio_pipe_line = {
        let fifo = dir.join("audio.fifo");
        let status = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(status.success(), "mkfifo failed");
        let fifo_path = fifo.clone();
        thread::spawn(move || loop {
            let Ok(mut f) = fs::File::open(&fifo_path) else {
                break;
            };
            let mut buf = [0u8; 4096];
            loop {
                match f.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        // Drain at 44.1 kHz, 16-bit stereo speed (176,400 bytes/s) so
                        // the helper plays in real time instead of instantly.
                        let ms = (n as u64 * 1000 / 176_400).max(1);
                        thread::sleep(Duration::from_millis(ms));
                    }
                }
            }
        });
        format!("audio_pipe = {}\n", fifo.display())
    };
    #[cfg(target_os = "windows")]
    let audio_pipe_line = String::new();
    let cert = fixtures_dir().join("tls/ca.pem");
    let text = format!(
        "user = test@example.com\n\
         password = test-password\n\
         audio_quality = medium\n\
         volume = 0\n\
         rpc_host = 127.0.0.1\n\
         rpc_tls_port = {}\n\
         ca_bundle = {}\n\
         {}",
        fx.rpc_port,
        cert.display(),
        audio_pipe_line
    );
    fs::write(&cfg, text).unwrap();
    cfg
}

