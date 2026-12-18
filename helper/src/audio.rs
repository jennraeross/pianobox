//! Audio pipeline: fetch the stream, decode AAC/MP3 to PCM, apply gain, and
//! play it through `cpal`.
//!
//! A song is downloaded and decoded in a worker thread before playback
//! starts, so pause, resume and track end need no network reconnect.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

const MAX_STREAM_BYTES: u64 = 64 * 1024 * 1024;

/// Decoded PCM: interleaved `f32` samples at the stream's own rate.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

/// Events sent by the audio worker to the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    Started,
    Finished,
    /// Stream fetch or decode failed. The session counts these and keeps the
    /// station until `max_retry` failures in a row.
    Error(String),
    /// Audio output failed. The session stops the station at once.
    Fatal(String),
}

/// Volume factor matching C's `pow(10, (volume + gain * gainMul) / 20)`.
pub fn volume_gain(volume_db: i64, file_gain: f32, gain_mul: f32) -> f32 {
    let db = volume_db as f32 + file_gain * gain_mul;
    10f32.powf(db / 20.0)
}

/// Download an audio stream into memory.
pub fn fetch_stream(url: &str, timeout_secs: u32) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs.max(1) as u64)))
        .http_status_as_error(true)
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("fetch failed: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(MAX_STREAM_BYTES)
        .read_to_vec()
        .map_err(|e| format!("read stream failed: {e}"))
}

/// Detect the container from the first bytes and decode it.
pub fn decode(data: &[u8]) -> Result<DecodedAudio, String> {
    if data.len() < 8 {
        return Err("stream is too small".into());
    }
    let is_mp4 = &data[4..8] == b"ftyp";
    let is_id3 = data.starts_with(b"ID3");
    let is_adts = data[0] == 0xFF && (data[1] & 0xF6) == 0xF0;
    let is_mp3_sync = data[0] == 0xFF && (data[1] & 0xE0) == 0xE0;

    if is_mp4 || is_adts {
        decode_aac(data)
    } else if is_id3 || is_mp3_sync {
        decode_mp3(data)
    } else {
        Err("unknown audio format".into())
    }
}

fn decode_aac(data: &[u8]) -> Result<DecodedAudio, String> {
    let audio = syom::decode_with(data, &syom::DecodeOptions::audio())
        .map_err(|e| format!("AAC decode failed: {e:?}"))?;
    let channels = audio.channels.len();
    let frames = audio.channels.iter().map(|c| c.len()).min().unwrap_or(0);
    if channels == 0 || frames == 0 || audio.sample_rate == 0 {
        return Err("AAC decode produced no audio".into());
    }
    let mut samples = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        for ch in &audio.channels {
            samples.push(ch[i]);
        }
    }
    Ok(DecodedAudio {
        sample_rate: audio.sample_rate,
        channels: channels as u16,
        samples,
    })
}

fn decode_mp3(data: &[u8]) -> Result<DecodedAudio, String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let source = Cursor::new(data.to_vec());
    let mss = MediaSourceStream::new(Box::new(source), Default::default());
    let mut reader = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("MP3 probe failed: {e}"))?;
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or_else(|| "no audio track found".to_string())?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| "no audio codec parameters found".to_string())?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| format!("MP3 decoder failed: {e}"))?;

    let mut samples: Vec<f32> = Vec::new();
    let mut tmp: Vec<f32> = Vec::new();
    let mut sample_rate = 0u32;
    let mut channels = 0usize;
    let mut errors = 0usize;

    loop {
        let packet = match reader.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(e) => return Err(format!("MP3 read failed: {e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                if sample_rate == 0 {
                    sample_rate = decoded.spec().rate();
                    channels = decoded.spec().channels().count();
                }
                tmp.clear();
                decoded.copy_to_vec_interleaved::<f32>(&mut tmp);
                samples.extend_from_slice(&tmp);
            }
            Err(_) => errors += 1,
        }
    }

    if sample_rate == 0 || channels == 0 || samples.is_empty() {
        return Err("MP3 decode produced no audio".into());
    }
    if errors > 0 {
        eprintln!("pianobar helper: MP3 skipped {errors} bad packet(s)");
    }
    Ok(DecodedAudio {
        sample_rate,
        channels: channels as u16,
        samples,
    })
}

