#!/usr/bin/env bash
# Builds the SolidCraft plugin package in solidcraft-fdm-threads/, and with --zip the
# installable solidcraft-fdm-threads-<version>.zip beside it.
# Needs: rustup (plugin/crate/rust-toolchain.toml installs the toolchain and the wasm
# target) and wasm-tools (cargo install wasm-tools --locked). Works in Git Bash on Windows.
# Then check and test it with SolidCraft:
#   solidcraft-cli plugin check plugin/solidcraft-fdm-threads
#   solidcraft-cli plugin test plugin/solidcraft-fdm-threads --require-cases
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
pkg="$here/solidcraft-fdm-threads"
export PATH="$HOME/.cargo/bin:$PATH"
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
  version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
  zip="$here/solidcraft-fdm-threads-$version.zip"
  rm -f "$zip"
  # The package's tests/ stay out of the zip. cargo builds the zip, so no zip tool is needed.
  cargo run --quiet --bin package -- "$zip" "$pkg/plugin.json" "$pkg/solidcraft-fdm-threads.wasm"
  echo "built $zip"
fi
echo "built $pkg"
