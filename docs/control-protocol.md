# Control protocol

Pianobar's `--control stdio` mode is a local JSON-lines channel for Pianobox.

## Transport

- Start the helper with `pianobar --config PATH --control stdio`.
- Commands arrive on stdin. Events and replies leave on stdout. Logs go to stderr.
- Each record is one JSON object on one line, UTF-8, ending in `\n`.
- The helper ignores FIFO and `event_command` in this mode.
- When stdin closes, the helper stops playback and exits.

The helper logs in from the config file. A frontend should write `user` and either `password_command` or `password`. Do not send passwords over the control channel.

## Records

Every request has a version, an integer id and a command:

```json
{"v":1,"id":7,"cmd":"pause"}
```

Every reply echoes the id:

```json
{"v":1,"id":7,"ok":true}
{"v":1,"id":7,"ok":true,"message":"Bookmarked song"}
{"v":1,"id":7,"ok":false,"error":"unknown command"}
```

A reply can carry an optional `message` for actions with no other visible result. Show it as a short status line.

Events have no id:

```json
{"v":1,"event":"track_started","track":{...}}
```

Events can arrive before a command's reply when the command calls a pianobar action. Match replies by id. Use full `state` events as the source of truth.

## Commands

| Command | Extra fields | Effect |
|---|---|---|
| `get_state` | none | Reply includes the full `state`. No state event follows. |
| `select_station` | `"station":"<id>"` | Selects a station by id. Playback starts when its playlist arrives. |
| `search_music` | `"query":"Muse"` | Searches Pandora. Emits `search_results` with up to 12 matches. The reply error tells you when the search failed. |
| `create_station` | `"query":"Muse"` | Searches Pandora and creates a station from the first matching artist, or else the first matching song. Emits `stations` and `state`. The reply error tells you when nothing matched. |
| `create_station_from_music` | `"music_id":"<token>"` | Creates a station from a search result music token. Emits `stations` and `state`. |
| `create_station_from_track` | `"kind":"song"` or `"artist"` | Creates a station from the current track or its artist. Needs a current track. Emits `stations` and `state`. |
| `rename_station` | `"station":"<id>"`, `"name":"New name"` | Renames a station. The name is trimmed and must be 1 to 100 characters. Emits `stations` and `state`. |
| `add_seed` | `"station":"<id>"`, `"music_id":"<token>"` | Adds an artist or song seed to a station. The reply has a `message`. |
| `set_quickmix` | `"stations":["<id>", ...]` | Sets which stations play in QuickMix. The list must name existing stations, not the QuickMix station. Emits `stations` and `state`. The reply has a `message`. |
| `add_shared_station` | `"station_id":"123456"` | Adds a shared station. The id must use digits only. Emits `stations` and `state`. |
| `bookmark` | `"kind":"song"` or `"artist"` | Bookmarks the current track or its artist. The reply has a `message`. |
| `get_genre_stations` | none | Reads Pandora's genre stations. Emits `genre_stations`. |
| `get_station_info` | `"station":"<id>"` | Reads the seeds and feedback of a station. Emits `station_info`. |
| `delete_seed` | `"station":"<id>"`, `"kind":"artist"`, `"song"` or `"station"`, `"seed_id":"<id>"` | Removes a seed from a station. Emits fresh `station_info`, then the reply with a `message`. |
| `delete_feedback` | `"station":"<id>"`, `"feedback_id":"<id>"` | Removes a feedback item from a station. Emits fresh `station_info`, then the reply with a `message`. |
| `get_station_modes` | `"station":"<id>"` | Reads the modes of a station. Emits `station_modes`. Fails for QuickMix. |
| `set_station_mode` | `"station":"<id>"`, `"mode_id": 1` | Sets the mode of a station. Emits fresh `station_modes`, then the reply with a `message`. |
| `get_settings` | none | Reads Pandora account settings. Emits `account_settings`. |
| `set_settings` | `"explicit_content_filter": true` or `false` | Sets the explicit content filter. Emits `account_settings`. The reply has a `message`. |
| `delete_station` | `"station":"<id>"` | Deletes a station by id. If it is the current station, playback stops. Emits `stations` and `state`. |
| `play` | none | Resumes playback. |
| `pause` | none | Pauses playback. |
| `next` | none | Skips the current track. |
| `set_volume` | `"volume": -10` | Sets volume in dB. Values are clamped to -30 through 5. |
| `rate` | `"rating":"love"`, `"ban"` or `"tired"` | Rates the current track. |
| `explain` | none | Asks Pandora why the current track was selected. |
| `shutdown` | none | Stops playback and exits. |

