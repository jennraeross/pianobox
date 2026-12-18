# Plan: Enable a Windows build

Status: implemented in code and CI on branch `windows-build`. The Windows
runner check, clean-system check, and release are not done.

Related: `docs/rust-helper-plan.md`, `.github/workflows/release.yml`,
`README.md`.

## Goal

Build and ship a Windows x86_64 build of Pianobox and the Rust helper. Users
unzip a folder and run `pianobox.exe`. Keep the macOS and Linux builds
unchanged. Keep the control protocol at version 1.

Out of scope for the first build:

- Windows ARM64.
- An MSI or setup installer.
- Code signing.
- New Pandora or UI features.

## Why this looks feasible

- The app uses `eframe`/`egui`, which supports Windows.
- The helper uses Rust crates for network, JSON, decoding and audio. `cpal`
  supports Windows audio devices. No Unix shell, ALSA or CoreAudio code is in
  the playback path.
- The app and helper talk with JSON lines over stdin and stdout. The app starts
  and stops the helper with normal process calls. There are no Unix signals or
  Unix sockets.
- The existing release workflow can build on a `windows-latest` runner.

Windows build support is now in the code and CI. It has not run on a Windows
runner yet. A cross-check on the Mac stopped because the local toolchain has
no Windows headers. The Windows runner has the full Windows build tools.

## What must change

### 1. Build and package

- Add a Windows job to the release matrix:
  - runner: `windows-latest`
  - name: `windows-x86_64`
  - package: `pianobox-<version>-windows-x86_64.zip`
- The shared version and tag-check steps use bash syntax. The default shell on
  Windows runners is PowerShell. Set `shell: bash` on those steps, or rewrite
  them so they work in both shells.
- Skip the Linux ALSA package step on Windows.
- Add a Windows package step:
  1. Create `pianobox-<version>-windows-x86_64`.
  2. Copy `target\release\pianobox.exe` and
     `helper\target\release\pianobar.exe` into it.
  3. Copy `assets\icon.png` and a short `README.txt` with run steps.
  4. Zip the folder with PowerShell `Compress-Archive`.
  5. Upload the zip as a build artifact.
- Run the app and helper tests in the Windows job before packaging.
- Run the workflow by hand early with `workflow_dispatch`. This tests the
  Windows build without making a release.

Check that the TLS C code builds on the Windows runner. `ureq` pulls in
`aws-lc-sys`, which compiles C code. If the runner lacks a build tool, install
it. As a fallback, use the `ring` TLS provider, which the helper tests already
use.

### 2. App paths and files

- **Helper name:** Windows binaries end in `.exe`. In `src/main.rs` and
  `src/bin/probe.rs`, use `std::env::consts::EXE_SUFFIX` for the default helper
  path and the sibling helper path. On Windows the helper is `pianobar.exe`.
  Keep `--helper` and `PIANOBAR_HELPER` as exact path overrides.
- **Config path:** On Windows, the default config path is
  `%APPDATA%\pianobar\config`. Keep `$XDG_CONFIG_HOME` and `$HOME/.config` on
  macOS and Linux. If `APPDATA` is not set, fall back to
  `%USERPROFILE%\.config\pianobar\config`.
- **Config privacy:** Keep file mode `0600` for Unix only. On Windows, store
  the file under the per-user `APPDATA` folder, which already has per-user
  access rules. Do not add a Windows access-control library for the first
  build. State this in the README.
- **`password_command`:** The helper runs it with `sh -c`. On Windows, run it
  with `cmd.exe /C` instead. Keep the same error messages and trim the output.
- **Fonts:** Add Windows system font paths in `src/theme.rs`, such as
  `C:\Windows\Fonts\segoeui.ttf` and `segoeuib.ttf`. Keep the built-in egui
  fonts as the fallback.
- **Window icon:** Set the window icon from `assets/icon.png` at startup. The
  `image` crate is already a dependency. A file icon in Explorer can wait for
  a later build.
- **Console windows:**
  - Hide the app console in release builds with
    `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`.
  - Keep the helper as a console program so it can read pipes and print
    errors from a terminal.
  - In `src/control/client.rs`, start the helper on Windows with the
    `CREATE_NO_WINDOW` process flag (0x0800_0000). This stops a black console
    window from flashing when the app starts the helper.

### 3. Windows media keys

`souvlaki` supports Windows, but its Windows path needs a real window handle
(HWND). On Windows, `MediaControls::new` panics if `hwnd` is `None`.

- Add `souvlaki` for the Windows target in `Cargo.toml`.
- Use `cc.window_handle()` in `PianoboxApp::new` to read the Win32 window
  handle. `eframe` 0.38 provides this through the `raw-window-handle` 0.6
  window-handle trait.
- Do not pass the handle to the worker thread. Create the media controls on the
  UI thread and keep them in `PianoboxApp`.
- Add an app-owned channel for media key events. The app forwards each event to
  the active worker. The app also updates the now-playing display from worker
  events. This keeps media keys correct when the worker restarts after a login
  change.
- On macOS and Linux, keep the current worker-thread path to avoid changing
  code that already works.
- If media keys fail to start, print the note and keep the app open, as it does
  today.

