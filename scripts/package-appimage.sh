#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

VERSION=""
SKIP_BUILD=0
USE_DOCKER=0
USE_REMOTE=0
BIN_DIR="$REPO_ROOT/target"
MAX_GLIBC="${WASOS_MAX_GLIBC:-2.36}"
BUILD_RECORD=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --docker)
      USE_DOCKER=1
      shift
      ;;
    --remote)
      USE_REMOTE=1
      shift
      ;;
    --build-record)
      BUILD_RECORD="$2"
      shift 2
      ;;
    --bin-dir)
      if [[ $# -lt 2 ]]; then
        echo "Error: falta el directorio para --bin-dir" >&2
        exit 2
      fi
      BIN_DIR="$2"
      shift 2
      ;;
    -h|--help)
      echo "Uso: $0 [VERSION] [--skip-build] [--docker] [--remote] [--bin-dir DIR] [--build-record JSON]"
      exit 0
      ;;
    *)
      if [[ -z "$VERSION" ]]; then
        VERSION="$1"
        shift
      else
        echo "Argumento inesperado: $1" >&2
        exit 2
      fi
      ;;
  esac
done

if [[ -z "$VERSION" ]]; then
  VERSION="$(git describe --tags --always 2>/dev/null || echo v0.1.0)"
fi

if [[ -n "$BUILD_RECORD" && ( "$USE_REMOTE" -eq 1 || "$USE_DOCKER" -eq 1 || "$SKIP_BUILD" -ne 1 ) ]]; then
  echo "Error: --build-record requiere el build ya capturado en este entorno (--skip-build)" >&2
  exit 2
fi

if [[ "$USE_REMOTE" -eq 1 ]]; then
  exec "$REPO_ROOT/scripts/remote-build.sh" appimage "$VERSION"
fi

if [[ "$USE_DOCKER" -eq 1 ]]; then
  if ! command -v docker >/dev/null 2>&1; then
    echo "Error: se requiere 'docker' para --docker" >&2
    exit 1
  fi
  if ! docker info >/dev/null 2>&1; then
    echo "Error: no se puede conectar al demonio de Docker" >&2
    exit 1
  fi
  IMAGE_TAG="wasos-release-bookworm"
  docker build -f "$REPO_ROOT/infra/Dockerfile.release" -t "$IMAGE_TAG" "$REPO_ROOT/infra"
  docker run --rm \
    -v "$REPO_ROOT:/work" \
    -v wasos-bookworm-target:/cargo-target \
    -v wasos-bookworm-cargo:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/cargo-target \
    -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    -e WASOS_MAX_GLIBC="$MAX_GLIBC" \
    -e VERSION="$VERSION" \
    "$IMAGE_TAG" \
    bash -euo pipefail -c '
      cargo build --release --locked -p wasos-app --all-features
      cargo build --release --locked -p wasos-worker --bin wasos-abi-child
      cargo build --release --locked -p wasos-gpu --bin wasos-gpu-child
      cp /cargo-target/release/wasos-app /cargo-target/wasos-desktop
      cp /cargo-target/release/wasos-abi-child /cargo-target/wasos-abi-child
      cp /cargo-target/release/wasos-gpu-child /cargo-target/wasos-gpu-child
      ./scripts/build-media-helper.sh
      ./scripts/package-appimage.sh "$VERSION" --skip-build --bin-dir /cargo-target
      chown "$HOST_UID:$HOST_GID" "/work/dist/WasOS-${VERSION}-x86_64.AppImage" /work/dist/SHA256SUMS.txt
    '
  exit 0
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  ./dev --local release
fi

REQUIRED_FILES=(
  "$BIN_DIR/wasos-desktop"
  "$BIN_DIR/wasos-abi-child"
  "$BIN_DIR/wasos-gpu-child"
  "$BIN_DIR/wasos-media-helper"
  "LICENSE"
)
for f in "${REQUIRED_FILES[@]}"; do
  if [[ ! -f "$f" ]]; then
    echo "Error: falta archivo requerido para el AppImage: $f" >&2
    exit 1
  fi
done

