#!/usr/bin/env bash
# El árbol remoto ~/wasos/src es un espejo desechable del código local.
set -euo pipefail
cd "$(dirname "$0")/.."
mode=${1:-build}
case "$mode" in
    build|release|test|browser|check|status|wasm|fast-gate|gate|appimage) ;;
    case) [[ $# -ge 3 && -n "$2" && -n "$3" ]] || { echo "Faltan paquete y caso" >&2; exit 2; } ;;
    *) echo "Uso: $0 [build|release|test|browser|check|status|wasm|fast-gate|gate|appimage|case]" >&2; exit 2 ;;
esac
builder=$PWD/infra/builder
for file in inventory.ini known_hosts private/id_ed25519; do
    [[ -s "$builder/$file" ]] || { echo "Falta infra/builder/$file. Consulta docs/DESARROLLO.md" >&2; exit 1; }
done
ip=$(awk '/^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+ / {print $1}' "$builder/inventory.ini")
[[ $ip =~ ^192\.168\.1\.[0-9]+$ ]] || exit 1
remote=${WASOS_REMOTE_USER:-$USER}@$ip
opts=(-F /dev/null -i "$builder/private/id_ed25519" -o IdentitiesOnly=yes -o ConnectTimeout=8 -o BatchMode=yes -o StrictHostKeyChecking=yes -o "UserKnownHostsFile=$builder/known_hosts" -o ServerAliveInterval=30)
if [[ $mode == status ]]; then
    exec ssh "${opts[@]}" "$remote" 'set -e; hostname; rustc -V; nproc; free -h; mountpoint -q /mnt/wasos-tmp; df -h / /mnt/wasos-tmp'
fi
printf -v transport '%q ' ssh "${opts[@]}"
mkdir -p target
exec 9>target/remote-build.lock
flock -n 9 || { echo "Ya hay un trabajo remoto en curso" >&2; exit 1; }
rsync -a --checksum --safe-links --delete -e "$transport" \
    --include='/.cargo/' --include='/.cargo/config.toml' --include='/.github/***' --include='/Cargo.toml' --include='/Cargo.lock' --include='/LICENSE' --include='/dev' \
    --include='/crates/***' --include='/fixtures/***' --include='/www/***' \
    --include='/examples/***' --include='/scripts/***' --include='/docs/***' --include='/infra/' --include='/infra/Dockerfile.release' --include='/infra/nginx.conf' --exclude='/sdk/target/***' --include='/sdk/***' --exclude='/ROADMAP_DONE.md' --include='/*.md' --exclude='*' \
    ./ "$remote:wasos/src/"
if [[ $mode == appimage ]]; then
    version="${2:-$(git describe --tags --always 2>/dev/null || echo v0.1.0)}"
    printf -v qver '%q' "$version"
    ssh "${opts[@]}" "$remote" "cd ~/wasos/src && CARGO_BUILD_JOBS=24 ./scripts/package-appimage.sh $qver --docker"
    mkdir -p dist
    rsync -a -e "$transport" "$remote:wasos/src/dist/WasOS-${version}-x86_64.AppImage" dist/
    (
        cd dist
        shopt -s nullglob
        artifacts=(*.tar.gz *.AppImage)
        if [[ "${#artifacts[@]}" -gt 0 ]]; then
            sha256sum "${artifacts[@]}" > SHA256SUMS.txt
            sha256sum -c SHA256SUMS.txt
        fi
    )
    echo "AppImage remoto descargado: dist/WasOS-${version}-x86_64.AppImage"
    exit 0
fi
jobs=10
threads=2
if [[ $mode == build || $mode == release ]]; then
    jobs=24
elif [[ $mode == test || $mode == fast-gate || $mode == gate || $mode == case ]]; then
    # Hasta ocho retiradas simultáneas con tres trabajos de Cargo cada una.
    jobs=3
    threads=8
fi
printf -v args '%q ' "${@:-build}"
ssh "${opts[@]}" "$remote" "cd ~/wasos/src && mountpoint -q /mnt/wasos-tmp &&
    TMPDIR=/mnt/wasos-tmp CARGO_TARGET_DIR=\$HOME/wasos/target CARGO_BUILD_JOBS=$jobs RUST_TEST_THREADS=$threads ./scripts/build-workflow.sh $args"
if [[ $mode == build || $mode == release ]]; then
    rsync -a -e "$transport" "$remote:wasos/src/target/wasos-desktop" target/wasos-desktop
    rsync -a -e "$transport" "$remote:wasos/src/target/wasos-abi-child" target/wasos-abi-child
    rsync -a -e "$transport" "$remote:wasos/src/target/wasos-gpu-child" target/wasos-gpu-child
    rsync -a -e "$transport" "$remote:wasos/target/wasos-media-helper" target/wasos-media-helper
    echo "Ejecuta ./dev run"
elif [[ $mode == wasm ]]; then
    rsync -a --checksum -e "$transport" --include='*.wasm' --exclude='*' "$remote:wasos/src/www/" www/
fi
