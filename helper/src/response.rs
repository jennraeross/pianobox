//! Pandora response parsing, ported from `libpiano/response.c` (pianobar, MIT).
//!
//! Functions take the raw response text and return typed data, or a
//! `PianoReturn` error that matches what C would return.

use crate::crypto::BlowfishEcb;
use crate::error::PianoReturn;
use crate::request::{AudioFormat, AudioQuality, Rating};
use serde_json::Value;

/// Check the `stat` envelope. Use `login_step1 = true` for `auth.userLogin`
/// replies so a bad password maps to `InvalidLogin` like C.
pub fn check_reply(body: &str, login_step1: bool) -> Result<Value, PianoReturn> {
    ok_result(body, login_step1)
}

fn ok_result(body: &str, login_step1: bool) -> Result<Value, PianoReturn> {
    let root: Value = serde_json::from_str(body).map_err(|_| PianoReturn::InvalidResponse)?;
    let stat = root
        .get("stat")
        .and_then(Value::as_str)
        .ok_or(PianoReturn::InvalidResponse)?;
    if stat != "ok" {
        let code = root.get("code").ok_or(PianoReturn::InvalidResponse)?;
        let code = value_to_i64(code) as i32;
        // The user login step reuses INVALID_PARTNER_LOGIN for a wrong
        // password; C maps it to PIANO_RET_INVALID_LOGIN for a better message.
        if login_step1 && code == 1002 {
            return Err(PianoReturn::InvalidLogin);
        }
        return Err(PianoReturn::pandora(code));
    }
    Ok(root.get("result").cloned().unwrap_or(Value::Null))
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `json_object_get_string` on a non-string value converts it; keep the common
/// string case exact and accept numbers/bools as text too.
fn text_field(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn bool_field(v: &Value, key: &str, default: bool) -> bool {
    match v.get(key) {
        None | Some(Value::Null) => default,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn value_to_i64(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Value::Bool(b) => i64::from(*b),
        Value::String(s) => s
            .trim_start()
            .parse::<i64>()
            .or_else(|_| {
                let t = s.trim_start();
                let digits: String = t
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '+')
                    .collect();
                digits.parse::<i64>()
            })
            .unwrap_or(0),
        _ => 0,
    }
}

fn value_to_f64(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartnerLogin {
    pub partner_auth_token: Option<String>,
    pub partner_id: i64,
    /// Timestamp from the decrypted `syncTime`, in Unix seconds.
    pub timestamp: i64,
}

/// Parse a partner login reply and decrypt `syncTime`.
///
/// Returns the login data and `time_offset = now - timestamp`, like C sets
/// `ph->timeOffset`.
pub fn parse_partner_login(
    body: &str,
    inkey: &str,
    now: i64,
) -> Result<(PartnerLogin, i64), PianoReturn> {
    let result = ok_result(body, false)?;

    let partner_id = result
        .get("partnerId")
        .ok_or(PianoReturn::InvalidResponse)
        .map(value_to_i64)?;

    let sync_time = result
        .get("syncTime")
        .and_then(Value::as_str)
        .ok_or(PianoReturn::InvalidResponse)?;

    let cipher = BlowfishEcb::new(inkey).map_err(|_| PianoReturn::CryptoInit)?;
    let decrypted = cipher.decrypt_hex(sync_time).map_err(|_| PianoReturn::Unknown)?;
    if decrypted.len() <= 4 {
        return Err(PianoReturn::Unknown);
    }
    // Skip four bytes of garbage, then parse like strtoul(..., NULL, 0).
    let text = String::from_utf8_lossy(&decrypted[4..]);
    let text = text.trim_end_matches('\0');
    let timestamp = parse_strtoul(text).ok_or(PianoReturn::Unknown)?;
    let time_offset = now - timestamp;

    Ok((
        PartnerLogin {
            partner_auth_token: str_field(&result, "partnerAuthToken"),
            partner_id,
            timestamp,
        },
        time_offset,
    ))
}

/// C `strtoul(s, NULL, 0)`: base from prefix (`0x` hex, leading `0` octal,
/// else decimal). Returns None if no digits are found.
fn parse_strtoul(s: &str) -> Option<i64> {
    let t = s.trim_start();
    let t = t.strip_prefix('+').unwrap_or(t);
    let (radix, digits) = if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        (16, hex)
    } else if let Some(rest) = t.strip_prefix('0') {
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            (8, rest)
        } else {
            (10, rest)
        }
    } else {
        (10, t)
    };
    let end = digits
        .find(|c: char| c.to_digit(radix).is_none())
        .unwrap_or(digits.len());
    if end == 0 {
        // "0" alone is a valid zero in octal handling above; the decimal case
        // with no digits is invalid.
        if radix == 8 {
            return Some(0);
        }
        return None;
    }
    i64::from_str_radix(&digits[..end], radix).ok()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserLogin {
    pub user_id: Option<String>,
    pub user_auth_token: Option<String>,
}

pub fn parse_user_login(body: &str) -> Result<UserLogin, PianoReturn> {
    let result = ok_result(body, true)?;
    Ok(UserLogin {
        user_id: str_field(&result, "userId"),
        user_auth_token: str_field(&result, "userAuthToken"),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Station {
    pub id: Option<String>,
    pub name: Option<String>,
    pub seed_id: Option<String>,
    pub is_creator: bool,
    pub is_quick_mix: bool,
    pub use_quick_mix: bool,
}

fn parse_station(v: &Value) -> Station {
    // C: isCreator = !getBoolDefault(j, "isShared", !false), so a missing
    // isShared field means "shared" (isCreator false).
    let is_shared = bool_field(v, "isShared", true);
    Station {
        name: str_field(v, "stationName"),
        id: str_field(v, "stationToken"),
        seed_id: str_field(v, "seedId"),
        is_creator: !is_shared,
        is_quick_mix: bool_field(v, "isQuickMix", false),
        use_quick_mix: false,
    }
}

/// Parse the station object returned by `station.createStation`.
pub fn parse_created_station(body: &str) -> Result<Station, PianoReturn> {
    let result = ok_result(body, false)?;
    Ok(parse_station(&result))
}

pub fn parse_station_list(body: &str) -> Result<Vec<Station>, PianoReturn> {
    let result = ok_result(body, false)?;
    let Some(stations) = result.get("stations").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };

    let mut list: Vec<Station> = stations.iter().map(parse_station).collect();

    // The quick mix station lists the stations that use it. C keeps the list
    // from the last quick mix station it sees.
    let mut mix: Option<Vec<String>> = None;
    for s in stations {
        let station = parse_station(s);
        if station.is_quick_mix {
            mix = s
                .get("quickMixStationIds")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|id| id.as_str().map(str::to_string))
                        .collect()
                });
        }
    }
    if let Some(mix) = mix {
        for station in &mut list {
            if let Some(id) = &station.id {
                if mix.iter().any(|m| m == id) {
                    station.use_quick_mix = true;
                }
            }
        }
    }
    Ok(list)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Song {
    pub artist: Option<String>,
    pub station_id: Option<String>,
    pub album: Option<String>,
    pub audio_url: Option<String>,
    pub cover_art: Option<String>,
    pub music_id: Option<String>,
    pub title: Option<String>,
    pub seed_id: Option<String>,
    pub feedback_id: Option<String>,
    pub detail_url: Option<String>,
    pub track_token: Option<String>,
    pub file_gain: f32,
    pub length: u32,
    pub rating: Rating,
    pub audio_format: AudioFormat,
}

/// Parse a playlist reply for the chosen audio quality.
///
/// Items without `artistName` are skipped, like C. If an item has
/// `audioUrlMap` but no entry for the chosen quality, the whole call fails
/// with `QualityUnavailable`.
pub fn parse_playlist(body: &str, quality: AudioQuality) -> Result<Vec<Song>, PianoReturn> {
    let result = ok_result(body, false)?;
    let Some(items) = result.get("items").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let quality_key = match quality {
        AudioQuality::Low => "lowQuality",
        AudioQuality::Medium => "mediumQuality",
        AudioQuality::High => "highQuality",
        AudioQuality::Unknown => "",
    };

    let mut playlist = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if !obj.contains_key("artistName") {
            continue;
        }

        let mut song = Song {
            artist: str_field(item, "artistName"),
            album: str_field(item, "albumName"),
            title: str_field(item, "songName"),
            track_token: str_field(item, "trackToken"),
            station_id: str_field(item, "stationId"),
            cover_art: str_field(item, "albumArtUrl"),
            detail_url: str_field(item, "songDetailUrl"),
            file_gain: item
                .get("trackGain")
                .map(|v| value_to_f64(v) as f32)
                .unwrap_or(0.0),
            length: item
                .get("trackLength")
                .map(|v| value_to_i64(v) as u32)
                .unwrap_or(0),
            ..Song::default()
        };

        if let Some(umap) = obj.get("audioUrlMap") {
            let qmap = umap.get(quality_key).filter(|q| q.is_object());
            let encoding = qmap.and_then(|q| q.get("encoding"));
            let (Some(qmap), Some(encoding)) = (qmap, encoding) else {
                return Err(PianoReturn::QualityUnavailable);
            };
            song.audio_format = match encoding.as_str() {
                Some("aacplus") => AudioFormat::Aacplus,
                Some("mp3") => AudioFormat::Mp3,
                _ => AudioFormat::Unknown,
            };
            song.audio_url = str_field(qmap, "audioUrl");
        }

        if item
            .get("songRating")
            .map(|v| value_to_i64(v) == 1)
            .unwrap_or(false)
        {
            song.rating = Rating::Love;
        }

        playlist.push(song);
    }
    Ok(playlist)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchArtist {
    pub name: Option<String>,
    pub music_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchSong {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub music_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResult {
    pub artists: Vec<SearchArtist>,
    pub songs: Vec<SearchSong>,
}

pub fn parse_search(body: &str) -> Result<SearchResult, PianoReturn> {
    let result = ok_result(body, false)?;
    let mut out = SearchResult::default();
    if let Some(artists) = result.get("artists").and_then(Value::as_array) {
        for a in artists {
            out.artists.push(SearchArtist {
                name: str_field(a, "artistName"),
                music_id: str_field(a, "musicToken"),
            });
        }
    }
    if let Some(songs) = result.get("songs").and_then(Value::as_array) {
        for s in songs {
            out.songs.push(SearchSong {
                title: str_field(s, "songName"),
                artist: str_field(s, "artistName"),
                music_id: str_field(s, "musicToken"),
            });
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Genre {
    pub name: Option<String>,
    pub music_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GenreCategory {
    pub name: Option<String>,
    pub stations: Vec<Genre>,
}

pub fn parse_genre_stations(body: &str) -> Result<Vec<GenreCategory>, PianoReturn> {
    let result = ok_result(body, false)?;
    let mut out = Vec::new();
    let Some(categories) = result.get("categories").and_then(Value::as_array) else {
        return Ok(out);
    };
    for c in categories {
        let mut cat = GenreCategory {
            name: str_field(c, "categoryName"),
            stations: Vec::new(),
        };
        if let Some(stations) = c.get("stations").and_then(Value::as_array) {
            for s in stations {
                cat.stations.push(Genre {
                    name: str_field(s, "stationName"),
                    music_id: str_field(s, "stationToken"),
                });
            }
        }
        out.push(cat);
    }
    Ok(out)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedSong {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub seed_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedArtist {
    pub name: Option<String>,
    pub seed_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedbackSong {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub feedback_id: Option<String>,
    pub rating: Rating,
    pub length: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StationInfo {
    pub song_seeds: Vec<SeedSong>,
    pub artist_seeds: Vec<SeedArtist>,
    pub feedback: Vec<FeedbackSong>,
}

pub fn parse_station_info(body: &str) -> Result<StationInfo, PianoReturn> {
    let result = ok_result(body, false)?;
    let mut info = StationInfo::default();

    if let Some(music) = result.get("music") {
        if let Some(songs) = music.get("songs").and_then(Value::as_array) {
            for s in songs {
                info.song_seeds.push(SeedSong {
                    title: str_field(s, "songName"),
                    artist: str_field(s, "artistName"),
                    seed_id: str_field(s, "seedId"),
                });
            }
        }
        if let Some(artists) = music.get("artists").and_then(Value::as_array) {
            for a in artists {
                info.artist_seeds.push(SeedArtist {
                    name: str_field(a, "artistName"),
                    seed_id: str_field(a, "seedId"),
                });
            }
        }
    }

    if let Some(feedback) = result.get("feedback") {
        for key in ["thumbsUp", "thumbsDown"] {
            let Some(items) = feedback.get(key).and_then(Value::as_array) else {
                continue;
            };
            for s in items {
                info.feedback.push(FeedbackSong {
                    title: str_field(s, "songName"),
                    artist: str_field(s, "artistName"),
                    feedback_id: str_field(s, "feedbackId"),
                    rating: if bool_field(s, "isPositive", false) {
                        Rating::Love
                    } else {
                        Rating::Ban
                    },
                    length: s
                        .get("trackLength")
                        .map(|v| value_to_i64(v) as u32)
                        .unwrap_or(0),
                });
            }
        }
    }
    Ok(info)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountSettings {
    pub username: Option<String>,
    pub explicit_content_filter: bool,
}

pub fn parse_settings(body: &str) -> Result<AccountSettings, PianoReturn> {
    let result = ok_result(body, false)?;
    Ok(AccountSettings {
        username: str_field(&result, "username"),
        explicit_content_filter: bool_field(&result, "isExplicitContentFilterEnabled", false),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StationMode {
    pub id: i64,
    pub name: Option<String>,
    pub description: Option<String>,
    pub is_algorithmic: bool,
    pub is_takeover: bool,
    pub active: bool,
}

pub fn parse_station_modes(body: &str) -> Result<Vec<StationMode>, PianoReturn> {
    let result = ok_result(body, false)?;
    let active = result
        .get("currentModeId")
        .map(value_to_i64)
        .unwrap_or(-1);
    let mut modes = Vec::new();
    let Some(available) = result.get("availableModes").and_then(Value::as_array) else {
        return Ok(modes);
    };
    for val in available {
        if !val.is_object() {
            continue;
        }
        let mut mode = StationMode::default();
        if let Some(mode_id) = val.get("modeId") {
            mode.id = value_to_i64(mode_id);
            mode.name = str_field(val, "modeName");
            mode.description = str_field(val, "modeDescription");
            mode.is_algorithmic = bool_field(val, "isAlgorithmicMode", false);
            mode.is_takeover = bool_field(val, "isTakeoverMode", false);
            mode.active = active == mode.id;
        }
        modes.push(mode);
    }
    Ok(modes)
}

/// Check the reply to `setAndGetAvailableModes`. C returns `PIANO_RET_ERR`
/// when the active mode is not the requested one.
pub fn parse_set_station_mode(body: &str, requested_id: i64) -> Result<(), PianoReturn> {
    let result = ok_result(body, false)?;
    let active = result
        .get("currentModeId")
        .map(value_to_i64)
        .unwrap_or(-1);
    if active != requested_id {
        return Err(PianoReturn::Unknown);
    }
    Ok(())
}

/// Build the explanation text like C: join `focusTraitName` values with
/// commas and " and ". Truncated to 767 bytes, like the 768-byte C buffer.
pub fn parse_explain(body: &str) -> Result<Option<String>, PianoReturn> {
    let result = ok_result(body, false)?;
    let Some(items) = result.get("explanations").and_then(Value::as_array) else {
        return Ok(None);
    };
    if items.is_empty() {
        return Ok(None);
    }
    let mut out = String::from("We're playing this track because it features ");
    let len = items.len();
    for (i, e) in items.iter().enumerate() {
        if let Some(trait_name) = text_field(e, "focusTraitName") {
            out.push_str(&trait_name);
        }
        if i + 2 < len {
            out.push_str(", ");
        } else if i + 2 == len {
            out.push_str(" and ");
        } else {
            out.push('.');
        }
    }
    while out.len() > 767 {
        out.pop();
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_envelope_matches_c() {
        assert_eq!(
            ok_result(r#"{"stat":"fail","code":1002}"#, false),
            Err(PianoReturn::Pandora(1002))
        );
        assert_eq!(
            ok_result(r#"{"stat":"fail","code":1002}"#, true),
            Err(PianoReturn::InvalidLogin)
        );
        assert_eq!(
            ok_result(r#"{"stat":"fail"}"#, false),
            Err(PianoReturn::InvalidResponse)
        );
        assert_eq!(ok_result("not json", false), Err(PianoReturn::InvalidResponse));
        assert_eq!(ok_result(r#"{"ok":true}"#, false), Err(PianoReturn::InvalidResponse));
        assert_eq!(
            ok_result(r#"{"stat":"fail","code":1001}"#, true),
            Err(PianoReturn::Pandora(1001))
        );
    }

    #[test]
    fn partner_login_decrypts_sync_time() {
        let inkey = "R=U!LH$O2B#";
        let cipher = BlowfishEcb::new(inkey).unwrap();
        // Same shape the fake server and real Pandora use: 4 garbage chars
        // followed by the timestamp text.
        let sync = cipher.encrypt_hex("XXXX1700000000");
        let body = format!(
            r#"{{"stat":"ok","result":{{"partnerAuthToken":"PT","partnerId":77,"syncTime":"{sync}"}}}}"#
        );
        let (login, offset) = parse_partner_login(&body, inkey, 1_700_000_500).unwrap();
        assert_eq!(login.partner_auth_token.as_deref(), Some("PT"));
        assert_eq!(login.partner_id, 77);
        assert_eq!(login.timestamp, 1_700_000_000);
        assert_eq!(offset, 500);

        // Hex with an odd length or bad characters: C returns PIANO_RET_ERR.
        let bad = r#"{"stat":"ok","result":{"partnerAuthToken":"PT","partnerId":77,"syncTime":"zz"}}"#;
        assert_eq!(parse_partner_login(bad, inkey, 0), Err(PianoReturn::Unknown));

        // Missing partnerId is an invalid response.
        let body = format!(
            r#"{{"stat":"ok","result":{{"partnerAuthToken":"PT","syncTime":"{sync}"}}}}"#
        );
        assert!(parse_partner_login(&body, inkey, 0).is_err());

        // Short plaintext (<= 4 bytes) is rejected.
        let short = cipher.encrypt_hex("");
        let body = format!(
            r#"{{"stat":"ok","result":{{"partnerAuthToken":"PT","partnerId":77,"syncTime":"{short}"}}}}"#
        );
        assert_eq!(parse_partner_login(&body, inkey, 0), Err(PianoReturn::Unknown));
    }

    #[test]
    fn strtoul_semantics() {
        assert_eq!(parse_strtoul("1700000000"), Some(1_700_000_000));
        assert_eq!(parse_strtoul("0x10"), Some(16));
        assert_eq!(parse_strtoul("010"), Some(8));
        assert_eq!(parse_strtoul(" 12abc"), Some(12));
        assert_eq!(parse_strtoul("abc"), None);
    }

    #[test]
    fn user_login() {
        let r = parse_user_login(r#"{"stat":"ok","result":{"userId":"9","userAuthToken":"UT"}}"#).unwrap();
        assert_eq!(r.user_id.as_deref(), Some("9"));
        assert_eq!(r.user_auth_token.as_deref(), Some("UT"));

        let err = parse_user_login(r#"{"stat":"fail","code":1002}"#);
        assert_eq!(err, Err(PianoReturn::InvalidLogin));
    }

    #[test]
    fn station_list_sets_quickmix_flags() {
        let body = r#"{"stat":"ok","result":{"stations":[
            {"stationName":"QuickMix","stationToken":"1001","isQuickMix":true,"isShared":false,"quickMixStationIds":["2001"]},
            {"stationName":"Rock","stationToken":"2001","isShared":false},
            {"stationName":"Jazz","stationToken":"2002","isShared":true},
            {"stationName":"Shared","stationToken":"2003"}
        ]}}"#;
        let stations = parse_station_list(body).unwrap();
        assert_eq!(stations.len(), 4);
        assert!(stations[0].is_quick_mix);
        // isShared=false means the user owns the station.
        assert!(stations[0].is_creator);
        assert!(!stations[0].use_quick_mix);
        assert!(stations[1].is_creator);
        assert!(stations[1].use_quick_mix);
        assert!(!stations[2].is_creator);
        assert!(!stations[2].use_quick_mix);
        // Missing isShared counts as shared, like C's !false default.
        assert!(!stations[3].is_creator);
    }

    #[test]
    fn playlist_selects_quality() {
        let body = r#"{"stat":"ok","result":{"items":[
            {"artistName":"A","albumName":"Al","songName":"S","trackToken":"tok","stationId":"2001",
             "albumArtUrl":"art","songDetailUrl":"url","trackGain":-4.5,"trackLength":215,"songRating":1,
             "audioUrlMap":{"lowQuality":{"encoding":"aacplus","audioUrl":"low"},"mediumQuality":{"encoding":"mp3","audioUrl":"mid"},"highQuality":{"encoding":"aacplus","audioUrl":"high"}}},
            {"songName":"No artist"},
            {"artistName":"B","songName":"T"}
        ]}}"#;
        let high = parse_playlist(body, AudioQuality::High).unwrap();
        assert_eq!(high.len(), 2);
        assert_eq!(high[0].title.as_deref(), Some("S"));
        assert_eq!(high[0].artist.as_deref(), Some("A"));
        assert_eq!(high[0].audio_url.as_deref(), Some("high"));
        assert_eq!(high[0].audio_format, AudioFormat::Aacplus);
        assert_eq!(high[0].file_gain, -4.5);
        assert_eq!(high[0].length, 215);
        assert_eq!(high[0].rating, Rating::Love);
        assert_eq!(high[1].audio_url, None);
        assert_eq!(high[1].audio_format, AudioFormat::Unknown);

        let medium = parse_playlist(body, AudioQuality::Medium).unwrap();
        assert_eq!(medium[0].audio_format, AudioFormat::Mp3);
        assert_eq!(medium[0].audio_url.as_deref(), Some("mid"));
        // The third item has no audioUrlMap at all: kept without an url.
        assert_eq!(medium[1].audio_url, None);

        // An item with audioUrlMap but no entry for the chosen quality fails
        // the whole call, like C.
        let mid_only = r#"{"stat":"ok","result":{"items":[{"artistName":"B","songName":"T","audioUrlMap":{"mediumQuality":{"encoding":"mp3","audioUrl":"mid2"}}}]}}"#;
        assert_eq!(
            parse_playlist(mid_only, AudioQuality::Low),
            Err(PianoReturn::QualityUnavailable)
        );
        assert_eq!(
            parse_playlist(mid_only, AudioQuality::Medium).unwrap()[0]
                .audio_url
                .as_deref(),
            Some("mid2")
        );
    }

    #[test]
    fn search_and_genres() {
        let body = r#"{"stat":"ok","result":{
            "artists":[{"artistName":"Band","musicToken":"m1"}],
            "songs":[{"songName":"Song","artistName":"Band","musicToken":"m2"}]
        }}"#;
        let r = parse_search(body).unwrap();
        assert_eq!(r.artists.len(), 1);
        assert_eq!(r.artists[0].name.as_deref(), Some("Band"));
        assert_eq!(r.artists[0].music_id.as_deref(), Some("m1"));
        assert_eq!(r.songs[0].title.as_deref(), Some("Song"));
        assert_eq!(r.songs[0].music_id.as_deref(), Some("m2"));

        let body = r#"{"stat":"ok","result":{"categories":[
            {"categoryName":"Rock","stations":[{"stationName":"Classic","stationToken":"g1"}]}
        ]}}"#;
        let cats = parse_genre_stations(body).unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].name.as_deref(), Some("Rock"));
        assert_eq!(cats[0].stations[0].music_id.as_deref(), Some("g1"));
    }

    #[test]
    fn station_info_and_settings() {
        let body = r#"{"stat":"ok","result":{
            "music":{
                "songs":[{"songName":"S","artistName":"A","seedId":"sd"}],
                "artists":[{"artistName":"A","seedId":"sa"}]
            },
            "feedback":{
                "thumbsUp":[{"songName":"U","artistName":"A","feedbackId":"fu","isPositive":true,"trackLength":100}],
                "thumbsDown":[{"songName":"D","artistName":"A","feedbackId":"fd","trackLength":200}]
            }
        }}"#;
        let info = parse_station_info(body).unwrap();
        assert_eq!(info.song_seeds[0].seed_id.as_deref(), Some("sd"));
        assert_eq!(info.artist_seeds[0].seed_id.as_deref(), Some("sa"));
        assert_eq!(info.feedback.len(), 2);
        assert_eq!(info.feedback[0].rating, Rating::Love);
        assert_eq!(info.feedback[0].length, 100);
        assert_eq!(info.feedback[1].rating, Rating::Ban);
        assert_eq!(info.feedback[1].length, 200);

        let body = r#"{"stat":"ok","result":{"username":"me","isExplicitContentFilterEnabled":true}}"#;
        let settings = parse_settings(body).unwrap();
        assert_eq!(settings.username.as_deref(), Some("me"));
        assert!(settings.explicit_content_filter);
    }

    #[test]
    fn station_modes_and_explain() {
        let body = r#"{"stat":"ok","result":{"currentModeId":2,"availableModes":[
            {"modeId":1,"modeName":"A","modeDescription":"d1","isAlgorithmicMode":true},
            {"modeId":2,"modeName":"B","modeDescription":"d2","isTakeoverMode":true}
        ]}}"#;
        let modes = parse_station_modes(body).unwrap();
        assert_eq!(modes.len(), 2);
        assert_eq!(modes[0].id, 1);
        assert!(modes[0].is_algorithmic);
        assert!(!modes[0].active);
        assert_eq!(modes[1].name.as_deref(), Some("B"));
        assert!(modes[1].is_takeover);
        assert!(modes[1].active);

        assert_eq!(parse_set_station_mode(body, 2), Ok(()));
        assert_eq!(parse_set_station_mode(body, 1), Err(PianoReturn::Unknown));

        let body = r#"{"stat":"ok","result":{"explanations":[
            {"focusTraitName":"guitar"},{"focusTraitName":"drums"},{"focusTraitName":"bass"}
        ]}}"#;
        assert_eq!(
            parse_explain(body).unwrap().as_deref(),
            Some("We're playing this track because it features guitar, drums and bass.")
        );
        let one = r#"{"stat":"ok","result":{"explanations":[{"focusTraitName":"guitar"}]}}"#;
        assert_eq!(
            parse_explain(one).unwrap().as_deref(),
            Some("We're playing this track because it features guitar.")
        );
        let none = r#"{"stat":"ok","result":{}}"#;
        assert_eq!(parse_explain(none).unwrap(), None);
    }
}
