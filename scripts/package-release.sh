#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

VERSION=""
SKIP_BUILD=0
DIST_DIR="$REPO_ROOT/dist"
BIN_DIR="$REPO_ROOT/target"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --out-dir)
      DIST_DIR="$2"
      shift 2
      ;;
    --bin-dir)
      BIN_DIR="$2"
      shift 2
      ;;
    -h|--help)
      echo "Uso: $0 [VERSION] [--skip-build] [--out-dir DIR] [--bin-dir DIR]"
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
    echo "Error: falta archivo requerido para el paquete: $f" >&2
    exit 1
  fi
done

PKG_NAME="wasos-${VERSION}-linux-x86_64"
STAGE_DIR="$DIST_DIR/$PKG_NAME"
TARBALL="$DIST_DIR/${PKG_NAME}.tar.gz"
SUMS_FILE="$DIST_DIR/SHA256SUMS.txt"

rm -rf "$STAGE_DIR" "$TARBALL"
mkdir -p "$STAGE_DIR"

install -m 0755 "$BIN_DIR/wasos-desktop" "$STAGE_DIR/wasos-desktop"
install -m 0755 "$BIN_DIR/wasos-abi-child" "$STAGE_DIR/wasos-abi-child"
install -m 0755 "$BIN_DIR/wasos-gpu-child" "$STAGE_DIR/wasos-gpu-child"
install -m 0755 "$BIN_DIR/wasos-media-helper" "$STAGE_DIR/wasos-media-helper"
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

python3 - "$REPO_ROOT" "$STAGE_DIR" "$VERSION" <<'PY'
import hashlib, json, re, subprocess, sys
from pathlib import Path

repo, stage, version = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
profile = json.loads((repo / "scripts" / "release-profile.json").read_text(encoding="utf-8"))

def parse_const(rel: str, name: str) -> int:
    text = (repo / rel).read_text(encoding="utf-8")
    m = re.search(rf"pub const {name}:\s*u16\s*=\s*(\d+)\s*;", text)
    if not m:
        raise SystemExit(f"No se encontró {name} en {rel}")
    return int(m.group(1))

def digest(path: Path) -> dict:
    h = hashlib.sha256()
    size = 0
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
            size += len(chunk)
    return {"sha256": h.hexdigest(), "size_bytes": size}

def cmd_out(*args: str) -> str:
    res = subprocess.run(args, cwd=repo, capture_output=True, text=True, timeout=10, check=True)
    if not res.stdout.strip():
        raise SystemExit(f"Comando sin resultado: {args[0]}")
    return res.stdout.strip()

git = ("git", "-c", f"safe.directory={repo}")
git_revision = cmd_out(*git, "rev-parse", "--verify", "HEAD")
if not re.fullmatch(r"[0-9a-f]{40}", git_revision):
    raise SystemExit("No se pudo identificar el commit exacto")
source_dirty = bool(subprocess.check_output([*git, "--no-optional-locks", "status", "--porcelain"], cwd=repo, text=True).strip())

manifest = {
    "schema_version": 1,
    "version": version,
    "profile_id": profile["profile_id"],
    "platform": "linux-x86_64",
    "git_revision": git_revision,
    "source_dirty": source_dirty,
    "rustc_version": cmd_out("rustc", "--version"),
    "protocol_versions": {
        "abi_ipc": parse_const("crates/wasos-worker/src/abi_ipc.rs", "ABI_IPC_VERSION"),
        "media_helper": parse_const("crates/wasos-media/src/protocol.rs", "HELPER_PROTOCOL_VERSION"),
    },
    "binaries": {
        name: digest(stage / name)
        for name in profile.get("binaries", {}).get(
            "required",
            ("wasos-desktop", "wasos-abi-child", "wasos-gpu-child", "wasos-media-helper"),
        )
    },
    "files": {
        name: digest(stage / name)
        for name in ("LICENSE", "run-wasos.sh", "README.md", "RELEASE_NOTES.md")
        if (stage / name).is_file()
    },
}
(stage / "manifest.json").write_text(
    json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
)
PY

tar -C "$DIST_DIR" -czf "$TARBALL" "$PKG_NAME"
(
  cd "$DIST_DIR"
  sha256sum "${PKG_NAME}.tar.gz" > "$SUMS_FILE"
  sha256sum -c "$SUMS_FILE"
)
rm -rf "$STAGE_DIR"

python3 "$REPO_ROOT/scripts/verify-release-package.py" \
  "$TARBALL" \
  --profile "$REPO_ROOT/scripts/release-profile.json" \
  --sums "$SUMS_FILE"

echo "Paquete generado: $TARBALL"
echo "Checksums:        $SUMS_FILE"
