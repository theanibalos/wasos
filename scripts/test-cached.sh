#!/usr/bin/env bash
# Sin argumentos ejecuta la regresión completa. Los argumentos se pasan a cargo test.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4} RUST_TEST_THREADS=${RUST_TEST_THREADS:-1}
if (( $# == 0 )); then set -- --workspace --locked; fi

cache_bin=$(command -v sccache || true)
if [[ -z $cache_bin && -x "$PWD/target/tools/sccache" ]]; then
    cache_bin="$PWD/target/tools/sccache"
fi
if [[ -z $cache_bin || -n ${RUSTC_WRAPPER:-} || ${WASOS_CACHE:-1} == 0 ]]; then
    echo 'Sin caché de WasOS. Se conserva la configuración de Cargo.' >&2
    if [[ $1 == --verify ]]; then exit 1; fi
    exec cargo test "$@"
fi

# Socket exclusivo por ejecución. Las copias conservan su propio CARGO_TARGET_DIR.
server=$(mktemp -d /tmp/wasos-cache.XXXXXXXX)
trap 'rm -rf -- "$server"' EXIT
export RUSTC_WRAPPER="$cache_bin" SCCACHE_SERVER_UDS="$server/socket"
export WASOS_REMOVAL_CACHE=1
export SCCACHE_DIR="$PWD/target/wasos-sccache" SCCACHE_CACHE_SIZE=2G
"$cache_bin" --start-server
finish() {
    "$cache_bin" --stop-server || echo 'No se pudo detener sccache' >&2
    rm -rf -- "$server"
}
trap finish EXIT
if [[ $1 == --verify ]]; then
    bash scripts/check-build-cache.sh
else
    cargo test "$@"
fi