`rate` and `explain` need a current track. `select_station` needs a known station id.

## Events

| Event | Fields |
|---|---|
| `ready` | `version`, `protocol` |
| `logged_in` | none |
| `stations` | `stations`: array of station objects |
| `station_changed` | `station`: station object |
| `track_started` | `track`: track object |
| `playback_changed` | `playback`: playback object |
| `progress` | `playback`: playback object; sent once per second while playing |
| `queue` | `queue`: array of track objects |
| `history` | `history`: array of track objects |
| `rating_changed` | `track`, `rating`: `love`, `ban` or `tired` |
| `explanation` | `text`: string, possibly empty |
| `search_results` | `query`: string, `results`: array of music objects |
| `account_settings` | `username`: string, `explicit_content_filter`: boolean |
| `genre_stations` | `categories`: array of `{name, stations: [{name, music_id}]}` |
| `station_info` | `station`: id, `artists`: array of `{seed_id, name}`, `songs`: array of `{seed_id, title, artist}`, `feedback`: array of `{feedback_id, title, artist, rating}` |
| `station_modes` | `station`: id, `modes`: array of `{id, name, description, active}` |
| `state` | `state`: full snapshot |
| `error` | `message` |
| `exited` | `reason`: `shutdown` or `stdin_closed` |

## State

```json
{
  "logged_in": true,
  "station": {"id": "...", "name": "...", "is_quickmix": false,
              "use_quickmix": true, "is_creator": true},
  "stations": [],
  "track": null,
  "playback": {"state": "playing", "paused": false, "elapsed": 42,
               "duration": 214, "volume": 0},
  "queue": [],
  "history": []
}
```

- `station`, `track` are objects or `null`.
- `playback.state` is `stopped`, `loading`, `playing` or `paused`.
- Track objects have `id`, `title`, `artist`, `album`, `cover_art`, `detail_url`, `station_id`, `duration` and `rating`.
- Station objects have `id`, `name`, `is_quickmix`, `use_quickmix` and `is_creator`.
- Music objects in `search_results` have `kind` (`artist` or `song`), `music_id`, `name` and `detail`. For a song, `detail` is the artist name. For an artist, `detail` is empty.
- Pass a genre `music_id` from `genre_stations` to `create_station_from_music` to add a genre station.
- A feedback `rating` is `love` or `ban`.
- A `state` event follows login, station load, station change, track start, track finish, playback change, rating change and explain. `get_state` returns a snapshot in its reply.

## Example

```text
<< {"v":1,"event":"ready","version":"pianobar 2024.12.21","protocol":1}
>> {"v":1,"id":1,"cmd":"select_station","station":"4571016831508553881"}
<< {"v":1,"id":1,"ok":true}
<< {"v":1,"event":"station_changed","station":{...}}
<< {"v":1,"event":"queue","queue":[...]}
<< {"v":1,"event":"state","state":{...}}
<< {"v":1,"event":"track_started","track":{...}}
>> {"v":1,"id":2,"cmd":"pause"}
<< {"v":1,"id":2,"ok":true}
<< {"v":1,"event":"playback_changed","playback":{...}}
<< {"v":1,"event":"state","state":{...}}
```
