#!/usr/bin/env python3
"""Verificador fail-closed de artefactos de distribución Linux x86_64 (REL03)."""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path, PurePosixPath
import stat
import subprocess
import sys
import tarfile
import tempfile

REPO = Path(__file__).resolve().parents[1]
DEFAULT_PROFILE = REPO / "scripts" / "release-profile.json"
_FALLBACK_BINARIES = ("wasos-desktop", "wasos-abi-child", "wasos-gpu-child", "wasos-media-helper")
ED25519_SIG_BYTES = 64


def _load_required_binaries(profile_path: Path) -> tuple[str, ...]:
    try:
        data = json.loads(profile_path.read_text(encoding="utf-8"))
        req = data.get("binaries", {}).get("required")
        if isinstance(req, list) and req and all(isinstance(x, str) for x in req):
            return tuple(req)
    except (OSError, json.JSONDecodeError):
        pass
    return _FALLBACK_BINARIES


REQUIRED_BINARIES = _load_required_binaries(DEFAULT_PROFILE)
REQUIRED_FILES = ("LICENSE", "run-wasos.sh")
VERSION_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._+-]{0,63}$")
MAX_TAR_MEMBERS = 64
MAX_TAR_EXTRACT_BYTES = 512 * 1024 * 1024


def is_valid_version(value: object) -> bool:
    return (
        isinstance(value, str)
        and VERSION_RE.fullmatch(value) is not None
        and ".." not in value
    )


def is_safe_manifest_filename(name: object) -> bool:
    return (
        isinstance(name, str)
        and bool(name)
        and name not in (".", "..")
        and "/" not in name
        and "\\" not in name
        and "\x00" not in name
    )


def sha256_file(path: Path) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(65536)
            if not chunk:
                break
            digest.update(chunk)
            size += len(chunk)
    return digest.hexdigest(), size


def is_valid_sha256(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(ch in "0123456789abcdef" for ch in value)
        and len(set(value)) >= 2
    )


def verify_tarball_checksum_bytes(
    actual_sha: str,
    expected_name: str,
    sums_bytes: bytes,
    sums_name: str,
) -> list[str]:
    try:
        text = sums_bytes.decode("utf-8")
    except UnicodeDecodeError as exc:
        return [f"INVALID_SUMS: {exc}"]
    matched = None
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        parts = line.split(None, 1)
        if len(parts) != 2:
            continue
        digest, fname = parts[0], parts[1].lstrip("*").strip()
        if fname == expected_name:
            matched = digest
            break
    if matched is None:
        return [f"MISSING_TARBALL_SUM: {expected_name} no figura en {sums_name}"]
    if matched != actual_sha:
        return [f"TARBALL_SUM_MISMATCH: esperado={matched} actual={actual_sha}"]
    return []


def verify_tarball_checksum(tarball: Path, sums_path: Path) -> list[str]:
    if not sums_path.is_file():
        return [f"MISSING_SUMS: {sums_path}"]
    actual_sha, _ = sha256_file(tarball)
    return verify_tarball_checksum_bytes(
        actual_sha=actual_sha,
        expected_name=tarball.name,
        sums_bytes=sums_path.read_bytes(),
        sums_name=sums_path.name,
    )


