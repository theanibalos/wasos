#!/usr/bin/env python3
"""Auditoría offline de Cargo.lock y dependencias nativas de WasOS (DEP01)."""
import argparse
from datetime import date, datetime, timezone
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tomllib

REPO = Path(__file__).resolve().parents[1]
DEFAULT_LOCK = REPO / "Cargo.lock"
DEFAULT_POLICY = REPO / "scripts" / "deps-audit-policy.json"
DEFAULT_ADVISORIES = REPO / "scripts" / "deps-advisories.json"


def parse_iso_date(raw: str, label: str) -> date:
    try:
        return date.fromisoformat(raw)
    except (TypeError, ValueError) as exc:
        raise ValueError(f"fecha ISO inválida en {label}: {raw!r}") from exc


def probe_pkg_config(pkg: str | None) -> str:
    if not pkg:
        return "system"
    try:
        res = subprocess.run(
            ["pkg-config", "--modversion", pkg],
            capture_output=True,
            text=True,
            timeout=5,
        )
    except (FileNotFoundError, subprocess.SubprocessError):
        return "not-detected"
    if res.returncode == 0 and res.stdout.strip():
        return res.stdout.strip()
    return "not-detected"


def is_valid_sha256(value: object) -> bool:
    if not isinstance(value, str) or len(value) != 64:
        return False
    if any(ch not in "0123456789abcdef" for ch in value):
        return False
    return len(set(value)) >= 2


def is_valid_source_uri(value: object) -> bool:
    if not isinstance(value, str):
        return False
    for scheme in ("https://", "file://"):
        if value.startswith(scheme) and value[len(scheme):].strip():
            return True
    return False


def version_matches(version: str, patterns: list[str]) -> bool:
    for pat in patterns:
        if pat == "*" or pat == version:
            return True
        if pat.endswith(".*") and version.startswith(pat[:-1]):
            return True
    return False


def validate_policy(policy: dict) -> list[str]:
    errors: list[str] = []
    if not isinstance(policy.get("owner"), str) or not policy["owner"].strip():
        errors.append("INVALID_POLICY: falta owner")
    cadence = policy.get("cadence")
    if not isinstance(cadence, dict):
        errors.append("INVALID_POLICY: falta cadence")
    else:
        if cadence.get("on_dependency_change") is not True:
            errors.append("INVALID_POLICY: cadence.on_dependency_change debe ser true")
        if not isinstance(cadence.get("weekly"), str) or not cadence["weekly"].strip():
            errors.append("INVALID_POLICY: falta cadence.weekly")
    if not isinstance(policy.get("max_db_age_days"), int) or policy["max_db_age_days"] <= 0:
        errors.append("INVALID_POLICY: max_db_age_days debe ser > 0")
    if not isinstance(policy.get("max_exception_days"), int) or policy["max_exception_days"] <= 0:
        errors.append("INVALID_POLICY: max_exception_days debe ser > 0")
    return errors


