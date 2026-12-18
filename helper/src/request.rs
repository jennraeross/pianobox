//! Pandora request building, ported from `libpiano/request.c` (pianobar, MIT).
//!
//! `build_request` turns a `RequestKind` and the current session auth into the
//! URL path and POST body, exactly like `PianoRequest` in C: standard requests
//! are JSON, encrypted with the partner out-key (Blowfish ECB, hex), sent over
//! TLS only for the secure methods.

use crate::crypto::BlowfishEcb;
use crate::error::PianoReturn;

/// RPC path prefix, see `PIANO_RPC_PATH`.
pub const RPC_PATH: &str = "/services/json/?";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioQuality {
    #[default]
    Unknown,
    Low,
    Medium,
    High,
}

impl AudioQuality {
    /// Parse a config value (`low`, `medium`, `high`). Unknown text gives None.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "low" => Some(AudioQuality::Low),
            "medium" => Some(AudioQuality::Medium),
            "high" => Some(AudioQuality::High),
            _ => None,
        }
    }

    pub fn config_name(self) -> &'static str {
        match self {
            AudioQuality::Unknown => "high",
            AudioQuality::Low => "low",
            AudioQuality::Medium => "medium",
            AudioQuality::High => "high",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioFormat {
    #[default]
    Unknown,
    Aacplus,
    Mp3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rating {
    #[default]
    None,
    Love,
    Ban,
    Tired,
}

/// Auth state needed to sign requests. Mirrors the fields of `PianoHandle_t`
/// that `PianoRequest` reads.
#[derive(Debug, Clone)]
pub struct ApiAuth {
    pub partner_user: String,
    pub partner_password: String,
    pub device: String,
    pub inkey: String,
    pub outkey: String,
    pub partner_auth_token: Option<String>,
    pub partner_id: i64,
    pub user_auth_token: Option<String>,
    pub user_id: Option<String>,
    pub time_offset: i64,
}

impl Default for ApiAuth {
    fn default() -> Self {
        Self {
            partner_user: String::new(),
            partner_password: String::new(),
            device: String::new(),
            inkey: String::new(),
            outkey: String::new(),
            partner_auth_token: None,
            partner_id: 0,
            user_auth_token: None,
            user_id: None,
            time_offset: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeOption {
    Unset,
    False,
    True,
}

impl Default for ChangeOption {
    fn default() -> Self {
        ChangeOption::Unset
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicType {
    /// `PIANO_MUSICTYPE_INVALID`: use `musicToken`.
    Invalid,
    Song,
    Artist,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RequestKind {
    PartnerLogin,
    UserLogin {
        username: String,
        password: String,
    },
    GetStations,
    GetPlaylist {
        station_id: String,
    },
    RateSong {
        station_id: String,
        track_token: String,
        positive: bool,
    },
    RenameStation {
        station_id: String,
        new_name: String,
    },
    DeleteStation {
        station_id: String,
    },
    Search {
        query: String,
    },
    CreateStation {
        token: String,
        music_type: MusicType,
    },
    AddSeed {
        station_id: String,
        music_id: String,
    },
    AddTiredSong {
        track_token: String,
    },
    SetQuickMix {
        station_ids: Vec<String>,
    },
    GetGenreStations,
    TransformStation {
        station_id: String,
    },
    Explain {
        track_token: String,
    },
    BookmarkSong {
        track_token: String,
    },
    BookmarkArtist {
        track_token: String,
    },
    GetStationInfo {
        station_id: String,
    },
    DeleteFeedback {
        feedback_id: String,
    },
    DeleteSeed {
        seed_id: String,
    },
    GetSettings,
    ChangeSettings {
        current_username: String,
        current_password: String,
        explicit_content_filter: ChangeOption,
        new_username: Option<String>,
        new_password: Option<String>,
    },
    GetStationModes {
        station_id: String,
    },
    SetStationMode {
        station_id: String,
        mode_id: i64,
    },
}

/// A signed request, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// Use TLS (HTTPS) for this request.
    pub secure: bool,
    /// Path and query, for example `/services/json/?method=...`.
    pub url_path: String,
    /// POST body: JSON text for plain requests, lowercase hex ciphertext for
    /// encrypted requests.
    pub post_data: String,
}

/// curl's `curl_easy_escape`: keep alphanumeric and `-._~`, encode all other
/// bytes as `%XX` with uppercase hex.
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Build a request like `PianoRequest` in `libpiano/request.c`.
///
/// `now` is the current Unix time in seconds. The signed `syncTime` is
/// `now - auth.time_offset`, as in C.
pub fn build_request(
    kind: &RequestKind,
    auth: &ApiAuth,
    now: i64,
) -> Result<Request, PianoReturn> {
    let timestamp = now - auth.time_offset;
    let mut secure = false;
    let method: &str;
    let mut body = serde_json::Map::new();

    match kind {
        RequestKind::PartnerLogin => {
            secure = true;
            body.insert("username".into(), auth.partner_user.clone().into());
            body.insert("password".into(), auth.partner_password.clone().into());
            body.insert("deviceModel".into(), auth.device.clone().into());
            body.insert("version".into(), "5".into());
            body.insert("includeUrls".into(), true.into());
            let url_path = format!("{RPC_PATH}method=auth.partnerLogin");
            return Ok(Request {
                secure,
                url_path,
                post_data: serde_json::Value::Object(body).to_string(),
            });
        }
        RequestKind::UserLogin { username, password } => {
            secure = true;
            body.insert("loginType".into(), "user".into());
            body.insert("username".into(), username.clone().into());
            body.insert("password".into(), password.clone().into());
            let partner_token = auth.partner_auth_token.as_deref().unwrap_or("");
            body.insert("partnerAuthToken".into(), partner_token.into());
            body.insert("syncTime".into(), timestamp.into());
            let url_path = format!(
                "{RPC_PATH}method=auth.userLogin&auth_token={}&partner_id={}",
                url_encode(partner_token),
                auth.partner_id
            );
            let post_data = encrypt_body(&auth.outkey, &body)?;
            return Ok(Request {
                secure,
                url_path,
                post_data,
            });
        }
        RequestKind::GetStations => {
            body.insert("returnAllStations".into(), true.into());
            method = "user.getStationList";
        }
        RequestKind::GetPlaylist { station_id } => {
            secure = true;
            body.insert("stationToken".into(), station_id.clone().into());
            body.insert("includeTrackLength".into(), true.into());
            method = "station.getPlaylist";
        }
        RequestKind::RateSong {
            station_id,
            track_token,
            positive,
        } => {
            body.insert("stationToken".into(), station_id.clone().into());
            body.insert("trackToken".into(), track_token.clone().into());
            body.insert("isPositive".into(), (*positive).into());
            method = "station.addFeedback";
        }
        RequestKind::RenameStation {
            station_id,
            new_name,
        } => {
            body.insert("stationToken".into(), station_id.clone().into());
            body.insert("stationName".into(), new_name.clone().into());
            method = "station.renameStation";
        }
        RequestKind::DeleteStation { station_id } => {
            body.insert("stationToken".into(), station_id.clone().into());
            method = "station.deleteStation";
        }
        RequestKind::Search { query } => {
            body.insert("searchText".into(), query.clone().into());
            method = "music.search";
        }
        RequestKind::CreateStation { token, music_type } => {
            match music_type {
                MusicType::Invalid => {
                    body.insert("musicToken".into(), token.clone().into());
                }
                MusicType::Song | MusicType::Artist => {
                    body.insert("trackToken".into(), token.clone().into());
                    body.insert(
                        "musicType".into(),
                        if *music_type == MusicType::Song {
                            "song".into()
                        } else {
                            "artist".into()
                        },
                    );
                }
            }
            method = "station.createStation";
        }
        RequestKind::AddSeed {
            station_id,
            music_id,
        } => {
            body.insert("musicToken".into(), music_id.clone().into());
            body.insert("stationToken".into(), station_id.clone().into());
            method = "station.addMusic";
        }
        RequestKind::AddTiredSong { track_token } => {
            body.insert("trackToken".into(), track_token.clone().into());
            method = "user.sleepSong";
        }
        RequestKind::SetQuickMix { station_ids } => {
            body.insert(
                "quickMixStationIds".into(),
                serde_json::Value::Array(
                    station_ids.iter().cloned().map(Into::into).collect(),
                ),
            );
            method = "user.setQuickMix";
        }
        RequestKind::GetGenreStations => {
            method = "station.getGenreStations";
        }
        RequestKind::TransformStation { station_id } => {
            body.insert("stationToken".into(), station_id.clone().into());
            method = "station.transformSharedStation";
        }
        RequestKind::Explain { track_token } => {
            body.insert("trackToken".into(), track_token.clone().into());
            method = "track.explainTrack";
        }
        RequestKind::BookmarkSong { track_token } => {
            body.insert("trackToken".into(), track_token.clone().into());
            method = "bookmark.addSongBookmark";
        }
        RequestKind::BookmarkArtist { track_token } => {
            body.insert("trackToken".into(), track_token.clone().into());
            method = "bookmark.addArtistBookmark";
        }
        RequestKind::GetStationInfo { station_id } => {
            body.insert("stationToken".into(), station_id.clone().into());
            body.insert("includeExtendedAttributes".into(), true.into());
            body.insert("includeExtraParams".into(), true.into());
            method = "station.getStation";
        }
        RequestKind::DeleteFeedback { feedback_id } => {
            body.insert("feedbackId".into(), feedback_id.clone().into());
            method = "station.deleteFeedback";
        }
        RequestKind::DeleteSeed { seed_id } => {
            body.insert("seedId".into(), seed_id.clone().into());
            method = "station.deleteMusic";
        }
        RequestKind::GetSettings => {
            method = "user.getSettings";
        }
        RequestKind::ChangeSettings {
            current_username,
            current_password,
            explicit_content_filter,
            new_username,
            new_password,
        } => {
            body.insert("userInitiatedChange".into(), true.into());
            body.insert("currentUsername".into(), current_username.clone().into());
            body.insert("currentPassword".into(), current_password.clone().into());
            if *explicit_content_filter != ChangeOption::Unset {
                body.insert(
                    "isExplicitContentFilterEnabled".into(),
                    (*explicit_content_filter == ChangeOption::True).into(),
                );
            }
            if let Some(v) = new_username {
                body.insert("newUsername".into(), v.clone().into());
            }
            if let Some(v) = new_password {
                body.insert("newPassword".into(), v.clone().into());
            }
            secure = true;
            method = "user.changeSettings";
        }
        RequestKind::GetStationModes { station_id } => {
            body.insert("stationId".into(), station_id.clone().into());
            method = "interactiveradio.v1.getAvailableModesSimple";
            secure = true;
        }
        RequestKind::SetStationMode {
            station_id,
            mode_id,
        } => {
            body.insert("stationId".into(), station_id.clone().into());
            body.insert("modeId".into(), (*mode_id).into());
            method = "interactiveradio.v1.setAndGetAvailableModes";
            secure = true;
        }
    }

    let user_token = auth.user_auth_token.as_deref().unwrap_or("");
    let listener_id = auth.user_id.as_deref().unwrap_or("");
    let url_path = format!(
        "{RPC_PATH}method={}&auth_token={}&partner_id={}&user_id={}",
        method,
        url_encode(user_token),
        auth.partner_id,
        listener_id
    );
    body.insert("userAuthToken".into(), user_token.into());
    body.insert("syncTime".into(), timestamp.into());

    let post_data = encrypt_body(&auth.outkey, &body)?;
    Ok(Request {
        secure,
        url_path,
        post_data,
    })
}

fn encrypt_body(
    outkey: &str,
    body: &serde_json::Map<String, serde_json::Value>,
) -> Result<String, PianoReturn> {
    let cipher = BlowfishEcb::new(outkey).map_err(|_| PianoReturn::CryptoInit)?;
    let text = serde_json::Value::Object(body.clone()).to_string();
    Ok(cipher.encrypt_hex(&text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn auth() -> ApiAuth {
        ApiAuth {
            partner_user: "android".into(),
            partner_password: "AC7IBG09A3DTSYM4R41UJWL07VLN8JI7".into(),
            device: "android-generic".into(),
            inkey: "R=U!LH$O2B#".into(),
            outkey: "6#26FRL$ZWD".into(),
            partner_auth_token: Some("pa+token/1=".into()),
            partner_id: 42,
            user_auth_token: Some("user token".into()),
            user_id: Some("999".into()),
            time_offset: 100,
        }
    }

    fn decode(post_data: &str) -> Value {
        let cipher = BlowfishEcb::new("6#26FRL$ZWD").unwrap();
        let raw = cipher.decrypt_hex(post_data).unwrap();
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        serde_json::from_slice(&raw[..end]).unwrap()
    }

    #[test]
    fn url_encode_matches_curl_escape() {
        assert_eq!(url_encode("abcXYZ019"), "abcXYZ019");
        assert_eq!(url_encode("-._~"), "-._~");
        assert_eq!(url_encode("a b+c/d=e&f"), "a%20b%2Bc%2Fd%3De%26f");
        assert_eq!(url_encode("ü"), "%C3%BC");
    }

    #[test]
    fn partner_login_is_plain_json() {
        let req = build_request(&RequestKind::PartnerLogin, &auth(), 1000).unwrap();
        assert!(req.secure);
        assert_eq!(req.url_path, "/services/json/?method=auth.partnerLogin");
        let v: Value = serde_json::from_str(&req.post_data).unwrap();
        assert_eq!(v["username"], "android");
        assert_eq!(v["password"], "AC7IBG09A3DTSYM4R41UJWL07VLN8JI7");
        assert_eq!(v["deviceModel"], "android-generic");
        assert_eq!(v["version"], "5");
        assert_eq!(v["includeUrls"], true);
    }

    #[test]
    fn user_login_is_encrypted_with_synctime() {
        let req = build_request(
            &RequestKind::UserLogin {
                username: "me@example.test".into(),
                password: "pw".into(),
            },
            &auth(),
            1000,
        )
        .unwrap();
        assert!(req.secure);
        assert_eq!(
            req.url_path,
            "/services/json/?method=auth.userLogin&auth_token=pa%2Btoken%2F1%3D&partner_id=42"
        );
        let v = decode(&req.post_data);
        assert_eq!(v["loginType"], "user");
        assert_eq!(v["username"], "me@example.test");
        assert_eq!(v["password"], "pw");
        assert_eq!(v["partnerAuthToken"], "pa+token/1=");
        assert_eq!(v["syncTime"], 900);
    }

    #[test]
    fn get_stations_is_plain_http_and_has_standard_fields() {
        let req = build_request(&RequestKind::GetStations, &auth(), 1000).unwrap();
        assert!(!req.secure);
        assert_eq!(
            req.url_path,
            "/services/json/?method=user.getStationList&auth_token=user%20token&partner_id=42&user_id=999"
        );
        let v = decode(&req.post_data);
        assert_eq!(v["returnAllStations"], true);
        assert_eq!(v["userAuthToken"], "user token");
        assert_eq!(v["syncTime"], 900);
    }

    #[test]
    fn get_playlist_is_secure() {
        let req = build_request(
            &RequestKind::GetPlaylist {
                station_id: "2001".into(),
            },
            &auth(),
            1000,
        )
        .unwrap();
        assert!(req.secure);
        assert_eq!(
            req.url_path,
            "/services/json/?method=station.getPlaylist&auth_token=user%20token&partner_id=42&user_id=999"
        );
        let v = decode(&req.post_data);
        assert_eq!(v["stationToken"], "2001");
        assert_eq!(v["includeTrackLength"], true);
    }

    #[test]
    fn rate_song_uses_add_feedback_method() {
        let req = build_request(
            &RequestKind::RateSong {
                station_id: "2001".into(),
                track_token: "tok".into(),
                positive: true,
            },
            &auth(),
            1000,
        )
        .unwrap();
        assert!(!req.secure);
        assert!(req.url_path.contains("method=station.addFeedback&"));
        let v = decode(&req.post_data);
        assert_eq!(v["stationToken"], "2001");
        assert_eq!(v["trackToken"], "tok");
        assert_eq!(v["isPositive"], true);
    }

    #[test]
    fn other_methods_and_secure_flags() {
        let a = auth();
        let cases: Vec<(RequestKind, bool, &str)> = vec![
            (
                RequestKind::RenameStation {
                    station_id: "s".into(),
                    new_name: "n".into(),
                },
                false,
                "station.renameStation",
            ),
            (
                RequestKind::DeleteStation {
                    station_id: "s".into(),
                },
                false,
                "station.deleteStation",
            ),
            (
                RequestKind::Search { query: "q".into() },
                false,
                "music.search",
            ),
            (
                RequestKind::CreateStation {
                    token: "t".into(),
                    music_type: MusicType::Song,
                },
                false,
                "station.createStation",
            ),
            (
                RequestKind::AddSeed {
                    station_id: "s".into(),
                    music_id: "m".into(),
                },
                false,
                "station.addMusic",
            ),
            (
                RequestKind::AddTiredSong {
                    track_token: "t".into(),
                },
                false,
                "user.sleepSong",
            ),
            (
                RequestKind::SetQuickMix {
                    station_ids: vec!["a".into(), "b".into()],
                },
                false,
                "user.setQuickMix",
            ),
            (RequestKind::GetGenreStations, false, "station.getGenreStations"),
            (
                RequestKind::TransformStation {
                    station_id: "s".into(),
                },
                false,
                "station.transformSharedStation",
            ),
            (
                RequestKind::Explain {
                    track_token: "t".into(),
                },
                false,
                "track.explainTrack",
            ),
            (
                RequestKind::BookmarkSong {
                    track_token: "t".into(),
                },
                false,
                "bookmark.addSongBookmark",
            ),
            (
                RequestKind::BookmarkArtist {
                    track_token: "t".into(),
                },
                false,
                "bookmark.addArtistBookmark",
            ),
            (
                RequestKind::GetStationInfo {
                    station_id: "s".into(),
                },
                false,
                "station.getStation",
            ),
            (
                RequestKind::DeleteFeedback {
                    feedback_id: "f".into(),
                },
                false,
                "station.deleteFeedback",
            ),
            (
                RequestKind::DeleteSeed {
                    seed_id: "x".into(),
                },
                false,
                "station.deleteMusic",
            ),
            (RequestKind::GetSettings, false, "user.getSettings"),
            (
                RequestKind::GetStationModes {
                    station_id: "s".into(),
                },
                true,
                "interactiveradio.v1.getAvailableModesSimple",
            ),
            (
                RequestKind::SetStationMode {
                    station_id: "s".into(),
                    mode_id: 2,
                },
                true,
                "interactiveradio.v1.setAndGetAvailableModes",
            ),
        ];
        for (kind, secure, method) in cases {
            let req = build_request(&kind, &a, 1000).unwrap();
            assert_eq!(req.secure, secure, "{method}");
            assert!(
                req.url_path.contains(&format!("method={method}&")),
                "{}",
                req.url_path
            );
            let v = decode(&req.post_data);
            assert_eq!(v["userAuthToken"], "user token");
            assert_eq!(v["syncTime"], 900);
        }
    }

    #[test]
    fn change_settings_fields() {
        let req = build_request(
            &RequestKind::ChangeSettings {
                current_username: "me".into(),
                current_password: "pw".into(),
                explicit_content_filter: ChangeOption::False,
                new_username: Some("new".into()),
                new_password: None,
            },
            &auth(),
            1000,
        )
        .unwrap();
        assert!(req.secure);
        let v = decode(&req.post_data);
        assert_eq!(v["userInitiatedChange"], true);
        assert_eq!(v["currentUsername"], "me");
        assert_eq!(v["currentPassword"], "pw");
        assert_eq!(v["isExplicitContentFilterEnabled"], false);
        assert_eq!(v["newUsername"], "new");
        assert!(v.get("newPassword").is_none());
    }

    #[test]
    fn create_station_variants() {
        let a = auth();
        let req = build_request(
            &RequestKind::CreateStation {
                token: "tok".into(),
                music_type: MusicType::Invalid,
            },
            &a,
            1000,
        )
        .unwrap();
        let v = decode(&req.post_data);
        assert_eq!(v["musicToken"], "tok");
        assert!(v.get("trackToken").is_none());

        let req = build_request(
            &RequestKind::CreateStation {
                token: "tok".into(),
                music_type: MusicType::Artist,
            },
            &a,
            1000,
        )
        .unwrap();
        let v = decode(&req.post_data);
        assert_eq!(v["trackToken"], "tok");
        assert_eq!(v["musicType"], "artist");
    }
}
