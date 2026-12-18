//! Control transcript test: run a helper binary against a fake Pandora server
//! and compare its control-protocol output with a golden file.
//!
//! By default this runs the Rust helper binary built by cargo and compares its
//! output with `tests/golden/control-basic.jsonl`.
//!
//! To re-record the golden file with the C helper:
//!   PIANOBOX_HELPER_BIN=$PWD/../target/pianobar/pianobar PIANOBOX_UPDATE_GOLDEN=1 \
//!     cargo test --test control_transcript -- --nocapture

mod support;

use support::{FakePandora, STATION_ROCK, write_config};

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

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

struct Harness<'a> {
    stdin: &'a mut std::process::ChildStdin,
    rx: mpsc::Receiver<String>,
    transcript: Vec<String>,
    deadline: Instant,
}

impl Harness<'_> {
    fn send(&mut self, line: &str) -> Result<(), String> {
        send(self.stdin, line)
    }

    fn wait(&mut self, what: &str, pred: impl Fn(&Value) -> bool) -> Result<Value, String> {
        wait_for(
            &self.rx,
            &mut self.transcript,
            self.deadline,
            what,
            pred,
        )
    }
}

fn run_scenario(
    helper: &Path,
    scenario: fn(&mut Harness) -> Result<(), String>,
) -> Result<Run, String> {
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
        // Transcript tests use the silent clock so they do not need an audio
        // device and stay fast. Audio decode is tested in audio_test.rs.
        .env("PIANOBOX_SILENT_AUDIO", "1")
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
    let transcript: Vec<String>;
    let result = {
        let mut h = Harness {
            stdin: &mut stdin,
            rx,
            transcript: Vec::new(),
            deadline,
        };
        let r = scenario(&mut h);
        transcript = h.transcript;
        r
    };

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
    let stderr = err_thread.join().unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);

    result?;
    Ok(Run {
        lines: transcript,
        stderr,
    })
}

fn is_event(name: &'static str) -> impl Fn(&Value) -> bool {
    move |v| v.get("event").and_then(Value::as_str) == Some(name)
}

fn is_reply(id: u64) -> impl Fn(&Value) -> bool {
    move |v| {
        v.get("id").and_then(Value::as_u64) == Some(id) && v.get("ok").is_some()
    }
}