DIST_DIR="$REPO_ROOT/dist"
APPDIR="$DIST_DIR/WasOS.AppDir"
OUT_APPIMAGE="$DIST_DIR/WasOS-${VERSION}-x86_64.AppImage"
SUMS_FILE="$DIST_DIR/SHA256SUMS.txt"

rm -rf "$APPDIR" "$OUT_APPIMAGE"
mkdir -p \
  "$APPDIR/usr/bin" \
  "$APPDIR/usr/lib" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps" \
  "$APPDIR/usr/share/licenses/wasos"

install -m 0755 "$BIN_DIR/wasos-desktop" "$APPDIR/usr/bin/wasos-desktop"
install -m 0755 "$BIN_DIR/wasos-abi-child" "$APPDIR/usr/bin/wasos-abi-child"
install -m 0755 "$BIN_DIR/wasos-gpu-child" "$APPDIR/usr/bin/wasos-gpu-child"
install -m 0755 "$BIN_DIR/wasos-media-helper" "$APPDIR/usr/bin/wasos-media-helper"
install -m 0644 LICENSE "$APPDIR/usr/share/licenses/wasos/LICENSE"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
exec "$HERE/usr/bin/wasos-desktop" --desktop --third-party "$@"
EOF
chmod 0755 "$APPDIR/AppRun"

cat > "$APPDIR/wasos.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=WasOS
Comment=Navegador y entorno de apps WebAssembly aislado
Exec=wasos-desktop
Icon=wasos
Categories=Network;WebBrowser;
Terminal=false
EOF

cat > "$APPDIR/wasos.svg" <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">
  <rect width="128" height="128" rx="24" fill="#111827"/>
  <path d="M26 36l18 56h12l8-28 8 28h12l18-56H89L78 73l-8-27H58l-8 27L39 36z" fill="#38bdf8"/>
</svg>
EOF
cp "$APPDIR/wasos.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/wasos.svg"

should_skip_lib() {
  local base="$1"
  case "$base" in
    linux-vdso*|ld-linux*|libc.so*|libm.so*|libmvec.so*|libdl.so*|libpthread.so*|librt.so*|libresolv.so*|libnss_*|\
    libgcc_s.so*|libstdc++.so*|libasound.so*|libvulkan*|libGL*|libEGL*|libGLES*|libdrm*|libgbm*|\
    libwayland*|libX11*|libxcb*|libXext*|libXrender*|libXfixes*|libXau*|libXdmcp*|\
    libva*|libvdpau*|libOpenCL*|libsystemd*|libdbus*|libfontconfig*|libfreetype*|libexpat*|\
    libglib*|libgobject*|libgio*|libgmodule*|libmount*|libblkid*|libffi*|libpcre2*|libz.so*|libseccomp*)
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

