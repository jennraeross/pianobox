//! Decode-compare: test pure-Rust audio decoders on audio files.
//!
//! Decodes a file with candidate Rust crates, prints what it found, writes a
//! WAV if asked, and compares the PCM with FFmpeg's decoder.

use std::env;
use std::f32::consts::PI;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const USAGE: &str = "\
usage:
  decode-compare <file> [--decoder auto|syom|fdk] [--save-wav <out.wav>] [--no-compare]
  decode-compare --make-samples <dir>

  Decodes <file> (.mp3, .m4a, .mp4, .aac) with pure-Rust crates.
  When ffmpeg is on PATH, it also decodes the file with ffmpeg and
  prints how close the Rust output is to the ffmpeg output.

  --decoder auto   syom for .m4a/.aac, plus fdk for ADTS .aac (default)
  --decoder syom   only syom
  --decoder fdk    only fdk-aac-rs (ADTS .aac files only)
  --save-wav       write the decoded audio as a 16-bit WAV file
  --no-compare     skip the ffmpeg comparison
  --make-samples   make test files (HE-AAC v1/v2, AAC-LC, MP3) in <dir>
";

enum Kind {
    Mp3,
    Aac,
}

struct Pcm {
    format: String,
    decoder: String,
    sample_rate: u32,
    channels: usize,
    samples: Vec<f32>, // interleaved
    notes: Vec<String>,
}

struct Compare {
    offset_frames: isize,
    ref_frames: usize,
    our_frames: usize,
    diff_db: f64,
    max_diff: f32,
    correlation: f64,
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--make-samples") {
        let Some(dir) = args.get(pos + 1) else {
            eprintln!("--make-samples needs a directory\n{USAGE}");
            std::process::exit(2);
        };
        if let Err(e) = make_samples(Path::new(dir)) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let mut file: Option<PathBuf> = None;
    let mut decoder = String::from("auto");
    let mut save_wav: Option<PathBuf> = None;
    let mut compare = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--decoder" => {
                i += 1;
                decoder = args.get(i).cloned().unwrap_or_default();
            }
            "--save-wav" => {
                i += 1;
                save_wav = args.get(i).map(PathBuf::from);
            }
            "--no-compare" => compare = false,
            a if a.starts_with('-') => {
                eprintln!("unknown option: {a}\n{USAGE}");
                std::process::exit(2);
            }
            a => file = Some(PathBuf::from(a)),
        }
        i += 1;
    }

    let Some(file) = file else {
        eprintln!("missing file\n{USAGE}");
        std::process::exit(2);
    };
    if let Err(e) = run_file(&file, &decoder, save_wav.as_deref(), compare) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run_file(
    path: &Path,
    decoder: &str,
    save_wav: Option<&Path>,
    compare: bool,
) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} is a directory", path.display()));
    }

    match detect(path)? {
        Kind::Mp3 => {
            let t0 = Instant::now();
            let pcm = decode_mp3(path)?;
            report(path, meta.len(), &pcm, t0.elapsed(), save_wav, compare)?;
        }
        Kind::Aac => {
            let mut which: Vec<&str> = Vec::new();
            match decoder {
                "auto" => {
                    which.push("syom");
                    if is_adts(path)? {
                        which.push("fdk");
                    }
                }
                "syom" => which.push("syom"),
                "fdk" => which.push("fdk"),
                other => {
                    return Err(format!(
                        "unknown decoder {other}; use auto, syom or fdk"
                    ))
                }
            }
            for (idx, d) in which.iter().enumerate() {
                let t0 = Instant::now();
                let pcm = match *d {
                    "syom" => decode_aac_syom(path)?,
                    "fdk" => decode_aac_fdk(path)?,
                    _ => unreachable!(),
                };
                let wav = save_wav.map(|p| {
                    if idx == 0 {
                        p.to_path_buf()
                    } else {
                        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("out");
                        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("wav");
                        p.with_file_name(format!("{stem}-{d}.{ext}"))
                    }
                });
                report(path, meta.len(), &pcm, t0.elapsed(), wav.as_deref(), compare)?;
            }
        }
    }
    Ok(())
}

