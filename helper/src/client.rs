//! Pandora API client: HTTP transport with `ureq`, login flow, and one typed
//! method per API call used by the helper.
//!
//! Mirrors `BarPianoHttpRequest` and `BarUiPianoCall` in `ui.c`: POST with
//! `Content-Type: text/plain`, timeout from config, retry on transport errors,
//! optional CA bundle and proxy, and re-login once on an invalid auth token.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ureq::Agent;
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};

use crate::config::Config;
use crate::error::PianoReturn;
use crate::request::{ApiAuth, ChangeOption, MusicType, Request, RequestKind, build_request};
use crate::response::{
    AccountSettings, GenreCategory, SearchResult, Station, StationInfo, StationMode, UserLogin,
    check_reply, parse_created_station, parse_explain, parse_genre_stations, parse_partner_login,
    parse_playlist, parse_search, parse_set_station_mode, parse_settings, parse_station_info,
    parse_station_list, parse_station_modes, parse_user_login,
};

const MAX_REPLY_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// The server or libpiano layer returned an error.
    Piano(PianoReturn),
    /// The HTTP request failed before a reply was read.
    Transport(String),
    /// `password_command` failed.
    PasswordCommand(String),
    /// Bad config value (missing CA file, bad proxy URL).
    Config(String),
}

impl ClientError {
    /// Build the control-protocol error message for an action, like C's
    /// `BarControlOnEvent`: `"action: PianoErrorToStr (curl strerror)"`, or
    /// `"action: PianoErrorToStr"` for a plain API error.
    pub fn message_for(&self, action: &str) -> String {
        match self {
            ClientError::Piano(p) => format!("{action}: {}", p.message()),
            ClientError::Transport(detail) => format!(
                "{action}: {} ({detail})",
                PianoReturn::Ok.message()
            ),
            ClientError::PasswordCommand(m) => format!("{action}: {m}"),
            ClientError::Config(m) => format!("{action}: {m}"),
        }
    }
}

pub struct Client {
    config: Config,
    auth: ApiAuth,
    agent: Agent,
    username: Option<String>,
    password: Option<String>,
}

