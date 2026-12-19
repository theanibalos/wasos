#!/usr/bin/env bash
# Ejecutar dentro del servidor privado de test-cached.sh.
set -euo pipefail
probe=$(mktemp -d "${TMPDIR:-/tmp}/wasos-probe.XXXXXXXX")
trap 'rm -rf -- "$probe"' EXIT

build_copy() {
    local dir="$probe/$1"
    mkdir -p "$dir/src"
    cat > "$dir/Cargo.toml" <<'TOML'
[workspace]
[package]
name = "cache-probe"
version = "0.1.0"
edition = "2024"
[dependencies]
cfg-if = "1"
TOML
    printf '%s\n' "$2" > "$dir/src/lib.rs"
    mkdir -p "$dir/.cargo"
    printf '[build]\ntarget-dir = "target"\n' > "$dir/.cargo/config.toml"
    (cd "$dir" && unset CARGO_TARGET_DIR && CARGO_INCREMENTAL=0 cargo build --offline)
}

hits() {
    "$RUSTC_WRAPPER" --show-stats | awk '$1=="Cache" && $2=="hits" && NF==3 { print $3 }'
}

cache_reuse() {
    build_copy one 'pub const FIRST: u8 = 1;'
    local before after
    before=$(hits)
    build_copy two 'pub const SECOND: u8 = 2;'
    after=$(hits)
    [[ -f "$probe/one/target/debug/libcache_probe.rlib" ]]
    [[ -f "$probe/two/target/debug/libcache_probe.rlib" ]]
    [[ $before =~ ^[0-9]+$ && $after =~ ^[0-9]+$ && $after -gt $before ]]
    echo "cache_reuse ok ($before -> $after)"
}

cache_rejects_stale() {
    mv "$probe/two/target" "$probe/previous-target"
    if build_copy two 'compile_error!("wasos-stale-probe");' >"$probe/error" 2>&1; then
        echo 'Se aceptó una compilación inválida' >&2
        exit 1
    fi
    grep -q '^error: wasos-stale-probe' "$probe/error"
    echo 'cache_rejects_stale ok'
}

cache_reuse
cache_rejects_stale
