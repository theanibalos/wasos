#!/usr/bin/env bash
# La misma secuencia se ejecuta en el equipo elegido por ./dev.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
export RUST_TEST_THREADS=${RUST_TEST_THREADS:-1}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}

check_workspace() {
    cargo fmt --all -- --check
    cargo check --workspace --locked
    python3 scripts/check-build-profiles.py -v
    python3 scripts/test-dev.py -v
    python3 scripts/test-deps-audit.py -v
    python3 scripts/test-fuzz.py -v
    python3 scripts/check-release-gate.py --quiet
    python3 scripts/gen-ai-context.py --check
}
test_browser() {
    cargo test --locked -p wasos-app --all-features --test browser
}
test_workspace() {
    cargo fetch --locked
    ./scripts/test-cached.sh --workspace --locked --no-fail-fast
}
case "$1" in
    build)
        cargo build --locked -p wasos-app --all-features
        mkdir -p target
        cp "$CARGO_TARGET_DIR/debug/wasos-app" "target/wasos-desktop.$$"
        mv "target/wasos-desktop.$$" target/wasos-desktop
        ./scripts/build-media-helper.sh ;;
    wasm) sh examples/build.sh ;;
    check) check_workspace ;;
    browser) test_browser ;;
    test) test_workspace ;;
    gate) check_workspace; test_browser; cargo test --locked -p wasos-app --all-features --test release; test_workspace ;;
    case)
        shift
        [[ $# -ge 2 && -n "$1" && -n "$2" && $2 != -* ]] || { echo "Faltan paquete y caso" >&2; exit 2; }
        log=$(mktemp)
        trap 'rm -f "$log"' EXIT
        cargo test --locked -p "$@" | tee "$log"
        grep -Eq '^test result: ok\. [1-9][0-9]* passed' "$log" || {
            echo "Ninguna prueba pasó con el filtro indicado" >&2
            exit 1
        } ;;
    *) exit 2 ;;
esac