Until this step lands, do not call `MediaControls::new` on Windows with
`hwnd: None`. Return a clear "not enabled on Windows yet" error instead.

### 4. Tests

- Most tests use only Rust and local sockets. One test helper does not:
  `helper/tests/support/mod.rs` runs `mkfifo` to make `audio.fifo`.
  `mkfifo` does not exist on Windows. Transcript tests set
  `PIANOBOX_SILENT_AUDIO=1`, so skip the FIFO and omit `audio_pipe` on Windows.
- Run both test suites in the Windows build job:
  - `cargo test --locked`
  - `cargo test --locked --manifest-path helper/Cargo.toml`
- Add focused tests for the Windows helper path and the Windows config path.
  Pass the environment values into the test functions so the tests do not
  depend on the process environment.

## Phases

### Phase 1: First Windows build and package (about 1 day)

- Add the Windows job, shell fixes, packaging step, and test run.
- Add the helper `.exe` lookup, config path, `password_command` shell, fonts,
  window icon, console flags, and test FIFO skip.
- Add `souvlaki` for Windows, but stop before `MediaControls::new` on Windows.
- Exit: the Windows job passes tests and builds
  `pianobox-<version>-windows-x86_64.zip` with both `.exe` files. The app
  starts and can log in and play without media keys.

### Phase 2: Media keys on Windows (about 1 day)

- Read the Win32 window handle from eframe in `PianoboxApp::new`.
- Start media keys on the UI thread, keep them in the app, and route key
  events to the active worker.
- Keep the fallback path when media keys cannot start.
- Exit: the Windows build passes, and a Windows check shows the media overlay
  and Play/Pause/Next. Previous stays a no-op. If media keys fail, the app
  still plays music.

### Phase 3: Clean-system check and release (about half a day)

- Test the zip on a clean Windows 10 or 11 x86_64 PC or VM. Do not install
  Rust, Git, FFmpeg, or build tools.
- Update `README.md` with the Windows download, config path, and SmartScreen
  note.
- Tag a pre-release such as `v0.3.0-beta.1` (or the next version chosen at
  release time) and check the release assets. A pre-release does not replace
  the stable release.
- Record the zip size.
- Exit: the release page has the Windows zip and it is listed in
  `SHA256SUMS`. The clean-system checklist passes.

## Manual Windows checklist

Run this on a clean Windows 10 or 11 x86_64 PC or VM with a real Pandora
account.

- Extract the zip to a path with spaces. Start `pianobox.exe`. No console
  window opens.
- First-run setup writes `%APPDATA%\pianobar\config`. Restart the app and check
  that the login is kept.
- Log in with a password. Log in with `password_command` through `cmd.exe /C`.
- Play a station. Check default audio device, volume, pause, resume, next,
  song end, and skip.
- Check the no-audio-device error. The app must not hang or crash.
- Check search, station switch, love/ban/tired, bookmark, QuickMix, station
  management, why-this-track, settings, and cover art.
- Check media keys and the Windows media overlay. Check that the app still
  works when media keys are unavailable.
- Close the app during a song. Check Task Manager for a leftover
  `pianobar.exe` process.
- Check Windows Defender SmartScreen. The zip is unsigned, so Windows may show
  a warning. Document the "More info" then "Run anyway" step until the app is
  signed.

## Risks

| Risk | Chance | What we do |
|---|---|---|
| TLS C build fails on the Windows runner | Low-Medium | Test early with `workflow_dispatch`; install missing build tools or switch to the `ring` TLS provider |
| Souvlaki panics on a null window handle | High if called early | Gate Windows media keys until the window handle is wired; never call `MediaControls::new` with `None` |
| Media controls fail on the wrong thread | Medium | Create them on the UI thread and keep them in the app; keep the non-blocking fallback |
| Audio device quirks on Windows | Medium | `cpal` picks Windows audio by default; test speakers, headphones, Bluetooth, and no device; keep the existing resampler and error path |
| Unix tools left in tests or helper code | Medium | Run both test suites on Windows; replace `mkfifo` in the test helper and use `cmd.exe /C` for `password_command` |
| Paths with spaces or non-ASCII user names fail | Medium | Use direct process arguments, not a shell, for the helper path; test under a normal user profile with spaces in the name |
| SmartScreen blocks the unsigned zip | High | Document the warning; sign the binaries in a later release |
| Helper console window flashes | Medium | Start the helper with `CREATE_NO_WINDOW`; test on a release build |

## Decisions

1. **First target:** Windows x86_64 only. Ship a portable zip, not an installer.
2. **Layout:** `pianobox.exe` and `pianobar.exe` stay in the same folder.
3. **Config:** `%APPDATA%\pianobar\config` on Windows. Keep the existing
   pianobar config format.
4. **Password command:** `cmd.exe /C` on Windows, `sh -c` on Unix.
5. **Media keys:** Use `souvlaki` with the app window handle. The app must
   still work if media keys cannot start.
6. **Protocol:** Keep control protocol version 1 unchanged.

## Rough total

About 2 to 3 focused days, plus the clean-system check on a Windows PC. The
first build and zip should take the most time. Media keys are the main code
change. The rest is small platform fixes, tests, and docs.
