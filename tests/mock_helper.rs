use std::path::PathBuf;
use std::time::Duration;

use pianobox::control::{Client, Command, Event, MusicKind, PlaybackState, Rating, SeedKind};

const TIMEOUT: Duration = Duration::from_secs(5);

fn mock_helper() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pianobox-mock-helper"))
}

fn wait_event<F>(client: &mut Client, predicate: F) -> Event
where
    F: Fn(&Event) -> bool,
{
    client
        .wait_event(TIMEOUT, predicate)
        .expect("expected event did not arrive")
}

fn expect_ok(client: &mut Client, id: u64) {
    let reply = client
        .wait_reply(id, TIMEOUT)
        .expect("reply did not arrive");
    assert!(reply.ok, "command failed: {:?}", reply.error);
}

#[test]
fn mock_helper_runs_a_full_session() {
    let mut client = Client::spawn(&mock_helper(), None).expect("spawn mock helper");

    let ready = wait_event(&mut client, |event| matches!(event, Event::Ready { .. }));
    match ready {
        Event::Ready { protocol, .. } => assert_eq!(protocol, 1),
        _ => unreachable!(),
    }

    let state = client
        .wait_state(TIMEOUT, |state| {
            state.logged_in && !state.stations.is_empty()
        })
        .expect("login state");
    assert_eq!(state.stations.len(), 3);
    assert!(state.track.is_none());

    // Commands that need a track fail before a station is selected.
    let id = client
        .send(Command::Rate {
            rating: Rating::Love,
            history_index: None,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("no track is playing"));

    let id = client.send(Command::Explain).unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);

    let id = client
        .send(Command::SelectStation {
            station: "no-such-station".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("station not found"));

    // Select a station and wait for the first track.
    let station = state.stations[0].clone();
    client.take_events();
    let id = client
        .send(Command::SelectStation {
            station: station.id.clone(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    wait_event(
        &mut client,
        |event| matches!(event, Event::StationChanged { station: changed } if changed.id == station.id),
    );
    let started = wait_event(&mut client, |event| {
        matches!(event, Event::TrackStarted { .. })
    });
    let first = match started {
        Event::TrackStarted { track } => track,
        _ => unreachable!(),
    };
    let state = client
        .wait_state(TIMEOUT, |state| state.track.is_some())
        .expect("state with track");
    assert_eq!(state.playback.state, PlaybackState::Playing);
    assert!(!state.playback.paused);
    assert_eq!(state.queue.len(), 2);
    assert_eq!(
        state.track.as_ref().map(|track| track.id.as_str()),
        Some(first.id.as_str())
    );

    // Pause and play.
    client.take_events();
    let id = client.send(Command::Pause).unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.playback.paused)
        .expect("paused state");
    assert_eq!(state.playback.state, PlaybackState::Paused);

    client.take_events();
    let id = client.send(Command::Play).unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| !state.playback.paused)
        .expect("playing state");
    assert_eq!(state.playback.state, PlaybackState::Playing);

    // Volume is clamped to the protocol range.
    client.take_events();
    let id = client.send(Command::SetVolume { volume: 42 }).unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.playback.volume == 5)
        .expect("clamped volume state");
    assert_eq!(state.playback.volume, 5);

    // Explain can arrive before the reply; the client must keep it.
    client.take_events();
    let id = client.send(Command::Explain).unwrap();
    expect_ok(&mut client, id);
    let explanation = wait_event(&mut client, |event| {
        matches!(event, Event::Explanation { .. })
    });
    match explanation {
        Event::Explanation { text } => assert!(!text.is_empty()),
        _ => unreachable!(),
    }

    // Love keeps the current track and sets rating 1.
    client.take_events();
    let id = client
        .send(Command::Rate {
            rating: Rating::Love,
            history_index: None,
        })
        .unwrap();
    expect_ok(&mut client, id);
    let rated = wait_event(&mut client, |event| {
        matches!(event, Event::RatingChanged { .. })
    });
    match rated {
        Event::RatingChanged { rating, track } => {
            assert_eq!(rating, Rating::Love);
            assert_eq!(track.rating, 1);
            assert_eq!(track.id, first.id);
        }
        _ => unreachable!(),
    }
    let state = client
        .wait_state(TIMEOUT, |state| {
            state.track.as_ref().is_some_and(|track| track.rating == 1)
        })
        .expect("loved track state");
    assert_eq!(
        state.track.as_ref().map(|track| track.id.as_str()),
        Some(first.id.as_str())
    );

    // Ban sets rating 2 and skips to the next track.
    client.take_events();
    let id = client
        .send(Command::Rate {
            rating: Rating::Ban,
            history_index: None,
        })
        .unwrap();
    expect_ok(&mut client, id);
    let rated = wait_event(&mut client, |event| {
        matches!(event, Event::RatingChanged { .. })
    });
    match rated {
        Event::RatingChanged { rating, track } => {
            assert_eq!(rating, Rating::Ban);
            assert_eq!(track.rating, 2);
            assert_eq!(track.id, first.id);
        }
        _ => unreachable!(),
    }
    let started = wait_event(&mut client, |event| {
        matches!(event, Event::TrackStarted { .. })
    });
    let second = match started {
        Event::TrackStarted { track } => track,
        _ => unreachable!(),
    };
    assert_ne!(second.id, first.id);
    assert_eq!(second.rating, 0);
    let state = client
        .wait_state(TIMEOUT, |state| {
            state
                .track
                .as_ref()
                .is_some_and(|track| track.id == second.id)
        })
        .expect("state after ban");
    assert_eq!(state.history.len(), 1);
    assert_eq!(state.history[0].id, first.id);
    assert_eq!(state.history[0].rating, 2);

    // Tired sets rating 3 and skips.
    client.take_events();
    let id = client
        .send(Command::Rate {
            rating: Rating::Tired,
            history_index: None,
        })
        .unwrap();
    expect_ok(&mut client, id);
    let rated = wait_event(&mut client, |event| {
        matches!(event, Event::RatingChanged { .. })
    });
    match rated {
        Event::RatingChanged { rating, track } => {
            assert_eq!(rating, Rating::Tired);
            assert_eq!(track.rating, 3);
        }
        _ => unreachable!(),
    }
    let started = wait_event(&mut client, |event| {
        matches!(event, Event::TrackStarted { .. })
    });
    let third = match started {
        Event::TrackStarted { track } => track,
        _ => unreachable!(),
    };
    assert_ne!(third.id, second.id);

    // Next moves on again.
    client.take_events();
    let id = client.send(Command::Next).unwrap();
    expect_ok(&mut client, id);
    let started = wait_event(&mut client, |event| {
        matches!(event, Event::TrackStarted { .. })
    });
    match started {
        Event::TrackStarted { track } => assert_ne!(track.id, third.id),
        _ => unreachable!(),
    }

    // Create a station, then delete it again.
    client.take_events();
    let id = client
        .send(Command::CreateStation {
            query: "Mock Band".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.stations.len() == 4)
        .expect("state after create");
    let created = state
        .stations
        .iter()
        .find(|station| station.id.starts_with("mock-user-"))
        .cloned()
        .expect("created station in list");
    assert_eq!(created.name, "Mock Band Radio");

    // A query with no match fails and returns the reason.
    let id = client
        .send(Command::CreateStation {
            query: "nothing at all".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("no match found for that name"));

    client.take_events();
    let id = client
        .send(Command::DeleteStation {
            station: created.id.clone(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.stations.len() == 3)
        .expect("state after delete");
    assert!(
        state
            .stations
            .iter()
            .all(|station| station.id != created.id)
    );

    // Deleting the station that is playing stops playback.
    let playing = state.stations[0].clone();
    client.take_events();
    let id = client
        .send(Command::DeleteStation {
            station: playing.id.clone(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.station.is_none())
        .expect("state after deleting current station");
    assert!(state.track.is_none());
    assert!(state.playback.paused);

    client.shutdown(TIMEOUT).expect("shutdown");
}

#[test]
fn mock_helper_supports_station_and_account_actions() {
    let mut client = Client::spawn(&mock_helper(), None).expect("spawn mock helper");
    let state = client
        .wait_state(TIMEOUT, |state| {
            state.logged_in && !state.stations.is_empty()
        })
        .expect("login state");
    assert_eq!(state.stations.len(), 3);

    // Bookmark needs a track.
    let id = client
        .send(Command::Bookmark {
            kind: MusicKind::Song,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("no track is playing"));

    // Account settings can be read and changed.
    client.take_events();
    let id = client.send(Command::GetSettings).unwrap();
    expect_ok(&mut client, id);
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::AccountSettings { .. })
    });
    match event {
        Event::AccountSettings {
            username,
            explicit_content_filter,
        } => {
            assert_eq!(username, "listener@example.com");
            assert!(!explicit_content_filter);
        }
        _ => unreachable!(),
    }

    client.take_events();
    let id = client
        .send(Command::SetSettings {
            explicit_content_filter: true,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("Explicit content filter on"));
    let event = wait_event(&mut client, |event| {
        matches!(
            event,
            Event::AccountSettings {
                explicit_content_filter: true,
                ..
            }
        )
    });
    assert!(matches!(
        event,
        Event::AccountSettings {
            explicit_content_filter: true,
            ..
        }
    ));

    // Start a station so there is a current track.
    client.take_events();
    let id = client
        .send(Command::SelectStation {
            station: "mock-rock".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    wait_event(&mut client, |event| {
        matches!(event, Event::TrackStarted { .. })
    });

    // Bookmark the current song and artist.
    let id = client
        .send(Command::Bookmark {
            kind: MusicKind::Song,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("Bookmarked song"));
    let id = client
        .send(Command::Bookmark {
            kind: MusicKind::Artist,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("Bookmarked artist"));

    // Search returns artists and songs.
    client.take_events();
    let id = client
        .send(Command::SearchMusic {
            query: "Mock Band".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::SearchResults { .. })
    });
    let artist_id = match event {
        Event::SearchResults { query, results } => {
            assert_eq!(query, "Mock Band");
            assert_eq!(results.len(), 2);
            assert_eq!(results[0].kind, MusicKind::Artist);
            assert_eq!(results[0].name, "Mock Band");
            assert_eq!(results[0].detail, "");
            assert_eq!(results[1].kind, MusicKind::Song);
            assert_eq!(results[1].name, "Test Signal");
            assert_eq!(results[1].detail, "The Fixtures");
            results[0].music_id.clone()
        }
        _ => unreachable!(),
    };

    let id = client
        .send(Command::SearchMusic {
            query: "nothing here".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::SearchResults { .. })
    });
    match event {
        Event::SearchResults { results, .. } => assert!(results.is_empty()),
        _ => unreachable!(),
    }

    // Create a station from a search result.
    client.take_events();
    let id = client
        .send(Command::CreateStationFromMusic {
            music_id: artist_id,
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.stations.len() == 4)
        .expect("state after create from music");
    assert!(
        state
            .stations
            .iter()
            .any(|station| station.name == "Mock Band Radio")
    );

    let id = client
        .send(Command::CreateStationFromMusic {
            music_id: "no-such-music".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("music not found"));

    // Create stations from the current track.
    client.take_events();
    let id = client
        .send(Command::CreateStationFromTrack {
            kind: MusicKind::Artist,
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.stations.len() == 5)
        .expect("state after artist station");
    assert!(
        state
            .stations
            .iter()
            .any(|station| station.name == "The Fixtures Radio")
    );

    client.take_events();
    let id = client
        .send(Command::CreateStationFromTrack {
            kind: MusicKind::Song,
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.stations.len() == 6)
        .expect("state after song station");
    assert!(
        state
            .stations
            .iter()
            .any(|station| station.name == "Test Signal Radio")
    );

    // Rename a station.
    client.take_events();
    let id = client
        .send(Command::RenameStation {
            station: "mock-rock".to_owned(),
            name: "  Renamed Rock  ".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| {
            state
                .stations
                .iter()
                .any(|station| station.id == "mock-rock" && station.name == "Renamed Rock")
        })
        .expect("state after rename");
    assert_eq!(
        state.station.as_ref().map(|station| station.name.as_str()),
        Some("Renamed Rock")
    );

    let id = client
        .send(Command::RenameStation {
            station: "mock-rock".to_owned(),
            name: "   ".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(
        reply.error.as_deref(),
        Some("station name must not be empty")
    );

    // Add music to a station.
    let id = client
        .send(Command::AddSeed {
            station: "mock-rock".to_owned(),
            music_id: "mock-artist:Mock Band".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("Music added to station"));

    let id = client
        .send(Command::AddSeed {
            station: "no-such-station".to_owned(),
            music_id: "mock-artist:Mock Band".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("station not found"));

    let id = client
        .send(Command::AddSeed {
            station: "mock-rock".to_owned(),
            music_id: "no-such-music".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("music not found"));

    // Add a shared station by id.
    let id = client
        .send(Command::AddSharedStation {
            station_id: "12ab".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(
        reply.error.as_deref(),
        Some("station ID must use digits only")
    );

    client.take_events();
    let id = client
        .send(Command::AddSharedStation {
            station_id: "123456789".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.stations.len() == 7)
        .expect("state after shared station");
    assert!(
        state
            .stations
            .iter()
            .any(|station| station.id == "123456789" && station.name == "Shared 123456789")
    );

    client.shutdown(TIMEOUT).expect("shutdown");
}

#[test]
fn mock_helper_supports_quickmix_selection() {
    let mut client = Client::spawn(&mock_helper(), None).expect("spawn mock helper");
    client
        .wait_state(TIMEOUT, |state| {
            state.logged_in && !state.stations.is_empty()
        })
        .expect("login state");

    // An empty list turns off every station in QuickMix.
    let id = client
        .send(Command::SetQuickMix { stations: vec![] })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| {
            state
                .stations
                .iter()
                .filter(|station| !station.is_quickmix)
                .all(|station| !station.use_quickmix)
        })
        .expect("state after clearing QuickMix");
    assert!(
        state
            .stations
            .iter()
            .find(|station| station.id == "mock-mix")
            .is_some_and(|station| station.is_quickmix && station.use_quickmix)
    );

    // Unknown stations and the QuickMix station itself are rejected.
    let id = client
        .send(Command::SetQuickMix {
            stations: vec!["no-such-station".to_owned()],
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("station not found"));

    let id = client
        .send(Command::SetQuickMix {
            stations: vec!["mock-mix".to_owned()],
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(
        reply.error.as_deref(),
        Some("cannot add QuickMix to itself")
    );

    // Pick one station and check the stations event and reply message.
    client.take_events();
    let id = client
        .send(Command::SetQuickMix {
            stations: vec!["mock-rock".to_owned()],
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("QuickMix updated"));
    let event = wait_event(&mut client, |event| matches!(event, Event::Stations { .. }));
    match event {
        Event::Stations { stations } => {
            assert!(
                stations
                    .iter()
                    .any(|station| station.id == "mock-rock" && station.use_quickmix)
            );
            assert!(
                stations
                    .iter()
                    .any(|station| station.id == "mock-jazz" && !station.use_quickmix)
            );
        }
        _ => unreachable!(),
    }
    let state = client
        .wait_state(TIMEOUT, |state| {
            state
                .stations
                .iter()
                .any(|station| station.id == "mock-rock" && station.use_quickmix)
        })
        .expect("state after QuickMix change");
    assert!(
        state
            .stations
            .iter()
            .any(|station| station.id == "mock-jazz" && !station.use_quickmix)
    );

    client.shutdown(TIMEOUT).expect("shutdown");
}

#[test]
fn mock_helper_supports_genres_and_station_management() {
    let mut client = Client::spawn(&mock_helper(), None).expect("spawn mock helper");
    client
        .wait_state(TIMEOUT, |state| {
            state.logged_in && !state.stations.is_empty()
        })
        .expect("login state");

    // Browse genre stations and create a station from one.
    client.take_events();
    let id = client.send(Command::GetGenreStations).unwrap();
    expect_ok(&mut client, id);
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::GenreStations { .. })
    });
    let genre_id = match event {
        Event::GenreStations { categories } => {
            assert_eq!(categories.len(), 2);
            assert_eq!(categories[0].name, "Rock");
            assert_eq!(categories[0].stations[0].name, "Classic Rock");
            categories[0].stations[0].music_id.clone()
        }
        _ => unreachable!(),
    };
    client.take_events();
    let id = client
        .send(Command::CreateStationFromMusic { music_id: genre_id })
        .unwrap();
    expect_ok(&mut client, id);
    let state = client
        .wait_state(TIMEOUT, |state| state.stations.len() == 4)
        .expect("state after genre station");
    assert!(
        state
            .stations
            .iter()
            .any(|station| station.name == "Classic Rock Radio")
    );

    // Read station info: seeds and feedback.
    client.take_events();
    let id = client
        .send(Command::GetStationInfo {
            station: "mock-rock".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::StationInfo { .. })
    });
    let (artist_seed, song_seed) = match event {
        Event::StationInfo { info } => {
            assert_eq!(info.station_id, "mock-rock");
            assert_eq!(info.artists.len(), 2);
            assert_eq!(info.songs.len(), 1);
            assert_eq!(info.feedback.len(), 2);
            assert_eq!(info.feedback[0].rating, Rating::Love);
            assert_eq!(info.feedback[1].rating, Rating::Ban);
            (
                info.artists[0].seed_id.clone(),
                info.songs[0].seed_id.clone(),
            )
        }
        _ => unreachable!(),
    };
    let id = client
        .send(Command::GetStationInfo {
            station: "no-such-station".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("station not found"));

    // Remove an artist seed and refresh the info.
    client.take_events();
    let id = client
        .send(Command::DeleteSeed {
            station: "mock-rock".to_owned(),
            kind: SeedKind::Artist,
            seed_id: artist_seed,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("Seed removed"));
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::StationInfo { .. })
    });
    match event {
        Event::StationInfo { info } => assert_eq!(info.artists.len(), 1),
        _ => unreachable!(),
    }
    let id = client
        .send(Command::DeleteSeed {
            station: "mock-rock".to_owned(),
            kind: SeedKind::Song,
            seed_id: "no-such-seed".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("seed not found"));

    // Remove the song seed.
    client.take_events();
    let id = client
        .send(Command::DeleteSeed {
            station: "mock-rock".to_owned(),
            kind: SeedKind::Song,
            seed_id: song_seed,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::StationInfo { .. })
    });
    match event {
        Event::StationInfo { info } => assert!(info.songs.is_empty()),
        _ => unreachable!(),
    }

    // Remove feedback.
    client.take_events();
    let id = client
        .send(Command::DeleteFeedback {
            station: "mock-rock".to_owned(),
            feedback_id: "mock-feedback-1".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("Feedback removed"));
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::StationInfo { .. })
    });
    match event {
        Event::StationInfo { info } => assert_eq!(info.feedback.len(), 1),
        _ => unreachable!(),
    }
    let id = client
        .send(Command::DeleteFeedback {
            station: "mock-rock".to_owned(),
            feedback_id: "nope".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("feedback not found"));

    // Station modes: read, change and reject bad input.
    client.take_events();
    let id = client
        .send(Command::GetStationModes {
            station: "mock-rock".to_owned(),
        })
        .unwrap();
    expect_ok(&mut client, id);
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::StationModes { .. })
    });
    match event {
        Event::StationModes { station, modes } => {
            assert_eq!(station, "mock-rock");
            assert_eq!(modes.len(), 3);
            assert!(modes[0].active);
            assert!(!modes[1].active);
        }
        _ => unreachable!(),
    }
    client.take_events();
    let id = client
        .send(Command::SetStationMode {
            station: "mock-rock".to_owned(),
            mode_id: 1,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(reply.ok);
    assert_eq!(reply.message.as_deref(), Some("Station mode set"));
    let event = wait_event(&mut client, |event| {
        matches!(event, Event::StationModes { .. })
    });
    match event {
        Event::StationModes { modes, .. } => {
            assert!(!modes[0].active);
            assert!(modes[1].active);
        }
        _ => unreachable!(),
    }
    let id = client
        .send(Command::SetStationMode {
            station: "mock-rock".to_owned(),
            mode_id: 99,
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error.as_deref(), Some("unknown station mode"));
    let id = client
        .send(Command::GetStationModes {
            station: "mock-mix".to_owned(),
        })
        .unwrap();
    let reply = client.wait_reply(id, TIMEOUT).unwrap();
    assert!(!reply.ok);
    assert_eq!(
        reply.error.as_deref(),
        Some("station mode is not available for QuickMix")
    );

    client.shutdown(TIMEOUT).expect("shutdown");
}
