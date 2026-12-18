//! Mock pianobar helper for tests. Speaks the control protocol and needs no
//! network or Pandora account.

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

#[derive(Clone, Copy)]
struct TrackDef {
    id: &'static str,
    title: &'static str,
    artist: &'static str,
    album: &'static str,
    duration: i64,
}

#[derive(Clone, Copy)]
struct StationDef {
    id: &'static str,
    name: &'static str,
    is_quickmix: bool,
    use_quickmix: bool,
    is_creator: bool,
    tracks: &'static [TrackDef],
}

const ROCK_TRACKS: [TrackDef; 3] = [
    TrackDef {
        id: "mock-rock-1",
        title: "Test Signal",
        artist: "The Fixtures",
        album: "Mock Sessions",
        duration: 180,
    },
    TrackDef {
        id: "mock-rock-2",
        title: "Fake Static",
        artist: "Loopback",
        album: "Mock Sessions",
        duration: 200,
    },
    TrackDef {
        id: "mock-rock-3",
        title: "Dry Run",
        artist: "The Fixtures",
        album: "Second Pass",
        duration: 160,
    },
];

const JAZZ_TRACKS: [TrackDef; 3] = [
    TrackDef {
        id: "mock-jazz-1",
        title: "Blue Unit Test",
        artist: "Quartet Zero",
        album: "Stub Standards",
        duration: 210,
    },
    TrackDef {
        id: "mock-jazz-2",
        title: "Slow Assert",
        artist: "Quartet Zero",
        album: "Stub Standards",
        duration: 190,
    },
    TrackDef {
        id: "mock-jazz-3",
        title: "Night Build",
        artist: "The Mocks",
        album: "Late Commit",
        duration: 230,
    },
];

const MIX_TRACKS: [TrackDef; 3] = [
    TrackDef {
        id: "mock-mix-1",
        title: "Mixed Bag",
        artist: "Sample Size",
        album: "Quickmix",
        duration: 170,
    },
    TrackDef {
        id: "mock-mix-2",
        title: "Shuffle On",
        artist: "Sample Size",
        album: "Quickmix",
        duration: 185,
    },
    TrackDef {
        id: "mock-mix-3",
        title: "Repeat Off",
        artist: "Loopback",
        album: "Quickmix",
        duration: 195,
    },
];

const MODES: [(i64, &str, &str); 3] = [
    (0, "Default", "Play a mix of songs like your seeds."),
    (1, "Discovery", "Add more new music to the mix."),
    (2, "Deep Cuts", "Play older and lesser-known songs."),
];

const STATIONS: [StationDef; 3] = [
    StationDef {
        id: "mock-rock",
        name: "Mock Rock",
        is_quickmix: false,
        use_quickmix: true,
        is_creator: true,
        tracks: &ROCK_TRACKS,
    },
    StationDef {
        id: "mock-jazz",
        name: "Mock Jazz",
        is_quickmix: false,
        use_quickmix: true,
        is_creator: true,
        tracks: &JAZZ_TRACKS,
    },
    StationDef {
        id: "mock-mix",
        name: "Mock Mix",
        is_quickmix: true,
        use_quickmix: true,
        is_creator: true,
        tracks: &MIX_TRACKS,
    },
];

fn main() {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                if args.next().is_none() {
                    eprintln!("pianobox-mock-helper: --config needs a path");
                    std::process::exit(2);
                }
            }
            "--control" => {
                if args.next().as_deref() != Some("stdio") {
                    eprintln!("pianobox-mock-helper: --control needs stdio");
                    std::process::exit(2);
                }
            }
            "-h" | "--help" => {
                println!(
                    "\
Usage: pianobox-mock-helper [--config PATH] --control stdio

Fake pianobar helper for tests. It speaks the JSON-lines control protocol,
needs no network or account, and ignores the config file."
                );
                return;
            }
            other => {
                eprintln!("pianobox-mock-helper: unknown argument {other}; use --help");
                std::process::exit(2);
            }
        }
    }
    run();
}

fn run() {
    let (line_tx, line_rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(line) => {
                    if line_tx.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    emit(&event_json(
        "ready",
        json!({"version": "pianobox-mock 1", "protocol": 1}),
    ));
    emit(&event_json("logged_in", json!({})));

    let mut mock = Mock::new();
    emit(&event_json(
        "stations",
        json!({"stations": mock.stations_json()}),
    ));
    mock.emit_state();

    loop {
        match line_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                if !mock.handle_line(&line) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                emit(&event_json("exited", json!({"reason": "stdin_closed"})));
                return;
            }
        }
        mock.tick();
    }
}

