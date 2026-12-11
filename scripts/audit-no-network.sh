#!/usr/bin/env bash
# Fail if application source contains a network client, except the one
# update-manifest GET in src-tauri/src/update.rs.
# Build scripts and docs are allowed to mention URLs. The installed app is not.
# Uses grep so CI runners do not need ripgrep.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PATTERN='reqwest|hyper::|ureq::|attohttpc|isahc|tungstenite|TcpStream|UdpSocket|fetch\(|XMLHttpRequest|WebSocket|EventSource|https?://'
ALLOW_URL='https://raw.githubusercontent.com/ericolamo/berry-workflow-recorder-updates/main/latest.json'
UPDATE=src-tauri/src/update.rs

if grep -RInE "$PATTERN" crates/recorder-core/src src-tauri/src ui --exclude=update.rs; then
  echo "Network API or URL found outside the update module." >&2
  exit 1
fi

if grep -RIn 'ureq' crates/recorder-core/src src-tauri/src ui --exclude=update.rs; then
  echo "ureq is only allowed in src-tauri/src/update.rs." >&2
  exit 1
fi

if grep -E 'reqwest|hyper::|TcpStream|UdpSocket|fetch\(|native_tls|native-tls' "$UPDATE"; then
  echo "The update module uses a client other than ureq." >&2
  exit 1
fi

urls=$(grep -oE 'https://[^"[:space:]]+' "$UPDATE" | sort -u)
if [ "$urls" != "$ALLOW_URL" ]; then
  echo "Update module URLs must be exactly the allowlisted manifest." >&2
  echo "$urls" >&2
  exit 1
fi

echo "No network APIs in application source."
echo "The only request is GET $ALLOW_URL"
