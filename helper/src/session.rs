//! Session state, pacing loop, and control protocol output, ported from
//! `control.c`, `main.c`, and the actions in `ui_act.c`.
//!
//! Phase 3 uses a silent sink: track time comes from a clock and the track
//! ends when its duration is reached.

use std::collections::VecDeque;
use std::io::Write;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::client::{Client, ClientError};
use crate::config::Config;
use crate::request::Rating;
use crate::response::{Song, Station};

const PROTOCOL: i64 = 1;
const VOLUME_MIN: i64 = -30;
const VOLUME_MAX: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Dead,
    Waiting,
    Playing,
    Finished,
}

/// Writes one JSON record per line to the control stream.
pub struct Output<W: Write> {
    w: W,
}

impl<W: Write> Output<W> {
    pub fn new(w: W) -> Self {
        Self { w }
    }

    pub fn emit(&mut self, v: &Value) {
        let _ = writeln!(self.w, "{v}");
        let _ = self.w.flush();
    }
}

pub struct Session {
    client: Client,
    config: Config,
    logged_in: bool,
    stations: Vec<Station>,
    current_station: Option<Station>,
    next_station: Option<Station>,
    /// Current track first, then the upcoming queue.
    playlist: VecDeque<Song>,
    /// Most recent first.
    history: Vec<Song>,
    volume: i64,
    paused: bool,
    mode: Mode,
    elapsed_base: u32,
    started_at: Option<Instant>,
    last_progress_at: Option<Instant>,
    exited: bool,
}

impl Session {
    pub fn new(client: Client, config: Config) -> Self {
        let volume = config.volume.clamp(VOLUME_MIN as i32, VOLUME_MAX as i32) as i64;
        Self {
            client,
            config,
            logged_in: false,
            stations: Vec::new(),
            current_station: None,
            next_station: None,
            playlist: VecDeque::new(),
            history: Vec::new(),
            volume,
            paused: false,
            mode: Mode::Dead,
            elapsed_base: 0,
            started_at: None,
            last_progress_at: None,
            exited: false,
        }
    }

    pub fn exited(&self) -> bool {
        self.exited
    }

    // ---- JSON shapes ----

    fn song_json(song: &Song) -> Value {
        let s = |o: &Option<String>| o.clone().unwrap_or_default();
        json!({
            "id": s(&song.music_id),
            "title": s(&song.title),
            "artist": s(&song.artist),
            "album": s(&song.album),
            "cover_art": s(&song.cover_art),
            "detail_url": s(&song.detail_url),
            "station_id": s(&song.station_id),
            "duration": song.length,
            "rating": rating_int(song.rating),
        })
    }

    fn station_json(station: &Station) -> Value {
        let s = |o: &Option<String>| o.clone().unwrap_or_default();
        json!({
            "id": s(&station.id),
            "name": s(&station.name),
            "is_quickmix": station.is_quick_mix,
            "use_quickmix": station.use_quick_mix,
            "is_creator": station.is_creator,
        })
    }

    fn stations_json(&self) -> Value {
        Value::Array(self.stations.iter().map(Self::station_json).collect())
    }

    fn queue_json(&self) -> Value {
        Value::Array(self.playlist.iter().skip(1).map(Self::song_json).collect())
    }

    fn history_json(&self) -> Value {
        Value::Array(self.history.iter().map(Self::song_json).collect())
    }

    fn elapsed(&self) -> u32 {
        if self.mode == Mode::Playing && !self.paused {
            if let Some(t) = self.started_at {
                return self.elapsed_base + t.elapsed().as_secs() as u32;
            }
        }
        self.elapsed_base
    }

    fn playback_json(&self, starting: bool) -> Value {
        let duration = self.playlist.front().map(|s| s.length).unwrap_or(0);
        let state = if self.playlist.is_empty() {
            "stopped"
        } else if starting {
            if self.paused { "paused" } else { "loading" }
        } else {
            match self.mode {
                Mode::Playing => {
                    if self.paused {
                        "paused"
                    } else {
                        "playing"
                    }
                }
                Mode::Waiting => "loading",
                Mode::Dead | Mode::Finished => "stopped",
            }
        };
        json!({
            "state": state,
            "paused": self.paused,
            "elapsed": self.elapsed(),
            "duration": duration,
            "volume": self.volume,
        })
    }

    fn state_json(&self, starting: bool) -> Value {
        json!({
            "logged_in": self.logged_in,
            "station": self.current_station.as_ref().map(Self::station_json),
            "stations": self.stations_json(),
            "track": self.playlist.front().map(Self::song_json),
            "playback": self.playback_json(starting),
            "queue": self.queue_json(),
            "history": self.history_json(),
        })
    }