echo "Copiando librerias dinamicas necesarias en usr/lib/..."
for bin in "$APPDIR/usr/bin/wasos-desktop" "$APPDIR/usr/bin/wasos-abi-child" "$APPDIR/usr/bin/wasos-gpu-child" "$APPDIR/usr/bin/wasos-media-helper"; do
  while IFS= read -r line; do
    lib_path="$(awk '{ if ($2 == "=>") print $3 }' <<< "$line")"
    [[ -n "$lib_path" && -f "$lib_path" ]] || continue
    soname="$(awk '{ print $1 }' <<< "$line")"
    [[ "$soname" != */* ]] || continue
    if should_skip_lib "$soname"; then
      continue
    fi
    if [[ ! -e "$APPDIR/usr/lib/$soname" ]]; then
      cp -L "$lib_path" "$APPDIR/usr/lib/$soname"
      chmod 0755 "$APPDIR/usr/lib/$soname"
    fi
  done < <(ldd "$bin")
done

if [[ -n "$BUILD_RECORD" ]]; then
  python3 - "$BUILD_RECORD" "$APPDIR" <<'PY_CHECK'
import hashlib, json, sys
from pathlib import Path
build = json.loads(Path(sys.argv[1]).read_text())["native_inventory"]
appdir = Path(sys.argv[2])
for directory, section in (("usr/bin", "binaries"), ("usr/lib", "libraries")):
    for path in (appdir / directory).iterdir():
        with path.open("rb") as fh:
            h = hashlib.file_digest(fh, "sha256").hexdigest()
        if path.name not in build[section] or h != build[section][path.name]["sha256"]:
            raise SystemExit(f"AppImage: origen sin acreditar o alterado: {path.name}")
PY_CHECK
fi

if ! command -v patchelf >/dev/null 2>&1; then
  echo "Error: se requiere 'patchelf' para fijar RPATH (\$ORIGIN/../lib) en el AppImage" >&2
  exit 1
fi
patchelf --set-rpath '$ORIGIN/../lib' \
  "$APPDIR/usr/bin/wasos-desktop" \
  "$APPDIR/usr/bin/wasos-abi-child" \
  "$APPDIR/usr/bin/wasos-gpu-child" \
  "$APPDIR/usr/bin/wasos-media-helper"
shopt -s nullglob
for lib in "$APPDIR/usr/lib/"*.so*; do
  if [[ -f "$lib" ]]; then
    patchelf --set-rpath '$ORIGIN' "$lib" 2>/dev/null || true
  fi
done
shopt -u nullglob

echo "Verificando techo GLIBC <= ${MAX_GLIBC}..."
if ! command -v objdump >/dev/null 2>&1; then
  echo "Error: se requiere 'objdump' para verificar versiones GLIBC del AppImage" >&2
  exit 1
fi
shopt -s nullglob
for f in "$APPDIR/usr/bin/"* "$APPDIR/usr/lib/"*.so*; do
  [[ -f "$f" ]] || continue
  found_ver="$(objdump -T "$f" 2>/dev/null | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' | sed 's/^GLIBC_//' | sort -uV | tail -n 1 || true)"
  if [[ -n "$found_ver" ]]; then
    highest="$(printf '%s\n%s\n' "$MAX_GLIBC" "$found_ver" | sort -V | tail -n 1)"
    if [[ "$highest" != "$MAX_GLIBC" ]]; then
      echo "Error: $f requiere GLIBC_${found_ver}, superior al límite GLIBC_${MAX_GLIBC}." >&2
      echo "Usa --docker para empaquetar con Debian 12 Bookworm o ajusta WASOS_MAX_GLIBC=${found_ver}." >&2
      exit 1
    fi
  fi
done
shopt -u nullglob

APPIMAGETOOL=""
if command -v appimagetool >/dev/null 2>&1; then
  APPIMAGETOOL="$(command -v appimagetool)"
else
  TOOLS_DIR="$REPO_ROOT/target/tools"
  mkdir -p "$TOOLS_DIR"
  APPIMAGETOOL="$TOOLS_DIR/appimagetool-x86_64.AppImage"
  APPIMAGETOOL_SHA256="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"
  if [[ ! -x "$APPIMAGETOOL" ]]; then
    echo "Descargando appimagetool 1.9.1..."
    curl -fsSL -o "$APPIMAGETOOL" \
      "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage"
    chmod 0755 "$APPIMAGETOOL"
  fi
  echo "${APPIMAGETOOL_SHA256}  ${APPIMAGETOOL}" | sha256sum -c -
fi

if [[ -n "$BUILD_RECORD" ]]; then
  python3 scripts/release-provenance.py appimage-stage --build-record "$BUILD_RECORD" --appdir "$APPDIR" \
    --bin-dir "$BIN_DIR" --out "$DIST_DIR/appimage-native-inventory.json"
fi

ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --no-appstream "$APPDIR" "$OUT_APPIMAGE"
rm -rf "$APPDIR"

(
  cd "$DIST_DIR"
  artifacts=()
  shopt -s nullglob
  for f in *.tar.gz *.AppImage; do
    artifacts+=("$f")
  done
  if [[ "${#artifacts[@]}" -gt 0 ]]; then
    sha256sum "${artifacts[@]}" > "$SUMS_FILE"
    sha256sum -c "$SUMS_FILE"
  fi
)

echo "AppImage generado: $OUT_APPIMAGE"
ls -lh "$OUT_APPIMAGE"
