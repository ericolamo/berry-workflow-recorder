#!/usr/bin/env bash
# The installed app must not construct a child process except through
# recorder_core::command, which sets CREATE_NO_WINDOW on Windows.
# A raw Command::new (or a Tauri sidecar spawn) would flash a console.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! grep -q 'windows_subsystem = "windows"' src-tauri/src/main.rs; then
  echo "src-tauri/src/main.rs must set windows_subsystem = \"windows\" for release builds." >&2
  exit 1
fi

hits="$(grep -RInE --include='*.rs' \
  'std::process::Command::new|tokio::process::Command::new|(Command|Proc)::new\(|::new_sidecar\(' \
  src-tauri crates \
  | grep -v 'crates/recorder-core/src/spawn.rs:' || true)"

if [[ -n "$hits" ]]; then
  echo "Child processes must be built with recorder_core::command so Windows sets CREATE_NO_WINDOW." >&2
  echo "$hits" >&2
  exit 1
fi

echo "No raw process spawns outside the hidden-command helper."