/// Convert channel count. Supports the common mono/stereo cases and maps
/// other layouts by repeating or averaging source channels.
fn convert_channels(audio: &DecodedAudio, out_channels: u16) -> Vec<f32> {
    let src_ch = audio.channels.max(1) as usize;
    let dst_ch = out_channels.max(1) as usize;
    if src_ch == dst_ch {
        return audio.samples.clone();
    }
    let frames = audio.samples.len() / src_ch;
    let mut out = Vec::with_capacity(frames * dst_ch);
    for f in 0..frames {
        let base = f * src_ch;
        for c in 0..dst_ch {
            let v = if src_ch == 1 {
                audio.samples[base]
            } else if dst_ch == 1 {
                let sum: f32 = (0..src_ch).map(|s| audio.samples[base + s]).sum();
                sum / src_ch as f32
            } else if c < src_ch {
                audio.samples[base + c]
            } else {
                // Extra output channels take the first source channel (or
                // silence for layouts wider than the source).
                0.0
            };
            out.push(v);
        }
    }
    out
}

/// Resample with `rubato` when the device rate differs from the stream rate.
fn resample(
    samples: Vec<f32>,
    channels: usize,
    rate_in: u32,
    rate_out: u32,
) -> Result<Vec<f32>, String> {
    if rate_in == rate_out || samples.is_empty() {
        return Ok(samples);
    }
    use rubato::audioadapter_buffers::owned::InterleavedOwned;
    use rubato::{Fft, FixedSync, Resampler};

    let frames = samples.len() / channels;
    let input = InterleavedOwned::new_from(samples, channels, frames)
        .map_err(|e| format!("resampler input: {e}"))?;
    let mut rs = Fft::<f32>::new(
        rate_in as usize,
        rate_out as usize,
        1024,
        channels,
        FixedSync::Input,
    )
    .map_err(|e| format!("resampler init: {e}"))?;
    let out = rs
        .process_all(&input, frames, None)
        .map_err(|e| format!("resample failed: {e}"))?;
    Ok(out.take_data())
}

/// A running stream and its shared controls.
pub struct AudioPlayer {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    gain: Arc<AtomicU32>,
    events: Receiver<PlayerEvent>,
}

impl AudioPlayer {
    /// Start a worker thread that fetches, decodes and plays `url`.
    pub fn start(
        url: String,
        volume_db: i64,
        file_gain: f32,
        gain_mul: f32,
        timeout_secs: u32,
        preferred_rate: Option<u32>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let gain = Arc::new(AtomicU32::new(volume_gain(volume_db, file_gain, gain_mul).to_bits()));
        let (tx, rx) = mpsc::channel();

        let stop_thread = stop.clone();
        let paused_thread = paused.clone();
        let gain_thread = gain.clone();
        thread::spawn(move || {
            worker(
                url,
                timeout_secs,
                preferred_rate,
                stop_thread,
                paused_thread,
                gain_thread,
                tx,
            );
        });

        Self {
            stop,
            paused,
            gain,
            events: rx,
        }
    }

