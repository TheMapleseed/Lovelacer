#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
cargo build -p lovelacer-ffi
cc -Iinclude examples/c_host/main.c \
  -L target/debug -llovelacer -lpthread -ldl -lm \
  -o target/c_host
./target/c_host
