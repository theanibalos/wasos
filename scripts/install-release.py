#!/usr/bin/env python3
"""Instalador, actualizador y recuperación atómica para paquetes REL03 (REL05)."""
import argparse
import fcntl
import importlib.util
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys

SCRIPT_DIR = Path(__file__).resolve().parent
REPO = SCRIPT_DIR.parent
DEFAULT_PROFILE = SCRIPT_DIR / "release-profile.json"
SEMVER_RE = re.compile(
    r"^v?(\d+)\.(\d+)\.(\d+)(?:-([A-Za-z0-9.-]+))?(?:\+[A-Za-z0-9.-]+)?$"
)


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


def _parse_semver(version: str) -> tuple[int, int, int, tuple[str, ...]] | None:
    m = SEMVER_RE.fullmatch(version)
    if not m:
        return None
    major, minor, patch = int(m.group(1)), int(m.group(2)), int(m.group(3))
    pre = tuple(m.group(4).split(".")) if m.group(4) else ()
    return major, minor, patch, pre


def _compare_semver(
    a: tuple[int, int, int, tuple[str, ...]],
    b: tuple[int, int, int, tuple[str, ...]],
) -> int:
    if a[:3] != b[:3]:
        return -1 if a[:3] < b[:3] else 1
    pre_a, pre_b = a[3], b[3]
    if pre_a == pre_b:
        return 0
    if not pre_a:
        return 1
    if not pre_b:
        return -1
    for ia, ib in zip(pre_a, pre_b):
        if ia == ib:
            continue
        da, db = ia.isdigit(), ib.isdigit()
        if da and db:
            return -1 if int(ia) < int(ib) else 1
        if da != db:
            return -1 if da else 1
        return -1 if ia < ib else 1
    return -1 if len(pre_a) < len(pre_b) else 1


def is_downgrade(current_ver: str, incoming_ver: str) -> bool:
    cur = _parse_semver(current_ver)
    inc = _parse_semver(incoming_ver)
    if cur is None or inc is None:
        return False
    return _compare_semver(inc, cur) < 0


