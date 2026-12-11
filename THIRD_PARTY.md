# Third-party notices

The recorder source in this repository is MIT licensed. A built installer also
contains FFmpeg and x264, which are GPL-2.0-or-later. Because those programs
are bundled and distributed with the app, the installer as a whole is
distributed under the GPL. They are separate programs: the app starts FFmpeg
as a process. It does not link FFmpeg into the Rust binary.

## FFmpeg

- License: GPL-2.0-or-later (this build enables `--enable-gpl` and libx264)
- Source pinned by `scripts/build-bundled-ffmpeg.sh`: FFmpeg tag `n7.1`
- <https://ffmpeg.org/legal.html>
- <https://www.gnu.org/licenses/old-licenses/gpl-2.0.html>

The build disables network protocols. The resulting `ffmpeg` binary is only an
encoder, a decoder for the files it writes, and a concat tool.

## x264

- License: GPL-2.0-or-later
- Commit pinned in `scripts/build-bundled-ffmpeg.sh`
- <https://code.videolan.org/videolan/x264>

## Tauri, wry, xcap, and the Rust crates in Cargo.lock

Those crates keep their own licenses, mostly MIT or Apache-2.0. `cargo deny`
and `cargo metadata` list them from `Cargo.lock`. None of them are an HTTP
client; the ban list in `deny.toml` is what CI enforces.
