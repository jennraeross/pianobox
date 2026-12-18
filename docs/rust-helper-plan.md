# Plan: Rust helper to replace the C pianobar helper

Status: draft for review (spike branch).
Related: `spikes/audio-decode/` (decoder test tool), `docs/control-protocol.md`.

## Goal

Replace the patched C `pianobar` helper with a Rust helper. The app stays
the same: it still starts a helper with `--config PATH --control stdio` and
speaks the same JSON-lines protocol (version 1).

Why do this:

- Packages get small. No FFmpeg, libao, libcurl, libgcrypt or json-c
  libraries. The helper becomes one Rust binary, plus ALSA on Linux.
- No libao plugin gap. Audio output goes through `cpal`, which uses
  CoreAudio on macOS and ALSA on Linux directly.
- No GPL/LGPL libraries in the helper.
- One language for the whole project. No C patches, no `build-pianobar.sh`.

Not in scope: changing the app UI, the control protocol (v1 stays frozen),
or adding new Pandora features.

## What the helper must do

The C helper is 8,988 lines after our patches. A Rust helper does not need
the terminal UI. Needed pieces:

| Piece | Source today | Notes |
|---|---|---|
| Pandora client (login, stations, playlist, feedback, search, genres, station info and modes, seeds, account settings) | `libpiano` (2,276 lines) + `ui_act.c` actions | HTTP + JSON + Blowfish (hex, zero padding) |
| Config file parsing | `settings.c` | Must read the keys the app writes: `user`, `password`, `password_command`, `audio_quality`, `volume` |
| Player | `player.c` (629 lines) | Fetch stream, decode AAC+/MP3, volume, output |
| Control protocol | `control.c` (our 1,178-line patch) | Commands, events, state snapshot |
| Session rules | `main.c`, `ui_act.c` | Playlist refill, skip rules, feedback timing, "tired" on early skip, error messages |

Not needed: `terminal.c`, `ui.c`, `ui_readline.c`, `ui_dispatch.c` (the
terminal interface).

## New helper design

New crate: `helper/` (package `pianobox-helper`, binary name `pianobar` so
`main.rs` default lookup and the app need no change).

| Module | Job | Crates |
|---|---|---|
| `main.rs` | Parse args (`--config`, `--control stdio`), start session and control loop | `clap` or hand parsing |
| `config.rs` | Read pianobar config file, run `password_command` | std, `shell-words` |
| `crypto.rs` | Blowfish ECB, zero padding to 8 bytes, hex encode/decode | `blowfish`, `cipher`, `hex` |
| `api/` | Pandora partner auth, request build, response parse, error map, typed models | `ureq` (rustls), `serde`, `serde_json`, `percent-encoding` |
| `client.rs` | One method per Pandora call used by the protocol | |
| `session.rs` | Station and playlist state, current track, history, queue, retries, feedback timing | |
| `audio/` | Fetch stream, demux, decode, gain, resample, output | `syom` (AAC+), `symphonia` (MP3), `rubato` (if resampling is needed), `cpal` |
| `control/` | JSON-lines reader and writer, command dispatch, events, state snapshot | `serde_json` |

Audio pipeline details:

- Fetch the stream with `ureq` (the app already uses it). Pandora audio URLs
  are plain HTTP today; handle HTTPS too.
- Detect the container from bytes: MP4/M4A, ADTS, MP3. Reuse the code from
  `spikes/audio-decode` (`detect`, `decode_*`).
- Decode AAC+ (HE-AAC v1/v2, AAC-LC) with `syom`. Decode MP3 with
  `symphonia`. The spike showed both give the same PCM as FFmpeg on test
  samples.
- Volume: multiply samples by the gain for `volume` dB. Same dB range as
  today (-30 to +5).
- Output: `cpal`. Try the default device at the stream's own rate and
  channel count. If the device wants another format or rate, convert with
  `rubato`.
- Download the song to memory in a worker thread (a song is a few MB). Then
  pause, resume and "song finished" need no network reconnect or seek. Skip
  and next cancel the download and the decoder.

## How we verify it

Four levels, each cheaper than the next:

1. **Pure-function recordings (Rust Anything).** Compile the C `libpiano`
   pieces and record what the original returns for generated and hand-made
   inputs. Port those functions to Rust and gate on the same recordings.
   Good candidates: `crypt.c`, the request signing and encryption in
   `request.c`, `response.c` parsing, settings parsing, error strings.
   Rust Anything is a development check only, not a build dependency.
2. **Control transcripts against a fake Pandora server.** Write a small
   local HTTP server that serves recorded or hand-made Pandora JSON replies.
   Point the C helper at it, run a script of control commands, and save the
   event stream. Run the Rust helper on the same script and compare the JSON
   (same events, same fields, same order where it matters). This replaces a
   real account for most of the protocol.
3. **Audio PCM and device tests.** Keep the spike tool. Add a test that
   decodes a few short streams and compares PCM with the saved FFmpeg
   reference. Manual check on real speakers for both platforms.
4. **Manual real-account checklist.** One pass on macOS and one on Linux:
   login (password and `password_command`), all three qualities, station
   switch, skip, love/ban/tired, explain, bookmark, search, create/rename/
   delete station, QuickMix, genre stations, station info, seeds, modes,
   explicit filter, volume, pause/resume, song end, network drop mid-song,
   quit during a song, clean exit.

## Phases

Each phase ends with something that builds and passes checks. Keep the C
helper as the default until Phase 6.

### Phase 0: Setup and fixtures (about 1 day)

- Merge the decode spike tool to `main` (or keep it on a tools branch).
- Create branch `rust-helper` and crate `helper/` (standalone package, not
  in the app build yet).