fn detect(path: &Path) -> Result<Kind, String> {
    let mut f = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut head = [0u8; 16];
    let n = f.read(&mut head).map_err(|e| format!("read {}: {e}", path.display()))?;
    if n < 8 {
        return Err(format!("{}: file is too small", path.display()));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "mp3" {
        return Ok(Kind::Mp3);
    }
    if matches!(ext.as_str(), "m4a" | "mp4" | "aac" | "adts") {
        return Ok(Kind::Aac);
    }
    if &head[4..8] == b"ftyp" {
        return Ok(Kind::Aac);
    }
    if head.starts_with(b"ID3") {
        return Ok(Kind::Mp3);
    }
    if head[0] == 0xFF && (head[1] & 0xF6) == 0xF0 {
        return Ok(Kind::Aac);
    }
    if head[0] == 0xFF && (head[1] & 0xE0) == 0xE0 {
        return Ok(Kind::Mp3);
    }
    Err(
        "could not tell the format from the extension or the first bytes; rename the file with .mp3, .m4a or .aac"
            .into(),
    )
}

fn is_adts(path: &Path) -> Result<bool, String> {
    let mut f = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut b = [0u8; 2];
    if f.read_exact(&mut b).is_err() {
        return Ok(false);
    }
    Ok(b[0] == 0xFF && (b[1] & 0xF6) == 0xF0)
}

fn decode_mp3(path: &Path) -> Result<Pcm, String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let file = fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut reader = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("symphonia probe: {e}"))?;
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
        .map_err(|e| format!("symphonia decoder: {e}"))?;

    let mut samples: Vec<f32> = Vec::new();
    let mut tmp: Vec<f32> = Vec::new();
    let mut sample_rate = 0u32;
    let mut channels = 0usize;
    let mut errors = 0usize;

    loop {
        let packet = match reader.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(e) => return Err(format!("symphonia read: {e}")),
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

    if sample_rate == 0 || samples.is_empty() || channels == 0 {
        return Err("no audio decoded".into());
    }
    let mut notes = Vec::new();
    if errors > 0 {
        notes.push(format!("{errors} packet(s) skipped on decode error"));
    }
    Ok(Pcm {
        format: "MP3".into(),
        decoder: "symphonia 0.6 (mp3)".into(),
        sample_rate,
        channels,
        samples,
        notes,
    })
}

fn decode_aac_syom(path: &Path) -> Result<Pcm, String> {
    let data = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let audio = syom::decode_with(&data, &syom::DecodeOptions::audio())
        .map_err(|e| format!("syom decode: {e:?}"))?;
    let channels = audio.channels.len();
    let frames = audio.channels.iter().map(|c| c.len()).min().unwrap_or(0);
    if channels == 0 || frames == 0 || audio.sample_rate == 0 {
        return Err("syom decoded no audio".into());
    }
    let mut samples = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        for ch in &audio.channels {
            samples.push(ch[i]);
        }
    }
    Ok(Pcm {
        format: "AAC".into(),
        decoder: "syom 0.10".into(),
        sample_rate: audio.sample_rate,
        channels,
        samples,
        notes: Vec::new(),
    })
}

fn decode_aac_fdk(path: &Path) -> Result<Pcm, String> {
    use fdk_aac_rs::decoder::{DecodeFlags, Decoder, DecoderError, Transport};

    let data = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if !is_adts(path)? {
        return Err(
            "the fdk decoder option only reads ADTS (.aac) files; use --decoder syom for .m4a"
                .into(),
        );
    }
    let mut dec = Decoder::new(Transport::Adts).map_err(|e| format!("fdk open: {e:?}"))?;
    let mut pcm = vec![0i16; 8 * 2048];
    let mut samples: Vec<f32> = Vec::new();
    let mut input: &[u8] = &data;
    let mut frames = 0usize;

    while !input.is_empty() {
        let consumed = dec.fill(input).map_err(|e| format!("fdk fill: {e:?}"))?;
        if consumed == 0 {
            return Err("fdk made no progress on the input".into());
        }
        input = &input[consumed..];
        loop {
            match dec.decode_frame(&mut pcm, DecodeFlags::empty()) {
                Ok(frame) => {
                    samples.extend(frame.samples().iter().map(|&s| s as f32 / 32768.0));
                    frames += 1;
                }
                Err(DecoderError::NotEnoughBits) => break,
                Err(e) => return Err(format!("fdk decode: {e:?}")),
            }
        }
    }
    loop {
        match dec.decode_frame(&mut pcm, DecodeFlags::empty()) {
            Ok(frame) => {
                samples.extend(frame.samples().iter().map(|&s| s as f32 / 32768.0));
                frames += 1;
            }
            Err(DecoderError::NotEnoughBits) if dec.pending_frames() == 0 => break,
            Err(DecoderError::NotEnoughBits) => {}
            Err(e) => return Err(format!("fdk flush: {e:?}")),
        }
    }

    let info = dec.stream_info();
    let sample_rate = info.sample_rate() as u32;
    let channels = info.num_channels() as usize;
    if frames == 0 || sample_rate == 0 || channels == 0 {
        return Err("fdk decoded no audio".into());
    }
    Ok(Pcm {
        format: "AAC".into(),
        decoder: "fdk-aac-rs 0.1 (fdk-aac 2.0.3 port)".into(),
        sample_rate,
        channels,
        samples,
        notes: Vec::new(),
    })
}

