//! Control transcript test: run a helper binary against a fake Pandora server
//! and compare its control-protocol output with a golden file.
//!
//! Recording the golden file with the C helper:
//!   PIANOBOX_HELPER_BIN=$PWD/../target/pianobar/pianobar PIANOBOX_UPDATE_GOLDEN=1 \
//!     cargo test --test control_transcript -- --ignored --nocapture
//!
//! Later, running the test without those variables checks the Rust helper.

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