    // ---- emission ----

    fn emit_event<W: Write>(out: &mut Output<W>, name: &str, extra: Value) {
        let mut o = serde_json::Map::new();
        o.insert("v".into(), json!(PROTOCOL));
        o.insert("event".into(), json!(name));
        if let Value::Object(map) = extra {
            for (k, v) in map {
                o.insert(k, v);
            }
        }
        out.emit(&Value::Object(o));
    }

    fn emit_state<W: Write>(&self, out: &mut Output<W>, starting: bool) {
        Self::emit_event(out, "state", json!({ "state": self.state_json(starting) }));
    }

    fn emit_error<W: Write>(out: &mut Output<W>, message: String) {
        Self::emit_event(out, "error", json!({ "message": message }));
    }

    fn reply_ok<W: Write>(out: &mut Output<W>, id: i64) {
        out.emit(&json!({ "v": PROTOCOL, "id": id, "ok": true }));
    }

    fn reply_error<W: Write>(out: &mut Output<W>, id: i64, message: &str) {
        out.emit(&json!({ "v": PROTOCOL, "id": id, "ok": false, "error": message }));
    }

    fn emit_history<W: Write>(&self, out: &mut Output<W>) {
        Self::emit_event(out, "history", json!({ "history": self.history_json() }));
    }

    fn emit_playback_changed<W: Write>(&self, out: &mut Output<W>) {
        Self::emit_event(
            out,
            "playback_changed",
            json!({ "playback": self.playback_json(false) }),
        );
    }

    // ---- startup ----

    /// Emit `ready`, log in, load stations, and pick an autostart station.
    pub fn startup<W: Write>(&mut self, out: &mut Output<W>) {
        Self::emit_event(
            out,
            "ready",
            json!({
                "version": format!("pianobar-helper {}", env!("CARGO_PKG_VERSION")),
                "protocol": PROTOCOL,
            }),
        );

        // userlogin
        match self.client.login_from_config() {
            Ok(()) => {
                Self::emit_event(out, "logged_in", json!({}));
            }
            Err(e) => {
                Self::emit_error(out, e.message_for("userlogin"));
                self.emit_state(out, false);
                if matches!(e, ClientError::Piano(_)) || matches!(e, ClientError::Transport(_)) {
                    self.exited = true;
                    return;
                }
                self.exited = true;
                return;
            }
        }
        self.emit_state(out, false);

        // usergetstations
        match self.client.get_stations() {
            Ok(stations) => {
                self.logged_in = true;
                self.stations = stations;
            }
            Err(e) => {
                Self::emit_error(out, e.message_for("usergetstations"));
                Self::emit_event(out, "stations", json!({ "stations": self.stations_json() }));
                self.emit_state(out, false);
                self.exited = true;
                return;
            }
        }
        Self::emit_event(out, "stations", json!({ "stations": self.stations_json() }));
        self.emit_state(out, false);

        // autostart station, if configured
        if let Some(id) = self.config.autostart_station.clone() {
            if let Some(st) = self.stations.iter().find(|s| s.id.as_deref() == Some(&id)) {
                self.next_station = Some(st.clone());
            }
        }
    }

    // ---- event loop steps ----

    /// Make progress on track changes and playlist loads.
    pub fn advance<W: Write>(&mut self, out: &mut Output<W>) {
        if self.mode == Mode::Finished {
            // songfinish
            self.emitted_songfinish(out);
            // dead: move current track to history, refill, start next
            if let Some(song) = self.playlist.pop_front() {
                self.history.insert(0, song);
                self.history.truncate(self.config.history as usize);
                self.emit_history(out);
            }
            self.mode = Mode::Dead;
        }
        if self.mode == Mode::Dead {
            if self.playlist.is_empty() {
                if let Some(station) = self.next_station.clone() {
                    self.fetch_playlist(out, &station);
                }
            }
            if !self.playlist.is_empty() {
                self.start_playback(out);
            }
        }
    }

    fn emitted_songfinish<W: Write>(&self, out: &mut Output<W>) {
        self.emit_state(out, false);
    }

    fn fetch_playlist<W: Write>(&mut self, out: &mut Output<W>, station: &Station) {
        let station_id = station.id.clone().unwrap_or_default();
        match self.client.get_playlist(&station_id, self.config.audio_quality) {
            Ok(list) => {
                self.playlist = list.into();
                if self.playlist.is_empty() {
                    self.next_station = None;
                }
                self.current_station = self.next_station.clone();
            }
            Err(e) => {
                self.next_station = None;
                self.current_station = None;
                Self::emit_error(out, e.message_for("stationfetchplaylist"));
            }
        }
        if let Some(cur) = self.current_station.clone() {
            Self::emit_event(
                out,
                "station_changed",
                json!({ "station": Self::station_json(&cur) }),
            );
        }
        Self::emit_event(out, "queue", json!({ "queue": self.queue_json() }));
        self.emit_state(out, false);
    }