fn basic_scenario(h: &mut Harness) -> Result<(), String> {
    h.wait("stations event", is_event("stations"))?;

    h.send(r#"{"v":1,"id":1,"cmd":"get_state"}"#)?;
    h.wait("reply 1", is_reply(1))?;

    h.send(&format!(
        r#"{{"v":1,"id":2,"cmd":"select_station","station":"{STATION_ROCK}"}}"#
    ))?;
    h.wait("reply 2", is_reply(2))?;
    h.wait("track_started", is_event("track_started"))?;

    thread::sleep(Duration::from_millis(250));
    h.send(r#"{"v":1,"id":3,"cmd":"pause"}"#)?;
    h.wait("reply 3", is_reply(3))?;
    h.wait("playback_changed paused", |v| {
        v.get("event").and_then(Value::as_str) == Some("playback_changed")
            && v.pointer("/playback/state").and_then(Value::as_str) == Some("paused")
    })?;

    h.send(r#"{"v":1,"id":4,"cmd":"play"}"#)?;
    h.wait("reply 4", is_reply(4))?;
    h.wait("playback_changed playing", |v| {
        v.get("event").and_then(Value::as_str) == Some("playback_changed")
            && v.pointer("/playback/state").and_then(Value::as_str) == Some("playing")
    })?;

    h.send(r#"{"v":1,"id":5,"cmd":"set_volume","volume":-6}"#)?;
    h.wait("reply 5", is_reply(5))?;

    // rate emits rating_changed before its reply.
    h.send(r#"{"v":1,"id":6,"cmd":"rate","rating":"love"}"#)?;
    h.wait("rating_changed", is_event("rating_changed"))?;
    h.wait("reply 6", is_reply(6))?;

    h.send(r#"{"v":1,"id":7,"cmd":"next"}"#)?;
    h.wait("reply 7", is_reply(7))?;
    h.wait("second track_started", |v| {
        v.get("event").and_then(Value::as_str) == Some("track_started")
            && v.pointer("/track/title").and_then(Value::as_str) == Some("Test Signal Two")
    })?;

    h.send(r#"{"v":1,"id":8,"cmd":"get_state"}"#)?;
    h.wait("reply 8", is_reply(8))?;

    h.send(r#"{"v":1,"id":9,"cmd":"shutdown"}"#)?;
    h.wait("reply 9", is_reply(9))?;
    h.wait("exited", is_event("exited"))?;
    Ok(())
}

fn management_scenario(h: &mut Harness) -> Result<(), String> {
    h.wait("stations event", is_event("stations"))?;

    h.send(r#"{"v":1,"id":1,"cmd":"search_music","query":"fixture"}"#)?;
    h.wait("reply 1", is_reply(1))?;
    h.wait("search_results", is_event("search_results"))?;

    h.send(r#"{"v":1,"id":2,"cmd":"create_station","query":"fixture"}"#)?;
    h.wait("reply 2", is_reply(2))?;
    h.wait("stations after create", is_event("stations"))?;

    h.send(r#"{"v":1,"id":3,"cmd":"create_station_from_music","music_id":"genre-1"}"#)?;
    h.wait("reply 3", is_reply(3))?;
    h.wait("stations after create from music", is_event("stations"))?;

    h.send(r#"{"v":1,"id":4,"cmd":"add_shared_station","station_id":"12345"}"#)?;
    h.wait("reply 4", is_reply(4))?;
    h.wait("stations after shared", is_event("stations"))?;

    h.send(r#"{"v":1,"id":5,"cmd":"get_settings"}"#)?;
    h.wait("reply 5", is_reply(5))?;
    h.wait("account_settings 5", is_event("account_settings"))?;

    h.send(r#"{"v":1,"id":6,"cmd":"set_settings","explicit_content_filter":true}"#)?;
    h.wait("account_settings 6", is_event("account_settings"))?;
    h.wait("reply 6", is_reply(6))?;

    h.send(r#"{"v":1,"id":7,"cmd":"get_genre_stations"}"#)?;
    h.wait("genre_stations", is_event("genre_stations"))?;
    h.wait("reply 7", is_reply(7))?;

    h.send(&format!(
        r#"{{"v":1,"id":8,"cmd":"get_station_info","station":"{STATION_ROCK}"}}"#
    ))?;
    h.wait("station_info", is_event("station_info"))?;
    h.wait("reply 8", is_reply(8))?;

    h.send(&format!(
        r#"{{"v":1,"id":9,"cmd":"get_station_modes","station":"{STATION_ROCK}"}}"#
    ))?;
    h.wait("station_modes", is_event("station_modes"))?;
    h.wait("reply 9", is_reply(9))?;

    h.send(&format!(
        r#"{{"v":1,"id":10,"cmd":"set_station_mode","station":"{STATION_ROCK}","mode_id":2}}"#
    ))?;
    h.wait("station_modes set", is_event("station_modes"))?;
    h.wait("reply 10", is_reply(10))?;

    h.send(&format!(
        r#"{{"v":1,"id":11,"cmd":"rename_station","station":"{STATION_ROCK}","name":"  Renamed Rock  "}}"#
    ))?;
    h.wait("reply 11", is_reply(11))?;
    h.wait("stations after rename", is_event("stations"))?;

    h.send(&format!(
        r#"{{"v":1,"id":12,"cmd":"select_station","station":"{STATION_ROCK}"}}"#
    ))?;
    h.wait("reply 12", is_reply(12))?;
    h.wait("track_started", is_event("track_started"))?;

    h.send(r#"{"v":1,"id":13,"cmd":"bookmark","kind":"song"}"#)?;
    h.wait("reply 13", is_reply(13))?;

    h.send(&format!(
        r#"{{"v":1,"id":14,"cmd":"add_seed","station":"{STATION_ROCK}","music_id":"artist-token-1"}}"#
    ))?;
    h.wait("reply 14", is_reply(14))?;

    h.send(&format!(
        r#"{{"v":1,"id":15,"cmd":"delete_seed","station":"{STATION_ROCK}","kind":"artist","seed_id":"seed-artist-1"}}"#
    ))?;
    h.wait("station_info after seed", is_event("station_info"))?;
    h.wait("reply 15", is_reply(15))?;

    h.send(&format!(
        r#"{{"v":1,"id":16,"cmd":"delete_feedback","station":"{STATION_ROCK}","feedback_id":"fb-up-1"}}"#
    ))?;
    h.wait("station_info after feedback", is_event("station_info"))?;
    h.wait("reply 16", is_reply(16))?;

    h.send(r#"{"v":1,"id":17,"cmd":"set_quickmix","stations":["2002"]}"#)?;
    h.wait("reply 17", is_reply(17))?;
    h.wait("stations after quickmix", is_event("stations"))?;

    h.send(r#"{"v":1,"id":18,"cmd":"create_station_from_track","kind":"song"}"#)?;
    h.wait("reply 18", is_reply(18))?;
    h.wait("stations after track", is_event("stations"))?;

    h.send(r#"{"v":1,"id":19,"cmd":"delete_station","station":"2002"}"#)?;
    h.wait("reply 19", is_reply(19))?;
    h.wait("stations after delete", is_event("stations"))?;

    h.send(r#"{"v":1,"id":20,"cmd":"shutdown"}"#)?;
    h.wait("reply 20", is_reply(20))?;
    h.wait("exited", is_event("exited"))?;
    Ok(())
}

fn run_transcript(helper: &Path) -> Result<Run, String> {
    run_scenario(helper, basic_scenario)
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

#[test]
fn control_management_transcript() {
    let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/control-management.jsonl");
    let helper = std::env::var_os("PIANOBOX_HELPER_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_pianobar")));

    let run = run_scenario(&helper, management_scenario)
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
