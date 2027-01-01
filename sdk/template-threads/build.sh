#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")"
export RUSTFLAGS='-Zunstable-target-features -Ctarget-feature=+atomics,+bulk-memory,+mutable-globals -Clink-arg=--shared-memory -Clink-arg=--import-memory=wasos_v1,memory -Clink-arg=--max-memory=67108864 -Clink-arg=--export-memory'
cargo +nightly build --locked -Zbuild-std=core,alloc --release --target wasm32-unknown-unknown "$@"
