//! Session state, pacing loop, and control protocol output, ported from
//! `control.c`, `main.c`, and the actions in `ui_act.c`.
//!
//! Phase 3 uses a silent sink: track time comes from a clock and the track
//! ends when its duration is reached.

use std::collections::VecDeque;
use std::io::Write;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::audio::{AudioPlayer, PlayerEvent, volume_gain};
use crate::client::{Client, ClientError};
use crate::config::Config;
use crate::error::PianoReturn;
use crate::request::{ChangeOption, MusicType, Rating};
use crate::response::{GenreCategory, Song, Station};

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
    genre_stations: Option<Vec<GenreCategory>>,
    elapsed_base: u32,
    started_at: Option<Instant>,
    last_progress_at: Option<Instant>,
    player: Option<AudioPlayer>,
    /// Consecutive playback errors, like `app->playerErrors` in C.
    player_errors: u32,
    use_audio: bool,
    exited: bool,
}

impl Session {
    /// Use real audio output unless `PIANOBOX_SILENT_AUDIO` is set (used by
    /// transcript tests, which only check the control protocol).
    pub fn new(client: Client, config: Config) -> Self {
        let use_audio = std::env::var_os("PIANOBOX_SILENT_AUDIO").is_none();
        Self::with_audio(client, config, use_audio)
    }