fn report(
    path: &Path,
    file_len: u64,
    pcm: &Pcm,
    elapsed: Duration,
    save_wav: Option<&Path>,
    compare: bool,
) -> Result<(), String> {
    let ch = pcm.channels.max(1);
    let frames = pcm.samples.len() / ch;
    let secs = frames as f64 / pcm.sample_rate as f64;
    let peak = pcm.samples.iter().fold(0f32, |m, &s| m.max(s.abs()));
    let rms = (pcm
        .samples
        .iter()
        .map(|&s| (s as f64) * (s as f64))
        .sum::<f64>()
        / pcm.samples.len().max(1) as f64)
        .sqrt();
    let db = |v: f64| if v > 0.0 { 20.0 * v.log10() } else { f64::NEG_INFINITY };

    println!();
    println!("file: {} ({:.1} KB)", path.display(), file_len as f64 / 1024.0);
    println!("decoder: {}", pcm.decoder);
    println!(
        "  format: {}, {} Hz, {} channel(s), {:.2} s ({} frames)",
        pcm.format, pcm.sample_rate, pcm.channels, secs, frames
    );
    println!(
        "  peak: {:.3} ({:.1} dBFS), rms: {:.3} ({:.1} dBFS)",
        peak,
        db(peak as f64),
        rms,
        db(rms)
    );
    let elapsed_s = elapsed.as_secs_f64();
    println!(
        "  decode time: {:.0} ms ({:.0}x realtime)",
        elapsed_s * 1000.0,
        if elapsed_s > 0.0 { secs / elapsed_s } else { 0.0 }
    );
    for n in &pcm.notes {
        println!("  note: {n}");
    }
    if let Some(w) = save_wav {
        write_wav(w, pcm.sample_rate, pcm.channels, &pcm.samples)?;
        println!("  wav: {}", w.display());
    }
    if compare {
        match compare_with_ffmpeg(path, pcm)? {
            None => println!("  vs ffmpeg: skipped (ffmpeg not found on PATH)"),
            Some(c) => {
                let verdict = if c.max_diff <= 2e-4 || c.diff_db <= -100.0 {
                    "effectively identical (rounding differences only)"
                } else if c.diff_db <= -50.0 {
                    "very close to ffmpeg (normal for a different decoder)"
                } else if c.diff_db <= -30.0 {
                    "close to ffmpeg"
                } else {
                    "differs from ffmpeg - listen to the WAV"
                };
                println!(
                    "  vs ffmpeg: {} vs {} frames (diff {}), aligned at offset {} frames",
                    c.our_frames,
                    c.ref_frames,
                    c.our_frames as isize - c.ref_frames as isize,
                    c.offset_frames
                );
                println!(
                    "    RMS difference: {:.1} dB below the signal, max difference: {:.4}, correlation: {:.6}",
                    c.diff_db, c.max_diff, c.correlation
                );
                println!("    verdict: {verdict}");
            }
        }
    }
    Ok(())
}