    fn start_playback<W: Write>(&mut self, out: &mut Output<W>) {
        let Some(song) = self.playlist.front().cloned() else {
            return;
        };
        Self::emit_event(out, "track_started", json!({ "track": Self::song_json(&song) }));
        self.emit_state(out, true);
        // Opening the stream takes a moment in C; stay in Waiting briefly so a
        // get_state right after track_started reports "loading".
        self.mode = Mode::Waiting;
        self.paused = false;
        self.elapsed_base = 0;
        self.started_at = Some(Instant::now());
        self.last_progress_at = None;
    }

    /// Call once per loop pass: progress events and the end of a track.
    pub fn tick<W: Write>(&mut self, out: &mut Output<W>) {
        if self.exited || self.playlist.is_empty() {
            return;
        }
        if self.mode == Mode::Waiting {
            if self.started_at.map(|t| t.elapsed() >= Duration::from_millis(25)).unwrap_or(true) {
                self.mode = Mode::Playing;
            }
        }
        if self.mode == Mode::Playing && !self.paused {
            let duration = self.playlist.front().map(|s| s.length).unwrap_or(0);
            if duration > 0 && self.elapsed() >= duration {
                self.mode = Mode::Finished;
            } else {
                let due = match self.last_progress_at {
                    None => true,
                    Some(t) => t.elapsed() >= Duration::from_secs(1),
                };
                if due {
                    self.last_progress_at = Some(Instant::now());
                    Self::emit_event(
                        out,
                        "progress",
                        json!({ "playback": self.playback_json(false) }),
                    );
                }
            }
        }
        self.advance(out);
    }

    /// Stop on stdin close. Emits `exited` with `stdin_closed` once.
    pub fn stdin_closed<W: Write>(&mut self, out: &mut Output<W>) {
        if self.exited {
            return;
        }
        self.exited = true;
        Self::emit_event(out, "exited", json!({ "reason": "stdin_closed" }));
    }

    // ---- commands ----

    /// Handle one JSON command line.
    pub fn handle_line<W: Write>(&mut self, out: &mut Output<W>, line: &str) {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            return;
        }
        let req: Value = match serde_json::from_str::<Value>(line) {
            Ok(v) if v.is_object() => v,
            _ => {
                Self::emit_error(out, "invalid JSON request".into());
                return;
            }
        };
        let id = req.get("id").map(value_to_i64).unwrap_or(-1);
        if let Some(v) = req.get("v") {
            if value_to_i64(v) != PROTOCOL {
                Self::reply_error(out, id, "unsupported protocol version");
                return;
            }
        }
        let Some(cmd) = req.get("cmd").and_then(Value::as_str) else {
            Self::reply_error(out, id, "missing cmd");
            return;
        };