struct StationEntry {
    id: String,
    name: String,
    is_quickmix: bool,
    use_quickmix: bool,
    is_creator: bool,
    tracks: &'static [TrackDef],
}

struct Mock {
    stations: Vec<StationEntry>,
    next_station: usize,
    station: Option<usize>,
    current: Option<usize>,
    queue: VecDeque<usize>,
    history: VecDeque<Value>,
    rating: i32,
    paused: bool,
    elapsed: i64,
    volume: i32,
    username: String,
    explicit_filter: bool,
    artist_seeds: Vec<(String, String)>,
    song_seeds: Vec<(String, String, String)>,
    feedback: Vec<(String, String, String, String)>,
    station_mode: i64,
    tick: Instant,
}

impl Mock {
    fn new() -> Self {
        let stations = STATIONS
            .iter()
            .map(|station| StationEntry {
                id: station.id.to_owned(),
                name: station.name.to_owned(),
                is_quickmix: station.is_quickmix,
                use_quickmix: station.use_quickmix,
                is_creator: station.is_creator,
                tracks: station.tracks,
            })
            .collect();
        let mut mock = Self {
            stations,
            next_station: 0,
            station: None,
            current: None,
            queue: VecDeque::new(),
            history: VecDeque::new(),
            rating: 0,
            paused: true,
            elapsed: 0,
            volume: 0,
            username: "listener@example.com".to_owned(),
            explicit_filter: false,
            artist_seeds: vec![
                ("mock-seed-artist-1".to_owned(), "The Fixtures".to_owned()),
                ("mock-seed-artist-2".to_owned(), "Loopback".to_owned()),
            ],
            song_seeds: vec![(
                "mock-seed-song-1".to_owned(),
                "Test Signal".to_owned(),
                "The Fixtures".to_owned(),
            )],
            feedback: vec![
                (
                    "mock-feedback-1".to_owned(),
                    "Test Signal".to_owned(),
                    "The Fixtures".to_owned(),
                    "love".to_owned(),
                ),
                (
                    "mock-feedback-2".to_owned(),
                    "Fake Static".to_owned(),
                    "Loopback".to_owned(),
                    "ban".to_owned(),
                ),
            ],
            station_mode: 0,
            tick: Instant::now(),
        };
        // Optional test hook: start with a station already playing.
        if let Ok(station_id) = std::env::var("PIANOBOX_MOCK_STATION")
            && let Some(index) = mock
                .stations
                .iter()
                .position(|station| station.id == station_id)
        {
            let count = mock.stations[index].tracks.len();
            mock.station = Some(index);
            mock.current = Some(0);
            mock.queue = (1..count).collect();
            mock.paused = false;
        }
        mock
    }

    fn stations_json(&self) -> Vec<Value> {
        (0..self.stations.len())
            .map(|index| self.station_json(index))
            .collect()
    }

    fn station_json(&self, index: usize) -> Value {
        let station = &self.stations[index];
        json!({
            "id": station.id,
            "name": station.name,
            "is_quickmix": station.is_quickmix,
            "use_quickmix": station.use_quickmix,
            "is_creator": station.is_creator,
        })
    }

    fn queue_json(&self) -> Vec<Value> {
        let Some(station) = self.station else {
            return Vec::new();
        };
        let def = &STATIONS[station];
        self.queue
            .iter()
            .map(|&index| Self::track_json(&def.tracks[index], def.id, 0))
            .collect()
    }

    fn history_json(&self) -> Vec<Value> {
        self.history.iter().cloned().collect()
    }

