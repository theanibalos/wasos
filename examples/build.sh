#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mkdir -p www
tmp=$(mktemp -d www/.build.XXXXXX)
trap 'rm -rf "$tmp"' EXIT
for source in examples/*/main.rs; do
    name=$(basename "$(dirname "$source")")
    rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib \
        -C opt-level=s -C panic=abort -C strip=symbols "$source" -o "$tmp/$name.wasm"
done
for file in "$tmp"/*.wasm; do
    mv "$file" www/
done