fn compare_with_ffmpeg(path: &Path, pcm: &Pcm) -> Result<Option<Compare>, String> {
    let ff = match ffmpeg_pcm(path, pcm.sample_rate, pcm.channels) {
        Ok(v) => v,
        Err(FfmpegError::Missing) => return Ok(None),
        Err(FfmpegError::Failed(e)) => return Err(e),
    };
    let ch = pcm.channels;
    let rf = ff.len() / ch;
    let of = pcm.samples.len() / ch;
    if rf == 0 || of == 0 {
        return Err("empty decode while comparing".into());
    }

    // Find the frame offset of our decode relative to ffmpeg (priming/trim can differ).
    // Use a 1 second window: a short window can lock onto the wrong period of a tone.
    let skip = (pcm.sample_rate as usize / 5).min(rf / 4);
    let win = (pcm.sample_rate as usize)
        .max(512)
        .min(rf.saturating_sub(skip));
    let mut best = 0isize;
    let mut best_mse = f64::INFINITY;
    let mut off = -8192isize;
    while off <= 8192 {
        if let Some(m) = mse_window(&ff, &pcm.samples, ch, skip, win, off) {
            if m < best_mse {
                best_mse = m;
                best = off;
            }
        }
        off += 16;
    }
    for off in (best - 16)..=(best + 16) {
        if let Some(m) = mse_window(&ff, &pcm.samples, ch, skip, win, off) {
            if m < best_mse {
                best_mse = m;
                best = off;
            }
        }
    }

    let start = if best < 0 { (-best) as usize } else { 0 };
    let end_ref = {
        let a = rf as isize;
        let b = of as isize - best;
        let e = a.min(b);
        if e <= 0 {
            0
        } else {
            e as usize
        }
    };
    if start >= end_ref {
        return Err("the two decodes do not overlap".into());
    }

    let mut sum_d2 = 0f64;
    let mut sum_a2 = 0f64;
    let mut sum_b2 = 0f64;
    let mut sum_ab = 0f64;
    let mut max_diff = 0f32;
    let mut n = 0usize;
    for r in start..end_ref {
        let o = (r as isize + best) as usize;
        for c in 0..ch {
            let a = ff[r * ch + c];
            let b = pcm.samples[o * ch + c];
            let d = a - b;
            sum_d2 += (d as f64) * (d as f64);
            sum_a2 += (a as f64) * (a as f64);
            sum_b2 += (b as f64) * (b as f64);
            sum_ab += (a as f64) * (b as f64);
            max_diff = max_diff.max(d.abs());
            n += 1;
        }
    }
    let rms_ref = (sum_a2 / n as f64).sqrt();
    let rms_diff = (sum_d2 / n as f64).sqrt();
    let diff_db = if rms_ref > 0.0 {
        20.0 * (rms_diff / rms_ref).log10()
    } else if rms_diff == 0.0 {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    let correlation = if sum_a2 > 0.0 && sum_b2 > 0.0 {
        sum_ab / (sum_a2 * sum_b2).sqrt()
    } else {
        0.0
    };

    Ok(Some(Compare {
        offset_frames: best,
        ref_frames: rf,
        our_frames: of,
        diff_db,
        max_diff,
        correlation,
    }))
}

/// Mean square error between ffmpeg (ref) frames at `skip` and our frames at `skip + offset`.
fn mse_window(
    reference: &[f32],
    ours: &[f32],
    channels: usize,
    skip: usize,
    len: usize,
    offset: isize,
) -> Option<f64> {
    let rf = reference.len() / channels;
    let of = ours.len() / channels;
    let mut sum = 0f64;
    let mut n = 0usize;
    for k in 0..len {
        let r = skip + k;
        let o = r as isize + offset;
        if r >= rf || o < 0 || o as usize >= of {
            continue;
        }
        let o = o as usize;
        for c in 0..channels {
            let d = (reference[r * channels + c] - ours[o * channels + c]) as f64;
            sum += d * d;
            n += 1;
        }
    }
    if n == 0 {
        None
    } else {
        Some(sum / n as f64)
    }
}

enum FfmpegError {
    Missing,
    Failed(String),
}

fn ffmpeg_pcm(path: &Path, rate: u32, channels: usize) -> Result<Vec<f32>, FfmpegError> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-f",
            "f32le",
            "-acodec",
            "pcm_f32le",
            "-ac",
            &channels.to_string(),
            "-ar",
            &rate.to_string(),
            "-",
        ])
        .output()
        .map_err(|_| FfmpegError::Missing)?;
    if !out.status.success() {
        return Err(FfmpegError::Failed(format!(
            "ffmpeg failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let bytes = out.stdout;
    let mut v = Vec::with_capacity(bytes.len() / 4);
    for chunk in bytes.chunks_exact(4) {
        v.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(v)
}

fn write_wav(path: &Path, rate: u32, channels: usize, samples: &[f32]) -> Result<(), String> {
    let data_len = samples.len() * 2;
    let mut f = fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let write = |f: &mut fs::File, bytes: &[u8]| -> Result<(), String> {
        f.write_all(bytes).map_err(|e| format!("write {}: {e}", path.display()))
    };
    write(&mut f, b"RIFF")?;
    write(&mut f, &((36 + data_len) as u32).to_le_bytes())?;
    write(&mut f, b"WAVEfmt ")?;
    write(&mut f, &16u32.to_le_bytes())?;
    write(&mut f, &1u16.to_le_bytes())?;
    write(&mut f, &(channels as u16).to_le_bytes())?;
    write(&mut f, &rate.to_le_bytes())?;
    write(&mut f, &(rate * channels as u32 * 2).to_le_bytes())?;
    write(&mut f, &((channels as u16) * 2).to_le_bytes())?;
    write(&mut f, &16u16.to_le_bytes())?;
    write(&mut f, b"data")?;
    write(&mut f, &(data_len as u32).to_le_bytes())?;
    let mut buf = Vec::with_capacity(data_len);
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        buf.extend_from_slice(&v.to_le_bytes());
    }
    write(&mut f, &buf)?;
    Ok(())
}

fn make_samples(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let rate = 44_100u32;
    let secs = 8u32;
    let total = (rate * secs) as usize;
    let mut left = Vec::with_capacity(total);
    let mut right = Vec::with_capacity(total);
    for i in 0..total {
        let t = i as f32 / rate as f32;
        let p = t / secs as f32;
        let l = 0.22 * (2.0 * PI * 220.0 * t).sin()
            + 0.18 * (2.0 * PI * (440.0 + 330.0 * p) * t).sin()
            + 0.12 * (2.0 * PI * 880.0 * t).sin() * (2.0 * PI * 2.0 * t).sin()
            + 0.08 * (2.0 * PI * 1320.0 * t).sin() * p;
        let r = 0.22 * (2.0 * PI * 330.0 * t).sin()
            + 0.18 * (2.0 * PI * (660.0 - 220.0 * p) * t).sin()
            + 0.12 * (2.0 * PI * 990.0 * t).sin() * (2.0 * PI * 2.5 * t).sin()
            + 0.08 * (2.0 * PI * 1100.0 * t).sin() * (1.0 - p);
        left.push(l.clamp(-0.99, 0.99));
        right.push(r.clamp(-0.99, 0.99));
    }
    let source = dir.join("source.wav");
    let mut interleaved = Vec::with_capacity(total * 2);
    for i in 0..total {
        interleaved.push(left[i]);
        interleaved.push(right[i]);
    }
    write_wav(&source, rate, 2, &interleaved)?;

    let enc = |opts: &syom::EncodeOptions, name: &str| -> Result<(), String> {
        let bytes = syom::encode_with(&[&left, &right], rate, opts)
            .map_err(|e| format!("syom encode {name}: {e:?}"))?;
        fs::write(dir.join(name), bytes).map_err(|e| format!("write {name}: {e}"))
    };
    enc(
        &syom::EncodeOptions::adts().with_bitrate_bps(48_000).with_he(true),
        "he-aac-v1-48k.aac",
    )?;
    enc(
        &syom::EncodeOptions::m4a().with_bitrate_bps(48_000).with_he(true),
        "he-aac-v1-48k.m4a",
    )?;
    enc(
        &syom::EncodeOptions::adts().with_bitrate_bps(32_000).with_he_v2(true),
        "he-aac-v2-32k.aac",
    )?;
    enc(
        &syom::EncodeOptions::m4a().with_bitrate_bps(32_000).with_he_v2(true),
        "he-aac-v2-32k.m4a",
    )?;

    let ff = |name: &str, extra: &[&str]| -> Result<(), String> {
        let status = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-i"])
            .arg(&source)
            .args(extra)
            .arg(dir.join(name))
            .status();
        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("ffmpeg failed for {name} ({s})")),
            Err(e) => Err(format!("could not run ffmpeg: {e}")),
        }
    };
    ff("aac-lc-96k.m4a", &["-c:a", "aac", "-b:a", "96k"])?;
    ff("aac-lc-96k.aac", &["-c:a", "aac", "-b:a", "96k", "-f", "adts"])?;
    ff("mp3-128k.mp3", &["-c:a", "libmp3lame", "-b:a", "128k"])?;
    ff("mp3-192k.mp3", &["-c:a", "libmp3lame", "-b:a", "192k"])?;

    println!("wrote test samples to {}", dir.display());
    Ok(())
}