        match cmd {
            "get_state" => {
                let reply = json!({
                    "v": PROTOCOL, "id": id, "ok": true, "state": self.state_json(false)
                });
                out.emit(&reply);
            }
            "select_station" => self.cmd_select_station(out, id, &req),
            "play" => self.cmd_pause(out, id, false),
            "pause" => self.cmd_pause(out, id, true),
            "next" => self.cmd_next(out, id),
            "set_volume" => self.cmd_set_volume(out, id, &req),
            "rate" => self.cmd_rate(out, id, &req),
            "explain" => self.cmd_explain(out, id),
            "shutdown" => {
                Self::reply_ok(out, id);
                Self::emit_event(out, "exited", json!({ "reason": "shutdown" }));
                self.exited = true;
            }
            _ => Self::reply_error(out, id, "unknown command"),
        }
    }

    fn cmd_select_station<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req.get("station").and_then(Value::as_str) else {
            Self::reply_error(out, id, "select_station needs a station id");
            return;
        };
        let Some(station) = self
            .stations
            .iter()
            .find(|s| s.id.as_deref() == Some(station_id))
            .cloned()
        else {
            Self::reply_error(out, id, "station not found");
            return;
        };
        self.next_station = Some(station);
        // drainPlaylist: stop the current song and drop the rest of the queue.
        if !self.playlist.is_empty() {
            self.playlist.truncate(1);
            if self.mode == Mode::Playing || self.mode == Mode::Waiting {
                self.mode = Mode::Finished;
            } else if self.mode == Mode::Dead {
                // Not playing: C moves the idle current song to history.
                if let Some(song) = self.playlist.pop_front() {
                    self.history.insert(0, song);
                    self.history.truncate(self.config.history as usize);
                    self.emit_history(out);
                }
            }
            self.paused = false;
        }
        Self::reply_ok(out, id);
    }

    fn cmd_pause<W: Write>(&mut self, out: &mut Output<W>, id: i64, pause: bool) {
        if !self.playlist.is_empty() && (self.mode == Mode::Playing || self.mode == Mode::Waiting) {
            if pause && !self.paused {
                self.elapsed_base = self.elapsed();
                self.started_at = None;
            } else if !pause && self.paused {
                self.started_at = Some(Instant::now());
            }
            self.paused = pause;
        }
        Self::reply_ok(out, id);
        self.emit_playback_changed(out);
        self.emit_state(out, false);
    }

    fn cmd_next<W: Write>(&mut self, out: &mut Output<W>, id: i64) {
        if self.playlist.is_empty() {
            Self::reply_error(out, id, "no track is playing");
            return;
        }
        if self.mode == Mode::Playing || self.mode == Mode::Waiting {
            self.mode = Mode::Finished;
            self.paused = false;
        }
        Self::reply_ok(out, id);
    }

    fn cmd_set_volume<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(vol) = req.get("volume").and_then(Value::as_i64) else {
            Self::reply_error(out, id, "set_volume needs an integer volume");
            return;
        };
        self.volume = vol.clamp(VOLUME_MIN, VOLUME_MAX);
        Self::reply_ok(out, id);
        self.emit_playback_changed(out);
        self.emit_state(out, false);
    }

    fn cmd_rate<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(rating) = req.get("rating").and_then(Value::as_str) else {
            Self::reply_error(out, id, "rate needs a rating: love, ban or tired");
            return;
        };
        if self.playlist.is_empty() || self.current_station.is_none() {
            Self::reply_error(out, id, "no track is playing");
            return;
        }
        let (event, label, new_rating, result) = match rating {
            "love" => {
                let song = self.playlist.front().unwrap().clone();
                let r = self.rate_call("songlove", &song, true);
                ("songlove", "love", Rating::Love, r)
            }
            "ban" => {
                let song = self.playlist.front().unwrap().clone();
                let r = self.rate_call("songban", &song, false);
                ("songban", "ban", Rating::Ban, r)
            }
            "tired" => {
                let song = self.playlist.front().unwrap().clone();
                let token = song.track_token.clone().unwrap_or_default();
                let r = self
                    .client
                    .add_tired_song(&token)
                    .map_err(|e| e.message_for("songshelf"));
                ("songshelf", "tired", Rating::Tired, r)
            }
            _ => {
                Self::reply_error(out, id, "rating must be love, ban or tired");
                return;
            }
        };

        if let Err(message) = result {
            Self::emit_error(out, message);
        } else {
            if let Some(cur) = self.playlist.front_mut() {
                cur.rating = new_rating;
            }
            // ban and tired skip the current track after the API call succeeds.
            if (event == "songban" || event == "songshelf")
                && (self.mode == Mode::Playing || self.mode == Mode::Waiting)
            {
                self.mode = Mode::Finished;
                self.paused = false;
            }
        }

        if let Some(cur) = self.playlist.front() {
            Self::emit_event(
                out,
                "rating_changed",
                json!({ "track": Self::song_json(cur), "rating": label }),
            );
        }
        self.emit_state(out, false);
        Self::reply_ok(out, id);
    }

    fn rate_call(&mut self, action: &str, song: &Song, positive: bool) -> Result<(), String> {
        let station_id = song.station_id.clone().unwrap_or_default();
        let token = song.track_token.clone().unwrap_or_default();
        self.client
            .rate_song(&station_id, &token, positive)
            .map_err(|e| e.message_for(action))
    }

    fn cmd_explain<W: Write>(&mut self, out: &mut Output<W>, id: i64) {
        if self.playlist.is_empty() || self.current_station.is_none() {
            Self::reply_error(out, id, "no track is playing");
            return;
        }
        let token = self
            .playlist
            .front()
            .and_then(|s| s.track_token.clone())
            .unwrap_or_default();
        match self.client.explain(&token) {
            Ok(text) => {
                Self::emit_event(
                    out,
                    "explanation",
                    json!({ "text": text.unwrap_or_default() }),
                );
            }
            Err(e) => Self::emit_error(out, e.message_for("songexplain")),
        }
        self.emit_state(out, false);
        Self::reply_ok(out, id);
    }
}

fn rating_int(rating: Rating) -> i32 {
    match rating {
        Rating::None => 0,
        Rating::Love => 1,
        Rating::Ban => 2,
        Rating::Tired => 3,
    }
}

fn value_to_i64(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        Value::Bool(b) => i64::from(*b),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}
