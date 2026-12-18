# pianobar helper

Pianobox uses a patched pianobar as its audio player and Pandora client.

The source is not stored in this repository. `scripts/build-pianobar.sh` fetches the pinned release, verifies its SHA-256, applies patches from `patches/pianobar/`, and builds `target/pianobar/pianobar`.

## Pin

See `pin.env`:

- Version: 2024.12.21
- Source: https://6xq.net/pianobar/pianobar-2024.12.21.tar.bz2
- SHA-256: `16f4dd2d64da38690946a9670e59bc72a789cf6a323f792e159bb3a39cf4a7f5`

## Build

macOS:

```sh
brew install ffmpeg@5 libao
scripts/build-pianobar.sh
```

Linux: install FFmpeg 5 development packages, libao, libcurl, libgcrypt and json-c, then run the same script.

Output: `target/pianobar/pianobar`.

## Control mode

```sh
target/pianobar/pianobar --config /path/to/config --control stdio
```

The protocol is in `docs/control-protocol.md`.

## Licenses

- pianobar is MIT-licensed. Keep its copyright and permission notice.
- libao is GPL-2.0-or-later. A distributed helper linked to libao carries GPL duties.
- FFmpeg is LGPL-2.1-or-later by default. Some builds enable GPL parts.

If Pianobox ships the helper, publish the helper source (pinned pianobar, our patch and build scripts) and include all notices. Keep the helper as a separate process from the Rust app.