def safe_extract_tar(tarball: Path, dest: Path) -> tuple[Path | None, list[str]]:
    reasons: list[str] = []
    seen_names: set[str] = set()
    top_dirs: set[str] = set()
    dest_resolved = dest.resolve()

    try:
        tf = tarfile.open(tarball, mode="r:gz")
    except (OSError, tarfile.TarError) as exc:
        return None, [f"INVALID_TARBALL: {exc}"]

    with tf:
        members = tf.getmembers()
        if not members:
            return None, ["EMPTY_TARBALL"]
        if len(members) > MAX_TAR_MEMBERS:
            return None, [f"TOO_MANY_TAR_MEMBERS: {len(members)}"]
        total_bytes = 0
        for member in members:
            raw_name = member.name
            if "\\" in raw_name or "\x00" in raw_name:
                reasons.append(f"UNSAFE_MEMBER_NAME: {raw_name!r}")
                continue
            pure = PurePosixPath(raw_name)
            if pure.is_absolute() or ".." in pure.parts:
                reasons.append(f"UNSAFE_MEMBER_PATH: {raw_name!r}")
                continue
            if member.issym() or member.islnk() or member.ischr() or member.isblk() or member.isfifo():
                reasons.append(f"UNSAFE_MEMBER_TYPE: {raw_name!r}")
                continue
            if not (member.isreg() or member.isdir()):
                reasons.append(f"UNSAFE_MEMBER_TYPE: {raw_name!r}")
                continue
            parts = [p for p in pure.parts if p not in ("", ".")]
            if not parts:
                continue
            norm = "/".join(parts)
            if norm in seen_names:
                reasons.append(f"DUPLICATE_MEMBER: {norm}")
                continue
            seen_names.add(norm)
            top_dirs.add(parts[0])
            if len(parts) == 1 and not member.isdir():
                reasons.append(f"UNEXPECTED_ROOT_FILE: {norm}")
                continue

        if len(top_dirs) != 1:
            reasons.append(f"INVALID_PACKAGE_ROOT: {sorted(top_dirs)}")
            return None, reasons

        pkg_root_name = next(iter(top_dirs))
        if not (pkg_root_name.startswith("wasos-") and pkg_root_name.endswith("-linux-x86_64")):
            reasons.append(f"INVALID_PACKAGE_NAME: {pkg_root_name}")
        if reasons:
            return None, reasons

        for member in members:
            pure = PurePosixPath(member.name)
            parts = [p for p in pure.parts if p not in ("", ".")]
            if not parts:
                continue
            target = (dest_resolved / Path(*parts)).resolve()
            if not str(target).startswith(str(dest_resolved) + os.sep):
                reasons.append(f"PATH_ESCAPE: {member.name}")
                return None, reasons
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                src = tf.extractfile(member)
                if src is None:
                    reasons.append(f"UNREADABLE_MEMBER: {member.name}")
                    return None, reasons
                with src, target.open("wb") as out:
                    if member.size < 0:
                        reasons.append("TAR_SIZE_LIMIT_EXCEEDED")
                        return None, reasons
                    while True:
                        chunk = src.read(65536)
                        if not chunk:
                            break
                        total_bytes += len(chunk)
                        if total_bytes > MAX_TAR_EXTRACT_BYTES:
                            reasons.append("TAR_SIZE_LIMIT_EXCEEDED")
                            return None, reasons
                        out.write(chunk)
                mode = member.mode & 0o755
                os.chmod(target, mode)

    return dest_resolved / pkg_root_name, reasons


