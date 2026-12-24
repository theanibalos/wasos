#!/usr/bin/env python3
"""Ejecutor del arnés externo de fuzzing de WasOS (FZ01).

Copia el manifiesto del arnés (reescribiendo rutas relativas a absolutas),
`src/main.rs` y el `Cargo.lock` raíz hacia `<CARGO_TARGET_DIR>/fuzz-stage/`
para no crear lockfiles ni artefactos dentro de `scripts/fuzz/` ni tocar el
workspace raíz ni los binarios de producción.
"""
import argparse
from datetime import datetime, timezone
import os
from pathlib import Path
import shutil
import subprocess
import sys

REPO = Path(__file__).resolve().parents[1]
HARNESS_DIR = REPO / "scripts" / "fuzz"
DEFAULT_CORPUS = HARNESS_DIR / "corpus"


def stage_and_build() -> Path:
    cargo_target_env = os.environ.get("CARGO_TARGET_DIR")
    base_target = Path(cargo_target_env) if cargo_target_env else (REPO / "target")
    stage_dir = base_target / "fuzz-stage"
    stage_src = stage_dir / "src"
    fuzz_target_dir = base_target / "fuzz"

    stage_src.mkdir(parents=True, exist_ok=True)
    manifest = (HARNESS_DIR / "Cargo.toml").read_text(encoding="utf-8")
    manifest = manifest.replace("../../crates/", f"{(REPO / 'crates').as_posix()}/")
    stage_manifest = stage_dir / "Cargo.toml"
    if not stage_manifest.exists() or stage_manifest.read_text(encoding="utf-8") != manifest:
        stage_manifest.write_text(manifest, encoding="utf-8")

    src_main = (HARNESS_DIR / "src" / "main.rs").read_bytes()
    dst_main = stage_src / "main.rs"
    if not dst_main.exists() or dst_main.read_bytes() != src_main:
        dst_main.write_bytes(src_main)

    root_lock = (REPO / "Cargo.lock").read_bytes()
    stage_lock = stage_dir / "Cargo.lock"
    if not stage_lock.exists() or stage_lock.read_bytes() != root_lock:
        stage_lock.write_bytes(root_lock)

    cmd = [
        "cargo",
        "build",
        "--manifest-path",
        str(stage_manifest),
        "--offline",
        "--target-dir",
        str(fuzz_target_dir),
    ]
    res = subprocess.run(cmd, cwd=REPO, capture_output=True, text=True)
    if res.returncode != 0:
        sys.stderr.write(res.stdout)
        sys.stderr.write(res.stderr)
        raise SystemExit(res.returncode)

    exe_name = "wasos-fuzz-harness.exe" if os.name == "nt" else "wasos-fuzz-harness"
    return fuzz_target_dir / "debug" / exe_name


def default_nightly_seed() -> int:
    today = datetime.now(timezone.utc).strftime("%Y%m%d")
    return int(today)


def main() -> int:
    parser = argparse.ArgumentParser(description="Arnés externo de fuzzing WasOS (FZ01)")
    parser.add_argument(
        "--mode",
        choices=("short", "nightly", "replay", "fuzz", "replay-file"),
        default="short",
    )
    parser.add_argument("--target", default="all")
    parser.add_argument("--corpus", default=str(DEFAULT_CORPUS))
    parser.add_argument("--input", default=None)
    parser.add_argument("--iterations", type=int, default=None)
    parser.add_argument("--seed", type=int, default=None)
    parser.add_argument("--max-seconds", type=int, default=None)
    parser.add_argument("--artifacts", default=None)
    parser.add_argument("--report", default=None)
    parser.add_argument("--synthetic-fault-token", default=None)
    args = parser.parse_args()

    exe = stage_and_build()

    if args.mode == "short":
        subcmd = "fuzz"
        iterations = 128 if args.iterations is None else args.iterations
        seed = 1 if args.seed is None else args.seed
        max_seconds = 30 if args.max_seconds is None else args.max_seconds
    elif args.mode == "nightly":
        subcmd = "fuzz"
        iterations = 10_000 if args.iterations is None else args.iterations
        seed = default_nightly_seed() if args.seed is None else args.seed
        max_seconds = 180 if args.max_seconds is None else args.max_seconds
    else:
        subcmd = args.mode
        iterations = 128 if args.iterations is None else args.iterations
        seed = 1 if args.seed is None else args.seed
        max_seconds = 30 if args.max_seconds is None else args.max_seconds

    cmd = [
        str(exe),
        subcmd,
        "--target",
        args.target,
        "--corpus",
        args.corpus,
        "--iterations",
        str(iterations),
        "--seed",
        str(seed),
        "--max-seconds",
        str(max_seconds),
    ]
    if args.input is not None:
        cmd.extend(["--input", args.input])
    if args.artifacts is not None:
        cmd.extend(["--artifacts", args.artifacts])
    if args.report is not None:
        cmd.extend(["--report", args.report])
    if args.synthetic_fault_token is not None:
        cmd.extend(["--synthetic-fault-token", args.synthetic_fault_token])

    res = subprocess.run(cmd, cwd=REPO)
    return res.returncode


if __name__ == "__main__":
    raise SystemExit(main())