def build_report(
    lock_path: Path,
    policy_path: Path,
    advisories_path: Path,
    as_of: date,
) -> dict:
    policy = json.loads(policy_path.read_text(encoding="utf-8"))
    advisory_db = json.loads(advisories_path.read_text(encoding="utf-8"))
    lock_bytes = lock_path.read_bytes()
    lock_sha256 = hashlib.sha256(lock_bytes).hexdigest()
    lock_data = tomllib.loads(lock_bytes.decode("utf-8"))

    reasons: list[str] = []
    policy_errors = validate_policy(policy)
    if policy_errors:
        reasons.extend(policy_errors)

    max_db_age_days = int(policy.get("max_db_age_days", 14))
    max_exception_days = int(policy.get("max_exception_days", 30))

    packages = lock_data.get("package", [])
    external_pkgs = [p for p in packages if "source" in p]
    workspace_pkgs = [p for p in packages if "source" not in p]

    critical_names = set(policy.get("critical_crates", []))
    critical_versions: dict[str, list[str]] = {}
    for pkg in external_pkgs:
        name = pkg.get("name", "")
        if name in critical_names:
            critical_versions.setdefault(name, []).append(pkg.get("version", ""))
    for versions in critical_versions.values():
        versions.sort()

    native_inventory = []
    for entry in policy.get("native_dependencies", []):
        native_inventory.append(
            {
                "name": entry["name"],
                "pkg_config": entry.get("pkg_config"),
                "component": entry.get("component", ""),
                "link_mode": entry.get("link_mode", ""),
                "license_note": entry.get("license_note", ""),
                "purpose": entry.get("purpose", ""),
                "detected_version": probe_pkg_config(entry.get("pkg_config")),
                "source_package": entry.get("debian_source"),
                "target_version": entry.get("debian_13_version"),
            }
        )

    schema_version = advisory_db.get("schema_version")
    feeds_raw = advisory_db.get("feeds")
    validated_feeds: dict[str, dict] = {}
    if not isinstance(schema_version, int) or isinstance(schema_version, bool) or schema_version < 2:
        reasons.append("INCOMPLETE_FEEDS")
    if not isinstance(feeds_raw, dict):
        reasons.append("INCOMPLETE_FEEDS")
    else:
        for eco in ("rust", "native"):
            entry = feeds_raw.get(eco)
            if not isinstance(entry, dict):
                reasons.append("INCOMPLETE_FEEDS")
                continue
            src = entry.get("source")
            src_uri = entry.get("source_uri")
            sha256 = entry.get("sha256")
            cnt = entry.get("record_count")
            upd = entry.get("updated_at")
            if not isinstance(src, str) or not src.strip():
                reasons.append("EMPTY_FEED")
            if not isinstance(cnt, int) or isinstance(cnt, bool) or cnt <= 0:
                reasons.append("EMPTY_FEED")
            if not is_valid_sha256(sha256):
                reasons.append("UNVERIFIED_FEED")
            if not is_valid_source_uri(src_uri):
                reasons.append("UNVERIFIED_FEED")
            if not isinstance(upd, str) or not upd.strip():
                reasons.append("INCOMPLETE_FEEDS")
            else:
                try:
                    eco_date = parse_iso_date(upd, f"advisories.feeds.{eco}.updated_at")
                    eco_age = (as_of - eco_date).days
                    if eco_age < 0 or eco_age > max_db_age_days:
                        reasons.append("STALE_DB")
                except ValueError:
                    reasons.append("STALE_DB")
            feed_meta = {
                "source": src,
                "source_uri": src_uri,
                "updated_at": upd,
                "record_count": cnt,
                "sha256": sha256,
            }
            if isinstance(entry.get("filter_policy"), str) and entry["filter_policy"].strip():
                feed_meta["filter_policy"] = entry["filter_policy"].strip()
            validated_feeds[eco] = feed_meta

    expected_rust = {(p.get("name", ""), p.get("version", "")) for p in external_pkgs}
    covered_rust: set[tuple[str, str]] = set()
    covered_native: set[tuple[str, str | None, str, str]] = set()
    coverage = advisory_db.get("coverage")
    cargo_lock_sha256_matched = False
    if not isinstance(coverage, dict):
        reasons.append("MISSING_COVERAGE")
    else:
        if coverage.get("cargo_lock_sha256") == lock_sha256:
            cargo_lock_sha256_matched = True
        else:
            reasons.append("COVERAGE_MISMATCH")

        rust_queried = coverage.get("rust_packages_queried")
        if not isinstance(rust_queried, list):
            reasons.append("UNCOVERED_INVENTORY")
        else:
            for item in rust_queried:
                if (
                    isinstance(item, dict)
                    and isinstance(item.get("name"), str)
                    and item["name"].strip()
                    and isinstance(item.get("version"), str)
                    and item["version"].strip()
                ):
                    covered_rust.add((item["name"].strip(), item["version"].strip()))
            if expected_rust - covered_rust:
                reasons.append("UNCOVERED_INVENTORY")

        native_queried = coverage.get("native_packages_queried")
        if not isinstance(native_queried, list):
            reasons.append("UNCOVERED_INVENTORY")
        else:
            # El resultado de una consulta para una versión no cubre otra versión ni
            # otro paquete fuente. No aceptar inventarios históricos de solo nombres.
            for item in native_queried:
                if not isinstance(item, dict):
                    continue
                name = item.get("name")
                pkg_config = item.get("pkg_config")
                source = item.get("source_package")
                version = item.get("target_version")
                if (isinstance(name, str) and name and
                    (pkg_config is None or isinstance(pkg_config, str)) and
                    isinstance(source, str) and source and
                    isinstance(version, str) and version):
                    covered_native.add((name, pkg_config, source, version))

    native_covered_count = 0
    for entry in native_inventory:
        key = (entry["name"], entry["pkg_config"], entry["source_package"], entry["target_version"])
        if key in covered_native:
            native_covered_count += 1
    if native_covered_count < len(native_inventory):
        reasons.append("UNCOVERED_INVENTORY")

    advisories_raw = advisory_db.get("advisories")
    if not isinstance(advisories_raw, list):
        reasons.append("EMPTY_FEED")
        advisories_list: list[dict] = []
    else:
        advisories_list = advisories_raw

    db_updated_raw = advisory_db.get("updated_at", "")
    db_age_days: int | None = None
    try:
        db_updated = parse_iso_date(db_updated_raw, "advisories.updated_at")
        db_age_days = (as_of - db_updated).days
        if db_age_days < 0 or db_age_days > max_db_age_days:
            reasons.append("STALE_DB")
    except ValueError:
        reasons.append("STALE_DB")

    active_exceptions: list[dict] = []
    expired_exceptions: list[dict] = []
    for exc in policy.get("exceptions", []):
        required = ("id", "advisory_id", "crate", "owner", "reason", "expires_on")
        if any(not isinstance(exc.get(k), str) or not exc[k].strip() for k in required):
            reasons.append("EXPIRED_EXCEPTION")
            expired_exceptions.append(exc)
            continue
        try:
            expires_on = parse_iso_date(exc["expires_on"], f"exception.{exc['id']}.expires_on")
        except ValueError:
            reasons.append("EXPIRED_EXCEPTION")
            expired_exceptions.append(exc)
            continue
        days_left = (expires_on - as_of).days
        if days_left < 0 or days_left > max_exception_days:
            reasons.append("EXPIRED_EXCEPTION")
            expired_exceptions.append(exc)
        else:
            active_exceptions.append(exc)

    exc_keys = {(e["advisory_id"], e["crate"]) for e in active_exceptions}
    findings: list[dict] = []
    applied_exceptions: list[dict] = []
    for adv in advisories_list:
        if not isinstance(adv, dict):
            reasons.append("INCOMPLETE_FEEDS")
            continue
        adv_id = adv.get("id", "")
        ecosystem = adv.get("ecosystem", "rust")
        crate_name = adv.get("crate", "")
        patterns = adv.get("versions", [])
        if ecosystem == "native":
            target_lower = crate_name.lower()
            for entry in native_inventory:
                entry_name = entry["name"].lower()
                pkg_cfg = (entry.get("pkg_config") or "").lower()
                if entry_name != target_lower and pkg_cfg != target_lower:
                    continue
                # Los avisos Debian del snapshot corresponden a su versión objetivo,
                # no a la versión que pkg-config encuentra en esta máquina.
                ver = entry["target_version"] or "uncovered"
                if not version_matches(ver, patterns):
                    continue
                if (adv_id, crate_name) in exc_keys:
                    matching = [
                        e
                        for e in active_exceptions
                        if e["advisory_id"] == adv_id and e["crate"] == crate_name
                    ]
                    applied_exceptions.extend(matching)
                    continue
                findings.append(
                    {
                        "id": adv_id,
                        "ecosystem": "native",
                        "crate": crate_name,
                        "version": ver,
                        "severity": adv.get("severity", "unknown"),
                        "summary": adv.get("summary", ""),
                    }
                )
        else:
            for pkg in external_pkgs:
                if pkg.get("name") != crate_name:
                    continue
                ver = pkg.get("version", "")
                if not version_matches(ver, patterns):
                    continue
                if (adv_id, crate_name) in exc_keys:
                    matching = [
                        e
                        for e in active_exceptions
                        if e["advisory_id"] == adv_id and e["crate"] == crate_name
                    ]
                    applied_exceptions.extend(matching)
                    continue
                findings.append(
                    {
                        "id": adv_id,
                        "ecosystem": "rust",
                        "crate": crate_name,
                        "version": ver,
                        "severity": adv.get("severity", "unknown"),
                        "summary": adv.get("summary", ""),
                    }
                )

    if findings:
        reasons.append("FLAGGED")

    # Mantener orden estable sin duplicados.
    unique_reasons = list(dict.fromkeys(reasons))
    status = "OK" if not unique_reasons else "BLOCKED"
    generated_at = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    return {
        "schema_version": 1,
        "generated_at": generated_at,
        "as_of": as_of.isoformat(),
        "status": status,
        "reasons": unique_reasons,
        "policy": {
            "owner": policy.get("owner"),
            "cadence": policy.get("cadence"),
            "max_db_age_days": max_db_age_days,
            "max_exception_days": max_exception_days,
        },
        "cargo_lock": {
            "path": str(lock_path),
            "sha256": lock_sha256,
            "workspace_packages": len(workspace_pkgs),
            "external_packages": len(external_pkgs),
            "critical_crates": critical_versions,
        },
        "native_dependencies": native_inventory,
        "native_audit_scope": "debian-13-policy-baseline; not an artifact audit",
        "advisory_db": {
            "source": advisory_db.get("source"),
            "updated_at": db_updated_raw,
            "age_days": db_age_days,
            "advisory_count": len(advisories_list),
            "feeds": validated_feeds,
            "coverage": {
                "cargo_lock_sha256_matched": cargo_lock_sha256_matched,
                "rust_packages_expected": len(expected_rust),
                "rust_packages_covered": len(expected_rust & covered_rust),
                "native_packages_expected": len(native_inventory),
                "native_packages_covered": native_covered_count,
            },
        },
        "findings": findings,
        "exceptions": applied_exceptions,
        "expired_exceptions": expired_exceptions,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Auditoría offline de dependencias de WasOS")
    parser.add_argument("--lock", type=Path, default=DEFAULT_LOCK)
    parser.add_argument("--policy", type=Path, default=DEFAULT_POLICY)
    parser.add_argument("--advisories", type=Path, default=DEFAULT_ADVISORIES)
    parser.add_argument("--as-of", type=str, default=None, help="Fecha de evaluación YYYY-MM-DD")
    parser.add_argument("--out", type=Path, default=None, help="Ruta de salida JSON")
    args = parser.parse_args()

    as_of = (
        parse_iso_date(args.as_of, "--as-of")
        if args.as_of
        else datetime.now(timezone.utc).date()
    )
    report = build_report(args.lock, args.policy, args.advisories, as_of)
    rendered = json.dumps(report, indent=2, ensure_ascii=False) + "\n"
    if args.out is not None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(rendered, encoding="utf-8")
    else:
        sys.stdout.write(rendered)
    return 0 if report["status"] == "OK" else 1


if __name__ == "__main__":
    raise SystemExit(main())