    fn current_track(&self) -> Option<&'static TrackDef> {
        let station = self.station?;
        let current = self.current?;
        self.stations[station].tracks.get(current)
    }

    fn current_track_json(&self) -> Option<Value> {
        let station = self.station?;
        let def = &self.stations[station];
        let current = self.current?;
        Some(Self::track_json(&def.tracks[current], &def.id, self.rating))
    }

    fn track_json(track: &TrackDef, station_id: &str, rating: i32) -> Value {
        let cover = std::env::var("PIANOBOX_MOCK_COVER").unwrap_or_default();
        json!({
            "id": track.id,
            "title": track.title,
            "artist": track.artist,
            "album": track.album,
            "cover_art": cover,
            "detail_url": "",
            "station_id": station_id,
            "duration": track.duration,
            "rating": rating,
        })
    }

    fn playback_json(&self) -> Value {
        let duration = self
            .current_track()
            .map(|track| track.duration)
            .unwrap_or(0);
        let state = if self.current.is_none() {
            "stopped"
        } else if self.paused {
            "paused"
        } else {
            "playing"
        };
        json!({
            "state": state,
            "paused": self.paused,
            "elapsed": self.elapsed,
            "duration": duration,
            "volume": self.volume,
        })
    }

    fn state_json(&self) -> Value {
        let station = self.station.map(|index| self.station_json(index));
        let track = self.current_track_json();
        json!({
            "logged_in": true,
            "station": station,
            "stations": self.stations_json(),
            "track": track,
            "playback": self.playback_json(),
            "queue": self.queue_json(),
            "history": self.history_json(),
        })
    }

    fn emit_state(&self) {
        emit(&event_json("state", json!({"state": self.state_json()})));
    }

    fn emit_playback_changed(&self) {
        emit(&event_json(
            "playback_changed",
            json!({"playback": self.playback_json()}),
        ));
    }

    fn handle_line(&mut self, line: &str) -> bool {
        let line = line.trim();
        if line.is_empty() {
            return true;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                emit(&event_json(
                    "error",
                    json!({"message": format!("invalid JSON: {error}")}),
                ));
                return true;
            }
        };
        let Some(id) = value.get("id").and_then(Value::as_i64) else {
            emit(&event_json(
                "error",
                json!({"message": "request has no integer id"}),
            ));
            return true;
        };
        let Some(cmd) = value.get("cmd").and_then(Value::as_str) else {
            emit(&reply_error(id, "request has no cmd"));
            return true;
        };
        match cmd {
            "get_state" => {
                emit(&json!({
                    "v": 1,
                    "id": id,
                    "ok": true,
                    "state": self.state_json(),
                }));
                true
            }
            "select_station" => self.select_station(id, &value),
            "create_station" => self.create_station(id, &value),
            "create_station_from_music" => self.create_station_from_music(id, &value),
            "create_station_from_track" => self.create_station_from_track(id, &value),
            "rename_station" => self.rename_station(id, &value),
            "add_seed" => self.add_seed(id, &value),
            "set_quickmix" => self.set_quickmix(id, &value),
            "add_shared_station" => self.add_shared_station(id, &value),
            "bookmark" => self.bookmark(id, &value),
            "search_music" => self.search_music(id, &value),
            "get_settings" => self.get_settings(id),
            "set_settings" => self.set_settings(id, &value),
            "get_genre_stations" => self.get_genre_stations(id),
            "get_station_info" => self.get_station_info(id, &value),
            "delete_seed" => self.delete_seed(id, &value),
            "delete_feedback" => self.delete_feedback(id, &value),
            "get_station_modes" => self.get_station_modes(id, &value),
            "set_station_mode" => self.set_station_mode(id, &value),
            "delete_station" => self.delete_station(id, &value),
            "play" => self.play(id),
            "pause" => self.pause(id),
            "next" => self.next(id),
            "set_volume" => self.set_volume(id, &value),
            "rate" => self.rate(id, &value),
            "explain" => self.explain(id),
            "shutdown" => {
                emit(&reply_ok(id));
                emit(&event_json("exited", json!({"reason": "shutdown"})));
                false
            }
            _ => {
                emit(&reply_error(id, "unknown command"));
                true
            }
        }
    }

    fn select_station(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "select_station needs a station id"));
            return true;
        };
        let Some(index) = self
            .stations
            .iter()
            .position(|station| station.id == station_id)
        else {
            emit(&reply_error(id, "station not found"));
            return true;
        };

        let count = self.stations[index].tracks.len();
        self.station = Some(index);
        self.current = Some(0);
        self.queue = (1..count).collect();
        self.history.clear();
        self.rating = 0;
        self.paused = false;
        self.elapsed = 0;
        self.tick = Instant::now();

        emit(&reply_ok(id));
        emit(&event_json(
            "station_changed",
            json!({"station": self.station_json(index)}),
        ));
        emit(&event_json("queue", json!({"queue": self.queue_json()})));
        if let Some(track) = self.current_track_json() {
            emit(&event_json("track_started", json!({"track": track})));
        }
        self.emit_playback_changed();
        emit(&event_json(
            "history",
            json!({"history": self.history_json()}),
        ));
        self.emit_state();
        true
    }

    fn create_station(&mut self, id: i64, request: &Value) -> bool {
        let Some(query) = request.get("query").and_then(Value::as_str) else {
            emit(&reply_error(id, "create_station needs a query"));
            return true;
        };
        let query = query.trim();
        if query.is_empty() {
            emit(&reply_error(id, "create_station needs a query"));
            return true;
        }
        if query.to_lowercase().contains("nothing") {
            emit(&reply_error(id, "no match found for that name"));
            return true;
        }
        let station_id = self.add_station(format!("{query} Radio"));
        let _ = station_id;
        emit(&reply_ok(id));
        emit(&event_json(
            "stations",
            json!({"stations": self.stations_json()}),
        ));
        self.emit_state();
        true
    }

    fn add_station(&mut self, name: String) -> String {
        let station_id = format!("mock-user-{}", self.next_station);
        self.next_station += 1;
        self.stations.push(StationEntry {
            id: station_id.clone(),
            name,
            is_quickmix: false,
            use_quickmix: true,
            is_creator: true,
            tracks: &ROCK_TRACKS,
        });
        station_id
    }

    fn emit_stations(&self) {
        emit(&event_json(
            "stations",
            json!({"stations": self.stations_json()}),
        ));
    }

    fn search_music(&mut self, id: i64, request: &Value) -> bool {
        let Some(query) = request.get("query").and_then(Value::as_str) else {
            emit(&reply_error(id, "search_music needs a query"));
            return true;
        };
        let query = query.trim();
        if query.is_empty() {
            emit(&reply_error(id, "search_music needs a query"));
            return true;
        }
        let results: Vec<Value> = if query.to_lowercase().contains("nothing") {
            Vec::new()
        } else {
            vec![
                json!({
                    "kind": "artist",
                    "music_id": format!("mock-artist:{query}"),
                    "name": query,
                    "detail": "",
                }),
                json!({
                    "kind": "song",
                    "music_id": "mock-song:mock-rock-1",
                    "name": "Test Signal",
                    "detail": "The Fixtures",
                }),
            ]
        };
        emit(&event_json(
            "search_results",
            json!({"query": query, "results": results}),
        ));
        emit(&reply_ok(id));
        true
    }

    fn get_genre_stations(&mut self, id: i64) -> bool {
        emit(&event_json(
            "genre_stations",
            json!({
                "categories": [
                    {
                        "name": "Rock",
                        "stations": [
                            {"name": "Classic Rock", "music_id": "mock-genre:classic-rock"},
                            {"name": "Indie Rock", "music_id": "mock-genre:indie-rock"},
                        ],
                    },
                    {
                        "name": "Jazz",
                        "stations": [
                            {"name": "Smooth Jazz", "music_id": "mock-genre:smooth-jazz"},
                        ],
                    },
                ],
            }),
        ));
        emit(&reply_ok(id));
        true
    }

    fn station_is_quickmix(&self, station_id: &str) -> Option<bool> {
        self.stations
            .iter()
            .find(|station| station.id == station_id)
            .map(|station| station.is_quickmix)
    }

    fn emit_station_info(&self, station_id: &str) {
        let artists: Vec<Value> = self
            .artist_seeds
            .iter()
            .map(|(seed_id, name)| json!({"seed_id": seed_id, "name": name}))
            .collect();
        let songs: Vec<Value> = self
            .song_seeds
            .iter()
            .map(|(seed_id, title, artist)| {
                json!({"seed_id": seed_id, "title": title, "artist": artist})
            })
            .collect();
        let feedback: Vec<Value> = self
            .feedback
            .iter()
            .map(|(feedback_id, title, artist, rating)| {
                json!({
                    "feedback_id": feedback_id,
                    "title": title,
                    "artist": artist,
                    "rating": rating,
                })
            })
            .collect();
        emit(&event_json(
            "station_info",
            json!({
                "station": station_id,
                "artists": artists,
                "songs": songs,
                "feedback": feedback,
            }),
        ));
    }

    fn get_station_info(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "get_station_info needs a station id"));
            return true;
        };
        if self.station_is_quickmix(station_id).is_none() {
            emit(&reply_error(id, "station not found"));
            return true;
        }
        self.emit_station_info(station_id);
        emit(&reply_ok(id));
        true
    }

    fn delete_seed(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "delete_seed needs a station id"));
            return true;
        };
        let Some(kind) = request.get("kind").and_then(Value::as_str) else {
            emit(&reply_error(
                id,
                "delete_seed needs a kind: artist, song or station",
            ));
            return true;
        };
        let Some(seed_id) = request.get("seed_id").and_then(Value::as_str) else {
            emit(&reply_error(id, "delete_seed needs a seed id"));
            return true;
        };
        if self.station_is_quickmix(station_id).is_none() {
            emit(&reply_error(id, "station not found"));
            return true;
        }
        let removed = match kind {
            "artist" => {
                let before = self.artist_seeds.len();
                self.artist_seeds.retain(|(seed, _)| seed != seed_id);
                self.artist_seeds.len() != before
            }
            "song" => {
                let before = self.song_seeds.len();
                self.song_seeds.retain(|(seed, _, _)| seed != seed_id);
                self.song_seeds.len() != before
            }
            "station" => false,
            _ => {
                emit(&reply_error(id, "kind must be artist, song or station"));
                return true;
            }
        };
        if !removed {
            emit(&reply_error(id, "seed not found"));
            return true;
        }
        self.emit_station_info(station_id);
        emit(&reply_ok_message(id, "Seed removed"));
        true
    }

    fn delete_feedback(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "delete_feedback needs a station id"));
            return true;
        };
        let Some(feedback_id) = request.get("feedback_id").and_then(Value::as_str) else {
            emit(&reply_error(id, "delete_feedback needs a feedback id"));
            return true;
        };
        if self.station_is_quickmix(station_id).is_none() {
            emit(&reply_error(id, "station not found"));
            return true;
        }
        let before = self.feedback.len();
        self.feedback
            .retain(|(feedback, _, _, _)| feedback != feedback_id);
        if self.feedback.len() == before {
            emit(&reply_error(id, "feedback not found"));
            return true;
        }
        self.emit_station_info(station_id);
        emit(&reply_ok_message(id, "Feedback removed"));
        true
    }

    fn modes_json(&self) -> Vec<Value> {
        MODES
            .iter()
            .map(|(id, name, description)| {
                json!({
                    "id": id,
                    "name": name,
                    "description": description,
                    "active": *id == self.station_mode,
                })
            })
            .collect()
    }

    fn emit_station_modes(&self, station_id: &str) {
        emit(&event_json(
            "station_modes",
            json!({"station": station_id, "modes": self.modes_json()}),
        ));
    }

    fn get_station_modes(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "get_station_modes needs a station id"));
            return true;
        };
        match self.station_is_quickmix(station_id) {
            None => {
                emit(&reply_error(id, "station not found"));
                return true;
            }
            Some(true) => {
                emit(&reply_error(
                    id,
                    "station mode is not available for QuickMix",
                ));
                return true;
            }
            Some(false) => {}
        }
        self.emit_station_modes(station_id);
        emit(&reply_ok(id));
        true
    }

    fn set_station_mode(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "set_station_mode needs a station id"));
            return true;
        };
        let Some(mode_id) = request.get("mode_id").and_then(Value::as_i64) else {
            emit(&reply_error(
                id,
                "set_station_mode needs an integer mode id",
            ));
            return true;
        };
        match self.station_is_quickmix(station_id) {
            None => {
                emit(&reply_error(id, "station not found"));
                return true;
            }
            Some(true) => {
                emit(&reply_error(
                    id,
                    "station mode is not available for QuickMix",
                ));
                return true;
            }
            Some(false) => {}
        }
        if !MODES.iter().any(|(mode, _, _)| *mode == mode_id) {
            emit(&reply_error(id, "unknown station mode"));
            return true;
        }
        self.station_mode = mode_id;
        self.emit_station_modes(station_id);
        emit(&reply_ok_message(id, "Station mode set"));
        true
    }

    fn create_station_from_music(&mut self, id: i64, request: &Value) -> bool {
        let Some(music_id) = request.get("music_id").and_then(Value::as_str) else {
            emit(&reply_error(
                id,
                "create_station_from_music needs a music id",
            ));
            return true;
        };
        let name = if let Some(rest) = music_id.strip_prefix("mock-artist:") {
            format!("{rest} Radio")
        } else if music_id.starts_with("mock-song:") {
            "Test Signal Radio".to_owned()
        } else if let Some(rest) = music_id.strip_prefix("mock-genre:") {
            format!("{} Radio", title_words(rest))
        } else {
            emit(&reply_error(id, "music not found"));
            return true;
        };
        self.add_station(name);
        emit(&reply_ok(id));
        self.emit_stations();
        self.emit_state();
        true
    }

    fn create_station_from_track(&mut self, id: i64, request: &Value) -> bool {
        let Some(kind) = request.get("kind").and_then(Value::as_str) else {
            emit(&reply_error(id, "create_station_from_track needs a kind"));
            return true;
        };
        let Some(station) = self.station else {
            emit(&reply_error(id, "no track is playing"));
            return true;
        };
        let Some(current) = self.current else {
            emit(&reply_error(id, "no track is playing"));
            return true;
        };
        let track = self.stations[station].tracks[current];
        let name = match kind {
            "song" => format!("{} Radio", track.title),
            "artist" => format!("{} Radio", track.artist),
            _ => {
                emit(&reply_error(id, "kind must be song or artist"));
                return true;
            }
        };
        self.add_station(name);
        emit(&reply_ok(id));
        self.emit_stations();
        self.emit_state();
        true
    }

    fn rename_station(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "rename_station needs a station id"));
            return true;
        };
        let Some(name) = request.get("name").and_then(Value::as_str) else {
            emit(&reply_error(id, "rename_station needs a name"));
            return true;
        };
        let name = name.trim();
        if name.is_empty() {
            emit(&reply_error(id, "station name must not be empty"));
            return true;
        }
        let Some(station) = self
            .stations
            .iter_mut()
            .find(|station| station.id == station_id)
        else {
            emit(&reply_error(id, "station not found"));
            return true;
        };
        station.name = name.to_owned();
        emit(&reply_ok(id));
        self.emit_stations();
        self.emit_state();
        true
    }

    fn add_seed(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "add_seed needs a station id"));
            return true;
        };
        let Some(music_id) = request.get("music_id").and_then(Value::as_str) else {
            emit(&reply_error(id, "add_seed needs a music id"));
            return true;
        };
        if !self.stations.iter().any(|station| station.id == station_id) {
            emit(&reply_error(id, "station not found"));
            return true;
        }
        if music_id.is_empty() {
            emit(&reply_error(id, "add_seed needs a music id"));
            return true;
        }
        if !music_id.starts_with("mock-") {
            emit(&reply_error(id, "music not found"));
            return true;
        }
        emit(&reply_ok_message(id, "Music added to station"));
        true
    }

    fn set_quickmix(&mut self, id: i64, request: &Value) -> bool {
        let Some(items) = request.get("stations").and_then(Value::as_array) else {
            emit(&reply_error(id, "set_quickmix needs a stations list"));
            return true;
        };
        if !self.stations.iter().any(|station| station.is_quickmix) {
            emit(&reply_error(id, "no QuickMix station found"));
            return true;
        }
        let mut ids: Vec<&str> = Vec::new();
        for item in items {
            let Some(station_id) = item.as_str() else {
                emit(&reply_error(id, "set_quickmix needs station ids"));
                return true;
            };
            let Some(station) = self
                .stations
                .iter()
                .find(|station| station.id == station_id)
            else {
                emit(&reply_error(id, "station not found"));
                return true;
            };
            if station.is_quickmix {
                emit(&reply_error(id, "cannot add QuickMix to itself"));
                return true;
            }
            ids.push(station_id);
        }
        for station in &mut self.stations {
            if !station.is_quickmix {
                station.use_quickmix = ids.contains(&station.id.as_str());
            }
        }
        emit(&reply_ok_message(id, "QuickMix updated"));
        self.emit_stations();
        self.emit_state();
        true
    }

    fn add_shared_station(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station_id").and_then(Value::as_str) else {
            emit(&reply_error(id, "add_shared_station needs a station id"));
            return true;
        };
        if station_id.is_empty() || !station_id.chars().all(|c| c.is_ascii_digit()) {
            emit(&reply_error(id, "station ID must use digits only"));
            return true;
        }
        self.stations.push(StationEntry {
            id: station_id.to_owned(),
            name: format!("Shared {station_id}"),
            is_quickmix: false,
            use_quickmix: true,
            is_creator: true,
            tracks: &ROCK_TRACKS,
        });
        emit(&reply_ok(id));
        self.emit_stations();
        self.emit_state();
        true
    }

    fn bookmark(&mut self, id: i64, request: &Value) -> bool {
        let Some(kind) = request.get("kind").and_then(Value::as_str) else {
            emit(&reply_error(id, "bookmark needs a kind: song or artist"));
            return true;
        };
        if !matches!(kind, "song" | "artist") {
            emit(&reply_error(id, "kind must be song or artist"));
            return true;
        }
        if self.current_track().is_none() {
            emit(&reply_error(id, "no track is playing"));
            return true;
        }
        let message = match kind {
            "artist" => "Bookmarked artist",
            _ => "Bookmarked song",
        };
        emit(&reply_ok_message(id, message));
        true
    }

    fn get_settings(&mut self, id: i64) -> bool {
        emit(&event_json(
            "account_settings",
            json!({
                "username": self.username,
                "explicit_content_filter": self.explicit_filter,
            }),
        ));
        emit(&reply_ok(id));
        true
    }

    fn set_settings(&mut self, id: i64, request: &Value) -> bool {
        let Some(enabled) = request
            .get("explicit_content_filter")
            .and_then(Value::as_bool)
        else {
            emit(&reply_error(
                id,
                "set_settings needs explicit_content_filter true or false",
            ));
            return true;
        };
        self.explicit_filter = enabled;
        emit(&event_json(
            "account_settings",
            json!({
                "username": self.username,
                "explicit_content_filter": self.explicit_filter,
            }),
        ));
        emit(&reply_ok_message(
            id,
            if enabled {
                "Explicit content filter on"
            } else {
                "Explicit content filter off"
            },
        ));
        true
    }

    fn delete_station(&mut self, id: i64, request: &Value) -> bool {
        let Some(station_id) = request.get("station").and_then(Value::as_str) else {
            emit(&reply_error(id, "delete_station needs a station id"));
            return true;
        };
        let Some(index) = self
            .stations
            .iter()
            .position(|station| station.id == station_id)
        else {
            emit(&reply_error(id, "station not found"));
            return true;
        };
        self.stations.remove(index);
        match self.station {
            Some(current) if current == index => {
                self.station = None;
                self.current = None;
                self.queue.clear();
                self.paused = true;
                self.elapsed = 0;
                self.tick = Instant::now();
            }
            Some(current) if current > index => self.station = Some(current - 1),
            _ => {}
        }
        emit(&reply_ok(id));
        emit(&event_json(
            "stations",
            json!({"stations": self.stations_json()}),
        ));
        emit(&event_json("queue", json!({"queue": self.queue_json()})));
        self.emit_state();
        true
    }

    fn play(&mut self, id: i64) -> bool {
        self.paused = false;
        self.tick = Instant::now();
        emit(&reply_ok(id));
        self.emit_playback_changed();
        self.emit_state();
        true
    }

    fn pause(&mut self, id: i64) -> bool {
        self.paused = true;
        emit(&reply_ok(id));
        self.emit_playback_changed();
        self.emit_state();
        true
    }

    fn next(&mut self, id: i64) -> bool {
        if self.current_track().is_none() {
            emit(&reply_error(id, "no track is playing"));
            return true;
        }
        emit(&reply_ok(id));
        self.advance();
        true
    }

    fn set_volume(&mut self, id: i64, request: &Value) -> bool {
        let Some(volume) = request.get("volume").and_then(Value::as_i64) else {
            emit(&reply_error(id, "set_volume needs a volume number"));
            return true;
        };
        self.volume = volume.clamp(-30, 5) as i32;
        emit(&reply_ok(id));
        self.emit_playback_changed();
        self.emit_state();
        true
    }

    fn rate(&mut self, id: i64, request: &Value) -> bool {
        let Some(rating) = request.get("rating").and_then(Value::as_str) else {
            emit(&reply_error(id, "rate needs love, ban or tired"));
            return true;
        };
        let Some(value) = (match rating {
            "love" => Some(1),
            "ban" => Some(2),
            "tired" => Some(3),
            _ => None,
        }) else {
            emit(&reply_error(id, "rating must be love, ban or tired"));
            return true;
        };
        if let Some(index) = request.get("history_index").and_then(Value::as_u64) {
            let Some(entry) = self.history.get_mut(index as usize) else {
                emit(&reply_error(id, "no such track in history"));
                return true;
            };
            let Some(obj) = entry.as_object_mut() else {
                emit(&reply_error(id, "no such track in history"));
                return true;
            };
            obj.insert("rating".to_owned(), json!(value));
            let track = entry.clone();
            emit(&reply_ok(id));
            emit(&event_json(
                "rating_changed",
                json!({"track": track, "rating": rating}),
            ));
            emit(&event_json(
                "history",
                json!({"history": self.history_json()}),
            ));
            self.emit_state();
            return true;
        }
        if self.current_track().is_none() {
            emit(&reply_error(id, "no track is playing"));
            return true;
        }

        self.rating = value;
        let track = self.current_track_json();
        emit(&reply_ok(id));
        emit(&event_json(
            "rating_changed",
            json!({"track": track, "rating": rating}),
        ));
        self.emit_state();
        // Ban and tired skip the track. Love keeps playing.
        if rating != "love" {
            self.advance();
        }
        true
    }

    fn explain(&mut self, id: i64) -> bool {
        let Some(station) = self.station else {
            emit(&reply_error(id, "no track is playing"));
            return true;
        };
        let Some(current) = self.current else {
            emit(&reply_error(id, "no track is playing"));
            return true;
        };
        let def = &self.stations[station];
        let track = &def.tracks[current];
        let text = format!(
            "Mock explanation: \"{}\" by {} fits \"{}\".",
            track.title, track.artist, def.name
        );
        emit(&event_json("explanation", json!({"text": text})));
        emit(&reply_ok(id));
        true
    }

    fn advance(&mut self) {
        let Some(station) = self.station else {
            return;
        };
        let Some(current) = self.current else {
            return;
        };
        let def = &self.stations[station];
        let finished = Self::track_json(&def.tracks[current], &def.id, self.rating);
        self.history.push_front(finished);
        while self.history.len() > 10 {
            self.history.pop_back();
        }

        let next = match self.queue.pop_front() {
            Some(index) => index,
            None => (current + 1) % def.tracks.len(),
        };
        self.queue.clear();
        for step in 1..def.tracks.len() {
            self.queue.push_back((next + step) % def.tracks.len());
        }
        self.current = Some(next);
        self.rating = 0;
        self.elapsed = 0;
        self.tick = Instant::now();

        if let Some(track) = self.current_track_json() {
            emit(&event_json("track_started", json!({"track": track})));
        }
        emit(&event_json("queue", json!({"queue": self.queue_json()})));
        emit(&event_json(
            "history",
            json!({"history": self.history_json()}),
        ));
        self.emit_playback_changed();
        self.emit_state();
    }

    fn tick(&mut self) {
        if self.current_track().is_none() || self.paused {
            self.tick = Instant::now();
            return;
        }
        let now = Instant::now();
        while now.duration_since(self.tick) >= Duration::from_secs(1) {
            self.tick += Duration::from_secs(1);
            let duration = self
                .current_track()
                .map(|track| track.duration)
                .unwrap_or(0);
            if self.elapsed + 1 >= duration {
                self.advance();
            } else {
                self.elapsed += 1;
                emit(&event_json(
                    "progress",
                    json!({"playback": self.playback_json()}),
                ));
            }
            if self.current_track().is_none() || self.paused {
                break;
            }
        }
    }
}

fn title_words(value: &str) -> String {
    value
        .split('-')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn event_json(name: &str, fields: Value) -> Value {
    let mut map = Map::new();
    map.insert("v".to_owned(), json!(1));
    map.insert("event".to_owned(), json!(name));
    if let Value::Object(fields) = fields {
        for (key, value) in fields {
            map.insert(key, value);
        }
    }
    Value::Object(map)
}

fn reply_ok(id: i64) -> Value {
    json!({"v": 1, "id": id, "ok": true})
}

fn reply_ok_message(id: i64, message: &str) -> Value {
    json!({"v": 1, "id": id, "ok": true, "message": message})
}

fn reply_error(id: i64, message: &str) -> Value {
    json!({"v": 1, "id": id, "ok": false, "error": message})
}

fn emit(value: &Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}