    pub fn try_recv(&self) -> Option<PlayerEvent> {
        match self.events.try_recv() {
            Ok(ev) => Some(ev),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn set_gain(&self, gain: f32) {
        self.gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn worker(
    url: String,
    timeout_secs: u32,
    preferred_rate: Option<u32>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    gain: Arc<AtomicU32>,
    tx: mpsc::Sender<PlayerEvent>,
) {
    if url.is_empty() {
        let _ = tx.send(PlayerEvent::Error("missing audio url".into()));
        return;
    }
    let bytes = match fetch_stream(&url, timeout_secs) {
        Ok(b) => b,
        Err(e) => {
            let _ = tx.send(PlayerEvent::Error(e));
            return;
        }
    };
    if stop.load(Ordering::Relaxed) {
        return;
    }
    let audio = match decode(&bytes) {
        Ok(a) => a,
        Err(e) => {
            let _ = tx.send(PlayerEvent::Error(e));
            return;
        }
    };
    if stop.load(Ordering::Relaxed) {
        return;
    }

    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        let _ = tx.send(PlayerEvent::Fatal("no audio output device".into()));
        return;
    };
    let default_cfg = match device.default_output_config() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(PlayerEvent::Fatal(format!("audio output config: {e}")));
            return;
        }
    };
    let wanted_rate = preferred_rate.unwrap_or(audio.sample_rate);
    let cfg = choose_output_config(&device, &default_cfg, audio.channels, wanted_rate);
    let config: StreamConfig = cfg.config();
    let out_channels = config.channels;
    let out_rate = config.sample_rate;
    let sample_format = cfg.sample_format();

    // Convert channel layout first, then resample to the device rate.
    let channel_data = convert_channels(&audio, out_channels);
    let out_channels_usize = out_channels.max(1) as usize;
    let samples = match resample(channel_data, out_channels_usize, audio.sample_rate, out_rate) {
        Ok(s) => s,
        Err(e) => {
            let _ = tx.send(PlayerEvent::Error(e));
            return;
        }
    };
    if samples.is_empty() {
        let _ = tx.send(PlayerEvent::Error("decoded audio is empty".into()));
        return;
    }

    let finished = Arc::new(AtomicBool::new(false));
    let stream_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let stream = match sample_format {
        SampleFormat::F32 => build_stream::<f32>(
            &device,
            config,
            samples,
            gain,
            paused,
            finished.clone(),
            stream_error.clone(),
        ),
        SampleFormat::F64 => build_stream::<f64>(
            &device,
            config,
            samples,
            gain,
            paused,
            finished.clone(),
            stream_error.clone(),
        ),
        SampleFormat::I16 => build_stream::<i16>(
            &device,
            config,
            samples,
            gain,
            paused,
            finished.clone(),
            stream_error.clone(),
        ),
        SampleFormat::U16 => build_stream::<u16>(
            &device,
            config,
            samples,
            gain,
            paused,
            finished.clone(),
            stream_error.clone(),
        ),
        SampleFormat::I32 => build_stream::<i32>(
            &device,
            config,
            samples,
            gain,
            paused,
            finished.clone(),
            stream_error.clone(),
        ),
        SampleFormat::I8 => build_stream::<i8>(
            &device,
            config,
            samples,
            gain,
            paused,
            finished.clone(),
            stream_error.clone(),
        ),
        SampleFormat::U8 => build_stream::<u8>(
            &device,
            config,
            samples,
            gain,
            paused,
            finished.clone(),
            stream_error.clone(),
        ),
        other => {
            let _ = tx.send(PlayerEvent::Fatal(format!(
                "unsupported output sample format: {other:?}"
            )));
            return;
        }
    };
    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            let _ = tx.send(PlayerEvent::Fatal(e));
            return;
        }
    };
    if let Err(e) = stream.play() {
        let _ = tx.send(PlayerEvent::Fatal(format!("start audio playback: {e}")));
        return;
    }
    let _ = tx.send(PlayerEvent::Started);

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Some(err) = stream_error.lock().ok().and_then(|g| g.clone()) {
            let _ = tx.send(PlayerEvent::Fatal(err));
            break;
        }
        if finished.load(Ordering::Relaxed) {
            let _ = tx.send(PlayerEvent::Finished);
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    drop(stream);
}

fn choose_output_config(
    device: &cpal::Device,
    default_cfg: &cpal::SupportedStreamConfig,
    source_channels: u16,
    source_rate: u32,
) -> cpal::SupportedStreamConfig {
    let ranges = match device.supported_output_configs() {
        Ok(r) => r,
        Err(_) => return *default_cfg,
    };
    let mut best: Option<(u8, cpal::SupportedStreamConfig)> = None;
    for range in ranges {
        if !range.contains_rate(source_rate) {
            continue;
        }
        let channels = range.channels();
        let channel_rank = if channels == source_channels {
            2
        } else if channels == 1 || channels == 2 {
            1
        } else {
            0
        };
        if channel_rank == 0 {
            continue;
        }
        let format_rank = match range.sample_format() {
            SampleFormat::F32 => 4,
            SampleFormat::I16 => 3,
            SampleFormat::U16 => 2,
            SampleFormat::I32 | SampleFormat::I8 | SampleFormat::U8 => 1,
            _ => 0,
        };
        if format_rank == 0 {
            continue;
        }
        let rank = channel_rank * 10 + format_rank;
        let cfg = range.with_sample_rate(source_rate);
        if best.as_ref().map(|(r, _)| rank > *r).unwrap_or(true) {
            best = Some((rank, cfg));
        }
    }
    best.map(|(_, c)| c).unwrap_or(*default_cfg)
}

