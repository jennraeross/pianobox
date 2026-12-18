use std::fmt;

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rating {
    Love,
    Ban,
    Tired,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MusicKind {
    Artist,
    Song,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SeedKind {
    Artist,
    Song,
    Station,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenreStation {
    pub name: String,
    pub music_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenreCategory {
    pub name: String,
    #[serde(default)]
    pub stations: Vec<GenreStation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SeedArtist {
    pub seed_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SeedSong {
    pub seed_id: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeedbackItem {
    pub feedback_id: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    pub rating: Rating,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StationInfo {
    #[serde(rename = "station")]
    pub station_id: String,
    #[serde(default)]
    pub artists: Vec<SeedArtist>,
    #[serde(default)]
    pub songs: Vec<SeedSong>,
    #[serde(default)]
    pub feedback: Vec<FeedbackItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StationMode {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MusicMatch {
    pub kind: MusicKind,
    pub music_id: String,
    pub name: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    GetState,
    SelectStation {
        station: String,
    },
    CreateStation {
        query: String,
    },
    CreateStationFromMusic {
        music_id: String,
    },
    CreateStationFromTrack {
        kind: MusicKind,
    },
    RenameStation {
        station: String,
        name: String,
    },
    AddSeed {
        station: String,
        music_id: String,
    },
    #[serde(rename = "set_quickmix")]
    SetQuickMix {
        stations: Vec<String>,
    },
    AddSharedStation {
        station_id: String,
    },
    Bookmark {
        kind: MusicKind,
    },
    SearchMusic {
        query: String,
    },
    GetSettings,
    SetSettings {
        explicit_content_filter: bool,
    },
    GetGenreStations,
    GetStationInfo {
        station: String,
    },
    DeleteSeed {
        station: String,
        kind: SeedKind,
        seed_id: String,
    },
    DeleteFeedback {
        station: String,
        feedback_id: String,
    },
    GetStationModes {
        station: String,
    },
    SetStationMode {
        station: String,
        mode_id: i64,
    },
    DeleteStation {
        station: String,
    },
    Play,
    Pause,
    Next,
    SetVolume {
        volume: i32,
    },
    Rate {
        rating: Rating,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        history_index: Option<usize>,
    },
    Explain,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub is_quickmix: bool,
    pub use_quickmix: bool,
    pub is_creator: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_art: String,
    pub detail_url: String,
    pub station_id: String,
    pub duration: i64,
    pub rating: i32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Stopped,
    Loading,
    Playing,
    Paused,
    #[serde(other)]
    Unknown,
}

impl fmt::Display for PlaybackState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            PlaybackState::Stopped => "stopped",
            PlaybackState::Loading => "loading",
            PlaybackState::Playing => "playing",
            PlaybackState::Paused => "paused",
            PlaybackState::Unknown => "unknown",
        };
        f.write_str(text)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Playback {
    pub state: PlaybackState,
    pub paused: bool,
    pub elapsed: i64,
    pub duration: i64,
    pub volume: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct State {
    pub logged_in: bool,
    pub station: Option<Station>,
    pub stations: Vec<Station>,
    pub track: Option<Track>,
    pub playback: Playback,
    pub queue: Vec<Track>,
    pub history: Vec<Track>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Reply {
    pub v: u32,
    pub id: i64,
    pub ok: bool,
    pub error: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    pub state: Option<State>,
}

#[derive(Debug, Clone)]
pub enum Event {
    Ready {
        version: String,
        protocol: u32,
    },
    LoggedIn,
    Stations {
        stations: Vec<Station>,
    },
    StationChanged {
        station: Station,
    },
    TrackStarted {
        track: Track,
    },
    PlaybackChanged {
        playback: Playback,
    },
    Progress {
        playback: Playback,
    },
    Queue {
        queue: Vec<Track>,
    },
    History {
        history: Vec<Track>,
    },
    RatingChanged {
        track: Track,
        rating: Rating,
    },
    Explanation {
        text: String,
    },
    SearchResults {
        query: String,
        results: Vec<MusicMatch>,
    },
    AccountSettings {
        username: String,
        explicit_content_filter: bool,
    },
    GenreStations {
        categories: Vec<GenreCategory>,
    },
    StationInfo {
        info: StationInfo,
    },
    StationModes {
        station: String,
        modes: Vec<StationMode>,
    },
    State {
        state: State,
    },
    Error {
        message: String,
    },
    Exited {
        reason: String,
    },
    Unknown {
        kind: String,
        raw: Value,
    },
}

impl Event {
    pub fn name(&self) -> &str {
        match self {
            Event::Ready { .. } => "ready",
            Event::LoggedIn => "logged_in",
            Event::Stations { .. } => "stations",
            Event::StationChanged { .. } => "station_changed",
            Event::TrackStarted { .. } => "track_started",
            Event::PlaybackChanged { .. } => "playback_changed",
            Event::Progress { .. } => "progress",
            Event::Queue { .. } => "queue",
            Event::History { .. } => "history",
            Event::RatingChanged { .. } => "rating_changed",
            Event::Explanation { .. } => "explanation",
            Event::SearchResults { .. } => "search_results",
            Event::AccountSettings { .. } => "account_settings",
            Event::GenreStations { .. } => "genre_stations",
            Event::StationInfo { .. } => "station_info",
            Event::StationModes { .. } => "station_modes",
            Event::State { .. } => "state",
            Event::Error { .. } => "error",
            Event::Exited { .. } => "exited",
            Event::Unknown { kind, .. } => kind,
        }
    }

    fn from_value(value: Value) -> Result<Self> {
        let kind = value
            .get("event")
            .and_then(Value::as_str)
            .context("event record has no name")?
            .to_owned();
        let object = value.as_object().context("event record is not an object")?;
        let event = match kind.as_str() {
            "ready" => Event::Ready {
                version: parse_field(object, "version")?,
                protocol: parse_field(object, "protocol")?,
            },
            "logged_in" => Event::LoggedIn,
            "stations" => Event::Stations {
                stations: parse_field(object, "stations")?,
            },
            "station_changed" => Event::StationChanged {
                station: parse_field(object, "station")?,
            },
            "track_started" => Event::TrackStarted {
                track: parse_field(object, "track")?,
            },
            "playback_changed" => Event::PlaybackChanged {
                playback: parse_field(object, "playback")?,
            },
            "progress" => Event::Progress {
                playback: parse_field(object, "playback")?,
            },
            "queue" => Event::Queue {
                queue: parse_field(object, "queue")?,
            },
            "history" => Event::History {
                history: parse_field(object, "history")?,
            },
            "rating_changed" => Event::RatingChanged {
                track: parse_field(object, "track")?,
                rating: parse_field(object, "rating")?,
            },
            "explanation" => Event::Explanation {
                text: object
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            },
            "search_results" => Event::SearchResults {
                query: object
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                results: parse_field(object, "results")?,
            },
            "account_settings" => Event::AccountSettings {
                username: object
                    .get("username")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                explicit_content_filter: object
                    .get("explicit_content_filter")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
            "genre_stations" => Event::GenreStations {
                categories: parse_field(object, "categories")?,
            },
            "station_info" => Event::StationInfo {
                info: serde_json::from_value(value.clone())
                    .context("invalid station_info event")?,
            },
            "station_modes" => Event::StationModes {
                station: object
                    .get("station")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                modes: parse_field(object, "modes")?,
            },
            "state" => Event::State {
                state: parse_field(object, "state")?,
            },
            "error" => Event::Error {
                message: object
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_owned(),
            },
            "exited" => Event::Exited {
                reason: object
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned(),
            },
            _ => Event::Unknown {
                kind,
                raw: value.clone(),
            },
        };
        Ok(event)
    }
}

#[derive(Debug, Clone)]
pub enum Record {
    Reply(Reply),
    Event(Event),
}

impl Record {
    pub fn from_value(value: Value) -> Result<Self> {
        let version = value
            .get("v")
            .and_then(Value::as_u64)
            .context("record has no protocol version")?;
        if version != PROTOCOL_VERSION as u64 {
            bail!("unsupported protocol version {version}");
        }
        if value.get("id").is_some() {
            let reply: Reply = serde_json::from_value(value).context("invalid reply record")?;
            Ok(Record::Reply(reply))
        } else if value.get("event").is_some() {
            Ok(Record::Event(Event::from_value(value)?))
        } else {
            bail!("record has neither id nor event")
        }
    }
}

fn parse_field<T: DeserializeOwned>(object: &Map<String, Value>, key: &str) -> Result<T> {
    let value = object
        .get(key)
        .with_context(|| format!("missing field {key}"))?;
    serde_json::from_value(value.clone()).with_context(|| format!("invalid field {key}"))
}
