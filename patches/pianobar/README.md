# pianobar patches

Patch files in this folder are applied in filename order by `scripts/build-pianobar.sh` against the pinned pianobar source.

## 0001-control-stdio.patch

Adds:

- `--config PATH`: read one explicit config file.
- `--control stdio`: a headless JSON-lines control mode. Commands arrive on stdin, events leave on stdout, logs go to stderr.
- Control commands for state, station selection, play, pause, next, volume, rating, explain and shutdown.
- Full `state` snapshots plus specific events. See `docs/control-protocol.md`.
- A fix for an uninitialized `PianoRequestDataExplain_t` in the stock Explain action. An empty explanation could leave a garbage pointer and crash on `free`.

FIFO and `event_command` stay unchanged when control mode is off.

The patch is against pianobar 2024.12.21.

## 0002-stations.patch

Adds control helpers for station changes: `create_station` and `delete_station`.

## 0003-features.patch

Adds control helpers for the remaining station, track and account actions:

- `search_music`: search artists and songs.
- `create_station_from_music`, `create_station_from_track`, `add_shared_station`.
- `rename_station`, `add_seed`, `add_shared_station`.
- `bookmark`: bookmark the current song or artist.
- `get_settings`, `set_settings`: read account settings and set the explicit content filter.
- A `message` field on success replies for actions with no other visible result.

See `docs/control-protocol.md`.

## 0004-quickmix.patch

Adds the `set_quickmix` control command. It sets which stations play in QuickMix and saves the list to Pandora.

## 0005-genres-manage.patch

Adds control commands for genre stations and station management:

- `get_genre_stations`: read Pandora's genre station list.
- `get_station_info`, `delete_seed`, `delete_feedback`: read seeds and feedback, and remove them.
- `get_station_modes`, `set_station_mode`: read and set a station mode.

See `docs/control-protocol.md`.
