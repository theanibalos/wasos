#!/usr/bin/env python3
"""Instalador, actualizador y recuperación atómica para paquetes REL03 (REL05)."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

SCRIPT_DIR = Path(__file__).resolve().parent
REPO = SCRIPT_DIR.parent
DEFAULT_PROFILE = SCRIPT_DIR / "release-profile.json"


def _load_verifier():
    spec = importlib.util.spec_from_file_location(
        "verify_release_package", SCRIPT_DIR / "verify-release-package.py"
    )
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def atomic_symlink(target_rel: str, link_path: Path) -> None:
    tmp_link = link_path.parent / f".{link_path.name}.tmp.{os.getpid()}"
    if tmp_link.exists() or tmp_link.is_symlink():
        tmp_link.unlink()
    os.symlink(target_rel, tmp_link)
    os.replace(tmp_link, link_path)


def verify_installed_dir(install_dir: Path, profile_path: Path) -> dict:
    verifier = _load_verifier()
    reasons: list[str] = []
    manifest_path = install_dir / "manifest.json"
    if not manifest_path.is_file():
        return {"status": "BLOCKED", "reasons": [f"MISSING_MANIFEST: {manifest_path}"]}
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return {"status": "BLOCKED", "reasons": [f"INVALID_MANIFEST: {exc}"]}

    profile = json.loads(profile_path.read_text(encoding="utf-8"))
    if manifest.get("profile_id") != profile.get("profile_id"):
        reasons.append("PROFILE_ID_MISMATCH")

    binaries = manifest.get("binaries", {})
    if set(binaries.keys()) != set(verifier.REQUIRED_BINARIES):
        reasons.append("INVALID_BINARY_SET")
    else:
        for name, meta in binaries.items():
            full = install_dir / name
            if not full.is_file():
                reasons.append(f"MISSING_BINARY: {name}")
                continue
            sha, size = verifier.sha256_file(full)
            if sha != meta.get("sha256") or size != meta.get("size_bytes"):
                reasons.append(f"BINARY_TAMPERED: {name}")

    if not reasons:
        desktop = install_dir / "wasos-desktop"
        env = dict(os.environ)
        env.pop("WASOS_ABI_LOCAL", None)
        env.pop("WASOS_GPU_LOCAL", None)
        try:
            proc = subprocess.run(
                [str(desktop), "--desktop", "--third-party", "--check-profile"],
                env=env,
                capture_output=True,
                text=True,
                timeout=15,
            )
            if proc.returncode != 0:
                reasons.append(f"PROFILE_CHECK_FAILED: {proc.stderr.strip()}")
            else:
                ids = json.loads(proc.stdout.strip())
                if ids != profile.get("providers", {}).get("desktop_ids"):
                    reasons.append(f"DESKTOP_PROFILE_MISMATCH: {ids!r}")
        except (OSError, subprocess.SubprocessError, json.JSONDecodeError) as exc:
            reasons.append(f"PROFILE_CHECK_ERROR: {exc}")

    return {
        "status": "PASS" if not reasons else "BLOCKED",
        "version": manifest.get("version"),
        "install_dir": str(install_dir),
        "reasons": reasons,
    }


def cmd_install(args: argparse.Namespace) -> int:
    verifier = _load_verifier()
    tarball = args.tarball.resolve()
    profile = args.profile.resolve()
    prefix = args.prefix.resolve()
    sums = args.sums.resolve() if args.sums else None

    if sums is None and not args.no_sums:
        cand = tarball.parent / "SHA256SUMS.txt"
        if cand.is_file():
            sums = cand

    require_sig = not args.allow_unsigned
    sig = args.sig.resolve() if args.sig else None
    if sig is None and sums is not None and require_sig:
        cand_sig = Path(f"{sums}.sig")
        if cand_sig.is_file():
            sig = cand_sig
    pubkey = args.pubkey.resolve() if args.pubkey else None

    report = verifier.verify_package(
        tarball=tarball,
        profile_path=profile,
        sums_path=sums,
        expected_abi_ipc=2,
        expected_media_helper=1,
        sig_path=sig,
        pubkey_path=pubkey,
        require_signature=require_sig,
    )
    if report["status"] != "PASS":
        sys.stdout.write(json.dumps({"status": "BLOCKED", "phase": "verify", "reasons": report["reasons"]}, indent=2) + "\n")
        return 1
    if args.fail_after_phase == "verify":
        sys.stdout.write(json.dumps({"status": "INTERRUPTED", "phase": "verify"}, indent=2) + "\n")
        return 10

    version = report["version"]
    versions_dir = prefix / "versions"
    versions_dir.mkdir(parents=True, exist_ok=True)
    # Limpia directorios staging huérfanos de intentos previos interrumpidos.
    for old_stage in versions_dir.glob(".staging-*"):
        if old_stage.is_dir():
            shutil.rmtree(old_stage, ignore_errors=True)
    current = prefix / "current"
    previous = prefix / "previous"
    if current.is_symlink() and os.readlink(current) == f"versions/{version}":
        sys.stdout.write(
            json.dumps(
                {
                    "status": "BLOCKED",
                    "phase": "verify",
                    "reasons": [f"VERSION_ALREADY_ACTIVE: {version}"],
                },
                indent=2,
            )
            + "\n"
        )
        return 1
    staging = versions_dir / f".staging-{version}-{os.getpid()}"
    if staging.exists():
        shutil.rmtree(staging)
    staging.mkdir(parents=True, exist_ok=True)

    try:
        pkg_dir, extract_reasons = verifier.safe_extract_tar(tarball, staging)
        if pkg_dir is None or extract_reasons:
            shutil.rmtree(staging, ignore_errors=True)
            sys.stdout.write(json.dumps({"status": "BLOCKED", "phase": "stage", "reasons": extract_reasons}, indent=2) + "\n")
            return 1

        if args.fail_after_phase == "stage":
            # Simula interrupción tras extraer staging antes de conmutar current.
            sys.stdout.write(json.dumps({"status": "INTERRUPTED", "phase": "stage", "staging": str(staging)}, indent=2) + "\n")
            return 11

        # Verificar integridad completa del árbol extraído ANTES de moverlo a versions/.
        staged_check = verify_installed_dir(pkg_dir, profile)
        if staged_check["status"] != "PASS":
            shutil.rmtree(staging, ignore_errors=True)
            sys.stdout.write(
                json.dumps(
                    {
                        "status": "BLOCKED",
                        "phase": "stage_verify",
                        "reasons": staged_check["reasons"],
                    },
                    indent=2,
                )
                + "\n"
            )
            return 1

        target = versions_dir / version
        backup_target: Path | None = None
        if target.exists():
            backup_target = versions_dir / f".old-{version}-{os.getpid()}"
            if backup_target.exists():
                shutil.rmtree(backup_target)
            os.replace(target, backup_target)
        try:
            os.replace(pkg_dir, target)
        except Exception:
            if backup_target is not None and backup_target.exists() and not target.exists():
                os.replace(backup_target, target)
            raise
        if backup_target is not None and backup_target.exists():
            shutil.rmtree(backup_target, ignore_errors=True)
        shutil.rmtree(staging, ignore_errors=True)

        if args.fail_after_phase == "replace_target":
            sys.stdout.write(json.dumps({"status": "INTERRUPTED", "phase": "replace_target", "version": version}, indent=2) + "\n")
            return 13

        old_rel: str | None = os.readlink(current) if current.is_symlink() else None
        if old_rel is not None and old_rel != f"versions/{version}":
            old_check = verify_installed_dir((prefix / old_rel).resolve(), profile)
            if old_check["status"] == "PASS":
                atomic_symlink(old_rel, previous)

        if args.fail_after_phase == "update_previous":
            sys.stdout.write(json.dumps({"status": "INTERRUPTED", "phase": "update_previous", "version": version}, indent=2) + "\n")
            return 14

        atomic_symlink(f"versions/{version}", current)

        if args.fail_after_phase == "post_switch":
            sys.stdout.write(json.dumps({"status": "INTERRUPTED", "phase": "post_switch", "version": version}, indent=2) + "\n")
            return 12

        post = verify_installed_dir(current.resolve(), profile)
        if post["status"] != "PASS":
            if previous.is_symlink():
                atomic_symlink(os.readlink(previous), current)
            if target.exists() and (not previous.is_symlink() or os.readlink(previous) != f"versions/{version}"):
                shutil.rmtree(target, ignore_errors=True)
            sys.stdout.write(json.dumps({"status": "ROLLED_BACK", "phase": "post_verify", "reasons": post["reasons"]}, indent=2) + "\n")
            return 1

        sys.stdout.write(json.dumps({
            "status": "INSTALLED",
            "version": version,
            "current": str(current.resolve()),
            "previous": str(previous.resolve()) if previous.is_symlink() else None,
        }, indent=2) + "\n")
        return 0
    except Exception as exc:
        shutil.rmtree(staging, ignore_errors=True)
        sys.stdout.write(json.dumps({"status": "BLOCKED", "phase": "exception", "reasons": [str(exc)]}, indent=2) + "\n")
        return 1


def cmd_rollback(args: argparse.Namespace) -> int:
    prefix = args.prefix.resolve()
    profile = args.profile.resolve()
    current = prefix / "current"
    previous = prefix / "previous"
    if not previous.is_symlink():
        sys.stdout.write(json.dumps({"status": "BLOCKED", "reasons": ["MISSING_PREVIOUS"]}, indent=2) + "\n")
        return 1
    prev_rel = os.readlink(previous)
    prev_dir = (prefix / prev_rel).resolve()
    check = verify_installed_dir(prev_dir, profile)
    if check["status"] != "PASS":
        sys.stdout.write(json.dumps({"status": "BLOCKED", "reasons": check["reasons"]}, indent=2) + "\n")
        return 1
    atomic_symlink(prev_rel, current)
    sys.stdout.write(json.dumps({
        "status": "ROLLED_BACK",
        "version": check["version"],
        "current": str(current.resolve()),
    }, indent=2) + "\n")
    return 0


def _recover_to_previous(prefix: Path, profile: Path, current: Path, previous: Path) -> dict | None:
    if not previous.is_symlink():
        return None
    prev_rel = os.readlink(previous)
    prev_dir = (prefix / prev_rel).resolve()
    prev_check = verify_installed_dir(prev_dir, profile)
    if prev_check["status"] != "PASS":
        return None
    atomic_symlink(prev_rel, current)
    prev_check["recovered_from_previous"] = True
    return prev_check


def cmd_verify(args: argparse.Namespace) -> int:
    prefix = args.prefix.resolve()
    profile = args.profile.resolve()
    current = prefix / "current"
    previous = prefix / "previous"
    if not current.is_symlink():
        if args.auto_recover:
            recovered = _recover_to_previous(prefix, profile, current, previous)
            if recovered is not None:
                sys.stdout.write(json.dumps(recovered, indent=2) + "\n")
                return 0
        sys.stdout.write(json.dumps({"status": "BLOCKED", "reasons": ["MISSING_CURRENT"]}, indent=2) + "\n")
        return 1
    check = verify_installed_dir(current.resolve(), profile)
    if check["status"] != "PASS" and args.auto_recover:
        recovered = _recover_to_previous(prefix, profile, current, previous)
        if recovered is not None:
            recovered["previous_failure"] = check["reasons"]
            sys.stdout.write(json.dumps(recovered, indent=2) + "\n")
            return 0
    sys.stdout.write(json.dumps(check, indent=2) + "\n")
    return 0 if check["status"] == "PASS" else 1


def main() -> int:
    parser = argparse.ArgumentParser(description="Instalación y recuperación atómica de WasOS (REL05/REL07/REL08)")
    sub = parser.add_subparsers(dest="command", required=True)

    p_inst = sub.add_parser("install")
    p_inst.add_argument("tarball", type=Path)
    p_inst.add_argument("--prefix", type=Path, required=True)
    p_inst.add_argument("--profile", type=Path, default=DEFAULT_PROFILE)
    p_inst.add_argument("--sums", type=Path, default=None)
    p_inst.add_argument("--no-sums", action="store_true")
    p_inst.add_argument("--sig", type=Path, default=None)
    p_inst.add_argument("--pubkey", type=Path, default=None)
    p_inst.add_argument("--allow-unsigned", action="store_true")
    p_inst.add_argument(
        "--fail-after-phase",
        choices=("verify", "stage", "replace_target", "update_previous", "post_switch"),
        default=None,
    )
    p_inst.set_defaults(func=cmd_install)

    p_rb = sub.add_parser("rollback")
    p_rb.add_argument("--prefix", type=Path, required=True)
    p_rb.add_argument("--profile", type=Path, default=DEFAULT_PROFILE)
    p_rb.set_defaults(func=cmd_rollback)

    p_ver = sub.add_parser("verify")
    p_ver.add_argument("--prefix", type=Path, required=True)
    p_ver.add_argument("--profile", type=Path, default=DEFAULT_PROFILE)
    p_ver.add_argument("--auto-recover", action="store_true")
    p_ver.set_defaults(func=cmd_verify)

    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
