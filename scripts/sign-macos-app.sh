#!/bin/bash
# Ad-hoc sign the Mac app and rebuild the disk image from that signed app.
#
# Apple Silicon refuses a quarantined app that is only linker-signed, and
# reports it as damaged. A real ad-hoc signature on the bundle is enough for
# the normal "unidentified developer" path (Open Anyway). This does not use a
# Developer ID certificate and does not notarize.
set -euo pipefail

target="${1:?usage: sign-macos-app.sh <target-triple>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
bundle_dir="$root/target/$target/release/bundle/macos"
app="$(find "$bundle_dir" -maxdepth 1 -name '*.app' -print -quit)"
if [[ -z "$app" || ! -d "$app" ]]; then
  echo "no .app in $bundle_dir" >&2
  exit 1
fi

ffmpeg="$app/Contents/MacOS/ffmpeg"
main="$app/Contents/MacOS/ai-workflow-recorder"
if [[ ! -f "$ffmpeg" || ! -f "$main" ]]; then
  echo "app is missing the recorder or the ffmpeg sidecar" >&2
  exit 1
fi

# Sign nested code first. --deep is only used later to verify, not to sign.
codesign --force --sign - --identifier com.berryai.workflow-recorder.ffmpeg "$ffmpeg"
codesign --force --sign - --identifier com.berryai.workflow-recorder "$app"

if [[ ! -f "$app/Contents/_CodeSignature/CodeResources" ]]; then
  echo "bundle signature resources were not written" >&2
  exit 1
fi

codesign --verify --deep --strict --verbose=2 "$app"

echo "---- codesign -dv --verbose=4 ----"
codesign -dv --verbose=4 "$app" 2>&1 || true
echo "---- designated requirement ----"
codesign -d -r- "$app" 2>&1 || true
echo "---- nested ffmpeg ----"
codesign -dv --verbose=4 "$ffmpeg" 2>&1 || true
echo "---- spctl (ad-hoc is expected to be rejected; a broken seal says invalid) ----"
spctl -a -vv "$app" 2>&1 || true

# Linker-signed-only bundles are what Gatekeeper calls damaged.
if codesign -dv --verbose=4 "$app" 2>&1 | grep -q 'linker-signed'; then
  echo "app is still only linker-signed" >&2
  exit 1
fi
if ! codesign -dv --verbose=4 "$app" 2>&1 | grep -q 'Signature=adhoc'; then
  echo "app is not ad-hoc signed" >&2
  exit 1
fi

dmg_dir="$root/target/$target/release/bundle/dmg"
mkdir -p "$dmg_dir"
existing="$(find "$dmg_dir" -maxdepth 1 -name '*.dmg' -print -quit || true)"
if [[ -n "$existing" ]]; then
  out="$existing"
else
  out="$dmg_dir/Berry Workflow Recorder.dmg"
fi
rm -f "$out"

stage="$(mktemp -d)"
ditto "$app" "$stage/$(basename "$app")"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "Berry Workflow Recorder" -srcfolder "$stage" -ov -format UDZO "$out"
rm -rf "$stage"

# The image must contain the signed app, not the pre-sign copy Tauri packed.
check="$(mktemp -d)"
hdiutil attach -nobrowse -readonly -mountpoint "$check" "$out" >/dev/null
mounted="$(find "$check" -maxdepth 1 -name '*.app' -print -quit)"
codesign --verify --deep --strict "$mounted"
hdiutil detach "$check" >/dev/null
rm -rf "$check"

echo "signed and verified $app"
echo "rebuilt $out"
