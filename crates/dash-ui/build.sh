#!/usr/bin/env bash
# Builds the page into dist/: index.html, start.js, dash-ui.js, dash-ui_bg.wasm, style.css, icon.svg.
# Needs: rustup target add wasm32-unknown-unknown
set -euo pipefail
cd "$(dirname "$0")"
version=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | tail -n1 | cut -d'"' -f2)
bindgen=${WASM_BINDGEN:-wasm-bindgen}
if [ "$("$bindgen" --version 2>/dev/null || true)" != "wasm-bindgen $version" ]; then
  # The tool must match the library exactly, so this copy is kept beside the build, not in ~/.cargo/bin.
  bindgen=target/tools/bin/wasm-bindgen
  if [ "$("$bindgen" --version 2>/dev/null || true)" != "wasm-bindgen $version" ]; then
    cargo install wasm-bindgen-cli --version "$version" --locked --root target/tools
  fi
fi
cargo build --release --locked --target wasm32-unknown-unknown --target-dir target
rm -rf dist
"$bindgen" --target web --no-typescript --remove-name-section --remove-producers-section --out-dir dist target/wasm32-unknown-unknown/release/dash-ui.wasm
cp static/* dist/
ls -l dist
