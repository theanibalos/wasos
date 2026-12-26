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
import urllib.request

REPO = Path(__file__).resolve().parents[1]
DEFAULT_POLICY = REPO / "scripts" / "deps-audit-policy.json"
DEFAULT_OUT = REPO / "scripts" / "deps-advisories.json"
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


def validate_and_normalize_feed(
    ecosystem: str,
    raw_bytes: bytes,
    max_db_age_days: int,
    as_of: date,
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
    as_of: date,
) -> dict:
    policy = json.loads(policy_path.read_text(encoding="utf-8"))
    max_db_age_days = int(policy.get("max_db_age_days", 14))

    rust_bytes = load_feed_bytes(rust_source)
    native_bytes = load_feed_bytes(native_source)

    rust_meta, rust_advs, rust_date = validate_and_normalize_feed(
        "rust", rust_bytes, max_db_age_days, as_of
    )
    native_meta, native_advs, native_date = validate_and_normalize_feed(
        "native", native_bytes, max_db_age_days, as_of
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
        "advisories": all_advisories,
    }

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
    return payload


def main() -> int:
    parser = argparse.ArgumentParser(description="Sincronizar avisos Rust y nativos (DEP02)")
    parser.add_argument("--rust-feed", required=True, help="Ruta local o URL https:// del feed Rust")
    parser.add_argument("--native-feed", required=True, help="Ruta local o URL https:// del feed nativo")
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
        result = sync_advisories(args.rust_feed, args.native_feed, args.out, args.policy, as_of)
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