def _acquire_lock(prefix: Path):
    prefix.mkdir(parents=True, exist_ok=True)
    lock_path = prefix / ".install.lock"
    fh = lock_path.open("a+b")
    try:
        fcntl.flock(fh.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        fh.close()
        return None
    return fh


def _resolve_version_link(
    prefix: Path, link_path: Path, verifier
) -> tuple[str | None, Path | None, list[str]]:
    if not link_path.is_symlink():
        return None, None, []
    try:
        rel = os.readlink(link_path)
    except OSError as exc:
        return None, None, [f"INVALID_SYMLINK_TARGET: {exc}"]
    pure = PurePosixPath(rel)
    if pure.is_absolute() or len(pure.parts) != 2 or pure.parts[0] != "versions":
        return None, None, [f"INVALID_SYMLINK_TARGET: {rel}"]
    ver = pure.parts[1]
    if not verifier.is_valid_version(ver):
        return None, None, [f"INVALID_SYMLINK_TARGET: {rel}"]
    versions_resolved = (prefix / "versions").resolve()
    target = (prefix / rel).resolve()
    if target.parent != versions_resolved:
        return None, None, [f"INVALID_SYMLINK_TARGET: {rel}"]
    return ver, target, []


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

    if manifest.get("schema_version") != 1:
        reasons.append(f"INVALID_MANIFEST_SCHEMA: {manifest.get('schema_version')!r}")
    version = manifest.get("version")
    if not verifier.is_valid_version(version):
        reasons.append(f"INVALID_MANIFEST_VERSION: {version!r}")

    protos = manifest.get("protocol_versions")
    if not isinstance(protos, dict):
        reasons.append("MISSING_PROTOCOL_VERSIONS")
    else:
        if protos.get("abi_ipc") != 2:
            reasons.append(f"ABI_IPC_VERSION_MISMATCH: actual={protos.get('abi_ipc')!r}")
        if protos.get("media_helper") != 1:
            reasons.append(
                f"MEDIA_HELPER_VERSION_MISMATCH: actual={protos.get('media_helper')!r}"
            )

    profile = json.loads(profile_path.read_text(encoding="utf-8"))
    if manifest.get("profile_id") != profile.get("profile_id"):
        reasons.append("PROFILE_ID_MISMATCH")

    binaries = manifest.get("binaries")
    if not isinstance(binaries, dict) or set(binaries.keys()) != set(verifier.REQUIRED_BINARIES):
        reasons.append("INVALID_BINARY_SET")
        binaries = {} if not isinstance(binaries, dict) else binaries

    files = manifest.get("files")
    if not isinstance(files, dict):
        reasons.append("MISSING_MANIFEST_FILES")
        files = {}
    else:
        for req_file in verifier.REQUIRED_FILES:
            if req_file not in files:
                reasons.append(f"MISSING_MANIFEST_FILE_ENTRY: {req_file}")

    expected_entries = set(binaries.keys()) | set(files.keys()) | {"manifest.json"}
    if install_dir.is_dir():
        for entry in install_dir.iterdir():
            rel = entry.name
            if entry.is_dir():
                reasons.append(f"UNEXPECTED_DIRECTORY: {rel}")
                continue
            if rel not in expected_entries:
                try:
                    mode = entry.stat().st_mode
                except OSError:
                    mode = 0
                if mode & (stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH):
                    reasons.append(f"UNEXPECTED_EXECUTABLE: {rel}")
                else:
                    reasons.append(f"UNEXPECTED_FILE: {rel}")

    for section_name, section, missing_code, tamper_code in (
        ("binaries", binaries, "MISSING_BINARY", "BINARY_TAMPERED"),
        ("files", files, "MISSING_PACKAGE_FILE", "FILE_TAMPERED"),
    ):
        for name, meta in section.items():
            if not verifier.is_safe_manifest_filename(name):
                reasons.append(f"UNSAFE_MANIFEST_ENTRY: {section_name}.{name}")
                continue
            if not isinstance(meta, dict):
                reasons.append(f"INVALID_HASH_ENTRY: {section_name}.{name}")
                continue
            full = install_dir / name
            if not full.is_file():
                reasons.append(f"{missing_code}: {name}")
                continue
            sha, size = verifier.sha256_file(full)
            if sha != meta.get("sha256") or size != meta.get("size_bytes"):
                reasons.append(f"{tamper_code}: {name}")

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
        "version": version,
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

    lock_fh = _acquire_lock(prefix)
    if lock_fh is None:
        sys.stdout.write(
            json.dumps(
                {"status": "BLOCKED", "phase": "lock", "reasons": ["INSTALL_LOCKED"]},
                indent=2,
            )
            + "\n"
        )
        return 1

    try:
        versions_dir = prefix / "versions"
        versions_dir.mkdir(parents=True, exist_ok=True)
        # Limpia directorios staging huérfanos de intentos previos interrumpidos.
        for old_stage in versions_dir.glob(".staging-*"):
            if not old_stage.is_symlink() and old_stage.is_dir():
                shutil.rmtree(old_stage, ignore_errors=True)

        staging = versions_dir / f".staging-tmp-{os.getpid()}"
        if staging.exists():
            shutil.rmtree(staging)
        staging.mkdir(parents=True, exist_ok=True)

        try:
            report = verifier.verify_package(
                tarball=tarball,
                profile_path=profile,
                sums_path=sums,
                expected_abi_ipc=2,
                expected_media_helper=1,
                sig_path=sig,
                pubkey_path=pubkey,
                require_signature=require_sig,
                extract_to=staging,
            )
            if report["status"] != "PASS":
                shutil.rmtree(staging, ignore_errors=True)
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "BLOCKED",
                            "phase": "verify",
                            "reasons": report["reasons"],
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 1
            if args.fail_after_phase == "verify":
                shutil.rmtree(staging, ignore_errors=True)
                sys.stdout.write(
                    json.dumps({"status": "INTERRUPTED", "phase": "verify"}, indent=2)
                    + "\n"
                )
                return 10

            version = report["version"]
            if not verifier.is_valid_version(version):
                shutil.rmtree(staging, ignore_errors=True)
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "BLOCKED",
                            "phase": "verify",
                            "reasons": [f"INVALID_MANIFEST_VERSION: {version!r}"],
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 1

            current = prefix / "current"
            previous = prefix / "previous"
            active_ver, active_dir, cur_link_err = _resolve_version_link(
                prefix, current, verifier
            )
            if cur_link_err:
                shutil.rmtree(staging, ignore_errors=True)
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "BLOCKED",
                            "phase": "verify",
                            "reasons": cur_link_err,
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 1
            if active_ver == version:
                shutil.rmtree(staging, ignore_errors=True)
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
            if (
                active_ver is not None
                and not args.allow_downgrade
                and is_downgrade(active_ver, version)
            ):
                shutil.rmtree(staging, ignore_errors=True)
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "BLOCKED",
                            "phase": "verify",
                            "reasons": [
                                f"DOWNGRADE_BLOCKED: actual={active_ver} entrante={version}"
                            ],
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 1

            pkg_dir = Path(report["extracted_dir"])
            if args.fail_after_phase == "stage":
                # Simula interrupción tras extraer staging antes de conmutar current.
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "INTERRUPTED",
                            "phase": "stage",
                            "staging": str(staging),
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 11

            target = versions_dir / version
            if target.resolve().parent != versions_dir.resolve():
                shutil.rmtree(staging, ignore_errors=True)
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "BLOCKED",
                            "phase": "stage_verify",
                            "reasons": [f"INVALID_TARGET_PATH: {version!r}"],
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 1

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

            backup_target: Path | None = None
            if target.exists():
                backup_target = versions_dir / f".old-{version}-{os.getpid()}"
                if backup_target.exists():
                    shutil.rmtree(backup_target)
                os.replace(target, backup_target)
            try:
                os.replace(pkg_dir, target)
            except Exception:
                if (
                    backup_target is not None
                    and backup_target.exists()
                    and not target.exists()
                ):
                    os.replace(backup_target, target)
                raise
            if backup_target is not None and backup_target.exists():
                shutil.rmtree(backup_target, ignore_errors=True)
            shutil.rmtree(staging, ignore_errors=True)

            if args.fail_after_phase == "replace_target":
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "INTERRUPTED",
                            "phase": "replace_target",
                            "version": version,
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 13

            if active_ver is not None and active_dir is not None and active_ver != version:
                old_check = verify_installed_dir(active_dir, profile)
                if old_check["status"] == "PASS":
                    atomic_symlink(f"versions/{active_ver}", previous)

            if args.fail_after_phase == "update_previous":
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "INTERRUPTED",
                            "phase": "update_previous",
                            "version": version,
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 14

            atomic_symlink(f"versions/{version}", current)

            if args.fail_after_phase == "post_switch":
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "INTERRUPTED",
                            "phase": "post_switch",
                            "version": version,
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 12

            post = verify_installed_dir(current.resolve(), profile)
            if post["status"] != "PASS":
                prev_ver, _, prev_err = _resolve_version_link(prefix, previous, verifier)
                if prev_ver is not None and not prev_err:
                    atomic_symlink(f"versions/{prev_ver}", current)
                if target.exists() and prev_ver != version:
                    shutil.rmtree(target, ignore_errors=True)
                sys.stdout.write(
                    json.dumps(
                        {
                            "status": "ROLLED_BACK",
                            "phase": "post_verify",
                            "reasons": post["reasons"],
                        },
                        indent=2,
                    )
                    + "\n"
                )
                return 1

            sys.stdout.write(
                json.dumps(
                    {
                        "status": "INSTALLED",
                        "version": version,
                        "current": str(current.resolve()),
                        "previous": str(previous.resolve())
                        if previous.is_symlink()
                        else None,
                    },
                    indent=2,
                )
                + "\n"
            )
            return 0
        except Exception as exc:
            shutil.rmtree(staging, ignore_errors=True)
            sys.stdout.write(
                json.dumps(
                    {"status": "BLOCKED", "phase": "exception", "reasons": [str(exc)]},
                    indent=2,
                )
                + "\n"
            )
            return 1
    finally:
        lock_fh.close()


def cmd_rollback(args: argparse.Namespace) -> int:
    verifier = _load_verifier()
    prefix = args.prefix.resolve()
    profile = args.profile.resolve()
    lock_fh = _acquire_lock(prefix)
    if lock_fh is None:
        sys.stdout.write(
            json.dumps({"status": "BLOCKED", "reasons": ["INSTALL_LOCKED"]}, indent=2)
            + "\n"
        )
        return 1
    try:
        current = prefix / "current"
        previous = prefix / "previous"
        if not previous.is_symlink():
            sys.stdout.write(
                json.dumps({"status": "BLOCKED", "reasons": ["MISSING_PREVIOUS"]}, indent=2)
                + "\n"
            )
            return 1
        prev_ver, prev_dir, link_err = _resolve_version_link(prefix, previous, verifier)
        if link_err or prev_ver is None or prev_dir is None:
            sys.stdout.write(
                json.dumps({"status": "BLOCKED", "reasons": link_err}, indent=2) + "\n"
            )
            return 1
        check = verify_installed_dir(prev_dir, profile)
        if check["status"] != "PASS":
            sys.stdout.write(
                json.dumps({"status": "BLOCKED", "reasons": check["reasons"]}, indent=2)
                + "\n"
            )
            return 1
        prev_rel = f"versions/{prev_ver}"
        atomic_symlink(prev_rel, current)
        sys.stdout.write(
            json.dumps(
                {
                    "status": "ROLLED_BACK",
                    "version": check["version"],
                    "current": str(current.resolve()),
                },
                indent=2,
            )
            + "\n"
        )
        return 0
    finally:
        lock_fh.close()


def _recover_to_previous(
    prefix: Path, profile: Path, current: Path, previous: Path, verifier
) -> dict | None:
    prev_ver, prev_dir, link_err = _resolve_version_link(prefix, previous, verifier)
    if link_err or prev_ver is None or prev_dir is None:
        return None
    prev_check = verify_installed_dir(prev_dir, profile)
    if prev_check["status"] != "PASS":
        return None
    atomic_symlink(f"versions/{prev_ver}", current)
    prev_check["recovered_from_previous"] = True
    return prev_check


def cmd_verify(args: argparse.Namespace) -> int:
    verifier = _load_verifier()
    prefix = args.prefix.resolve()
    profile = args.profile.resolve()
    lock_fh = _acquire_lock(prefix) if args.auto_recover else None
    if args.auto_recover and lock_fh is None:
        sys.stdout.write(
            json.dumps({"status": "BLOCKED", "reasons": ["INSTALL_LOCKED"]}, indent=2)
            + "\n"
        )
        return 1
    try:
        current = prefix / "current"
        previous = prefix / "previous"
        if not current.is_symlink():
            if args.auto_recover:
                recovered = _recover_to_previous(
                    prefix, profile, current, previous, verifier
                )
                if recovered is not None:
                    sys.stdout.write(json.dumps(recovered, indent=2) + "\n")
                    return 0
            sys.stdout.write(
                json.dumps({"status": "BLOCKED", "reasons": ["MISSING_CURRENT"]}, indent=2)
                + "\n"
            )
            return 1
        cur_ver, cur_dir, cur_link_err = _resolve_version_link(prefix, current, verifier)
        if cur_link_err or cur_ver is None or cur_dir is None:
            check = {
                "status": "BLOCKED",
                "version": None,
                "install_dir": str(current),
                "reasons": cur_link_err,
            }
        else:
            check = verify_installed_dir(cur_dir, profile)
        if check["status"] != "PASS" and args.auto_recover:
            recovered = _recover_to_previous(
                prefix, profile, current, previous, verifier
            )
            if recovered is not None:
                recovered["previous_failure"] = check["reasons"]
                sys.stdout.write(json.dumps(recovered, indent=2) + "\n")
                return 0
        sys.stdout.write(json.dumps(check, indent=2) + "\n")
        return 0 if check["status"] == "PASS" else 1
    finally:
        if lock_fh is not None:
            lock_fh.close()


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
    p_inst.add_argument("--allow-downgrade", action="store_true")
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
