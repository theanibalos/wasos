#!/usr/bin/env python3
"""Sincronizador fail-closed de avisos de seguridad Rust y nativos para WasOS (DEP02)."""
import argparse
from datetime import date, datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import tomllib
import urllib.request

REPO = Path(__file__).resolve().parents[1]
DEFAULT_LOCK = REPO / "Cargo.lock"
DEFAULT_POLICY = REPO / "scripts" / "deps-audit-policy.json"
DEFAULT_OUT = REPO / "scripts" / "deps-advisories.json"
OSV_QUERYBATCH_URL = "https://api.osv.dev/v1/querybatch"
OSV_VULN_URL = "https://api.osv.dev/v1/vulns/"
HTTP_TIMEOUT_SECS = 15


def parse_iso_date(raw: str, label: str) -> date:
    if not isinstance(raw, str) or not raw.strip():
        raise ValueError(f"fecha ISO ausente en {label}")
    try:
        return date.fromisoformat(raw.strip())
    except ValueError as exc:
        raise ValueError(f"fecha ISO inválida en {label}: {raw!r}") from exc


def load_feed_bytes(source: str) -> bytes:
    if source.startswith("https://"):
        req = urllib.request.Request(source, headers={"User-Agent": "wasos-dep-sync/1"})
        with urllib.request.urlopen(req, timeout=HTTP_TIMEOUT_SECS) as resp:
            return resp.read()
    if source.startswith("http://"):
        raise ValueError(f"URL insegura rechazada (solo https:// o archivo local): {source}")
    path = Path(source)
    if not path.is_file():
        raise ValueError(f"archivo de feed no encontrado: {path}")
    return path.read_bytes()


def build_coverage(lock_path: Path, policy: dict) -> dict:
    lock_bytes = lock_path.read_bytes()
    lock_sha256 = hashlib.sha256(lock_bytes).hexdigest()
    lock_data = tomllib.loads(lock_bytes.decode("utf-8"))
    packages = lock_data.get("package", [])
    external_pkgs = sorted(
        {(p["name"], p["version"]) for p in packages if "source" in p and "name" in p and "version" in p}
    )
    rust_packages = [{"name": name, "version": version} for name, version in external_pkgs]
    native_packages = sorted(
        [
            {
                "name": entry["name"],
                "pkg_config": entry.get("pkg_config"),
                "source_package": entry.get("debian_source"),
                "target_version": entry.get("debian_13_version"),
            }
            for entry in policy.get("native_dependencies", [])
        ],
        key=lambda e: e["name"].lower(),
    )
    return {
        "cargo_lock_sha256": lock_sha256,
        "rust_packages_queried": rust_packages,
        "native_packages_queried": native_packages,
    }


def osv_querybatch(queries: list[dict]) -> tuple[list[dict], bytes]:
    raw_chunks: list[bytes] = []
    results: list[dict] = []
    for start in range(0, len(queries), 100):
        batch = queries[start : start + 100]
        body = json.dumps({"queries": batch}).encode("utf-8")
        req = urllib.request.Request(
            OSV_QUERYBATCH_URL,
            data=body,
            headers={"Content-Type": "application/json", "User-Agent": "wasos-dep-sync/1"},
        )
        with urllib.request.urlopen(req, timeout=HTTP_TIMEOUT_SECS) as resp:
            raw = resp.read()
        raw_chunks.append(raw)
        data = json.loads(raw.decode("utf-8"))
        batch_results = data.get("results")
        if not isinstance(batch_results, list) or len(batch_results) != len(batch):
            raise ValueError("INCOMPLETE_FEEDS: respuesta OSV querybatch inválida")
        results.extend(batch_results)
    return results, b"\n".join(raw_chunks)


