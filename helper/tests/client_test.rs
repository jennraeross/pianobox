//! Pandora client test against the fake server: login, stations, playlist,
//! and every API call the control protocol uses.

mod support;

use support::{FakePandora, fixtures_dir};

use pianobox_helper::client::{Client, ClientError};
use pianobox_helper::config::Config;
use pianobox_helper::error::PianoReturn;
use pianobox_helper::request::{AudioFormat, AudioQuality, ChangeOption, MusicType};

/// Both tests change PIANOBOX_RPC_HTTP_PORT, which is process-wide.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn config_for(fake: &FakePandora) -> Config {
    let mut cfg = Config::default();
    cfg.username = Some("test@example.com".into());
    cfg.password = Some("test-password".into());
    cfg.audio_quality = AudioQuality::Medium;
    cfg.rpc_host = "127.0.0.1".into();
    cfg.rpc_tls_port = fake.fixture.rpc_port.to_string();
    cfg.ca_bundle = Some(
        fixtures_dir()
            .join("tls/ca.pem")
            .display()
            .to_string(),
    );
    cfg.timeout = 5;
    cfg.max_retry = 1;
    cfg
}

#[test]
fn client_full_flow() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fake = FakePandora::start();
    // Test hook: non-TLS RPC requests go to the plain listener, like the C
    // helper's PIANOBOX_RPC_HTTP_PORT patch.
    unsafe {
        std::env::set_var(
            "PIANOBOX_RPC_HTTP_PORT",
            fake.fixture.audio_port.to_string(),
        );
    }

    let mut client = Client::new(config_for(&fake)).unwrap();
    client.login_from_config().unwrap();

    // Stations: quick mix flags and creator flag.
    let stations = client.get_stations().unwrap();
    assert_eq!(stations.len(), 3);
    assert!(stations[0].is_quick_mix);
    assert!(stations[0].is_creator);
    assert!(stations[1].use_quick_mix);
    assert!(stations[2].use_quick_mix);

    // Playlist at medium quality: AAC+ URLs on the fake audio port.
    let songs = client.get_playlist("2001", AudioQuality::Medium).unwrap();
    assert_eq!(songs.len(), 3);
    assert_eq!(songs[0].title.as_deref(), Some("Test Signal One"));
    assert_eq!(songs[0].audio_format, AudioFormat::Aacplus);
    assert!(
        songs[0]
            .audio_url
            .as_deref()
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );

    // Commands with no data in the reply.
    client.rate_song("2001", "tok-2001-1", true).unwrap();
    client.rate_song("2001", "tok-2001-1", false).unwrap();
    client.add_tired_song("tok-2001-2").unwrap();
    client
        .set_quick_mix(vec!["2001".into(), "2002".into()])
        .unwrap();
    client.add_seed("2001", "artist-token-1").unwrap();
    client.bookmark_song("tok-2001-1").unwrap();
    client.bookmark_artist("tok-2001-1").unwrap();
    client.delete_feedback("fb-up-1").unwrap();
    client.delete_seed("seed-song-1").unwrap();
    client.rename_station("2001", "New Name").unwrap();
    client.delete_station("2002").unwrap();
    client.transform_station("2001").unwrap();
    client
        .change_settings(
            "test@example.com",
            "test-password",
            ChangeOption::False,
            Some("new@example.com".into()),
            None,
        )
        .unwrap();

    // Typed replies.
    let info = client.get_station_info("2001").unwrap();
    assert_eq!(info.song_seeds[0].seed_id.as_deref(), Some("seed-song-1"));
    assert_eq!(info.artist_seeds[0].seed_id.as_deref(), Some("seed-artist-1"));
    assert_eq!(info.feedback[0].feedback_id.as_deref(), Some("fb-up-1"));

    let settings = client.get_settings().unwrap();
    assert_eq!(settings.username.as_deref(), Some("test@example.com"));
    assert!(!settings.explicit_content_filter);

    let genres = client.get_genre_stations().unwrap();
    assert_eq!(genres[0].name.as_deref(), Some("Rock"));
    assert_eq!(
        genres[0].stations[0].music_id.as_deref(),
        Some("genre-1")
    );

    let search = client.search("fixture").unwrap();
    assert_eq!(search.artists[0].name.as_deref(), Some("The Fixtures"));
    assert_eq!(search.songs[0].music_id.as_deref(), Some("song-token-1"));

    let explain = client.explain("tok-2001-1").unwrap();
    assert_eq!(
        explain.as_deref(),
        Some("We're playing this track because it features guitar and drums.")
    );

    let modes = client.get_station_modes("2001").unwrap();
    assert_eq!(modes.len(), 2);
    assert!(modes[0].active);
    assert!(!modes[1].active);
    client.set_station_mode("2001", 2).unwrap();

    let station = client
        .create_station("artist-token-1", MusicType::Artist)
        .unwrap();
    assert_eq!(station.id.as_deref(), Some("3001"));
    assert_eq!(station.name.as_deref(), Some("New Station"));
    assert!(station.is_creator);
}

#[test]
fn login_errors_and_password_command() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fake = FakePandora::start();
    unsafe {
        std::env::set_var(
            "PIANOBOX_RPC_HTTP_PORT",
            fake.fixture.audio_port.to_string(),
        );
    }

    // Wrong password: C maps INVALID_PARTNER_LOGIN on user login step to
    // InvalidLogin.
    let mut cfg = config_for(&fake);
    cfg.username = Some("bad@example.test".into());
    let mut client = Client::new(cfg).unwrap();
    let err = client.login_from_config().unwrap_err();
    assert_eq!(err, ClientError::Piano(PianoReturn::InvalidLogin));
    assert_eq!(
        err.message_for("userlogin"),
        "userlogin: Wrong email address or password."
    );

    // password_command is used instead of password.
    let mut cfg = config_for(&fake);
    cfg.password = None;
    cfg.password_command = Some("printf 'from-command\\n'".into());
    let mut client = Client::new(cfg).unwrap();
    client.login_from_config().unwrap();
    client.get_stations().unwrap();

    // Missing user in config.
    let mut client = Client::new(Config::default()).unwrap();
    match client.login_from_config() {
        Err(ClientError::Config(m)) => assert!(m.contains("missing user")),
        other => panic!("expected Config error, got {other:?}"),
    }

    // Transport failure has the C message shape: OK text plus detail in
    // parentheses.
    let mut cfg = config_for(&fake);
    cfg.rpc_tls_port = "1".into();
    cfg.timeout = 1;
    let mut client = Client::new(cfg).unwrap();
    let err = client.login_from_config().unwrap_err();
    assert!(matches!(err, ClientError::Transport(_)), "{err:?}");
    let msg = err.message_for("userlogin");
    assert!(
        msg.starts_with("userlogin: Everything is fine :) ("),
        "{msg}"
    );
}
