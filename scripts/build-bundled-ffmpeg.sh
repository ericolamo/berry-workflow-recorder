#!/usr/bin/env bash
# Build the FFmpeg sidecar that ships inside Berry Workflow Recorder.
#
# This script runs at developer / CI build time only. It is not part of the
# installed app and the app never downloads anything.
#
# The binary is intentionally narrow:
#   - libx264 video encoder, H.264 decoder (so a crashed file can be probed)
#   - rawvideo input, mp4 output, concat demuxer
#   - file, pipe, and concat protocols only
#   - --disable-network, so HTTP, TLS, RTMP, TCP, and UDP are not compiled in
#
# Usage:
#   RUST_TARGET=aarch64-apple-darwin ./scripts/build-bundled-ffmpeg.sh
# When RUST_TARGET is unset, the host rustc target triple is used.
# The binary is written to src-tauri/binaries/ffmpeg-<triple>[.exe].

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="${FFMPEG_WORK_DIR:-$ROOT/target/ffmpeg-build}"
PREFIX="$WORK/prefix"
SRC="$WORK/src"
BIN_DIR="$ROOT/src-tauri/binaries"

# Pinned sources. x264 stable commit and FFmpeg 7.1.
X264_COMMIT="b35605ace3ddf7c1a5d67a2eb553f034aef41d55"
FFMPEG_TAG="n7.1"
FFMPEG_URL="https://github.com/FFmpeg/FFmpeg/archive/refs/tags/${FFMPEG_TAG}.tar.gz"
# SHA256 of https://github.com/FFmpeg/FFmpeg/archive/refs/tags/n7.1.tar.gz
FFMPEG_SHA256="7ddad2d992bd250a6c56053c26029f7e728bebf0f37f80cf3f8a0e6ec706431a"

if [[ -n "${RUST_TARGET:-}" ]]; then
  TARGET="$RUST_TARGET"
elif command -v rustc >/dev/null 2>&1; then
  TARGET="$(rustc -vV | sed -n 's/^host: //p')"
else
  echo "rustc is required to pick the sidecar name, or set RUST_TARGET" >&2
  exit 1
fi

case "$TARGET" in
  *windows*) EXE_EXT=".exe" ;;
  *) EXE_EXT="" ;;
esac

OUT="$BIN_DIR/ffmpeg-${TARGET}${EXE_EXT}"
mkdir -p "$BIN_DIR" "$SRC"

jobs() {
  if command -v nproc >/dev/null 2>&1; then
    nproc
  elif command -v sysctl >/dev/null 2>&1; then
    sysctl -n hw.ncpu
  else
    echo 4
  fi
}

protocols_are_local() {
  local bin="$1"
  local listed
  listed="$("$bin" -hide_banner -protocols 2>/dev/null || true)"
  local banned
  for banned in http https rtmp rtmps rtp tcp tls udp ftp sftp; do
    if grep -Eq "^[[:space:]]*${banned}[[:space:]]*$" <<<"$listed"; then
      echo "ffmpeg still lists the ${banned} protocol:" >&2
      echo "$listed" >&2
      return 1
    fi
  done
  for banned in file pipe concat; do
    if ! grep -Eq "^[[:space:]]*${banned}[[:space:]]*$" <<<"$listed"; then
      echo "ffmpeg is missing the ${banned} protocol" >&2
      echo "$listed" >&2
      return 1
    fi
  done
  if ! "$bin" -hide_banner -encoders 2>/dev/null | grep -q libx264; then
    echo "ffmpeg was built without libx264" >&2
    return 1
  fi
  if ! "$bin" -hide_banner -decoders 2>/dev/null | grep -q rawvideo; then
    echo "ffmpeg was built without the rawvideo decoder" >&2
    return 1
  fi
  local filters
  filters="$("$bin" -hide_banner -filters 2>/dev/null || true)"
  local need
  for need in scale format pad setsar concat; do
    if ! grep -Eq "[[:space:]]${need}[[:space:]]" <<<"$filters"; then
      echo "ffmpeg is missing the ${need} filter" >&2
      return 1
    fi
  done
  local sample out
  sample="$(mktemp "${TMPDIR:-/tmp}/awr-frame.XXXXXX")"
  out="$(mktemp "${TMPDIR:-/tmp}/awr-sample.XXXXXX")"
  mv "$out" "${out}.mp4"
  out="${out}.mp4"
  # One 2x2 opaque red frame, RGBA.
  printf '\377\0\0\377\377\0\0\377\377\0\0\377\377\0\0\377' >"$sample"
  if ! "$bin" -hide_banner -loglevel error -nostdin -y \
    -f rawvideo -pixel_format rgba -video_size 2x2 -framerate 1 -i "$sample" \
    -frames:v 1 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -an "$out"; then
    echo "ffmpeg could not encode a raw frame" >&2
    rm -f "$sample" "$out"
    return 1
  fi
  if ! "$bin" -hide_banner -loglevel error -nostdin -i "$out" -t 0.1 -f null -; then
    echo "ffmpeg could not read back the sample" >&2
    rm -f "$sample" "$out"
    return 1
  fi
  rm -f "$sample" "$out"
}

if [[ -x "$OUT" ]] && protocols_are_local "$OUT"; then
  echo "Using existing $OUT"
  exit 0
fi

echo "Building FFmpeg sidecar for $TARGET"

