# Pianobox

Pianobox is a desktop app for Pandora radio. It is written in Rust with
[egui](https://github.com/emilk/egui), and it uses a small Rust helper
process for Pandora and audio playback. It works on macOS, Linux and Windows.

Website: <https://jennraeross.github.io/pianobox/>

![Pianobox main window](docs/screenshots/main.png)

## Features

- **Now Playing** with album art, track details, a progress bar, play/pause,
  next, Love, Ban and Tired, plus a volume slider.
- **Station list** in the sidebar. Pick a station to start listening.
- **Station tools**: add a station by search, browse Pandora's genre stations,
  or add a shared station by its ID. Rename or delete stations too.
- **Manage station**: see and remove artist seeds, song seeds and feedback.
  Pick a station mode. For QuickMix, choose which stations play in the mix.
- **Track actions**: bookmark a song or artist, or start a new station from the
  current song or artist.
- **Account settings**: change the explicit content filter and change your
  login.
- **Compact player**: a small player bar that stays out of the way, with a
  button to return to the full window (see below).
- **Media keys**: use the keyboard media keys while Pianobox is open.
- **First-run setup**: enter your Pandora email and password in the app. It
  writes them to your pianobar config with file mode `0600` on macOS and Linux.

Album art is downloaded from Pandora. If there is no art, or it cannot load,
Pianobox shows a gradient placeholder.

> The screenshots in this README use the built-in mock helper and example data.

### Compact player

![Compact player](docs/screenshots/compact-player.png)

Press the small button in the top-right corner of the main window to switch to
the compact player (464×100). It shows the album art, track, play/pause, next,
Love and progress. Press the expand button, click the art or the title, or
press Esc to return to the full window.

### Manage station

![Manage station card](docs/screenshots/manage-station.png)

Open this card from the `⋯` button next to any station and choose
`Manage station`. It lists the artist seeds, song seeds and feedback of the
station, each with a `Remove` button. For stations other than QuickMix it also
lists the station modes; click one to select it.

## Download

Prebuilt releases are on the
[Releases](https://github.com/jennraeross/pianobox/releases) page.

- **macOS (Apple Silicon)**: open `pianobox-<version>-macos-arm64.dmg` and
drag Pianobox to Applications. The app is not notarized by Apple, so the first
time right-click the app and choose `Open`, or allow it in System Settings →
Privacy & Security. There is also a `.zip` of the app.
- **Linux (x86_64)**: extract `pianobox-<version>-linux-x86_64.tar.gz` and run
`./install.sh`. It installs to `~/.local` and adds a desktop menu entry. No
root access is needed.
- **Windows (x86_64)**: extract `pianobox-<version>-windows-x86_64.zip` and run
`pianobox.exe`. Keep `pianobar.exe` in the same folder. The build is not
signed, so Windows may show a SmartScreen warning. Click `More info`, then
`Run anyway`.

Each release also has a `SHA256SUMS` file. The packages include the helper
binary. You do not need to install FFmpeg or libao to run a release build.

## Requirements

- A recent Rust toolchain (stable).
- The helper binary, built from the Rust code in `helper/`.
- macOS: no extra packages (Xcode command line tools provide the compiler).
- Linux: ALSA development headers and `pkg-config` to build the helper, for
  example `sudo apt install libasound2-dev pkg-config`.
- Windows: Rust stable with the MSVC toolchain and Visual Studio Build Tools
  (C++ workload). No extra audio packages are needed.

Linux and Windows are targets, but their packaged builds and media keys have
not been checked yet.

## Build the helper

The helper is a standalone Rust crate in `helper/`. It speaks the
JSON-lines control protocol. It uses `cpal` for audio output and `syom` plus
`symphonia` for decoding.

```sh
cargo build --release --locked --manifest-path helper/Cargo.toml --bin pianobar
```

The helper is written to `helper/target/release/pianobar` (`pianobar.exe` on
Windows). See `docs/rust-helper-plan.md` for the design notes.

## Run the app

Build the helper first. Then:

```sh
cargo run --release -- --config /path/to/config
```

Omit `--config` to use `~/.config/pianobar/config` on macOS and Linux
(`$XDG_CONFIG_HOME/pianobar/config` when set), or `%APPDATA%\pianobar\config`
on Windows. Run `cargo run --release -- --help` to see all options.

On the first start, Pianobox reads `user` and `password` (or `password_command`)
from the config file. If it finds no login, it opens a setup screen. Enter your
Pandora email and password there. Pianobox writes them to the config file with
file mode `0600` on macOS and Linux, or in the per-user `%APPDATA%` folder on
Windows, and starts the helper. Other config keys and comments stay as they
are.

To change accounts later, use `Login / Change account` at the bottom of the
sidebar. This stops the helper. `Save and connect` writes the config and starts
the helper again.

`--helper PATH` and the `PIANOBAR_HELPER` environment variable change the helper
binary path.

## Using Pianobox

The main window opens at 1280×800.

- **Sidebar**: the brand header, the station list and the `Login / Change account`
  button. A playing station shows small equalizer bars.
- **`+` (next to STATIONS)**: add a station. Type an artist or song name, press
  `Search` and pick a match. The `Have a station ID?` link adds a shared station
  by its digits-only ID. The `Browse genre stations` link opens Pandora's genre
  list; pick a genre to add it as a station.
- **Gear button**: account settings. It shows your Pandora email and the
  explicit content filter switch. Username and password stay in
  `Login / Change account`.
- **`⋯` on a station row**: station options. `Manage station`, `Rename`,
  `Add music` and `Delete station`. For QuickMix there is also `Edit QuickMix`.
  `Add music` searches Pandora and adds the match you pick as a seed.
- **QuickMix**: `Edit QuickMix` lists your other stations with On/Off switches.
  Tap a row to change it, then press `Save` to update QuickMix on Pandora.
- **Track buttons**: below the rating chip there are `Bookmark song`,
  `Bookmark artist`, `Station from song` and `Station from artist`. A bookmark
  shows a short `Done` note in the hint card.
- **Why this track**: click the `WHY THIS TRACK` card to ask Pandora why the
  current track was picked.
- **Media keys hint**: shows the keyboard shortcuts at the bottom of the window.

All station, rating, bookmark and settings actions change your Pandora account.

## Media keys

Pianobox uses OS media keys through the `souvlaki` crate:

- macOS: the MediaPlayer framework (shows in Control Center).
- Linux: MPRIS over D-Bus with the zbus backend.
- Windows: Windows media controls (shows in the media overlay).

Media keys work while the app is open:

- Play/Pause toggles playback.
- Next skips the track.
- Previous does nothing, because pianobar has no previous-track command.

If the media keys cannot start, the app still works and prints a note to stderr.
Real media key presses and the packaged Windows and Linux builds have not been
checked yet.

## Mock helper (safe testing)

`pianobox-mock-helper` is a fake helper for tests and screenshots. It speaks the
same JSON-lines protocol as the patched helper. It needs no network, no config
and no Pandora account, and it never changes your account.

```sh
cargo build --bin pianobox-mock-helper
cargo run -- --helper target/debug/pianobox-mock-helper --config /tmp/pianobox-test-config
```

On Windows the mock helper is `target/debug/pianobox-mock-helper.exe`.

The mock serves three stations with three tracks each, progress updates, rating
events, explanations and errors. Love keeps the track. Ban and Tired skip to
the next track, like pianobar. It also handles music search, create from search
or track, rename, add seed, QuickMix selection, genre stations, station info
with seeds, feedback and modes, add shared station, bookmark and account
settings. A search with "nothing" in the query returns no matches.

Run the tests:

```sh
cargo test
```

The tests cover config read/write, media key mapping and full client sessions
against the mock helper.

## Run the Rust probe

`pianobox-probe` is a small command-line client for the helper. It logs in,
pauses, reads the state and shuts down. Add `--full` to also test volume,
station switch, next, play, pause and explain. The probe never sends `rate`.

```sh
cargo build --bin pianobox-probe
target/debug/pianobox-probe --config /path/to/config
```

Omit `--config` to use pianobar's default config. Use `--trace PATH` to save
incoming JSON lines. `--helper PATH` selects the helper binary;
`pianobox-probe --helper target/debug/pianobox-mock-helper --full` runs against
the mock.

## Development

- `docs/control-protocol.md`: the JSON-lines control protocol between Pianobox
  and the helper.
- `docs/windows-plan.md`: Windows build plan and notes.
- `helper/`: Rust helper crate (Pandora client, control channel and audio).
- `src/`: app, UI panels, theme, worker, media keys and control client.
- `src/bin/mock_helper.rs`: mock helper for tests.
- `tests/`: end-to-end tests against the mock helper.

## Releasing

Releases are built by GitHub Actions in `.github/workflows/release.yml`.

1. Bump `version` in `Cargo.toml` and commit the change.
2. Create a matching tag and push it:

   ```sh
   git tag v0.1.0
   git push origin v0.1.0
   ```

The workflow checks that the tag matches `Cargo.toml`. It runs the tests, builds
the helper and the app on macOS (arm64), Linux (x86_64) and Windows (x86_64),
then attaches the packages and a `SHA256SUMS` file to a new GitHub release. Tags
with a hyphen, such as `v0.2.0-beta.1`, are marked as pre-releases. You can also
run the workflow by hand from the Actions tab to test a build without making a
release.

## Licenses

Pianobox uses these third-party parts:

- The Rust helper uses open-source crates. Most are MIT or Apache-2.0; some use
  ISC or other permissive licenses. `symphonia` is MPL-2.0. `helper/Cargo.lock`
  lists all helper crates and their exact versions.
- Pianobox is inspired by pianobar, which is MIT-licensed.
- souvlaki is MIT-licensed.

If Pianobox ships the helper, publish the helper source in `helper/` and
include all notices.
