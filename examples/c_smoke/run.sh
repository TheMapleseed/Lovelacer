#!/bin/sh
# Build liblovelacer and link the C smoke test.
set -eu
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

cc -I"$ROOT/include" "$ROOT/examples/c_smoke/main.c" \
  -L"$LIBDIR" -llovelacer \
  -lpthread -ldl -lm \
  -o "$OUTDIR/c_smoke"

# Prefer dylib load path on macOS / Linux.
export DYLD_LIBRARY_PATH="$LIBDIR${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
export LD_LIBRARY_PATH="$LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
"$OUTDIR/c_smoke"
