#!/usr/bin/env bash
# The join graph uses scale, pad, setsar, and concat. format is the pixel step.
# This checks the build script, and a built sidecar when one is passed.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRIPT="$ROOT/scripts/build-bundled-ffmpeg.sh"
for name in scale format pad setsar concat; do
  if ! grep -q -- "--enable-filter=${name}" "$SCRIPT"; then
    echo "build-bundled-ffmpeg.sh does not enable ${name}" >&2
    exit 1
  fi
done
if [[ $# -ge 1 ]]; then
  bin="$1"
  listed="$("$bin" -hide_banner -filters 2>/dev/null || true)"
  for name in pad setsar concat; do
    if ! grep -Eq "[[:space:]]${name}[[:space:]]" <<<"$listed"; then
      echo "sidecar is missing the ${name} filter" >&2
      exit 1
    fi
  done
fi
echo "filter enables are present"
