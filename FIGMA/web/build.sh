#!/bin/sh
# Builds rf for the browser into web/dist (see "Run in the browser" in README.md):
# the WebAssembly binary, its JavaScript glue (wasm-bindgen) and the page.
set -e
cd "$(dirname "$0")/.."
cargo build -p rf-app --release --locked --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-dir web/dist --out-name rf \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/rf.wasm"
cp web/index.html web/dist/
echo "Built web/dist. Serve it, e.g.: python3 -m http.server 8080 -d web/dist"