#[allow(clippy::too_many_arguments)]
fn build_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    samples: Vec<f32>,
    gain: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    stream_error: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let total = samples.len();
    let mut pos = 0usize;
    let data_cb = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        let zero = T::from_sample(0.0f32);
        if paused.load(Ordering::Relaxed) {
            for out in data.iter_mut() {
                *out = zero;
            }
            return;
        }
        let g = f32::from_bits(gain.load(Ordering::Relaxed));
        for out in data.iter_mut() {
            if pos < total {
                *out = T::from_sample(samples[pos] * g);
                pos += 1;
            } else {
                *out = zero;
            }
        }
        if pos >= total {
            finished.store(true, Ordering::Relaxed);
        }
    };
    let err_cb = move |err: cpal::Error| {
        if let Ok(mut slot) = stream_error.lock() {
            if slot.is_none() {
                *slot = Some(format!("audio output error: {err}"));
            }
        }
    };
    device
        .build_output_stream(config, data_cb, err_cb, None)
        .map_err(|e| format!("open audio output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn gain_matches_c_formula() {
        assert!((volume_gain(0, 0.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((volume_gain(-6, 0.0, 1.0) - 0.501_187).abs() < 1e-4);
        assert!((volume_gain(5, 0.0, 1.0) - 1.778_279).abs() < 1e-4);
        assert!((volume_gain(0, -6.0, 1.0) - 0.501_187).abs() < 1e-4);
        assert!((volume_gain(0, -6.0, 0.5) - 10f32.powf(-3.0 / 20.0)).abs() < 1e-6);
    }

    #[test]
    fn decodes_aac_and_mp3_fixtures() {
        for (name, fmt) in [("sample.m4a", "AAC"), ("sample.mp3", "MP3")] {
            let data = fixture(name);
            let audio = decode(&data).unwrap_or_else(|e| panic!("{name} ({fmt}): {e}"));
            assert!(audio.sample_rate >= 22050, "{name}: rate {}", audio.sample_rate);
            assert!(audio.channels >= 1, "{name}: no channels");
            let ch = audio.channels as usize;
            assert_eq!(audio.samples.len() % ch, 0, "{name}: partial frame");
            let frames = audio.samples.len() / ch;
            let secs = frames as f64 / audio.sample_rate as f64;
            assert!(secs > 3.0, "{name}: decoded only {secs:.2} s");
            let peak = audio.samples.iter().fold(0f32, |m, &s| m.max(s.abs()));
            assert!(peak > 0.05, "{name}: peak {peak}");
            assert!(audio.samples.iter().all(|s| s.is_finite()), "{name}: non-finite sample");
        }
    }

    #[test]
    fn rejects_bad_data() {
        assert!(decode(b"short").is_err());
        assert!(decode(b"12345678abcdefgh").unwrap_err().contains("unknown audio format"));
    }

    #[test]
    fn channel_conversion() {
        let stereo = DecodedAudio {
            sample_rate: 44100,
            channels: 2,
            samples: vec![1.0, -1.0, 0.5, 0.5],
        };
        assert_eq!(convert_channels(&stereo, 2), stereo.samples);
        let mono = convert_channels(&stereo, 1);
        assert_eq!(mono, vec![0.0, 0.5]);
        let up = convert_channels(&stereo, 4);
        assert_eq!(up.len(), 8);
        assert_eq!(&up[..4], &[1.0, -1.0, 0.0, 0.0]);
    }

    #[test]
    fn player_reports_missing_url() {
        let player = AudioPlayer::start(String::new(), 0, 0.0, 1.0, 2, None);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut got = None;
        while std::time::Instant::now() < deadline {
            if let Some(ev) = player.try_recv() {
                got = Some(ev);
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, Some(PlayerEvent::Error("missing audio url".into())));
    }

    #[test]
    fn resamples_rate() {
        let frames = 4410usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / 44100.0;
            let v = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.2;
            samples.push(v);
            samples.push(v);
        }
        let out = resample(samples, 2, 44100, 48000).unwrap();
        let out_frames = out.len() / 2;
        let expect = 4800usize;
        assert!(out_frames.abs_diff(expect) <= 4, "got {out_frames}, expected about {expect}");
        let peak = out.iter().fold(0f32, |m, &s| m.max(s.abs()));
        assert!((peak - 0.2).abs() < 0.03, "peak {peak}");
    }
}