impl Client {
    /// Build a client from config. Reads `ca_bundle`, `proxy`,
    /// `control_proxy`, `timeout` and `max_retry` now; `rpc_host` and
    /// `rpc_tls_port` are read on each request.
    pub fn new(config: Config) -> Result<Self, ClientError> {
        let mut tls = TlsConfig::builder();
        if let Some(path) = &config.ca_bundle {
            let bytes = std::fs::read(path)
                .map_err(|e| ClientError::Config(format!("ca_bundle {path}: {e}")))?;
            let mut certs = Vec::new();
            for item in parse_pem(&bytes) {
                let item = item.map_err(|e| ClientError::Config(format!("ca_bundle {path}: {e}")))?;
                if let PemItem::Certificate(cert) = item {
                    certs.push(cert);
                }
            }
            if certs.is_empty() {
                return Err(ClientError::Config(format!("ca_bundle {path}: no certificates")));
            }
            tls = tls.root_certs(RootCerts::new_with_certs(&certs));
        }

        let mut builder = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(config.timeout.max(1) as u64)))
            .http_status_as_error(false)
            .tls_config(tls.build());

        let proxy_url = config
            .control_proxy
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(config.proxy.as_deref().filter(|s| !s.is_empty()));
        if let Some(url) = proxy_url {
            let proxy = ureq::Proxy::new(url)
                .map_err(|e| ClientError::Config(format!("proxy {url}: {e}")))?;
            builder = builder.proxy(Some(proxy));
        }
        let agent: Agent = builder.build().into();

        let auth = ApiAuth {
            partner_user: config.partner_user.clone(),
            partner_password: config.partner_password.clone(),
            device: config.device.clone(),
            inkey: config.inkey.clone(),
            outkey: config.outkey.clone(),
            ..ApiAuth::default()
        };

        Ok(Self {
            config,
            auth,
            agent,
            username: None,
            password: None,
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn auth(&self) -> &ApiAuth {
        &self.auth
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn url_for(&self, req: &Request) -> String {
        if req.secure {
            format!(
                "https://{}:{}{}",
                self.config.rpc_host, self.config.rpc_tls_port, req.url_path
            )
        } else {
            // Test hook, same name as C patch 0006. Default port is 80.
            let port = std::env::var("PIANOBOX_RPC_HTTP_PORT")
                .ok()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "80".to_string());
            format!("http://{}:{}{}", self.config.rpc_host, port, req.url_path)
        }
    }

    fn send_once(&self, req: &Request) -> Result<String, ClientError> {
        let url = self.url_for(req);
        let mut resp = self
            .agent
            .post(&url)
            .header("Content-Type", "text/plain")
            .send(req.post_data.as_str())
            .map_err(|e| ClientError::Transport(e.to_string()))?;
        resp.body_mut()
            .with_config()
            .limit(MAX_REPLY_BYTES)
            .read_to_string()
            .map_err(|e| ClientError::Transport(e.to_string()))
    }

    /// Send with retries up to `max_retry` attempts.
    fn send(&self, req: &Request) -> Result<String, ClientError> {
        let attempts = self.config.max_retry.max(1);
        let mut last = None;
        for _ in 0..attempts {
            match self.send_once(req) {
                Ok(body) => return Ok(body),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| ClientError::Transport("request failed".into())))
    }

    /// Partner login, then user login. Remembers the credentials for re-login
    /// on an expired user auth token.
    pub fn login(&mut self, username: &str, password: &str) -> Result<(), ClientError> {
        self.auth.partner_auth_token = None;
        self.auth.partner_id = 0;
        self.auth.user_id = None;
        self.auth.user_auth_token = None;
        self.auth.time_offset = 0;

        let req = build_request(&RequestKind::PartnerLogin, &self.auth, Self::now())
            .map_err(ClientError::Piano)?;
        let body = self.send(&req)?;
        let (login, offset) = parse_partner_login(&body, &self.config.inkey, Self::now())
            .map_err(ClientError::Piano)?;
        self.auth.partner_auth_token = login.partner_auth_token;
        self.auth.partner_id = login.partner_id;
        self.auth.time_offset = offset;

        let kind = RequestKind::UserLogin {
            username: username.to_string(),
            password: password.to_string(),
        };
        let req = build_request(&kind, &self.auth, Self::now()).map_err(ClientError::Piano)?;
        let body = self.send(&req)?;
        let user: UserLogin = parse_user_login(&body).map_err(ClientError::Piano)?;
        self.auth.user_id = user.user_id;
        self.auth.user_auth_token = user.user_auth_token;
        self.username = Some(username.to_string());
        self.password = Some(password.to_string());
        Ok(())
    }

    /// Log in with `user` and `password`/`password_command` from config.
    pub fn login_from_config(&mut self) -> Result<(), ClientError> {
        let username = self
            .config
            .username
            .clone()
            .ok_or_else(|| ClientError::Config("missing user in config".into()))?;
        let password = self
            .config
            .resolve_password()
            .map_err(ClientError::PasswordCommand)?;
        self.login(&username, &password)
    }

    /// Send an authenticated call. If the server says the auth token is bad
    /// (code 1001), log in again and retry once, like `BarUiPianoCall`.
    fn authed(&mut self, kind: &RequestKind) -> Result<String, ClientError> {
        let mut retried = false;
        loop {
            let req = build_request(kind, &self.auth, Self::now()).map_err(ClientError::Piano)?;
            let body = self.send(&req)?;
            match check_reply(&body, false) {
                Ok(_) => return Ok(body),
                Err(PianoReturn::Pandora(1001)) if !retried => {
                    retried = true;
                    let username = self.username.clone().unwrap_or_default();
                    let password = self.password.clone().unwrap_or_default();
                    self.login(&username, &password)?;
                }
                Err(e) => return Err(ClientError::Piano(e)),
            }
        }
    }

    fn call_unit(&mut self, kind: &RequestKind) -> Result<(), ClientError> {
        self.authed(kind).map(|_| ())
    }

    pub fn get_stations(&mut self) -> Result<Vec<Station>, ClientError> {
        let body = self.authed(&RequestKind::GetStations)?;
        parse_station_list(&body).map_err(ClientError::Piano)
    }

    pub fn get_playlist(
        &mut self,
        station_id: &str,
        quality: crate::request::AudioQuality,
    ) -> Result<Vec<crate::response::Song>, ClientError> {
        let body = self.authed(&RequestKind::GetPlaylist {
            station_id: station_id.to_string(),
        })?;
        parse_playlist(&body, quality).map_err(ClientError::Piano)
    }

    pub fn rate_song(
        &mut self,
        station_id: &str,
        track_token: &str,
        positive: bool,
    ) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::RateSong {
            station_id: station_id.to_string(),
            track_token: track_token.to_string(),
            positive,
        })
    }

    pub fn add_tired_song(&mut self, track_token: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::AddTiredSong {
            track_token: track_token.to_string(),
        })
    }

    pub fn rename_station(&mut self, station_id: &str, new_name: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::RenameStation {
            station_id: station_id.to_string(),
            new_name: new_name.to_string(),
        })
    }

    pub fn delete_station(&mut self, station_id: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::DeleteStation {
            station_id: station_id.to_string(),
        })
    }

    pub fn search(&mut self, query: &str) -> Result<SearchResult, ClientError> {
        let body = self.authed(&RequestKind::Search {
            query: query.to_string(),
        })?;
        parse_search(&body).map_err(ClientError::Piano)
    }

    pub fn create_station(
        &mut self,
        token: &str,
        music_type: MusicType,
    ) -> Result<Station, ClientError> {
        let body = self.authed(&RequestKind::CreateStation {
            token: token.to_string(),
            music_type,
        })?;
        parse_created_station(&body).map_err(ClientError::Piano)
    }

    pub fn add_seed(&mut self, station_id: &str, music_id: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::AddSeed {
            station_id: station_id.to_string(),
            music_id: music_id.to_string(),
        })
    }

    pub fn set_quick_mix(&mut self, station_ids: Vec<String>) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::SetQuickMix { station_ids })
    }

    pub fn get_genre_stations(&mut self) -> Result<Vec<GenreCategory>, ClientError> {
        let body = self.authed(&RequestKind::GetGenreStations)?;
        parse_genre_stations(&body).map_err(ClientError::Piano)
    }

    pub fn transform_station(&mut self, station_id: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::TransformStation {
            station_id: station_id.to_string(),
        })
    }

    pub fn explain(&mut self, track_token: &str) -> Result<Option<String>, ClientError> {
        let body = self.authed(&RequestKind::Explain {
            track_token: track_token.to_string(),
        })?;
        parse_explain(&body).map_err(ClientError::Piano)
    }

    pub fn bookmark_song(&mut self, track_token: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::BookmarkSong {
            track_token: track_token.to_string(),
        })
    }

    pub fn bookmark_artist(&mut self, track_token: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::BookmarkArtist {
            track_token: track_token.to_string(),
        })
    }

    pub fn get_station_info(&mut self, station_id: &str) -> Result<StationInfo, ClientError> {
        let body = self.authed(&RequestKind::GetStationInfo {
            station_id: station_id.to_string(),
        })?;
        parse_station_info(&body).map_err(ClientError::Piano)
    }

    pub fn delete_feedback(&mut self, feedback_id: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::DeleteFeedback {
            feedback_id: feedback_id.to_string(),
        })
    }

    pub fn delete_seed(&mut self, seed_id: &str) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::DeleteSeed {
            seed_id: seed_id.to_string(),
        })
    }

    pub fn get_settings(&mut self) -> Result<AccountSettings, ClientError> {
        let body = self.authed(&RequestKind::GetSettings)?;
        parse_settings(&body).map_err(ClientError::Piano)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn change_settings(
        &mut self,
        current_username: &str,
        current_password: &str,
        explicit_content_filter: ChangeOption,
        new_username: Option<String>,
        new_password: Option<String>,
    ) -> Result<(), ClientError> {
        self.call_unit(&RequestKind::ChangeSettings {
            current_username: current_username.to_string(),
            current_password: current_password.to_string(),
            explicit_content_filter,
            new_username,
            new_password,
        })
    }

    pub fn get_station_modes(&mut self, station_id: &str) -> Result<Vec<StationMode>, ClientError> {
        let body = self.authed(&RequestKind::GetStationModes {
            station_id: station_id.to_string(),
        })?;
        parse_station_modes(&body).map_err(ClientError::Piano)
    }

    pub fn set_station_mode(&mut self, station_id: &str, mode_id: i64) -> Result<(), ClientError> {
        let body = self.authed(&RequestKind::SetStationMode {
            station_id: station_id.to_string(),
            mode_id,
        })?;
        parse_set_station_mode(&body, mode_id).map_err(ClientError::Piano)
    }
}
