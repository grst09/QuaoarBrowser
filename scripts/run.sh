#!/usr/bin/env bash
# Build and run Quaoar on Linux. CEF (Chromium) binaries are downloaded once
# into $CEF_PATH (default ~/.local/share/cef) on the first build, ~2 GB.
# Extra arguments go to the browser, e.g. scripts/run.sh --url=https://example.com
set -euo pipefail
cd "$(dirname "$0")/.."
export CEF_PATH="${CEF_PATH:-$HOME/.local/share/cef}"
cargo build -p quaoar ${RELEASE:+--release}
cef_dir=$(ls -d "$CEF_PATH"/*/*/ | head -n1)
profile=${RELEASE:+release}
exec env LD_LIBRARY_PATH="$cef_dir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
  "target/${profile:-debug}/quaoar" "$@"
