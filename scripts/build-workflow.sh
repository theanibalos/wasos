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
    cargo fmt --manifest-path sdk/Cargo.toml --all -- --check
    cargo check --manifest-path sdk/Cargo.toml -p wasos-sdk --locked
    cargo check --manifest-path sdk/Cargo.toml --workspace --target wasm32-unknown-unknown --locked
    python3 scripts/check-build-profiles.py -v
    python3 scripts/test-dev.py -v
    python3 scripts/test-docs.py -v
    python3 scripts/test-deps-audit.py -v
    python3 scripts/test-release-provenance.py -v
    python3 scripts/test-fuzz.py -v
    python3 scripts/test-ai-context.py -v
    python3 scripts/check-release-gate.py --quiet
    python3 scripts/gen-ai-context.py --check
}
test_browser() {
    cargo test --locked -p wasos-app --all-features --test browser
}
test_workspace() {
    cargo fetch --locked
    ./scripts/test-cached.sh --workspace --locked --no-fail-fast
    cargo test --manifest-path sdk/Cargo.toml -p wasos-sdk --locked
}
# El host de pruebas prefiere el hijo del perfil de Cargo. Un test de
# wasos-app por sí solo no recompila los binarios de wasos-worker.
case "$1:${2:-}" in
    browser:*|test:*|fast-gate:*|gate:*|case:wasos-app)
        cargo build --locked -p wasos-worker --bin wasos-abi-child
        cargo build --locked -p wasos-gpu --bin wasos-gpu-child ;;
esac
case "$1" in
    build)
        cargo build --locked -p wasos-app --all-features
        cargo build --locked -p wasos-worker --bin wasos-abi-child
        cargo build --locked -p wasos-gpu --bin wasos-gpu-child
        mkdir -p target
        cp "$CARGO_TARGET_DIR/debug/wasos-app" "target/wasos-desktop.$$"
        strip --strip-unneeded "target/wasos-desktop.$$" 2>/dev/null || true
        mv "target/wasos-desktop.$$" target/wasos-desktop
        cp "$CARGO_TARGET_DIR/debug/wasos-abi-child" "target/wasos-abi-child.$$"
        strip --strip-unneeded "target/wasos-abi-child.$$" 2>/dev/null || true
        mv "target/wasos-abi-child.$$" target/wasos-abi-child
        cp "$CARGO_TARGET_DIR/debug/wasos-gpu-child" "target/wasos-gpu-child.$$"
        strip --strip-unneeded "target/wasos-gpu-child.$$" 2>/dev/null || true
        mv "target/wasos-gpu-child.$$" target/wasos-gpu-child
        ./scripts/build-media-helper.sh ;;
    release)
        cargo build --release --locked -p wasos-app --all-features
        cargo build --release --locked -p wasos-worker --bin wasos-abi-child
        cargo build --release --locked -p wasos-gpu --bin wasos-gpu-child
        mkdir -p target
        cp "$CARGO_TARGET_DIR/release/wasos-app" "target/wasos-desktop.$$"
        mv "target/wasos-desktop.$$" target/wasos-desktop
        cp "$CARGO_TARGET_DIR/release/wasos-abi-child" "target/wasos-abi-child.$$"
        mv "target/wasos-abi-child.$$" target/wasos-abi-child
        cp "$CARGO_TARGET_DIR/release/wasos-gpu-child" "target/wasos-gpu-child.$$"
        mv "target/wasos-gpu-child.$$" target/wasos-gpu-child
        ./scripts/build-media-helper.sh ;;
    wasm) sh examples/build.sh ;;
    check) check_workspace ;;
    browser) test_browser ;;
    test) test_workspace ;;
    fast-gate)
        check_workspace
        test_browser
        cargo test --locked -p wasos-app --all-features --test abi_process -- --test-threads=1
        cargo test --locked -p wasos-app --all-features --test security_network -- --test-threads=1
        cargo test --locked -p wasos-app --all-features --test nav --test release ;;
    gate)
        check_workspace
        test_browser
        cargo test --locked -p wasos-app --all-features --test abi_process -- --test-threads=1
        cargo test --locked -p wasos-app --all-features --test security_network -- --test-threads=1
        cargo test --locked -p wasos-app --all-features --test nav --test release
        cargo test --locked -p wasos-app --all-features --test media -- --test-threads=1
        cargo test --locked -p wasos-app --all-features --test stability -- --test-threads=1
        test_workspace ;;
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