    pub fn with_audio(client: Client, config: Config, use_audio: bool) -> Self {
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
            genre_stations: None,
            elapsed_base: 0,
            started_at: None,
            last_progress_at: None,
            player: None,
            player_errors: 0,
            use_audio,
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

    fn reply_ok_message<W: Write>(out: &mut Output<W>, id: i64, message: &str) {
        out.emit(&json!({ "v": PROTOCOL, "id": id, "ok": true, "message": message }));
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

    fn stop_player(&mut self) {
        if let Some(player) = self.player.take() {
            player.stop();
        }
    }

    fn update_player_gain(&self) {
        if let (Some(player), Some(song)) = (&self.player, self.playlist.front()) {
            player.set_gain(volume_gain(
                self.volume,
                song.file_gain,
                self.config.gain_mul,
            ));
        }
    }

    fn poll_audio<W: Write>(&mut self, out: &mut Output<W>) {
        let mut events = Vec::new();
        if let Some(player) = &self.player {
            while let Some(ev) = player.try_recv() {
                events.push(ev);
            }
        }
        for ev in events {
            match ev {
                PlayerEvent::Started => {
                    if self.mode == Mode::Waiting {
                        self.mode = Mode::Playing;
                        self.elapsed_base = 0;
                        self.started_at = Some(Instant::now());
                        self.last_progress_at = None;
                    }
                }
                PlayerEvent::Finished => {
                    self.player_errors = 0;
                    if self.mode == Mode::Waiting || self.mode == Mode::Playing {
                        self.mode = Mode::Finished;
                        self.paused = false;
                    }
                }
                PlayerEvent::Error(message) => {
                    self.stop_player();
                    Self::emit_error(out, format!("player: {message}"));
                    // Like C's softfail: skip the song, and stop the station
                    // only after `max_retry` errors in a row.
                    self.player_errors = self.player_errors.saturating_add(1);
                    if self.player_errors >= self.config.max_retry {
                        self.next_station = None;
                    }
                    if self.mode == Mode::Waiting || self.mode == Mode::Playing {
                        self.mode = Mode::Finished;
                        self.paused = false;
                    }
                }
                PlayerEvent::Fatal(message) => {
                    self.stop_player();
                    Self::emit_error(out, format!("player: {message}"));
                    self.next_station = None;
                    if self.mode == Mode::Waiting || self.mode == Mode::Playing {
                        self.mode = Mode::Finished;
                        self.paused = false;
                    }
                }
            }
        }
    }

    /// Make progress on track changes and playlist loads.
    pub fn advance<W: Write>(&mut self, out: &mut Output<W>) {
        if self.mode == Mode::Finished {
            self.stop_player();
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
        self.stop_player();
        if self.use_audio {
            let preferred = if self.config.sample_rate > 0 {
                Some(self.config.sample_rate)
            } else {
                None
            };
            let url = song.audio_url.clone().unwrap_or_default();
            self.player = Some(AudioPlayer::start(
                url,
                self.volume,
                song.file_gain,
                self.config.gain_mul,
                self.config.timeout,
                preferred,
            ));
        }
    }

    /// Call once per loop pass: progress events and the end of a track.
    pub fn tick<W: Write>(&mut self, out: &mut Output<W>) {
        if self.exited {
            return;
        }
        if self.use_audio {
            self.poll_audio(out);
        }
        if self.playlist.is_empty() {
            return;
        }
        if !self.use_audio && self.mode == Mode::Waiting {
            if self.started_at.map(|t| t.elapsed() >= Duration::from_millis(25)).unwrap_or(true) {
                self.mode = Mode::Playing;
            }
        }
        if self.mode == Mode::Playing && !self.paused {
            let duration = self.playlist.front().map(|s| s.length).unwrap_or(0);
            if !self.use_audio && duration > 0 && self.elapsed() >= duration {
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
        self.stop_player();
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
            "search_music" => self.cmd_search_music(out, id, &req),
            "create_station" => self.cmd_create_station(out, id, &req),
            "create_station_from_music" => {
                self.cmd_create_station_from_music(out, id, &req)
            }
            "create_station_from_track" => {
                self.cmd_create_station_from_track(out, id, &req)
            }
            "rename_station" => self.cmd_rename_station(out, id, &req),
            "add_seed" => self.cmd_add_seed(out, id, &req),
            "set_quickmix" => self.cmd_set_quickmix(out, id, &req),
            "add_shared_station" => self.cmd_add_shared_station(out, id, &req),
            "bookmark" => self.cmd_bookmark(out, id, &req),
            "get_genre_stations" => self.cmd_get_genre_stations(out, id),
            "get_station_info" => self.cmd_get_station_info(out, id, &req),
            "delete_seed" => self.cmd_delete_seed(out, id, &req),
            "delete_feedback" => self.cmd_delete_feedback(out, id, &req),
            "get_station_modes" => self.cmd_get_station_modes(out, id, &req),
            "set_station_mode" => self.cmd_set_station_mode(out, id, &req),
            "get_settings" => self.cmd_get_settings(out, id),
            "set_settings" => self.cmd_set_settings(out, id, &req),
            "delete_station" => self.cmd_delete_station(out, id, &req),
            "shutdown" => {
                Self::reply_ok(out, id);
                self.stop_player();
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
            if let Some(player) = &self.player {
                player.set_paused(pause);
            }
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
        self.update_player_gain();
        Self::reply_ok(out, id);
        self.emit_playback_changed(out);
        self.emit_state(out, false);
    }

    fn cmd_rate<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(rating) = req.get("rating").and_then(Value::as_str) else {
            Self::reply_error(out, id, "rate needs a rating: love, ban or tired");
            return;
        };
        if let Some(index) = req.get("history_index").and_then(Value::as_u64) {
            self.cmd_rate_history(out, id, rating, index as usize);
            return;
        }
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

    fn cmd_rate_history<W: Write>(
        &mut self,
        out: &mut Output<W>,
        id: i64,
        rating: &str,
        index: usize,
    ) {
        let Some(song) = self.history.get(index).cloned() else {
            Self::reply_error(out, id, "no such track in history");
            return;
        };
        let (label, new_rating, result) = match rating {
            "love" => {
                let r = self.rate_call("songlove", &song, true);
                ("love", Rating::Love, r)
            }
            "ban" => {
                let r = self.rate_call("songban", &song, false);
                ("ban", Rating::Ban, r)
            }
            "tired" => {
                let token = song.track_token.clone().unwrap_or_default();
                let r = self
                    .client
                    .add_tired_song(&token)
                    .map_err(|e| e.message_for("songshelf"));
                ("tired", Rating::Tired, r)
            }
            _ => {
                Self::reply_error(out, id, "rating must be love, ban or tired");
                return;
            }
        };
        if let Err(message) = result {
            Self::emit_error(out, message);
        } else {
            if let Some(entry) = self.history.get_mut(index) {
                entry.rating = new_rating;
                let track = Self::song_json(entry);
                Self::emit_event(
                    out,
                    "rating_changed",
                    json!({ "track": track, "rating": label }),
                );
            }
            self.emit_history(out);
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

    fn cmd_search_music<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(query) = req_str(req, "query") else {
            Self::reply_error(out, id, "search_music needs a query");
            return;
        };
        if query.is_empty() {
            Self::reply_error(out, id, "search_music needs a query");
            return;
        }
        match self.client.search(query) {
            Ok(result) => {
                Self::reply_ok(out, id);
                self.emit_search_results(out, query, &result);
            }
            Err(e) => {
                Self::reply_error(out, id, &act_error("search failed", &e));
            }
        }
    }

    fn emit_search_results<W: Write>(
        &self,
        out: &mut Output<W>,
        query: &str,
        result: &crate::response::SearchResult,
    ) {
        let mut items = Vec::new();
        let mut count = 0usize;
        for a in result.artists.iter().take(6) {
            items.push(json!({
                "kind": "artist",
                "music_id": a.music_id.clone().unwrap_or_default(),
                "name": a.name.clone().unwrap_or_default(),
                "detail": "",
            }));
            count += 1;
        }
        for s in result.songs.iter() {
            if count >= 12 {
                break;
            }
            items.push(json!({
                "kind": "song",
                "music_id": s.music_id.clone().unwrap_or_default(),
                "name": s.title.clone().unwrap_or_default(),
                "detail": s.artist.clone().unwrap_or_default(),
            }));
            count += 1;
        }
        Self::emit_event(
            out,
            "search_results",
            json!({ "query": query, "results": Value::Array(items) }),
        );
    }

    fn append_station(&mut self, station: Station) {
        if let Some(sid) = station.id.clone() {
            self.stations.retain(|s| s.id.as_deref() != Some(sid.as_str()));
        }
        self.stations.push(station);
    }

    fn find_station(&self, id: &str) -> Option<Station> {
        self.stations.iter().find(|s| s.id.as_deref() == Some(id)).cloned()
    }

    /// Transform a shared station into a private one, like `BarTransformIfShared`.
    fn transform_if_shared(&mut self, station: &Station) -> bool {
        if station.is_creator {
            return true;
        }
        let Some(sid) = station.id.clone() else {
            return true;
        };
        if self.client.transform_station(&sid).is_err() {
            return false;
        }
        if let Some(s) = self.stations.iter_mut().find(|s| s.id.as_deref() == Some(&sid)) {
            s.is_creator = true;
        }
        if let Some(cur) = self.current_station.as_mut() {
            if cur.id.as_deref() == Some(&sid) {
                cur.is_creator = true;
            }
        }
        true
    }

    fn emit_stations<W: Write>(&self, out: &mut Output<W>) {
        Self::emit_event(out, "stations", json!({ "stations": self.stations_json() }));
    }

    fn cmd_create_station<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(query) = req_str(req, "query") else {
            Self::reply_error(out, id, "create_station needs a query");
            return;
        };
        if query.is_empty() {
            Self::reply_error(out, id, "create_station needs a query");
            return;
        }
        let token = match self.client.search(query) {
            Ok(r) => {
                let artist = r
                    .artists
                    .first()
                    .and_then(|a| a.music_id.clone());
                let song = r.songs.first().and_then(|s| s.music_id.clone());
                artist.or(song)
            }
            Err(_) => None,
        };
        let Some(token) = token else {
            Self::reply_error(out, id, "no match found for that name");
            return;
        };
        match self.client.create_station(&token, MusicType::Invalid) {
            Ok(station) => {
                self.append_station(station);
                Self::reply_ok(out, id);
                self.emit_stations(out);
                self.emit_state(out, false);
            }
            Err(e) => Self::reply_error(out, id, &act_error("create station failed", &e)),
        }
    }

    fn cmd_create_station_from_music<W: Write>(
        &mut self,
        out: &mut Output<W>,
        id: i64,
        req: &Value,
    ) {
        let Some(music_id) = req_str(req, "music_id") else {
            Self::reply_error(out, id, "create_station_from_music needs a music id");
            return;
        };
        if music_id.is_empty() {
            Self::reply_error(out, id, "create_station_from_music needs a music id");
            return;
        }
        match self.client.create_station(music_id, MusicType::Invalid) {
            Ok(station) => {
                self.append_station(station);
                Self::reply_ok(out, id);
                self.emit_stations(out);
                self.emit_state(out, false);
            }
            Err(e) => Self::reply_error(out, id, &act_error("create station failed", &e)),
        }
    }

    fn cmd_create_station_from_track<W: Write>(
        &mut self,
        out: &mut Output<W>,
        id: i64,
        req: &Value,
    ) {
        let Some(kind) = req_str(req, "kind") else {
            Self::reply_error(out, id, "create_station_from_track needs a kind: song or artist");
            return;
        };
        let music_type = match kind {
            "artist" => MusicType::Artist,
            "song" => MusicType::Song,
            _ => {
                Self::reply_error(out, id, "kind must be song or artist");
                return;
            }
        };
        let Some(song) = self.playlist.front().cloned() else {
            Self::reply_error(out, id, "no track is playing");
            return;
        };
        let token = song.track_token.clone().unwrap_or_default();
        if token.is_empty() {
            Self::reply_error(out, id, "current track has no token");
            return;
        }
        match self.client.create_station(&token, music_type) {
            Ok(station) => {
                self.append_station(station);
                Self::reply_ok(out, id);
                self.emit_stations(out);
                self.emit_state(out, false);
            }
            Err(e) => Self::reply_error(out, id, &act_error("create station failed", &e)),
        }
    }

    fn cmd_rename_station<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "rename_station needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "rename_station needs a station id");
            return;
        }
        let Some(name) = req_str(req, "name") else {
            Self::reply_error(out, id, "rename_station needs a name");
            return;
        };
        let trimmed = name.trim_matches(|c| c == ' ' || c == '\t');
        if trimmed.is_empty() {
            Self::reply_error(out, id, "station name must not be empty");
            return;
        }
        if trimmed.len() > 100 {
            Self::reply_error(out, id, "station name is too long");
            return;
        }
        let Some(station) = self.find_station(station_id) else {
            Self::reply_error(out, id, "station not found");
            return;
        };
        if !self.transform_if_shared(&station) {
            Self::reply_error(out, id, "cannot rename this station");
            return;
        }
        match self.client.rename_station(station_id, trimmed) {
            Ok(()) => {
                if let Some(s) = self
                    .stations
                    .iter_mut()
                    .find(|s| s.id.as_deref() == Some(station_id))
                {
                    s.name = Some(trimmed.to_string());
                }
                if let Some(cur) = self.current_station.as_mut() {
                    if cur.id.as_deref() == Some(station_id) {
                        cur.name = Some(trimmed.to_string());
                    }
                }
                Self::reply_ok(out, id);
                self.emit_stations(out);
                self.emit_state(out, false);
            }
            Err(e) => Self::reply_error(out, id, &act_error("rename station failed", &e)),
        }
    }

    fn cmd_add_seed<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "add_seed needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "add_seed needs a station id");
            return;
        }
        let Some(music_id) = req_str(req, "music_id") else {
            Self::reply_error(out, id, "add_seed needs a music id");
            return;
        };
        if music_id.is_empty() {
            Self::reply_error(out, id, "add_seed needs a music id");
            return;
        }
        let Some(station) = self.find_station(station_id) else {
            Self::reply_error(out, id, "station not found");
            return;
        };
        if !self.transform_if_shared(&station) {
            Self::reply_error(out, id, "cannot change this station");
            return;
        }
        match self.client.add_seed(station_id, music_id) {
            Ok(()) => Self::reply_ok_message(out, id, "Music added to station"),
            Err(e) => Self::reply_error(out, id, &act_error("add music failed", &e)),
        }
    }

    fn cmd_set_quickmix<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(list) = req.get("stations").and_then(Value::as_array) else {
            Self::reply_error(out, id, "set_quickmix needs a stations list");
            return;
        };
        let mut ids = Vec::new();
        for item in list {
            let Some(s) = item.as_str() else {
                Self::reply_error(out, id, "set_quickmix needs station ids");
                return;
            };
            if s.is_empty() {
                Self::reply_error(out, id, "set_quickmix needs station ids");
                return;
            }
            ids.push(s.to_string());
        }
        if !self.stations.iter().any(|s| s.is_quick_mix) {
            Self::reply_error(out, id, "no QuickMix station found");
            return;
        }
        for sid in &ids {
            let Some(station) = self.find_station(sid) else {
                Self::reply_error(out, id, "station not found");
                return;
            };
            if station.is_quick_mix {
                Self::reply_error(out, id, "cannot add QuickMix to itself");
                return;
            }
        }
        let old: Vec<bool> = self.stations.iter().map(|s| s.use_quick_mix).collect();
        for s in &mut self.stations {
            if !s.is_quick_mix {
                s.use_quick_mix = s
                    .id
                    .as_ref()
                    .map(|sid| ids.iter().any(|x| x == sid))
                    .unwrap_or(false);
            }
        }
        match self.client.set_quick_mix(ids.clone()) {
            Ok(()) => {
                self.sync_current_quickmix();
                Self::reply_ok_message(out, id, "QuickMix updated");
                self.emit_stations(out);
                self.emit_state(out, false);
            }
            Err(e) => {
                for (s, flag) in self.stations.iter_mut().zip(old) {
                    if !s.is_quick_mix {
                        s.use_quick_mix = flag;
                    }
                }
                Self::reply_error(out, id, &act_error("set quickmix failed", &e));
            }
        }
    }

    fn sync_current_quickmix(&mut self) {
        let Some(cur_id) = self.current_station.as_ref().and_then(|s| s.id.clone()) else {
            return;
        };
        let flag = self
            .stations
            .iter()
            .find(|s| s.id.as_deref() == Some(cur_id.as_str()))
            .map(|s| s.use_quick_mix)
            .unwrap_or(false);
        if let Some(cur) = self.current_station.as_mut() {
            cur.use_quick_mix = flag;
        }
    }

    fn cmd_add_shared_station<W: Write>(
        &mut self,
        out: &mut Output<W>,
        id: i64,
        req: &Value,
    ) {
        let Some(station_id) = req_str(req, "station_id") else {
            Self::reply_error(out, id, "add_shared_station needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "add_shared_station needs a station id");
            return;
        }
        if !station_id.bytes().all(|b| b.is_ascii_digit()) {
            Self::reply_error(out, id, "station ID must use digits only");
            return;
        }
        if station_id.len() >= 50 {
            Self::reply_error(out, id, "station ID is too long");
            return;
        }
        match self.client.create_station(station_id, MusicType::Invalid) {
            Ok(station) => {
                self.append_station(station);
                Self::reply_ok(out, id);
                self.emit_stations(out);
                self.emit_state(out, false);
            }
            Err(e) => Self::reply_error(out, id, &act_error("add shared station failed", &e)),
        }
    }

    fn cmd_bookmark<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(kind) = req_str(req, "kind") else {
            Self::reply_error(out, id, "bookmark needs a kind: song or artist");
            return;
        };
        let artist = match kind {
            "artist" => true,
            "song" => false,
            _ => {
                Self::reply_error(out, id, "kind must be song or artist");
                return;
            }
        };
        let Some(song) = self.playlist.front().cloned() else {
            Self::reply_error(out, id, "no track is playing");
            return;
        };
        let token = song.track_token.clone().unwrap_or_default();
        if token.is_empty() {
            Self::reply_error(out, id, "current track has no token");
            return;
        }
        let result = if artist {
            self.client.bookmark_artist(&token)
        } else {
            self.client.bookmark_song(&token)
        };
        match result {
            Ok(()) => {
                let msg = if artist {
                    "Bookmarked artist"
                } else {
                    "Bookmarked song"
                };
                Self::reply_ok_message(out, id, msg);
            }
            Err(e) => Self::reply_error(out, id, &act_error("bookmark failed", &e)),
        }
    }

    fn cmd_get_genre_stations<W: Write>(&mut self, out: &mut Output<W>, id: i64) {
        if self.genre_stations.is_none() {
            match self.client.get_genre_stations() {
                Ok(cats) => self.genre_stations = Some(cats),
                Err(e) => {
                    Self::reply_error(out, id, &act_error("get genre stations failed", &e));
                    return;
                }
            }
        }
        let cats = self.genre_stations.clone().unwrap_or_default();
        let json_cats: Vec<Value> = cats
            .iter()
            .map(|c| {
                let stations: Vec<Value> = c
                    .stations
                    .iter()
                    .map(|g| {
                        json!({
                            "name": g.name.clone().unwrap_or_default(),
                            "music_id": g.music_id.clone().unwrap_or_default(),
                        })
                    })
                    .collect();
                json!({
                    "name": c.name.clone().unwrap_or_default(),
                    "stations": Value::Array(stations),
                })
            })
            .collect();
        Self::emit_event(
            out,
            "genre_stations",
            json!({ "categories": Value::Array(json_cats) }),
        );
        Self::reply_ok(out, id);
    }

    fn emit_station_info<W: Write>(&self, out: &mut Output<W>, station_id: &str, info: &crate::response::StationInfo) {
        let artists: Vec<Value> = info
            .artist_seeds
            .iter()
            .map(|a| {
                json!({
                    "seed_id": a.seed_id.clone().unwrap_or_default(),
                    "name": a.name.clone().unwrap_or_default(),
                })
            })
            .collect();
        let songs: Vec<Value> = info
            .song_seeds
            .iter()
            .map(|s| {
                json!({
                    "seed_id": s.seed_id.clone().unwrap_or_default(),
                    "title": s.title.clone().unwrap_or_default(),
                    "artist": s.artist.clone().unwrap_or_default(),
                })
            })
            .collect();
        let feedback: Vec<Value> = info
            .feedback
            .iter()
            .map(|f| {
                json!({
                    "feedback_id": f.feedback_id.clone().unwrap_or_default(),
                    "title": f.title.clone().unwrap_or_default(),
                    "artist": f.artist.clone().unwrap_or_default(),
                    "rating": if f.rating == Rating::Love { "love" } else { "ban" },
                })
            })
            .collect();
        Self::emit_event(
            out,
            "station_info",
            json!({
                "station": station_id,
                "artists": Value::Array(artists),
                "songs": Value::Array(songs),
                "feedback": Value::Array(feedback),
            }),
        );
    }

    fn emit_station_modes<W: Write>(&self, out: &mut Output<W>, station_id: &str, modes: &[crate::response::StationMode]) {
        let list: Vec<Value> = modes
            .iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "name": m.name.clone().unwrap_or_default(),
                    "description": m.description.clone().unwrap_or_default(),
                    "active": m.active,
                })
            })
            .collect();
        Self::emit_event(
            out,
            "station_modes",
            json!({ "station": station_id, "modes": Value::Array(list) }),
        );
    }

    fn cmd_get_station_info<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "get_station_info needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "get_station_info needs a station id");
            return;
        }
        if self.find_station(station_id).is_none() {
            Self::reply_error(out, id, "station not found");
            return;
        }
        match self.client.get_station_info(station_id) {
            Ok(info) => {
                self.emit_station_info(out, station_id, &info);
                Self::reply_ok(out, id);
            }
            Err(e) => Self::reply_error(out, id, &act_error("get station info failed", &e)),
        }
    }

    fn emit_fresh_station_info<W: Write>(&mut self, out: &mut Output<W>, station_id: &str) {
        if let Ok(info) = self.client.get_station_info(station_id) {
            self.emit_station_info(out, station_id, &info);
        }
    }

    fn emit_fresh_station_modes<W: Write>(&mut self, out: &mut Output<W>, station_id: &str) {
        if let Ok(modes) = self.client.get_station_modes(station_id) {
            self.emit_station_modes(out, station_id, &modes);
        }
    }

    fn cmd_delete_seed<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "delete_seed needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "delete_seed needs a station id");
            return;
        }
        let Some(kind) = req_str(req, "kind") else {
            Self::reply_error(out, id, "delete_seed needs a kind: artist, song or station");
            return;
        };
        let Some(seed_id) = req_str(req, "seed_id") else {
            Self::reply_error(out, id, "delete_seed needs a seed id");
            return;
        };
        if seed_id.is_empty() {
            Self::reply_error(out, id, "delete_seed needs a seed id");
            return;
        }
        if !matches!(kind, "artist" | "song" | "station") {
            Self::reply_error(out, id, "kind must be artist, song or station");
            return;
        }
        if self.find_station(station_id).is_none() {
            Self::reply_error(out, id, "station not found");
            return;
        }
        match self.client.delete_seed(seed_id) {
            Ok(()) => {
                self.emit_fresh_station_info(out, station_id);
                Self::reply_ok_message(out, id, "Seed removed");
            }
            Err(e) => Self::reply_error(out, id, &act_error("delete seed failed", &e)),
        }
    }

    fn cmd_delete_feedback<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "delete_feedback needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "delete_feedback needs a station id");
            return;
        }
        let Some(feedback_id) = req_str(req, "feedback_id") else {
            Self::reply_error(out, id, "delete_feedback needs a feedback id");
            return;
        };
        if feedback_id.is_empty() {
            Self::reply_error(out, id, "delete_feedback needs a feedback id");
            return;
        }
        if self.find_station(station_id).is_none() {
            Self::reply_error(out, id, "station not found");
            return;
        }
        match self.client.delete_feedback(feedback_id) {
            Ok(()) => {
                self.emit_fresh_station_info(out, station_id);
                Self::reply_ok_message(out, id, "Feedback removed");
            }
            Err(e) => Self::reply_error(out, id, &act_error("delete feedback failed", &e)),
        }
    }

    fn cmd_get_station_modes<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "get_station_modes needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "get_station_modes needs a station id");
            return;
        }
        let Some(station) = self.find_station(station_id) else {
            Self::reply_error(out, id, "station not found");
            return;
        };
        if station.is_quick_mix {
            Self::reply_error(out, id, "station mode is not available for QuickMix");
            return;
        }
        match self.client.get_station_modes(station_id) {
            Ok(modes) => {
                self.emit_station_modes(out, station_id, &modes);
                Self::reply_ok(out, id);
            }
            Err(e) => Self::reply_error(out, id, &act_error("get station modes failed", &e)),
        }
    }

    fn cmd_set_station_mode<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "set_station_mode needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "set_station_mode needs a station id");
            return;
        }
        let Some(mode_id) = req.get("mode_id").and_then(Value::as_i64) else {
            Self::reply_error(out, id, "set_station_mode needs an integer mode id");
            return;
        };
        if mode_id < 0 {
            Self::reply_error(out, id, "mode id must not be negative");
            return;
        }
        let Some(station) = self.find_station(station_id) else {
            Self::reply_error(out, id, "station not found");
            return;
        };
        if station.is_quick_mix {
            Self::reply_error(out, id, "station mode is not available for QuickMix");
            return;
        }
        match self.client.set_station_mode(station_id, mode_id) {
            Ok(()) => {
                self.emit_fresh_station_modes(out, station_id);
                Self::reply_ok_message(out, id, "Station mode set");
            }
            Err(e) => Self::reply_error(out, id, &act_error("set station mode failed", &e)),
        }
    }

    fn emit_account_settings<W: Write>(&self, out: &mut Output<W>, username: &str, enabled: bool) {
        Self::emit_event(
            out,
            "account_settings",
            json!({ "username": username, "explicit_content_filter": enabled }),
        );
    }

    fn cmd_get_settings<W: Write>(&mut self, out: &mut Output<W>, id: i64) {
        match self.client.get_settings() {
            Ok(settings) => {
                Self::reply_ok(out, id);
                self.emit_account_settings(
                    out,
                    &settings.username.unwrap_or_default(),
                    settings.explicit_content_filter,
                );
            }
            Err(e) => Self::reply_error(out, id, &act_error("get settings failed", &e)),
        }
    }

    fn cmd_set_settings<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(enabled) = req.get("explicit_content_filter").and_then(Value::as_bool) else {
            Self::reply_error(out, id, "set_settings needs explicit_content_filter true or false");
            return;
        };
        let Some(username) = self.config.username.clone() else {
            Self::reply_error(out, id, "login data is not available");
            return;
        };
        let password = match self.config.resolve_password() {
            Ok(p) => p,
            Err(_) => {
                Self::reply_error(out, id, "login data is not available");
                return;
            }
        };
        let option = if enabled {
            ChangeOption::True
        } else {
            ChangeOption::False
        };
        match self
            .client
            .change_settings(&username, &password, option, None, None)
        {
            Ok(()) => {
                self.emit_account_settings(out, &username, enabled);
                let msg = if enabled {
                    "Explicit content filter on"
                } else {
                    "Explicit content filter off"
                };
                Self::reply_ok_message(out, id, msg);
            }
            Err(e) => Self::reply_error(out, id, &act_error("change settings failed", &e)),
        }
    }

    fn cmd_delete_station<W: Write>(&mut self, out: &mut Output<W>, id: i64, req: &Value) {
        let Some(station_id) = req_str(req, "station") else {
            Self::reply_error(out, id, "delete_station needs a station id");
            return;
        };
        if station_id.is_empty() {
            Self::reply_error(out, id, "delete_station needs a station id");
            return;
        }
        let Some(station) = self.find_station(station_id) else {
            Self::reply_error(out, id, "station not found");
            return;
        };
        if !self.transform_if_shared(&station) {
            Self::reply_error(out, id, "cannot delete this station");
            return;
        }
        let is_current = self
            .current_station
            .as_ref()
            .map(|s| s.id.as_deref() == Some(station_id))
            .unwrap_or(false);
        match self.client.delete_station(station_id) {
            Ok(()) => {
                self.stations.retain(|s| s.id.as_deref() != Some(station_id));
                if is_current {
                    self.drain_playlist(out);
                    self.next_station = None;
                    self.current_station = None;
                }
                Self::reply_ok(out, id);
                self.emit_stations(out);
                self.emit_state(out, false);
            }
            Err(e) => Self::reply_error(out, id, &act_error("delete station failed", &e)),
        }
    }

    fn drain_playlist<W: Write>(&mut self, out: &mut Output<W>) {
        if self.playlist.is_empty() {
            return;
        }
        self.playlist.truncate(1);
        if self.mode == Mode::Playing || self.mode == Mode::Waiting {
            self.mode = Mode::Finished;
        } else if self.mode == Mode::Dead {
            if let Some(song) = self.playlist.pop_front() {
                self.history.insert(0, song);
                self.history.truncate(self.config.history as usize);
                self.emit_history(out);
            }
        }
        self.paused = false;
    }
}

fn req_str<'a>(req: &'a Value, key: &str) -> Option<&'a str> {
    req.get(key).and_then(Value::as_str)
}

fn act_error(prefix: &str, e: &ClientError) -> String {
    match e {
        ClientError::Piano(p) => format!("{prefix}: {}", p.message()),
        ClientError::Transport(_) => {
            format!("{prefix}: {}", PianoReturn::Ok.message())
        }
        ClientError::PasswordCommand(m) | ClientError::Config(m) => {
            format!("{prefix}: {m}")
        }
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