def osv_fetch_vuln_summary(vuln_id: str) -> tuple[str, str]:
    req = urllib.request.Request(
        f"{OSV_VULN_URL}{vuln_id}",
        headers={"User-Agent": "wasos-dep-sync/1"},
    )
    with urllib.request.urlopen(req, timeout=HTTP_TIMEOUT_SECS) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    summary = data.get("summary") or data.get("details") or f"Aviso {vuln_id}"
    if isinstance(summary, str):
        summary = summary.strip().splitlines()[0][:240]
    else:
        summary = f"Aviso {vuln_id}"
    severity = "unknown"
    db_spec = data.get("database_specific")
    if isinstance(db_spec, dict) and isinstance(db_spec.get("severity"), str):
        severity = db_spec["severity"].strip().lower()
    elif isinstance(data.get("severity"), list) and data["severity"]:
        severity = "reported"
    return severity, summary


def write_payload_atomic(out_path: Path, payload: dict) -> None:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=".deps-adv-", suffix=".tmp", dir=out_path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as tmp:
            tmp.write(json.dumps(payload, indent=2, ensure_ascii=False) + "\n")
            tmp.flush()
            os.fsync(tmp.fileno())
        os.replace(tmp_name, out_path)
    except Exception:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def validate_and_normalize_feed(
    ecosystem: str,
    raw_bytes: bytes,
    max_db_age_days: int,
    as_of: date,
    source_uri: str,
) -> tuple[dict, list[dict], date]:
    if not raw_bytes or not raw_bytes.strip():
        raise ValueError(f"EMPTY_FEED: el feed {ecosystem} está vacío")

    sha256 = hashlib.sha256(raw_bytes).hexdigest()
    try:
        data = json.loads(raw_bytes.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise ValueError(f"INCOMPLETE_FEEDS: JSON inválido en feed {ecosystem}: {exc}") from exc

    if not isinstance(data, dict):
        raise ValueError(f"INCOMPLETE_FEEDS: el feed {ecosystem} debe ser un objeto JSON")

    feed_source = data.get("source")
    if not isinstance(feed_source, str) or not feed_source.strip():
        raise ValueError(f"INCOMPLETE_FEEDS: falta source en feed {ecosystem}")

    updated_raw = data.get("updated_at")
    if not isinstance(updated_raw, str) or not updated_raw.strip():
        raise ValueError(f"INCOMPLETE_FEEDS: falta updated_at en feed {ecosystem}")
    updated_date = parse_iso_date(updated_raw, f"{ecosystem}.updated_at")
    age_days = (as_of - updated_date).days
    if age_days < 0 or age_days > max_db_age_days:
        raise ValueError(
            f"STALE_DB: feed {ecosystem} caducado (updated_at={updated_date.isoformat()}, age_days={age_days})"
        )

    record_count = data.get("record_count")
    if not isinstance(record_count, int) or isinstance(record_count, bool) or record_count <= 0:
        raise ValueError(f"EMPTY_FEED: record_count inválido o vacío en feed {ecosystem}: {record_count!r}")

    raw_advisories = data.get("advisories")
    if not isinstance(raw_advisories, list):
        raise ValueError(f"INCOMPLETE_FEEDS: falta lista advisories en feed {ecosystem}")

    normalized: list[dict] = []
    for idx, entry in enumerate(raw_advisories):
        if not isinstance(entry, dict):
            raise ValueError(f"INCOMPLETE_FEEDS: aviso inválido {ecosystem}[{idx}]")
        adv_id = entry.get("id")
        pkg_name = entry.get("crate") if isinstance(entry.get("crate"), str) else entry.get("package")
        versions = entry.get("versions")
        severity = entry.get("severity")
        summary = entry.get("summary")
        if (
            not isinstance(adv_id, str)
            or not adv_id.strip()
            or not isinstance(pkg_name, str)
            or not pkg_name.strip()
            or not isinstance(versions, list)
            or not versions
            or any(not isinstance(v, str) or not v.strip() for v in versions)
            or not isinstance(severity, str)
            or not severity.strip()
            or not isinstance(summary, str)
            or not summary.strip()
        ):
            raise ValueError(f"INCOMPLETE_FEEDS: campos incompletos en {ecosystem}[{idx}]")
        normalized.append(
            {
                "id": adv_id.strip(),
                "ecosystem": ecosystem,
                "crate": pkg_name.strip(),
                "versions": [v.strip() for v in versions],
                "severity": severity.strip(),
                "summary": summary.strip(),
            }
        )

    meta = {
        "source": feed_source.strip(),
        "source_uri": source_uri,
        "updated_at": updated_date.isoformat(),
        "record_count": record_count,
        "sha256": sha256,
    }
    return meta, normalized, updated_date


def sync_advisories(
    rust_source: str,
    native_source: str,
    out_path: Path,
    policy_path: Path,
    lock_path: Path,
    as_of: date,
) -> dict:
    policy = json.loads(policy_path.read_text(encoding="utf-8"))
    max_db_age_days = int(policy.get("max_db_age_days", 14))

    rust_bytes = load_feed_bytes(rust_source)
    native_bytes = load_feed_bytes(native_source)
    rust_uri = rust_source if rust_source.startswith("https://") else f"file://{Path(rust_source).name}"
    native_uri = native_source if native_source.startswith("https://") else f"file://{Path(native_source).name}"

    rust_meta, rust_advs, rust_date = validate_and_normalize_feed(
        "rust", rust_bytes, max_db_age_days, as_of, rust_uri
    )
    native_meta, native_advs, native_date = validate_and_normalize_feed(
        "native", native_bytes, max_db_age_days, as_of, native_uri
    )

    oldest_date = min(rust_date, native_date).isoformat()
    all_advisories = sorted(
        rust_advs + native_advs,
        key=lambda a: (a["ecosystem"], a["crate"], a["id"]),
    )

    payload = {
        "schema_version": 2,
        "source": "wasos-synced-advisory-db",
        "updated_at": oldest_date,
        "feeds": {
            "rust": rust_meta,
            "native": native_meta,
        },
        "coverage": build_coverage(lock_path, policy),
        "advisories": all_advisories,
    }

    write_payload_atomic(out_path, payload)
    return payload


def sync_advisories_live_osv(
    out_path: Path,
    policy_path: Path,
    lock_path: Path,
    as_of: date,
) -> dict:
    policy = json.loads(policy_path.read_text(encoding="utf-8"))
    coverage = build_coverage(lock_path, policy)
    rust_pkgs = coverage["rust_packages_queried"]
    native_deps = policy.get("native_dependencies", [])

    if any(not isinstance(e.get(k), str) or not e[k].strip()
           for e in native_deps for k in ("debian_source", "debian_13_version")):
        raise ValueError("INCOMPLETE_FEEDS: falta origen/versión exacta nativa")

    if not rust_pkgs:
        raise ValueError("EMPTY_FEED: no hay paquetes externos en Cargo.lock")
    if not native_deps:
        raise ValueError("EMPTY_FEED: no hay dependencias nativas en la política")

    rust_queries = [
        {"package": {"name": p["name"], "ecosystem": "crates.io"}, "version": p["version"]}
        for p in rust_pkgs
    ]
    rust_results, rust_raw = osv_querybatch(rust_queries)
    rust_sha256 = hashlib.sha256(rust_raw).hexdigest()

    advisories: list[dict] = []
    for pkg, entry in zip(rust_pkgs, rust_results):
        for vuln in entry.get("vulns") or []:
            vid = vuln.get("id")
            if not isinstance(vid, str) or not vid.strip():
                continue
            severity, summary = osv_fetch_vuln_summary(vid)
            advisories.append(
                {
                    "id": vid.strip(),
                    "ecosystem": "rust",
                    "crate": pkg["name"],
                    "versions": [pkg["version"]],
                    "severity": severity,
                    "summary": summary,
                }
            )

    native_pairs: list[tuple[str, str]] = sorted(
        {
            (entry["debian_source"], entry["debian_13_version"])
            for entry in native_deps
            if isinstance(entry.get("debian_source"), str)
            and entry["debian_source"].strip()
            and isinstance(entry.get("debian_13_version"), str)
            and entry["debian_13_version"].strip()
        }
    )
    if not native_pairs:
        raise ValueError("INCOMPLETE_FEEDS: faltan debian_source/debian_13_version en native_dependencies")

    native_queries = [
        {"package": {"name": src, "ecosystem": "Debian:13"}, "version": ver}
        for src, ver in native_pairs
    ]
    native_results, native_raw = osv_querybatch(native_queries)
    native_sha256 = hashlib.sha256(native_raw).hexdigest()

    names_by_pair: dict[tuple[str, str], list[str]] = {}
    for entry in native_deps:
        key = (entry.get("debian_source", ""), entry.get("debian_13_version", ""))
        names_by_pair.setdefault(key, []).append(entry["name"])

    for pair, entry in zip(native_pairs, native_results):
        for vuln in entry.get("vulns") or []:
            vid = vuln.get("id")
            if not isinstance(vid, str) or not vid.startswith("DSA-"):
                continue
            severity, summary = osv_fetch_vuln_summary(vid)
            for dep_name in names_by_pair.get(pair, []):
                advisories.append(
                    {
                        "id": vid.strip(),
                        "ecosystem": "native",
                        "crate": dep_name,
                        "versions": ["*"],
                        "severity": severity,
                        "summary": summary,
                    }
                )

    advisories.sort(key=lambda a: (a["ecosystem"], a["crate"], a["id"]))
    date_str = as_of.isoformat()
    payload = {
        "schema_version": 2,
        "source": "wasos-synced-advisory-db",
        "updated_at": date_str,
        "feeds": {
            "rust": {
                "source": "osv-crates.io-rustsec",
                "source_uri": OSV_QUERYBATCH_URL,
                "updated_at": date_str,
                "record_count": len(rust_pkgs),
                "sha256": rust_sha256,
                "filter_policy": "exact-crate-version-match",
            },
            "native": {
                "source": "osv-debian-13-security-tracker",
                "source_uri": OSV_QUERYBATCH_URL,
                "updated_at": date_str,
                "record_count": len(native_deps),
                "sha256": native_sha256,
                "filter_policy": "debian-dsa-open-for-target-version",
            },
        },
        "coverage": coverage,
        "advisories": advisories,
    }
    write_payload_atomic(out_path, payload)
    return payload


def main() -> int:
    parser = argparse.ArgumentParser(description="Sincronizar avisos Rust y nativos (DEP02)")
    parser.add_argument("--rust-feed", help="Ruta local o URL https:// del feed Rust")
    parser.add_argument("--native-feed", help="Ruta local o URL https:// del feed nativo")
    parser.add_argument("--live-osv", action="store_true", help="Consultar OSV en vivo para Cargo.lock y Debian 13")
    parser.add_argument("--lock", type=Path, default=DEFAULT_LOCK)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--policy", type=Path, default=DEFAULT_POLICY)
    parser.add_argument("--as-of", type=str, default=None, help="Fecha de evaluación YYYY-MM-DD")
    args = parser.parse_args()

    as_of = (
        parse_iso_date(args.as_of, "--as-of")
        if args.as_of
        else datetime.now(timezone.utc).date()
    )
    try:
        if args.live_osv:
            if args.rust_feed or args.native_feed:
                raise ValueError("--live-osv no puede combinarse con --rust-feed/--native-feed")
            result = sync_advisories_live_osv(args.out, args.policy, args.lock, as_of)
        else:
            if not args.rust_feed or not args.native_feed:
                raise ValueError("se requieren --rust-feed y --native-feed (o --live-osv)")
            result = sync_advisories(args.rust_feed, args.native_feed, args.out, args.policy, args.lock, as_of)
    except Exception as exc:
        sys.stderr.write(f"ERROR sync-deps-advisories: {exc}\n")
        return 1

    sys.stdout.write(
        json.dumps(
            {
                "status": "OK",
                "out": str(args.out),
                "updated_at": result["updated_at"],
                "advisory_count": len(result["advisories"]),
                "feeds": result["feeds"],
            },
            indent=2,
            ensure_ascii=False,
        )
        + "\n"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
