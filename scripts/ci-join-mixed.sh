#!/usr/bin/env bash
# Join two different frame sizes with the sidecar that will ship.
# Also encode into a directory whose name has Chinese, a space, and an apostrophe.
set -euo pipefail
if [[ $# -lt 1 ]]; then
  echo "usage: ci-join-mixed.sh /path/to/ffmpeg" >&2
  exit 1
fi
BIN="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bash "$ROOT/scripts/check-ffmpeg-filters.sh" "$BIN"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
dir="$work/王小明 O'Brien"
mkdir -p "$dir"

encode() {
  local size="$1" raw="$2" out="$3"
  local w="${size%x*}" h="${size#*x}"
  local pixels=$((w * h))
  : >"$raw"
  local i
  for ((i = 0; i < pixels; i++)); do
    printf '\024\120\310\377' >>"$raw"
  done
  "$BIN" -hide_banner -loglevel error -nostdin -y \
    -f rawvideo -pixel_format rgba -video_size "$size" -framerate 1 -i "$raw" \
    -frames:v 4 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -an "$out"
}

# Encode from inside the folder so the Windows sidecar sees a relative path.
# MSYS path conversion can drop the Chinese characters when they are on argv.
(
  cd "$dir"
  encode 16x16 "$work/a.raw" "seg-0001.mp4"
  encode 32x16 "$work/b.raw" "seg-0002.mp4"
  cat >"filter-graph.txt" <<'EOF'
[0:v]scale=32:16:force_original_aspect_ratio=decrease,pad=32:16:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1[v0];[1:v]scale=32:16:force_original_aspect_ratio=decrease,pad=32:16:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1[v1];[v0][v1]concat=n=2:v=1:a=0[out]
EOF
  "$BIN" -hide_banner -loglevel error -nostdin -y \
    -i "seg-0001.mp4" -i "seg-0002.mp4" \
    -filter_complex_script "filter-graph.txt" -map "[out]" \
    -c:v libx264 -preset ultrafast -pix_fmt yuv420p -an "joined.mp4"
  test -s "joined.mp4"
)
echo "bundled sidecar joined mixed-size segments"
