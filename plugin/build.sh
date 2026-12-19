#!/usr/bin/env bash
# Builds the SolidCraft plugin package in solidcraft-fdm-threads/.
# Needs: rustup target add wasm32-unknown-unknown; cargo install wasm-tools.
# Then check and test it with SolidCraft:
#   solidcraft-cli plugin check solidcraft-fdm-threads
#   solidcraft-cli plugin test solidcraft-fdm-threads
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
pkg="$here/solidcraft-fdm-threads"
cd "$here/crate"
cargo run --quiet --bin manifest > "$pkg/plugin.json"
cargo test --quiet
cargo build --quiet --release --lib --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/solidcraft_fdm_threads.wasm \
  -o "$pkg/solidcraft-fdm-threads.wasm"
if wasm-tools component wit "$pkg/solidcraft-fdm-threads.wasm" | grep -q 'import wasi:'; then
  echo "error: the component imports WASI, which SolidCraft refuses" >&2
  exit 1
fi
if [[ "${1:-}" == "--zip" ]]; then
  version="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$pkg/plugin.json")"
  rm -f "$here/solidcraft-fdm-threads-$version.zip"
  (cd "$pkg" && zip -q "$here/solidcraft-fdm-threads-$version.zip" plugin.json solidcraft-fdm-threads.wasm)
  echo "built $here/solidcraft-fdm-threads-$version.zip"
fi
echo "built $pkg"
