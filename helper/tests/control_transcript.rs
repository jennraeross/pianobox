//! Control transcript test: run a helper binary against a fake Pandora server
//! and compare its control-protocol output with a golden file.
//!
//! Recording the golden file with the C helper:
//!   PIANOBOX_HELPER_BIN=$PWD/../target/pianobar/pianobar PIANOBOX_UPDATE_GOLDEN=1 \
//!     cargo test --test control_transcript -- --ignored --nocapture
//!
//! Later, running the test without those variables checks the Rust helper.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const INKEY: &str = "R=U!LH$O2B#";
const OUTKEY: &str = "6#26FRL$ZWD";
const STATION_ROCK: &str = "2001";
const STATION_JAZZ: &str = "2002";

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

struct Fixture {
    rpc_port: u16,
    audio_port: u16,
    sync_time_hex: String,
    audio_m4a: Vec<u8>,
    audio_mp3: Vec<u8>,
}

struct FakePandora {
    fixture: Arc<Fixture>,
    stop: Arc<AtomicBool>,
}

impl FakePandora {
    #[allow(deprecated)]
    fn start() -> Self {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let _ = rustls::crypto::ring::default_provider().install_default();
        });

        let base = fixtures_dir();
        let cert_file = fs::File::open(base.join("tls/cert.pem")).unwrap();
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
        "auth.userLogin" => json!({
            "stat": "ok",
            "result": {
                "userId": "777",
                "userAuthToken": "FAKE_USER_TOKEN"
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
        | "station.createStation"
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

fn write_config(dir: &Path, fx: &Fixture) -> PathBuf {
    let cfg = dir.join("config");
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
    let cert = fixtures_dir().join("tls/cert.pem");
    let text = format!(
        "user = test@example.com\n\
         password = test-password\n\
         audio_quality = medium\n\
         volume = 0\n\
         rpc_host = 127.0.0.1\n\
         rpc_tls_port = {}\n\
         ca_bundle = {}\n\
         audio_pipe = {}\n",
        fx.rpc_port,
        cert.display(),
        fifo.display()
    );
    fs::write(&cfg, text).unwrap();
    cfg
}

struct Run {
    lines: Vec<String>,
    stderr: String,
}

fn wait_for(
    rx: &mpsc::Receiver<String>,
    transcript: &mut Vec<String>,
    deadline: Instant,
    what: &str,
    pred: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(format!(
                "timeout waiting for {what}; transcript so far:\n{}",
                transcript.join("\n")
            ));
        }
        match rx.recv_timeout(deadline - now) {
            Ok(line) => {
                let v: Value = serde_json::from_str(&line)
                    .map_err(|e| format!("bad JSON line: {line} ({e})"))?;
                transcript.push(line);
                if pred(&v) {
                    return Ok(v);
                }
            }
            Err(_) => {
                return Err(format!(
                    "timeout waiting for {what}; transcript so far:\n{}",
                    transcript.join("\n")
                ));
            }
        }
    }
}

fn send(stdin: &mut impl Write, line: &str) -> Result<(), String> {
    writeln!(stdin, "{line}").map_err(|e| format!("write stdin: {e}"))?;
    stdin.flush().map_err(|e| format!("flush stdin: {e}"))
}

fn run_transcript(helper: &Path) -> Result<Run, String> {
    let fake = FakePandora::start();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "pianobox-helper-transcript-{}-{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let cfg = write_config(&dir, &fake.fixture);

    let mut child = Command::new(helper)
        .arg("--config")
        .arg(&cfg)
        .arg("--control")
        .arg("stdio")
        // Test hook from patches/pianobar/0006-test-hooks.patch: the C helper
        // sends non-TLS RPC requests to this port instead of port 80.
        .env("PIANOBOX_RPC_HTTP_PORT", fake.fixture.audio_port.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", helper.display()))?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();

    let (tx, rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(l) => {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let err_thread = thread::spawn(move || {
        let mut s = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut s);
        s
    });

    let deadline = Instant::now() + Duration::from_secs(25);
    let mut transcript: Vec<String> = Vec::new();
    let result = (|| -> Result<(), String> {
        let is_event = |name: &'static str| move |v: &Value| v.get("event").and_then(Value::as_str) == Some(name);
        let is_reply = |id: u64| move |v: &Value| v.get("id").and_then(Value::as_u64) == Some(id) && v.get("ok").is_some();

        wait_for(&rx, &mut transcript, deadline, "stations event", is_event("stations"))?;

        send(&mut stdin, r#"{"v":1,"id":1,"cmd":"get_state"}"#)?;
        wait_for(&rx, &mut transcript, deadline, "reply 1", is_reply(1))?;

        send(
            &mut stdin,
            &format!(r#"{{"v":1,"id":2,"cmd":"select_station","station":"{STATION_ROCK}"}}"#),
        )?;
        wait_for(&rx, &mut transcript, deadline, "reply 2", is_reply(2))?;
        wait_for(&rx, &mut transcript, deadline, "track_started", is_event("track_started"))?;

        thread::sleep(Duration::from_millis(250));
        send(&mut stdin, r#"{"v":1,"id":3,"cmd":"pause"}"#)?;
        wait_for(&rx, &mut transcript, deadline, "reply 3", is_reply(3))?;
        wait_for(
            &rx,
            &mut transcript,
            deadline,
            "playback_changed paused",
            |v| {
                v.get("event").and_then(Value::as_str) == Some("playback_changed")
                    && v.pointer("/playback/state").and_then(Value::as_str) == Some("paused")
            },
        )?;

        send(&mut stdin, r#"{"v":1,"id":4,"cmd":"play"}"#)?;
        wait_for(&rx, &mut transcript, deadline, "reply 4", is_reply(4))?;
        wait_for(
            &rx,
            &mut transcript,
            deadline,
            "playback_changed playing",
            |v| {
                v.get("event").and_then(Value::as_str) == Some("playback_changed")
                    && v.pointer("/playback/state").and_then(Value::as_str) == Some("playing")
            },
        )?;

        send(&mut stdin, r#"{"v":1,"id":5,"cmd":"set_volume","volume":-6}"#)?;
        wait_for(&rx, &mut transcript, deadline, "reply 5", is_reply(5))?;

        // rate emits rating_changed before its reply.
        send(&mut stdin, r#"{"v":1,"id":6,"cmd":"rate","rating":"love"}"#)?;
        wait_for(&rx, &mut transcript, deadline, "rating_changed", is_event("rating_changed"))?;
        wait_for(&rx, &mut transcript, deadline, "reply 6", is_reply(6))?;

        send(&mut stdin, r#"{"v":1,"id":7,"cmd":"next"}"#)?;
        wait_for(&rx, &mut transcript, deadline, "reply 7", is_reply(7))?;
        wait_for(
            &rx,
            &mut transcript,
            deadline,
            "second track_started",
            |v| {
                v.get("event").and_then(Value::as_str) == Some("track_started")
                    && v.pointer("/track/title").and_then(Value::as_str) == Some("Test Signal Two")
            },
        )?;

        send(&mut stdin, r#"{"v":1,"id":8,"cmd":"get_state"}"#)?;
        wait_for(&rx, &mut transcript, deadline, "reply 8", is_reply(8))?;

        send(&mut stdin, r#"{"v":1,"id":9,"cmd":"shutdown"}"#)?;
        wait_for(&rx, &mut transcript, deadline, "reply 9", is_reply(9))?;
        wait_for(&rx, &mut transcript, deadline, "exited", is_event("exited"))?;
        Ok(())
    })();

    // Stop the helper even if a wait failed.
    let wait_until = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < wait_until => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    thread::sleep(Duration::from_millis(100));
    while let Ok(line) = rx.try_recv() {
        transcript.push(line);
    }
    let stderr = err_thread.join().unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);

    result?;
    Ok(Run {
        lines: transcript,
        stderr,
    })
}

fn normalize(v: &mut Value) {
    match v {
        Value::Object(map) => {
            if map.contains_key("elapsed") {
                map.insert("elapsed".into(), json!(0));
            }
            if map.get("event").and_then(Value::as_str) == Some("ready")
                && map.contains_key("version")
            {
                map.insert("version".into(), json!("<version>"));
            }
            for (_, val) in map.iter_mut() {
                normalize(val);
            }
        }
        Value::Array(arr) => {
            for val in arr {
                normalize(val);
            }
        }
        _ => {}
    }
}

fn canonical_lines(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        let Ok(mut v) = serde_json::from_str::<Value>(line) else {
            out.push(format!("UNPARSED {line}"));
            continue;
        };
        if v.get("event").and_then(Value::as_str) == Some("progress") {
            continue;
        }
        normalize(&mut v);
        out.push(serde_json::to_string(&v).unwrap());
    }
    out.sort();
    out
}

#[test]
#[ignore = "needs the Rust helper control mode; record the golden with the C helper first"]
fn control_basic_transcript() {
    let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/control-basic.jsonl");
    let helper = std::env::var_os("PIANOBOX_HELPER_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_pianobar")));

    let run = run_transcript(&helper)
        .unwrap_or_else(|e| panic!("helper {}: {e}", helper.display()));
    let lines = canonical_lines(&run.lines);

    if std::env::var_os("PIANOBOX_UPDATE_GOLDEN").is_some() {
        fs::write(&golden_path, lines.join("\n") + "\n").unwrap();
        println!(
            "updated golden {} ({} lines) from {}",
            golden_path.display(),
            lines.len(),
            helper.display()
        );
        return;
    }

    let golden = fs::read_to_string(&golden_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", golden_path.display()));
    let want: Vec<String> = golden
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    if lines != want {
        let missing: Vec<_> = want.iter().filter(|l| !lines.contains(l)).collect();
        let extra: Vec<_> = lines.iter().filter(|l| !want.contains(l)).collect();
        panic!(
            "transcript from {} differs from {}\nmissing (in golden, not in run):\n{}\nextra (in run, not in golden):\n{}\nstderr:\n{}",
            helper.display(),
            golden_path.display(),
            missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"),
            extra.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"),
            run.stderr
        );
    }
}
