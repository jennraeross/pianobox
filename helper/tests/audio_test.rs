//! Audio fetch and decode tests against the fake Pandora server.

mod support;

use std::fs;
use support::{FakePandora, fixtures_dir};

#[test]
fn fetch_and_decode_fixture_streams() {
    let fake = FakePandora::start();
    let base = format!("http://127.0.0.1:{}/audio/", fake.fixture.audio_port);

    for name in ["sample.m4a", "sample.mp3"] {
        let url = format!("{base}{name}");
        let bytes = pianobox_helper::audio::fetch_stream(&url, 5).unwrap();
        let on_disk = fs::read(fixtures_dir().join("audio").join(name)).unwrap();
        assert_eq!(bytes, on_disk, "{name}: bytes differ from fixture");

        let audio = pianobox_helper::audio::decode(&bytes).unwrap();
        assert!(audio.sample_rate >= 22050, "{name}: rate");
        assert!(audio.channels >= 1, "{name}: channels");
        let frames = audio.samples.len() / audio.channels as usize;
        let secs = frames as f64 / audio.sample_rate as f64;
        assert!(secs > 3.0, "{name}: only {secs:.2} s decoded");
    }

    let missing = format!("{base}missing.m4a");
    let err = pianobox_helper::audio::fetch_stream(&missing, 5).unwrap_err();
    assert!(
        err.contains("fetch failed") || err.contains("404"),
        "unexpected error: {err}"
    );
}
