use std::env;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use pianobox::control::{Client, Command, Event, Reply, State, Track};

struct Options {
    helper: PathBuf,
    config: Option<PathBuf>,
    full: bool,
    timeout: Duration,
    trace: Option<PathBuf>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("probe failed: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let options = parse_args()?;
    if !options.helper.exists() {
        bail!(
            "helper not found at {}; run cargo build --release --manifest-path helper/Cargo.toml --bin pianobar",
            options.helper.display()
        );
    }

    let mut client = Client::spawn(&options.helper, options.config.as_deref())?;
    if let Some(trace) = &options.trace {
        client.set_trace(trace)?;
    }

    let result = session(&mut client, &options);
    if result.is_err() {
        let tail = client.stderr_tail();
        if !tail.is_empty() {
            eprintln!("helper stderr:\n{tail}");
        }
    }
    result
}

fn session(client: &mut Client, options: &Options) -> Result<()> {
    let ready = wait_checked(client, options.timeout, "ready", |event| {
        matches!(event, Event::Ready { .. })
    })?;
    let (version, protocol) = match ready {
        Event::Ready { version, protocol } => (version, protocol),
        _ => unreachable!(),
    };
    if protocol != 1 {
        bail!("unsupported helper protocol {protocol}; expected 1");
    }
    println!("ready: {version} (protocol {protocol})");

    let state = client
        .wait_state(options.timeout, |state| {
            state.logged_in && !state.stations.is_empty()
        })
        .context("wait for login and stations")?;
    println!("logged in: {} stations", state.stations.len());
    print_state(&state);

    client.send(Command::Pause).and_then(|id| {
        expect_ok(client, id, options.timeout, "pause")?;
        Ok(())
    })?;

    let id = client.send(Command::GetState)?;
    let reply = client.wait_reply(id, options.timeout)?;
    ensure_ok(&reply, "get_state")?;
    let state = reply.state.context("get_state reply has no state")?;
    if !state.logged_in {
        bail!("get_state says not logged in");
    }
    println!("get_state: ok");
    print_state(&state);

    if options.full {
        full_session(client, &state, options.timeout)?;
    }

    client.shutdown(options.timeout)?;
    println!("shutdown: ok");
    println!("probe passed");
    Ok(())
}

fn full_session(client: &mut Client, state: &State, timeout: Duration) -> Result<()> {
    let original_volume = state.playback.volume;
    let target_volume = if original_volume == -10 { -11 } else { -10 };
    client.take_events();
    let id = client.send(Command::SetVolume {
        volume: target_volume,
    })?;
    expect_ok(client, id, timeout, "set_volume")?;
    wait_for_volume(client, timeout, target_volume)?;
    println!("set_volume: {target_volume} dB");

    let current_station = state.station.as_ref().map(|station| station.id.as_str());
    let station = state
        .stations
        .iter()
        .find(|station| Some(station.id.as_str()) != current_station)
        .unwrap_or(&state.stations[0]);
    let target_station = station.id.clone();
    client.take_events();
    let id = client.send(Command::SelectStation {
        station: target_station.clone(),
    })?;
    expect_ok(client, id, timeout, "select_station")?;
    let changed = wait_checked(
        client,
        timeout,
        "station_changed",
        |event| matches!(event, Event::StationChanged { station } if station.id == target_station),
    )?;
    let station_name = match changed {
        Event::StationChanged { station } => station.name,
        _ => unreachable!(),
    };
    let started = wait_checked(client, timeout, "track_started", |event| {
        matches!(event, Event::TrackStarted { .. })
    })?;
    let track = match started {
        Event::TrackStarted { track } => track,
        _ => unreachable!(),
    };
    println!("select_station: {:?}", station_name);
    println!("track_started: {}", track_label(&track));
    pause(client, timeout)?;

    client.take_events();
    let id = client.send(Command::Next)?;
    expect_ok(client, id, timeout, "next")?;
    let started = wait_checked(client, timeout, "track_started after next", |event| {
        matches!(event, Event::TrackStarted { .. })
    })?;
    let track = match started {
        Event::TrackStarted { track } => track,
        _ => unreachable!(),
    };
    println!("next: {}", track_label(&track));
    pause(client, timeout)?;

    client.take_events();
    let id = client.send(Command::Play)?;
    expect_ok(client, id, timeout, "play")?;
    wait_for_paused(client, timeout, false)?;
    println!("play: ok");
    pause(client, timeout)?;

    client.take_events();
    let id = client.send(Command::Explain)?;
    expect_ok(client, id, timeout, "explain")?;
    let explanation = wait_checked(client, timeout, "explanation", |event| {
        matches!(event, Event::Explanation { .. })
    })?;
    let text = match explanation {
        Event::Explanation { text } => text,
        _ => unreachable!(),
    };
    if text.is_empty() {
        println!("explain: (no explanation)");
    } else {
        println!("explain: {text}");
    }

    client.take_events();
    let id = client.send(Command::SetVolume {
        volume: original_volume,
    })?;
    expect_ok(client, id, timeout, "restore set_volume")?;
    wait_for_volume(client, timeout, original_volume)?;
    println!("set_volume restored: {original_volume} dB");
    Ok(())
}

fn pause(client: &mut Client, timeout: Duration) -> Result<()> {
    let id = client.send(Command::Pause)?;
    expect_ok(client, id, timeout, "pause")?;
    wait_for_paused(client, timeout, true)
}

fn wait_for_paused(client: &mut Client, timeout: Duration, paused: bool) -> Result<()> {
    wait_state_checked(client, timeout, "playback state", |state| {
        state.playback.paused == paused
    })?;
    Ok(())
}

fn wait_for_volume(client: &mut Client, timeout: Duration, volume: i32) -> Result<()> {
    wait_state_checked(client, timeout, "volume state", |state| {
        state.playback.volume == volume
    })?;
    Ok(())
}

fn wait_state_checked<F>(
    client: &mut Client,
    timeout: Duration,
    description: &str,
    predicate: F,
) -> Result<State>
where
    F: Fn(&State) -> bool,
{
    let event = wait_checked(
        client,
        timeout,
        description,
        |event| matches!(event, Event::State { state } if predicate(state)),
    )?;
    match event {
        Event::State { state } => Ok(state),
        _ => unreachable!(),
    }
}

fn wait_checked<F>(
    client: &mut Client,
    timeout: Duration,
    description: &str,
    predicate: F,
) -> Result<Event>
where
    F: Fn(&Event) -> bool,
{
    let event = client.wait_event(timeout, |event| {
        predicate(event) || matches!(event, Event::Error { .. })
    })?;
    match event {
        Event::Error { message } => {
            bail!("helper error while waiting for {description}: {message}")
        }
        event => Ok(event),
    }
}

fn expect_ok(client: &mut Client, id: u64, timeout: Duration, name: &str) -> Result<()> {
    let reply = client.wait_reply(id, timeout)?;
    ensure_ok(&reply, name)
}

fn ensure_ok(reply: &Reply, name: &str) -> Result<()> {
    if reply.ok {
        return Ok(());
    }
    bail!(
        "{name} failed: {}",
        reply.error.as_deref().unwrap_or("unknown error")
    );
}

fn print_state(state: &State) {
    let station = state
        .station
        .as_ref()
        .map(|station| station.name.as_str())
        .unwrap_or("-");
    let track = state
        .track
        .as_ref()
        .map(track_label)
        .unwrap_or_else(|| "-".to_owned());
    println!(
        "state: station={station:?} track={track:?} playback={} paused={} volume={}",
        state.playback.state, state.playback.paused, state.playback.volume
    );
}

fn track_label(track: &Track) -> String {
    format!("{} - {}", track.artist, track.title)
}

fn parse_args() -> Result<Options> {
    let mut options = Options {
        helper: env::var_os("PIANOBAR_HELPER")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("helper/target/release")
                    .join(format!("pianobar{}", env::consts::EXE_SUFFIX))
            }),
        config: None,
        full: false,
        timeout: Duration::from_secs(30),
        trace: None,
    };

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--helper" => {
                options.helper = PathBuf::from(args.next().context("--helper needs a path")?);
            }
            "--config" => {
                options.config = Some(PathBuf::from(args.next().context("--config needs a path")?));
            }
            "--full" => options.full = true,
            "--timeout" => {
                let value = args.next().context("--timeout needs seconds")?;
                let seconds: u64 = value
                    .parse()
                    .with_context(|| format!("--timeout value {value:?} is not a whole number"))?;
                if seconds == 0 {
                    bail!("--timeout must be at least 1 second");
                }
                options.timeout = Duration::from_secs(seconds);
            }
            "--trace" => {
                options.trace = Some(PathBuf::from(args.next().context("--trace needs a path")?));
            }
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            other => bail!("unknown argument {other}; use --help"),
        }
    }
    Ok(options)
}

fn print_help() {
    println!(
        "\
Usage: pianobox-probe [OPTIONS]

Start the pianobar helper in control mode and check a session.

Options:
  --helper PATH   helper binary (default: helper/target/release/pianobar; .exe on Windows)
  --config PATH   config file; omit to use pianobar's default config
  --full          also test volume, station switch, next, play and explain
  --timeout SECS  timeout per step (default: 30)
  --trace PATH    write incoming JSON lines to PATH
  -h, --help      show this help

The probe never sends the rate command."
    );
}
