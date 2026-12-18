//! pianobar helper (Rust). Runs the control channel on stdio.
//!
//! Usage: `pianobar --config <path> --control stdio`.

use std::fs;
use std::io::{BufRead, Write};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use pianobox_helper::client::Client;
use pianobox_helper::config::parse_config;
use pianobox_helper::session::{Output, Session};

const USAGE: &str = "\
usage: pianobar --config <path> --control stdio

Rust replacement for the patched C pianobar helper.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return;
    }

    let mut config_path: Option<String> = None;
    let mut control_stdio = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" if i + 1 < args.len() => {
                config_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--control" if i + 1 < args.len() => {
                if args[i + 1] != "stdio" {
                    eprintln!("Unknown control mode: {}", args[i + 1]);
                    std::process::exit(2);
                }
                control_stdio = true;
                i += 2;
            }
            other => {
                eprintln!("pianobar helper: unknown argument: {other}");
                eprint!("{USAGE}");
                std::process::exit(2);
            }
        }
    }

    let Some(config_path) = config_path else {
        eprintln!("pianobar helper: --config is required");
        std::process::exit(2);
    };
    if !control_stdio {
        eprintln!("pianobar helper: only --control stdio is supported");
        std::process::exit(2);
    }

    let text = match fs::read_to_string(&config_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("pianobar helper: cannot read {config_path}: {e}");
            std::process::exit(2);
        }
    };
    let (config, notes) = parse_config(&text);
    for note in notes {
        eprintln!("{note}");
    }

    let client = match Client::new(config.clone()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pianobar helper: {e:?}");
            std::process::exit(2);
        }
    };
    let mut session = Session::new(client, config);
    let stdout = std::io::stdout();
    let mut out = Output::new(stdout.lock());

    session.startup(&mut out);
    if session.exited() {
        let _ = out;
        std::process::exit(1);
    }

    // Read stdin on a thread so the main loop can tick progress and track end.
    let (tx, rx) = mpsc::channel::<Option<String>>();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(l) => {
                    if tx.send(Some(l)).is_err() {
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(None);
    });

    loop {
        session.advance(&mut out);
        if session.exited() {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Some(line)) => session.handle_line(&mut out, &line),
            Ok(None) => {
                session.stdin_closed(&mut out);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                session.stdin_closed(&mut out);
                break;
            }
        }
        if session.exited() {
            break;
        }
        session.tick(&mut out);
    }
    let _ = std::io::stdout().flush();
}
