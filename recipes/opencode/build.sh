#!/usr/bin/env bash
set -euo pipefail
SRC="$SRCDIR/data/data/com.termux/files/usr/bin/opencode"
if [ ! -f "$SRC" ]; then
  echo "opencode binary not found in deb payload" >&2
  exit 1
fi
mkdir -p "$STAGE/bin" "$STAGE/share/doc/opencode"
install -m 0755 "$SRC" "$STAGE/bin/opencode"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
install -m 0644 "$SCRIPT_DIR/LICENSE" "$STAGE/share/doc/opencode/LICENSE"