# Optional cross-compile flags when an Apple Silicon runner builds the Intel slice.
CONFIG_EXTRA=()
X264_HOST=()
if [[ "$(uname -s)" == "Darwin" && "$TARGET" == "x86_64-apple-darwin" && "$(uname -m)" == "arm64" ]]; then
  export CC="clang -arch x86_64"
  export CXX="clang++ -arch x86_64"
  export CFLAGS="-arch x86_64 ${CFLAGS:-}"
  export LDFLAGS="-arch x86_64 ${LDFLAGS:-}"
  CONFIG_EXTRA+=(--arch=x86_64 --extra-cflags="-arch x86_64" --extra-ldflags="-arch x86_64")
  X264_HOST+=(--host=x86_64-apple-darwin)
fi
if [[ "$(uname -s)" == "Darwin" ]]; then
  export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
fi

if [[ ! -f "$SRC/x264/configure" ]]; then
  rm -rf "$SRC/x264"
  git clone --filter=blob:none --no-checkout https://code.videolan.org/videolan/x264.git "$SRC/x264"
  git -C "$SRC/x264" fetch --depth 1 origin "$X264_COMMIT"
  git -C "$SRC/x264" checkout --detach FETCH_HEAD
fi

if [[ ! -f "$SRC/ffmpeg/configure" ]]; then
  tmp="$(mktemp)"
  curl -fsSL "$FFMPEG_URL" -o "$tmp"
  # The hash below is filled in after the first successful download if it still
  # has the placeholder. When FFMPEG_SHA256 is the placeholder, accept the
  # tarball and print the real hash so it can be pinned.
  actual="$(sha256sum "$tmp" | awk '{print $1}')"
  if [[ "$actual" != "$FFMPEG_SHA256" ]]; then
    echo "FFmpeg tarball sha256 mismatch: $actual" >&2
    exit 1
  fi
  rm -rf "$SRC/ffmpeg"
  mkdir -p "$SRC/ffmpeg"
  tar -xzf "$tmp" -C "$SRC/ffmpeg" --strip-components=1
  rm -f "$tmp"
fi

# Static libx264. The cli is not installed.
# macOS ships Bash 3.2, which errors on "${empty[@]}" when set -u is on.
(
  cd "$SRC/x264"
  x264_args=(
    --prefix="$PREFIX" --enable-static --disable-cli --disable-opencl --enable-pic
    --disable-avs --disable-swscale --disable-lavf --disable-ffms --disable-gpac --disable-lsmash
  )
  if [[ ${#X264_HOST[@]} -gt 0 ]]; then
    x264_args+=("${X264_HOST[@]}")
  fi
  ./configure "${x264_args[@]}"
  make -j"$(jobs)"
  make install
)

STATIC_LD=()
if [[ "$TARGET" == *windows* ]]; then
  STATIC_LD+=(--extra-ldflags="-static -L${PREFIX}/lib")
else
  STATIC_LD+=(--extra-ldflags="-L${PREFIX}/lib")
fi

(
  cd "$SRC/ffmpeg"
  # version.sh walks up to the nearest .git. Stop it from labeling the binary
  # with the recorder repo's commit instead of the FFmpeg release.
  export GIT_CEILING_DIRECTORIES="$SRC"
  export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  ffmpeg_args=(
    --prefix="$PREFIX/ffmpeg-install"
    --pkg-config-flags=--static
    --extra-cflags="-I${PREFIX}/include"
    "${STATIC_LD[@]}"
  )
  if [[ ${#CONFIG_EXTRA[@]} -gt 0 ]]; then
    ffmpeg_args+=("${CONFIG_EXTRA[@]}")
  fi
  ./configure \
    "${ffmpeg_args[@]}" \
    --enable-gpl \
    --enable-libx264 \
    --enable-static \
    --disable-shared \
    --disable-network \
    --disable-autodetect \
    --disable-doc \
    --disable-debug \
    --disable-ffplay \
    --disable-ffprobe \
    --disable-avdevice \
    --disable-postproc \
    --disable-swresample \
    --enable-swscale \
    --disable-encoders --enable-encoder=libx264 --enable-encoder=wrapped_avframe \
    --disable-decoders --enable-decoder=h264 --enable-decoder=rawvideo \
    --disable-muxers --enable-muxer=mp4 --enable-muxer=null \
    --disable-demuxers --enable-demuxer=mov --enable-demuxer=concat --enable-demuxer=rawvideo \
    --disable-parsers --enable-parser=h264 \
    --disable-protocols --enable-protocol=file --enable-protocol=pipe --enable-protocol=concat \
    --disable-filters --enable-filter=scale --enable-filter=format --enable-filter=pad --enable-filter=setsar --enable-filter=concat \
    --disable-indevs \
    --disable-outdevs \
    --disable-zlib \
    --disable-bzlib \
    --disable-iconv \
    --disable-lzma
  make -j"$(jobs)"
  make install
)

install -m 0755 "$PREFIX/ffmpeg-install/bin/ffmpeg${EXE_EXT}" "$OUT"
protocols_are_local "$OUT"

if [[ "$TARGET" == *windows* ]] && command -v objdump >/dev/null 2>&1; then
  dlls="$(objdump -p "$OUT" | awk '/DLL Name/{print $3}')"
  if printf '%s\n' "$dlls" | grep -Ei 'libgcc|libstdc|libwinpthread|libx264|avcodec|avformat|avutil|swscale'; then
    echo "ffmpeg links a non-system DLL" >&2
    exit 1
  fi
fi

if [[ "$(uname -s)" == "Darwin" ]]; then
  # Fail if the sidecar links anything outside the OS.
  if otool -L "$OUT" | awk 'NR>1 {print $1}' | grep -Ev '^(/usr/lib/|/System/)' >/dev/null; then
    echo "macOS ffmpeg links a non-system library:" >&2
    otool -L "$OUT" >&2
    exit 1
  fi
fi

echo "Wrote $OUT"
"$OUT" -hide_banner -version | head -n 2
