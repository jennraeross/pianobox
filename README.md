# Pianobox

A desktop frontend for pianobar, written in Rust with egui.

Status: the redesigned dark UI is in place (main window, setup screen, compact player). The app has a mock helper for safe tests and OS media keys on macOS and Linux. Real media key presses have not been tested, and the Linux build has not been checked yet.

## Build the helper

macOS:

```sh
brew install ffmpeg@5 libao
scripts/build-pianobar.sh
```

Output: `target/pianobar/pianobar`.

See `docs/control-protocol.md` for the JSON-lines control protocol.

## Run the app

Build the helper first. Then:

```sh
cargo run -- --config /path/to/config
```

Omit `--config` to use `~/.config/pianobar/config` (`$XDG_CONFIG_HOME/pianobar/config` when set).

On the first start, Pianobox reads `user` and `password` (or `password_command`) from the config file. If it finds no login, it opens a setup screen. Enter your Pandora email and password there. Pianobox writes them to the config file with file mode 0600 and starts the helper. The setup screen keeps other config keys and comments.

Use the `Login / Change account` button in the sidebar to open the setup screen again. This stops the helper. "Save and connect" writes the config and starts the helper again.

The main window opens at 1280×800. The sidebar has the brand header, the station list and the `Login / Change account` button. Next to `STATIONS` there are two small buttons:

- `+` adds a station. Type an artist or song name, press Search and pick one match from the list. The `Have a station ID?` link in the same panel adds a shared station by its digits-only id. The `Browse genre stations` link opens Pandora's genre list; pick a genre to add it as a station.
- The gear button opens Account settings. It shows your Pandora email and the explicit content filter switch. Username and password stay in `Login / Change account`.

The `⋯` button in a station row opens the station options panel: `Manage station`, `Rename`, `Add music` and `Delete station`. `Add music` searches Pandora and adds the match you pick as a seed to the station. `Manage station` opens a card in the center of the window. It shows the artist seeds, song seeds and feedback of the station, with a `Remove` button on each row. For stations other than QuickMix it also lists the station modes; click a mode to select it. For the QuickMix station, the panel also has `Edit QuickMix`. It lists your other stations with On/Off switches. Tap a row to change it, then press `Save` to update QuickMix on Pandora.

The rest of the window shows the current track with album art, progress, play/pause, next and rating buttons, a "Why this track" card, volume, the queue, the history and a media key hint. Below the rating chip there are four small track buttons: `Bookmark song`, `Bookmark artist`, `Station from song` and `Station from artist`. A bookmark shows a short `Done` note in the hint card, and music keys clear it. Album art is downloaded from the cover URL in the track data and shown in the main card, the compact player, the queue and the history. If there is no art, or it cannot load, a gradient placeholder is shown. All station, rating, bookmark and settings actions change your Pandora account. Use the mock helper for tests.

The button in the top-right corner (next to the state pill) switches to the compact player (420×100): art, track, play/pause, next, Love and progress. Click the art or the title, or press Esc, to return to the full window.

`PIANOBAR_HELPER` and `--helper PATH` change the helper binary path.

## Media keys

Pianobox uses OS media keys through the `souvlaki` crate:

- macOS: the MediaPlayer framework (now playing in Control Center).
- Linux: MPRIS over D-Bus with the zbus backend.

Media keys work while the app is open:

- Play/Pause toggles playback.
- Next skips the track.
- Previous does nothing, because pianobar has no previous-track command.

If the media keys cannot start, the app still works and prints a note to stderr.

## Mock helper

`pianobox-mock-helper` is a fake helper for tests. It speaks the same JSON-lines protocol as the patched helper. It needs no network, no config and no Pandora account, and it never changes your account.

```sh
cargo build --bin pianobox-mock-helper
cargo run -- --helper target/debug/pianobox-mock-helper --config /path/to/any/file
```

The mock accepts `--config PATH` and ignores it. It serves three stations with three tracks each, progress updates, rating events, explanations and errors. Love keeps the track. Ban and Tired skip to the next track, like pianobar. It also handles music search, create from search or track, rename, add seed, QuickMix selection, genre stations, station info with seeds, feedback and modes, add shared station, bookmark and account settings. A search with "nothing" in the query returns no matches.

Run the tests:

```sh
cargo test
```

The tests cover config read/write, media key mapping and a full client session against the mock helper.

## Run the Rust probe

Build the helper first. Then:

```sh
cargo build --bin pianobox-probe
target/debug/pianobox-probe --config /path/to/config
```

Omit `--config` to use pianobar's default config.

The default probe logs in, pauses, reads the state and shuts down. Add `--full` to also test volume, station switch, next, play, pause and explain. The probe never sends `rate`. Use `--trace PATH` to save incoming JSON lines. `--helper PATH` selects the helper binary; `pianobox-probe --helper target/debug/pianobox-mock-helper --full` runs against the mock.

## Plan

- UI: egui + eframe.
- Backend: patch series on pinned pianobar, talking over a local control channel.
- v1 targets: macOS and Linux.
- Next: test real media keys and the Linux build.

## Licenses

- pianobar is MIT-licensed. Keep its copyright and permission notice.
- libao is GPL-2.0-or-later. A distributed helper linked to libao carries GPL duties.
- FFmpeg is LGPL-2.1-or-later by default. Some builds enable GPL parts.
- souvlaki is MIT-licensed.

If Pianobox ships the helper, publish the helper source (pinned pianobar, our patch and build scripts) and include all notices.
