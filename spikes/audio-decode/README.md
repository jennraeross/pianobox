# Audio decode spike

A standalone test tool for the "replace FFmpeg with Rust crates" idea.

It decodes audio files with pure-Rust crates, prints what it found, and
compares the result with FFmpeg's decoder. This checks the riskiest part of
the idea (AAC+ / HE-AAC decoding) before any pianobar code changes.

This folder is not part of the app build. Tests and CI ignore it.

## Quick start

From this folder:

```sh
./run.sh
```

That builds the tool, makes small test files in `samples/`, and decodes each
one. You get a report per file and decoder: format, rate, channels, length,
speed, and how close the PCM is to FFmpeg's output.

## What it tests

| Sample | Encoded by | Decoded by |
|---|---|---|
| `he-aac-v1-48k.aac` / `.m4a` | syom (HE-AAC v1, 48 kbps) | syom, and fdk-aac-rs for the ADTS file |
| `he-aac-v2-32k.aac` / `.m4a` | syom (HE-AAC v2, 32 kbps, parametric stereo) | syom, and fdk-aac-rs for the ADTS file |
| `aac-lc-96k.aac` / `.m4a` | FFmpeg (AAC-LC) | syom, and fdk-aac-rs for the ADTS file |
| `mp3-128k.mp3`, `mp3-192k.mp3` | FFmpeg (libmp3lame) | symphonia |

AAC+ is what Pandora sends at low and medium quality (and to free accounts).
MP3 is the high quality stream. So these cover the formats pianobar must
decode.

The crates: `syom` (AAC-LC, HE-AAC v1/v2), `fdk-aac-rs` (Rust port of
fdk-aac 2.0.3), `symphonia` (MP3).

## Try a real Pandora stream

Pianobar gets a stream URL from Pandora when a song starts. You can test a
real stream if you have the URL:

```sh
./try-url.sh '<stream-url>' my-song
```

The script downloads the stream with `curl` and runs the tool on it. The tool
tells the format from the file bytes. It also writes `samples/my-song.wav` so
you can listen.

The tool also accepts any local file:

```sh
cargo run --release -- /path/to/song.m4a --save-wav out.wav
```

Options:

- `--decoder auto|syom|fdk` - pick the decoder. `auto` runs every decoder that fits the file.
- `--save-wav <path>` - write the decoded audio as 16-bit WAV.
- `--no-compare` - skip the FFmpeg comparison (works without FFmpeg).

## What to look for

- **effectively identical (rounding differences only)** - best case.
- **very close to ffmpeg** (difference below -50 dB) - normal. Two different
  decoders rarely give bit-identical PCM.
- **close to ffmpeg** (-50 to -30 dB) - check the WAV by ear.
- **differs from ffmpeg** (above -30 dB) - the Rust decoder has a problem on
  this file. Listen to the WAV and report it.
- **error** - the decoder refused the file or crashed. Report the message.

Always listen to the WAV for HE-AAC. A decoder can be loud and wrong in ways
a number misses (for example, missing high frequencies or swapped channels).

## Limits

- `fdk-aac-rs` reads ADTS only in this tool (not `.m4a`). `syom` reads both.
- A truncated MP4/M4A file may fail if its header is at the end of the file.
  `try-url.sh` waits for the whole download for that reason.
- The comparison aligns the two outputs by frame offset (up to 8192 frames)
  because decoders trim or add priming samples differently. A length
  difference is printed next to the comparison.
- No real Pandora account was available when this was built, so real streams
  are untested here.
