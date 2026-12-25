#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

VERSION=""
SKIP_BUILD=0

for arg in "$@"; do
  case "$arg" in
    --skip-build)
      SKIP_BUILD=1
      ;;
    -h|--help)
      echo "Uso: $0 [VERSION] [--skip-build]"
      exit 0
      ;;
    *)
      if [[ -z "$VERSION" ]]; then
        VERSION="$arg"
      else
        echo "Argumento inesperado: $arg" >&2
        exit 2
      fi
      ;;
  esac
done

if [[ -z "$VERSION" ]]; then
  VERSION="$(git describe --tags --always 2>/dev/null || echo v0.1.0)"
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  ./dev --local release
fi

REQUIRED_FILES=(
  "target/wasos-desktop"
  "target/wasos-abi-child"
  "target/wasos-media-helper"
  "LICENSE"
)
for f in "${REQUIRED_FILES[@]}"; do
  if [[ ! -f "$f" ]]; then
    echo "Error: falta archivo requerido para el paquete: $f" >&2
    exit 1
  fi
done

PKG_NAME="wasos-${VERSION}-linux-x86_64"
DIST_DIR="$REPO_ROOT/dist"
STAGE_DIR="$DIST_DIR/$PKG_NAME"
TARBALL="$DIST_DIR/${PKG_NAME}.tar.gz"
SUMS_FILE="$DIST_DIR/SHA256SUMS.txt"

rm -rf "$STAGE_DIR" "$TARBALL"
mkdir -p "$STAGE_DIR"

install -m 0755 target/wasos-desktop "$STAGE_DIR/wasos-desktop"
install -m 0755 target/wasos-abi-child "$STAGE_DIR/wasos-abi-child"
install -m 0755 target/wasos-media-helper "$STAGE_DIR/wasos-media-helper"
install -m 0644 LICENSE "$STAGE_DIR/LICENSE"

if [[ -f README.md ]]; then
  install -m 0644 README.md "$STAGE_DIR/README.md"
fi
if [[ -f docs/DECISION_PUBLICACION.md ]]; then
  install -m 0644 docs/DECISION_PUBLICACION.md "$STAGE_DIR/RELEASE_NOTES.md"
fi

cat > "$STAGE_DIR/run-wasos.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
exec "$HERE/wasos-desktop" --desktop --third-party "$@"
EOF
chmod 0755 "$STAGE_DIR/run-wasos.sh"

tar -C "$DIST_DIR" -czf "$TARBALL" "$PKG_NAME"
(
  cd "$DIST_DIR"
  sha256sum "${PKG_NAME}.tar.gz" > "$SUMS_FILE"
  sha256sum -c "$SUMS_FILE"
)
rm -rf "$STAGE_DIR"

echo "Paquete generado: $TARBALL"
echo "Checksums:        $SUMS_FILE"
