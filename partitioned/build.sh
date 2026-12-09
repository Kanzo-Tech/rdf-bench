#!/bin/sh
# The wasm the workers load, into web/pkg. Needs a wasm-capable clang and wasm-bindgen-cli 0.2.120.
set -e
cd "$(dirname "$0")"
CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar \
  cargo build --release --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir web/pkg target/wasm32-unknown-unknown/release/partitioned.wasm
