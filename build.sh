#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown
cp -f target/wasm32-unknown-unknown/release/screen_crop.wasm web/screen_crop.wasm