def verify_sums_signature(
    sums_path: Path,
    sig_path: Path | None,
    pubkey_path: Path | None,
) -> list[str]:
    if pubkey_path is None or not pubkey_path.is_file():
        return [f"MISSING_SIGNING_KEY: {pubkey_path}"]
    if sig_path is None or not sig_path.is_file():
        return [f"MISSING_SIGNATURE: {sig_path}"]
    try:
        sig_size = sig_path.stat().st_size
    except OSError as exc:
        return [f"INVALID_SIGNATURE: {exc}"]
    if sig_size != ED25519_SIG_BYTES:
        return [
            f"INVALID_SIGNATURE_SIZE: esperado={ED25519_SIG_BYTES} actual={sig_size}"
        ]
    try:
        proc = subprocess.run(
            [
                "openssl",
                "pkeyutl",
                "-verify",
                "-pubin",
                "-inkey",
                str(pubkey_path),
                "-rawin",
                "-in",
                str(sums_path),
                "-sigfile",
                str(sig_path),
            ],
            capture_output=True,
            text=True,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return [f"SIGNATURE_VERIFY_ERROR: {exc}"]
    if proc.returncode != 0:
        detail = (proc.stderr or proc.stdout).strip()
        return [f"INVALID_SIGNATURE: {detail or f'openssl exit={proc.returncode}'}"]
    return []


def verify_sums_signature_bytes(
    sums_bytes: bytes,
    sig_path: Path | None,
    pubkey_path: Path | None,
    work_dir: Path,
) -> list[str]:
    tmp_sums = work_dir / ".verify-sums.tmp"
    try:
        tmp_sums.write_bytes(sums_bytes)
        return verify_sums_signature(tmp_sums, sig_path, pubkey_path)
    except OSError as exc:
        return [f"SIGNATURE_VERIFY_ERROR: {exc}"]
    finally:
        try:
            tmp_sums.unlink(missing_ok=True)
        except OSError:
            pass


def _copy_tarball_and_sha256(src: Path, dst: Path) -> str:
    digest = hashlib.sha256()
    with src.open("rb") as inp, dst.open("wb") as out:
        while True:
            chunk = inp.read(65536)
            if not chunk:
                break
            digest.update(chunk)
            out.write(chunk)
    return digest.hexdigest()


def verify_package(
    tarball: Path,
    profile_path: Path,
    sums_path: Path | None,
    expected_abi_ipc: int,
    expected_media_helper: int,
    sig_path: Path | None = None,
    pubkey_path: Path | None = None,
    require_signature: bool = False,
    extract_to: Path | None = None,
) -> dict:
    reasons: list[str] = []
    if not tarball.is_file():
        return {"status": "BLOCKED", "reasons": [f"MISSING_TARBALL: {tarball}"]}
    if not profile_path.is_file():
        return {"status": "BLOCKED", "reasons": [f"MISSING_PROFILE: {profile_path}"]}

    profile = json.loads(profile_path.read_text(encoding="utf-8"))
    expected_profile_id = profile.get("profile_id")
    expected_desktop_ids = profile.get("providers", {}).get("desktop_ids")

    signature_verified = False
    check_signature = require_signature or pubkey_path is not None or sig_path is not None

    result: dict = {
        "schema_version": 1,
        "status": "BLOCKED",
        "tarball": str(tarball),
        "profile_id": None,
        "version": None,
        "protocol_versions": None,
        "signature_verified": signature_verified,
        "binaries": {},
        "provider_ids": None,
        "reasons": reasons,
    }

    tmp_ctx: tempfile.TemporaryDirectory[str] | None = None
    if extract_to is not None:
        extract_to.mkdir(parents=True, exist_ok=True)
        work_dir = extract_to.resolve()
    else:
        tmp_ctx = tempfile.TemporaryDirectory(prefix="wasos-rel03-")
        work_dir = Path(tmp_ctx.name).resolve()

    pkg_dir: Path | None = None
    private_tarball = work_dir / ".verify-tarball.tmp.tar.gz"
    try:
        sums_bytes: bytes | None = None
        if sums_path is not None:
            if not sums_path.is_file():
                reasons.append(f"MISSING_SUMS: {sums_path}")
            else:
                try:
                    sums_bytes = sums_path.read_bytes()
                except OSError as exc:
                    reasons.append(f"MISSING_SUMS: {exc}")

        if check_signature:
            if sums_path is None:
                reasons.append("MISSING_SUMS: se requiere SHA256SUMS.txt para verificar la firma")
            elif sums_bytes is not None:
                effective_sig = sig_path if sig_path is not None else Path(f"{sums_path}.sig")
                sig_reasons = verify_sums_signature_bytes(
                    sums_bytes, effective_sig, pubkey_path, work_dir
                )
                if sig_reasons:
                    reasons.extend(sig_reasons)
                else:
                    signature_verified = True
                    result["signature_verified"] = True

        if reasons:
            return result

        try:
            actual_sha = _copy_tarball_and_sha256(tarball, private_tarball)
        except OSError as exc:
            reasons.append(f"INVALID_TARBALL: {exc}")
            return result

        if sums_bytes is not None and sums_path is not None:
            reasons.extend(
                verify_tarball_checksum_bytes(
                    actual_sha=actual_sha,
                    expected_name=tarball.name,
                    sums_bytes=sums_bytes,
                    sums_name=sums_path.name,
                )
            )
            if reasons:
                return result

        pkg_dir, extract_reasons = safe_extract_tar(private_tarball, work_dir)
        try:
            private_tarball.unlink(missing_ok=True)
        except OSError:
            pass
        reasons.extend(extract_reasons)
        if pkg_dir is None or reasons:
            return result

        manifest_path = pkg_dir / "manifest.json"
        if not manifest_path.is_file():
            reasons.append("MISSING_MANIFEST: manifest.json")
            return result
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            reasons.append(f"INVALID_MANIFEST_JSON: {exc}")
            return result

        if manifest.get("schema_version") != 1:
            reasons.append(f"INVALID_MANIFEST_SCHEMA: {manifest.get('schema_version')!r}")
        version = manifest.get("version")
        if not isinstance(version, str) or not version.strip():
            reasons.append("MISSING_MANIFEST_VERSION")
        elif not is_valid_version(version):
            reasons.append(f"INVALID_MANIFEST_VERSION: {version!r}")
        elif pkg_dir.name != f"wasos-{version}-linux-x86_64":
            reasons.append(
                f"VERSION_ROOT_MISMATCH: esperado=wasos-{version}-linux-x86_64 actual={pkg_dir.name}"
            )
        result["version"] = version

        profile_id = manifest.get("profile_id")
        result["profile_id"] = profile_id
        if profile_id != expected_profile_id:
            reasons.append(f"PROFILE_ID_MISMATCH: esperado={expected_profile_id!r} actual={profile_id!r}")

        if manifest.get("platform") != "linux-x86_64":
            reasons.append(f"PLATFORM_MISMATCH: {manifest.get('platform')!r}")

        for meta_key in ("git_revision", "rustc_version"):
            val = manifest.get(meta_key)
            if not isinstance(val, str) or not val.strip():
                reasons.append(f"MISSING_MANIFEST_FIELD: {meta_key}")

        if not isinstance(manifest.get("git_revision"), str) or not re.fullmatch(r"[0-9a-f]{40}", manifest["git_revision"]):
            reasons.append("INVALID_GIT_REVISION: se exige el identificador completo del commit")
        if manifest.get("rustc_version") == "unknown":
            reasons.append("INVALID_RUSTC_VERSION")
        if not isinstance(manifest.get("source_dirty"), bool):
            reasons.append("MISSING_SOURCE_DIRTY_FLAG")
        result["git_revision"] = manifest.get("git_revision")
        result["source_dirty"] = manifest.get("source_dirty")

        protos = manifest.get("protocol_versions")
        result["protocol_versions"] = protos
        if not isinstance(protos, dict):
            reasons.append("MISSING_PROTOCOL_VERSIONS")
        else:
            if protos.get("abi_ipc") != expected_abi_ipc:
                reasons.append(
                    f"ABI_IPC_VERSION_MISMATCH: esperado={expected_abi_ipc} actual={protos.get('abi_ipc')!r}"
                )
            if protos.get("media_helper") != expected_media_helper:
                reasons.append(
                    f"MEDIA_HELPER_VERSION_MISMATCH: esperado={expected_media_helper} actual={protos.get('media_helper')!r}"
                )

        binaries = manifest.get("binaries")
        if not isinstance(binaries, dict):
            reasons.append("MISSING_MANIFEST_BINARIES")
            return result
        if set(binaries.keys()) != set(REQUIRED_BINARIES):
            reasons.append(
                f"INVALID_BINARY_SET: esperado={sorted(REQUIRED_BINARIES)} actual={sorted(binaries.keys())}"
            )

        files = manifest.get("files")
        if not isinstance(files, dict):
            reasons.append("MISSING_MANIFEST_FILES")
            return result
        for req_file in REQUIRED_FILES:
            if req_file not in files:
                reasons.append(f"MISSING_MANIFEST_FILE_ENTRY: {req_file}")

        expected_entries = set(binaries.keys()) | set(files.keys()) | {"manifest.json"}
        for entry in pkg_dir.iterdir():
            rel = entry.name
            if entry.is_dir():
                reasons.append(f"UNEXPECTED_DIRECTORY: {rel}")
                continue
            if rel not in expected_entries:
                mode = entry.stat().st_mode
                if mode & (stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH):
                    reasons.append(f"UNEXPECTED_EXECUTABLE: {rel}")
                else:
                    reasons.append(f"UNEXPECTED_FILE: {rel}")

        for section_name, section in (("binaries", binaries), ("files", files)):
            for rel, meta in section.items():
                if not is_safe_manifest_filename(rel):
                    reasons.append(f"UNSAFE_MANIFEST_ENTRY: {section_name}.{rel}")
                    continue
                if not isinstance(meta, dict):
                    reasons.append(f"INVALID_HASH_ENTRY: {section_name}.{rel}")
                    continue
                exp_sha = meta.get("sha256")
                exp_size = meta.get("size_bytes")
                if not is_valid_sha256(exp_sha) or not isinstance(exp_size, int) or isinstance(exp_size, bool) or exp_size <= 0:
                    reasons.append(f"INVALID_HASH_METADATA: {section_name}.{rel}")
                    continue
                full = pkg_dir / rel
                if not full.is_file():
                    reasons.append(f"MISSING_PACKAGE_FILE: {rel}")
                    continue
                act_sha, act_size = sha256_file(full)
                if act_sha != exp_sha or act_size != exp_size:
                    reasons.append(
                        f"FILE_TAMPERED: {rel} (sha esperado={exp_sha} actual={act_sha}, size esperado={exp_size} actual={act_size})"
                    )
                if section_name == "binaries":
                    result["binaries"][rel] = {"sha256": act_sha, "size_bytes": act_size}

        if reasons:
            return result

        desktop_bin = pkg_dir / "wasos-desktop"
        if not os.access(desktop_bin, os.X_OK):
            os.chmod(desktop_bin, 0o755)
        env = dict(os.environ)
        env.pop("WASOS_ABI_LOCAL", None)
        env.pop("WASOS_GPU_LOCAL", None)
        try:
            proc = subprocess.run(
                [str(desktop_bin), "--desktop", "--third-party", "--check-profile"],
                env=env,
                capture_output=True,
                text=True,
                timeout=15,
            )
        except (OSError, subprocess.SubprocessError) as exc:
            reasons.append(f"PROFILE_CHECK_EXEC_FAILED: {exc}")
            return result
        if proc.returncode != 0:
            reasons.append(
                f"PROFILE_CHECK_FAILED: exit={proc.returncode} stderr={proc.stderr.strip()!r}"
            )
            return result
        try:
            actual_ids = json.loads(proc.stdout.strip())
        except json.JSONDecodeError as exc:
            reasons.append(f"PROFILE_CHECK_INVALID_JSON: {exc} stdout={proc.stdout!r}")
            return result
        result["provider_ids"] = actual_ids
        if actual_ids != expected_desktop_ids:
            reasons.append(
                f"DESKTOP_PROFILE_MISMATCH: esperado={expected_desktop_ids!r} actual={actual_ids!r}"
            )

        if not reasons:
            result["status"] = "PASS"
            if extract_to is not None:
                result["extracted_dir"] = str(pkg_dir)
        return result
    finally:
        try:
            private_tarball.unlink(missing_ok=True)
        except OSError:
            pass
        if extract_to is not None and result["status"] != "PASS" and pkg_dir is not None:
            import shutil
            shutil.rmtree(pkg_dir, ignore_errors=True)
        if tmp_ctx is not None:
            tmp_ctx.cleanup()


def main() -> int:
    parser = argparse.ArgumentParser(description="Verificar paquete de distribución WasOS (REL03)")
    parser.add_argument("tarball", type=Path)
    parser.add_argument("--profile", type=Path, default=DEFAULT_PROFILE)
    parser.add_argument("--sums", type=Path, default=None)
    parser.add_argument("--no-sums", action="store_true")
    parser.add_argument("--sig", type=Path, default=None)
    parser.add_argument("--pubkey", type=Path, default=None)
    parser.add_argument("--require-signature", action="store_true")
    parser.add_argument("--expected-abi-ipc", type=int, default=2)
    parser.add_argument("--expected-media-helper", type=int, default=1)
    args = parser.parse_args()

    sums_path: Path | None = None
    if not args.no_sums:
        if args.sums is not None:
            sums_path = args.sums
        else:
            candidate = args.tarball.parent / "SHA256SUMS.txt"
            if candidate.is_file():
                sums_path = candidate

    sig_path: Path | None = args.sig
    if sig_path is None and sums_path is not None and (args.require_signature or args.pubkey is not None):
        sig_candidate = Path(f"{sums_path}.sig")
        if sig_candidate.is_file():
            sig_path = sig_candidate

    report = verify_package(
        tarball=args.tarball.resolve(),
        profile_path=args.profile.resolve(),
        sums_path=sums_path.resolve() if sums_path else None,
        expected_abi_ipc=args.expected_abi_ipc,
        expected_media_helper=args.expected_media_helper,
        sig_path=sig_path.resolve() if sig_path else None,
        pubkey_path=args.pubkey.resolve() if args.pubkey else None,
        require_signature=args.require_signature,
    )
    sys.stdout.write(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    return 0 if report["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
