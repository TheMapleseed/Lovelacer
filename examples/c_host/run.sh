#!/usr/bin/env bash
# Build liblovelacer and link the C host sample.
set -euo pipefail
ROOT="$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
cargo build -p lovelacer-ffi

TARGET_DIR="${CARGO_TARGET_DIR:-}"
if [ -z "$TARGET_DIR" ]; then
  TARGET_DIR="$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
fi
LIBDIR="$TARGET_DIR/debug"
OUTDIR="$TARGET_DIR"
mkdir -p "$OUTDIR"

cc -I"$ROOT/include" "$ROOT/examples/c_host/main.c" \
  -L"$LIBDIR" -llovelacer \
  -lpthread -ldl -lm \
  -o "$OUTDIR/c_host"

export DYLD_LIBRARY_PATH="$LIBDIR${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
export LD_LIBRARY_PATH="$LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
"$OUTDIR/c_host"