- Build the fake Pandora server and control-transcript runner as test
  fixtures.
- Record the C helper's outputs on the fake server for a first scenario
  (login, stations, select station).
- Exit: fixture scripts run against the C helper and save transcripts.

### Phase 1: Pure logic (2-3 days)

- Port `crypto.c` and the pure parts of `request.c` / `response.c` / config
  parsing to Rust modules with tests.
- Record the C behavior with Rust Anything and gate the Rust against it.
- Exit: recordings match; `cargo test` covers crypt, request build, response
  parse and config parse.

### Phase 2: Pandora client (2 days)

- HTTP transport with `ureq`; timeouts and error mapping like libpiano.
- Partner login, user login (Blowfish-encrypted credentials, password and
  `password_command`), and every call the control protocol needs.
- Typed models for songs, stations, station info, modes, genres, search,
  settings.
- Exit: every recorded control command succeeds against the fake server;
  error cases match the C helper's `error` strings.

### Phase 3: Session and control protocol (3-4 days)

- JSON-lines control loop: all commands and events in
  `docs/control-protocol.md`, same `v`, `id`, `ok`, `error`, `message`
  fields and state shape.
- Session rules from `main.c` and `ui_act.c`: playlist refill threshold,
  skip rules, history and queue order, feedback sent at the right time,
  "tired" on early skip, station delete when current, shutdown and
  stdin-close exit.
- Use a silent audio sink for now (no sound needed) to test `progress`,
  track timing and track end.
- Exit: transcript diff against the C helper is clean for all scenarios
  (or every difference is understood and listed).

### Phase 4: Audio player (2-3 days)

- Stream fetch, container detect, decode, gain, output with `cpal`.
- Pause, resume, volume changes, skip/next cancel, track end, error paths,
  no output device (clear error, no hang).
- Exit: PCM test passes; manual listening test on macOS and Linux; control
  transcript shows the same `playback` and `progress` events as the C
  helper.

### Phase 5: Build, package, and clean-system tests (1-2 days)

- Build the Rust helper in both CI jobs. Drop the `brew install ffmpeg@5
  libao` and Linux FFmpeg/libao/libcurl/gcrypt/json-c packages from CI.
- Packaging: macOS app gets no helper dylibs. Linux bundles only
  `libasound.so.2` (or nothing, if we accept "system ALSA"). Keep the
  install script and desktop file.
- Switch `default_helper()` to the new binary; keep the C helper selectable
  with `PIANOBAR_HELPER` for rollback.
- Test the packaged app on a clean macOS account and a clean Ubuntu
  container (no Homebrew, no FFmpeg, no libao).
- Update README, licenses section, and the website if sizes change.
- Exit: release workflow passes; clean-system runs play music; sizes
  recorded.

### Phase 6: Remove the old helper (after a release or two)

- Delete `patches/`, `third_party/pianobar`, `scripts/build-pianobar.sh`,
  and the bundling scripts that are no longer needed.
- Decide on optional cleanup: put the helper in-process as a library in the
  app (one binary, no stdio pipe). Not required for the first cut-over.

## Risks

| Risk | Chance | What we do |
|---|---|---|
| Real Pandora responses differ from the fake server | Medium | Keep the client tolerant; compare libpiano field by field; manual real-account pass in each phase; keep the C helper as fallback |
| HE-AAC streams with unusual features decode wrong | Low-Medium | Spike showed parity on test files; test with real Pandora streams at all qualities; if `syom` fails on a stream, try `fdk-aac-rs` behind a flag |
| Audio device quirks (rates, formats, no device) | Medium | Convert with `rubato`; clear error event; manual Linux and macOS tests |
| Session timing differs (when "tired" is sent, playlist refill, progress ticks) | Medium | Read `ui_act.c`/`main.c` rules and copy them; transcript diffs; manual tests |
| TLS or proxy needs (`control_proxy` in config) | Low | `ureq` proxy support; check whether the app uses proxies; add if needed |
| `rust-anything` C workflow is awkward for our files | Low | It is optional per function; fall back to hand-written golden tests |
| Big-bang regression on cut-over | Low | Control protocol stays v1; `PIANOBAR_HELPER` switches back to C; do not delete the C helper until the new one has shipped and worked |

## Decisions to confirm before we start

1. **Crate layout.** A standalone crate `helper/` first (no app changes),
   or a workspace with a shared protocol crate now? My pick: standalone
   first; share types later only if the protocol changes again.
2. **Binary name.** Keep the helper binary named `pianobar` (zero app
   changes) or rename to `pianobox-helper` (update `main.rs` and scripts)?
   My pick: keep `pianobar` until cut-over, then rename.
3. **Pause/resume and seeking.** Download the whole song to memory and pause
   locally (simple, no reconnects; needs re-fetch only after an error), or
   copy pianobar's model of reconnect and seek? My pick: download to memory.
4. **Terminal UI.** Drop it (the app is the UI). Confirm no one uses the
   helper's terminal mode. My pick: drop.
5. **Stream URL hook.** Add a debug env var to the C helper (on the spike
   branch) to print the stream URL, so you can test real streams with
   `spikes/audio-decode/try-url.sh`. Useful before Phase 4 starts.

## Rough total

About 2 to 3 weeks of careful part-time work, plus manual real-account
passes on macOS and Linux. The payoff: installers around 10-15 MB, no
bundled FFmpeg or libao, and no plugin gap.

## Rollback

- Every phase is on branch `rust-helper`; `main` keeps releasing from the C
  helper until Phase 5 is done.
- At cut-over, `PIANOBAR_HELPER=/path/to/old/pianobar` brings back the old
  helper.
- Deleting the C helper (Phase 6) waits until the Rust helper has passed a
  real-account pass and shipped in a release.
