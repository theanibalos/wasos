"""Pruebas de auditoría de dependencias Rust y nativas (DEP01)."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest

REPO = Path(__file__).resolve().parents[1]
AUDIT_SCRIPT = REPO / "scripts" / "audit-deps.py"
SYNC_SCRIPT = REPO / "scripts" / "sync-deps-advisories.py"
RELEASE_GATE_SCRIPT = REPO / "scripts" / "check-release-gate.py"
POLICY_FILE = REPO / "scripts" / "deps-audit-policy.json"
ADVISORIES_FILE = REPO / "scripts" / "deps-advisories.json"


def valid_feeds(updated_at: str) -> dict:
    return {
        "rust": {
            "source": "rustsec-fixture",
            "source_uri": "https://api.osv.dev/v1/querybatch",
            "updated_at": updated_at,
            "record_count": 10,
            "sha256": hashlib.sha256(b"rust-fixture").hexdigest(),
        },
        "native": {
            "source": "debian-fixture",
            "source_uri": "https://api.osv.dev/v1/querybatch",
            "updated_at": updated_at,
            "record_count": 5,
            "sha256": hashlib.sha256(b"native-fixture").hexdigest(),
        },
    }


def valid_coverage(lock_path: Path, policy: dict) -> dict:
    lock_bytes = lock_path.read_bytes()
    lock_data = tomllib.loads(lock_bytes.decode("utf-8"))
    ext = sorted({(p["name"], p["version"]) for p in lock_data.get("package", []) if "source" in p})
    return {
        "cargo_lock_sha256": hashlib.sha256(lock_bytes).hexdigest(),
        "rust_packages_queried": [{"name": n, "version": v} for n, v in ext],
        "native_packages_queried": [
            {"name": e["name"], "pkg_config": e.get("pkg_config"),
             "source_package": e.get("debian_source"), "target_version": e.get("debian_13_version")}
            for e in policy.get("native_dependencies", [])
        ],
    }


class DepsAuditTests(unittest.TestCase):
    def run_audit(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(AUDIT_SCRIPT), *args],
            cwd=REPO,
            capture_output=True,
            text=True,
        )

    def run_sync(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(SYNC_SCRIPT), *args],
            cwd=REPO,
            capture_output=True,
            text=True,
        )

    def run_release_gate(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(RELEASE_GATE_SCRIPT), *args],
            cwd=REPO,
            capture_output=True,
            text=True,
        )

    def test_audit_clean_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            report_path = Path(tmp) / "report.json"
            result = self.run_audit("--out", str(report_path))
            self.assertEqual(
                result.returncode,
                0,
                f"stdout={result.stdout}\nstderr={result.stderr}",
            )
            self.assertTrue(report_path.is_file(), "no se generó el informe JSON fechado")
            report = json.loads(report_path.read_text(encoding="utf-8"))

            self.assertEqual(report["status"], "OK")
            self.assertEqual(report["reasons"], [])
            self.assertRegex(report["generated_at"], r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")
            self.assertRegex(report["as_of"], r"^\d{4}-\d{2}-\d{2}$")

            policy = report["policy"]
            self.assertTrue(policy["owner"])
            self.assertTrue(policy["cadence"]["on_dependency_change"])
            self.assertTrue(policy["cadence"]["weekly"])
            self.assertGreater(policy["max_db_age_days"], 0)
            self.assertGreater(policy["max_exception_days"], 0)

            lock = report["cargo_lock"]
            self.assertRegex(lock["sha256"], r"^[0-9a-f]{64}$")
            self.assertGreater(lock["external_packages"], 0)
            self.assertGreaterEqual(lock["workspace_packages"], 1)

            native_names = {entry["name"].lower() for entry in report["native_dependencies"]}
            for expected in (
                "sdl3",
                "alsa",
                "vulkan",
                "libavformat",
                "libavcodec",
                "libavutil",
                "libswresample",
                "libswscale",
                "libjpeg",
                "libwebp",
                "libc",
            ):
                self.assertIn(expected, native_names)

            self.assertEqual(report["findings"], [])

    def test_audit_stale_or_flagged_fixture(self):
        sample_lock = """version = 4

[[package]]
name = "demo-crate"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0000000000000000000000000000000000000000000000000000000000000000"
"""
        base_policy = {
            "owner": "seguridad-wasos",
            "cadence": {"on_dependency_change": True, "weekly": "0 6 * * 1"},
            "max_db_age_days": 14,
            "max_exception_days": 30,
            "critical_crates": ["demo-crate"],
            "native_dependencies": [],
            "exceptions": [],
        }

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            lock_path = root / "Cargo.lock"
            lock_path.write_text(sample_lock, encoding="utf-8")

            # 1. Base de avisos caducada -> BLOCKED / STALE_DB
            stale_policy = root / "policy-stale.json"
            stale_policy.write_text(json.dumps(base_policy), encoding="utf-8")
            stale_db = root / "db-stale.json"
            stale_db.write_text(
                json.dumps(
                    {
                        "schema_version": 2,
                        "source": "fixture",
                        "updated_at": "2026-11-01",
                        "feeds": valid_feeds("2026-11-01"),
                        "coverage": valid_coverage(lock_path, base_policy),
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )
            out_stale = root / "out-stale.json"
            res = self.run_audit(
                "--lock",
                str(lock_path),
                "--policy",
                str(stale_policy),
                "--advisories",
                str(stale_db),
                "--as-of",
                "2026-12-24",
                "--out",
                str(out_stale),
            )
            self.assertNotEqual(res.returncode, 0)
            rep_stale = json.loads(out_stale.read_text(encoding="utf-8"))
            self.assertEqual(rep_stale["status"], "BLOCKED")
            self.assertIn("STALE_DB", rep_stale["reasons"])

            # 2. Aviso pendiente sin excepción -> BLOCKED / FLAGGED
            flagged_db = root / "db-flagged.json"
            flagged_db.write_text(
                json.dumps(
                    {
                        "schema_version": 2,
                        "source": "fixture",
                        "updated_at": "2026-12-20",
                        "feeds": valid_feeds("2026-12-20"),
                        "coverage": valid_coverage(lock_path, base_policy),
                        "advisories": [
                            {
                                "id": "RUSTSEC-2026-9999",
                                "ecosystem": "rust",
                                "crate": "demo-crate",
                                "versions": ["1.2.3"],
                                "severity": "high",
                                "summary": "aviso sintético de prueba",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            out_flagged = root / "out-flagged.json"
            res = self.run_audit(
                "--lock",
                str(lock_path),
                "--policy",
                str(stale_policy),
                "--advisories",
                str(flagged_db),
                "--as-of",
                "2026-12-24",
                "--out",
                str(out_flagged),
            )
            self.assertNotEqual(res.returncode, 0)
            rep_flagged = json.loads(out_flagged.read_text(encoding="utf-8"))
            self.assertEqual(rep_flagged["status"], "BLOCKED")
            self.assertIn("FLAGGED", rep_flagged["reasons"])
            self.assertEqual(rep_flagged["findings"][0]["id"], "RUSTSEC-2026-9999")
            self.assertEqual(rep_flagged["findings"][0]["crate"], "demo-crate")

            # 3. Excepción caducada -> BLOCKED / EXPIRED_EXCEPTION + FLAGGED
            expired_policy = dict(base_policy)
            expired_policy["exceptions"] = [
                {
                    "id": "EXC-001",
                    "advisory_id": "RUSTSEC-2026-9999",
                    "crate": "demo-crate",
                    "owner": "seguridad-wasos",
                    "reason": "pendiente de parche",
                    "expires_on": "2026-12-20",
                }
            ]
            expired_policy_path = root / "policy-expired.json"
            expired_policy_path.write_text(json.dumps(expired_policy), encoding="utf-8")
            out_expired = root / "out-expired.json"
            res = self.run_audit(
                "--lock",
                str(lock_path),
                "--policy",
                str(expired_policy_path),
                "--advisories",
                str(flagged_db),
                "--as-of",
                "2026-12-24",
                "--out",
                str(out_expired),
            )
            self.assertNotEqual(res.returncode, 0)
            rep_expired = json.loads(out_expired.read_text(encoding="utf-8"))
            self.assertEqual(rep_expired["status"], "BLOCKED")
            self.assertIn("EXPIRED_EXCEPTION", rep_expired["reasons"])
            self.assertIn("FLAGGED", rep_expired["reasons"])

            # 4. Excepción vigente con responsable y caducidad dentro del límite -> OK
            valid_policy = dict(base_policy)
            valid_policy["exceptions"] = [
                {
                    "id": "EXC-002",
                    "advisory_id": "RUSTSEC-2026-9999",
                    "crate": "demo-crate",
                    "owner": "seguridad-wasos",
                    "reason": "mitigado temporalmente en laboratorio",
                    "expires_on": "2027-01-10",
                }
            ]
            valid_policy_path = root / "policy-valid.json"
            valid_policy_path.write_text(json.dumps(valid_policy), encoding="utf-8")
            out_valid = root / "out-valid.json"
            res = self.run_audit(
                "--lock",
                str(lock_path),
                "--policy",
                str(valid_policy_path),
                "--advisories",
                str(flagged_db),
                "--as-of",
                "2026-12-24",
                "--out",
                str(out_valid),
            )
            self.assertEqual(res.returncode, 0, f"stderr={res.stderr}")
            rep_valid = json.loads(out_valid.read_text(encoding="utf-8"))
            self.assertEqual(rep_valid["status"], "OK")
            self.assertEqual(len(rep_valid["exceptions"]), 1)
            self.assertEqual(rep_valid["exceptions"][0]["id"], "EXC-002")

    def test_remove_audit_control_preserves_cargo(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            shutil.copy2(REPO / "Cargo.toml", root / "Cargo.toml")
            shutil.copy2(REPO / "Cargo.lock", root / "Cargo.lock")
            for subdir in ("crates", "fixtures"):
                src = REPO / subdir
                if src.is_dir():
                    shutil.copytree(src, root / subdir)

            # Confirmar que el control de auditoría no está presente en el clon temporal.
            self.assertFalse((root / "scripts" / "audit-deps.py").exists())
            self.assertFalse((root / "scripts" / "sync-deps-advisories.py").exists())
            self.assertFalse((root / "scripts" / "deps-audit-policy.json").exists())
            self.assertFalse((root / "scripts" / "deps-advisories.json").exists())
            self.assertFalse((root / ".github" / "workflows" / "deps-audit.yml").exists())

            res = subprocess.run(
                [
                    "cargo",
                    "metadata",
                    "--locked",
                    "--offline",
                    "--no-deps",
                    "--format-version",
                    "1",
                ],
                cwd=root,
                capture_output=True,
                text=True,
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            meta = json.loads(res.stdout)
            self.assertGreaterEqual(len(meta["workspace_members"]), 1)


    def test_sync_rust_and_native_feeds(self):
        sample_lock = """version = 4

[[package]]
name = "demo-crate"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0000000000000000000000000000000000000000000000000000000000000000"
"""
        policy = {
            "owner": "seguridad-wasos",
            "cadence": {"on_dependency_change": True, "weekly": "0 6 * * 1"},
            "max_db_age_days": 14,
            "max_exception_days": 30,
            "critical_crates": ["demo-crate"],
            "native_dependencies": [
                {"name": "SDL3", "pkg_config": "sdl3", "component": "wasos-display",
                 "debian_source": "libsdl3", "debian_13_version": "3.2.10+ds-1"}
            ],
            "exceptions": [],
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            lock_path = root / "Cargo.lock"
            policy_path = root / "policy.json"
            rust_feed = root / "rust.json"
            native_feed = root / "native.json"
            synced_db = root / "synced.json"
            report_path = root / "report.json"
            lock_path.write_text(sample_lock, encoding="utf-8")
            policy_path.write_text(json.dumps(policy), encoding="utf-8")

            rust_feed.write_text(
                json.dumps(
                    {
                        "source": "rustsec-advisory-db",
                        "updated_at": "2026-12-25",
                        "record_count": 100,
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )
            native_feed.write_text(
                json.dumps(
                    {
                        "source": "debian-13-security-tracker",
                        "updated_at": "2026-12-24",
                        "record_count": 40,
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )
            res = self.run_sync(
                "--rust-feed",
                str(rust_feed),
                "--native-feed",
                str(native_feed),
                "--lock",
                str(lock_path),
                "--policy",
                str(policy_path),
                "--as-of",
                "2026-12-25",
                "--out",
                str(synced_db),
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            db = json.loads(synced_db.read_text(encoding="utf-8"))
            self.assertEqual(db["schema_version"], 2)
            self.assertEqual(db["updated_at"], "2026-12-24")
            self.assertIn("rust", db["feeds"])
            self.assertIn("native", db["feeds"])
            self.assertIn("coverage", db)

            res = self.run_audit(
                "--lock",
                str(lock_path),
                "--policy",
                str(policy_path),
                "--advisories",
                str(synced_db),
                "--as-of",
                "2026-12-25",
                "--out",
                str(report_path),
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            rep = json.loads(report_path.read_text(encoding="utf-8"))
            self.assertEqual(rep["status"], "OK")
            self.assertIn("rust", rep["advisory_db"]["feeds"])
            self.assertIn("native", rep["advisory_db"]["feeds"])

            # Aviso nativo coincidente -> BLOCKED / FLAGGED con ecosystem == "native"
            native_feed.write_text(
                json.dumps(
                    {
                        "source": "debian-13-security-tracker",
                        "updated_at": "2026-12-25",
                        "record_count": 41,
                        "advisories": [
                            {
                                "id": "CVE-2026-0001",
                                "package": "sdl3",
                                "versions": ["*"],
                                "severity": "high",
                                "summary": "aviso nativo sintético",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            res = self.run_sync(
                "--rust-feed",
                str(rust_feed),
                "--native-feed",
                str(native_feed),
                "--lock",
                str(lock_path),
                "--policy",
                str(policy_path),
                "--as-of",
                "2026-12-25",
                "--out",
                str(synced_db),
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            res = self.run_audit(
                "--lock",
                str(lock_path),
                "--policy",
                str(policy_path),
                "--advisories",
                str(synced_db),
                "--as-of",
                "2026-12-25",
                "--out",
                str(report_path),
            )
            self.assertNotEqual(res.returncode, 0)
            rep = json.loads(report_path.read_text(encoding="utf-8"))
            self.assertEqual(rep["status"], "BLOCKED")
            self.assertIn("FLAGGED", rep["reasons"])
            self.assertEqual(rep["findings"][0]["ecosystem"], "native")
            self.assertEqual(rep["findings"][0]["id"], "CVE-2026-0001")

    def test_empty_incomplete_or_stale_feed_blocked(self):
        sample_lock = """version = 4

[[package]]
name = "demo-crate"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0000000000000000000000000000000000000000000000000000000000000000"
"""
        policy = {
            "owner": "seguridad-wasos",
            "cadence": {"on_dependency_change": True, "weekly": "0 6 * * 1"},
            "max_db_age_days": 14,
            "max_exception_days": 30,
            "critical_crates": ["demo-crate"],
            "native_dependencies": [],
            "exceptions": [],
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            lock_path = root / "Cargo.lock"
            policy_path = root / "policy.json"
            good_rust = root / "good-rust.json"
            empty_native = root / "empty-native.json"
            zero_native = root / "zero-native.json"
            bad_json = root / "bad.json"
            stale_native = root / "stale-native.json"
            out_db = root / "out.json"
            out_rep = root / "rep.json"

            lock_path.write_text(sample_lock, encoding="utf-8")
            policy_path.write_text(json.dumps(policy), encoding="utf-8")
            good_rust.write_text(
                json.dumps(
                    {
                        "source": "rustsec",
                        "updated_at": "2026-12-25",
                        "record_count": 10,
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )
            empty_native.write_text("", encoding="utf-8")
            zero_native.write_text(
                json.dumps(
                    {
                        "source": "debian",
                        "updated_at": "2026-12-25",
                        "record_count": 0,
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )
            bad_json.write_text("{invalido", encoding="utf-8")
            stale_native.write_text(
                json.dumps(
                    {
                        "source": "debian",
                        "updated_at": "2026-11-01",
                        "record_count": 5,
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )

            for bad_feed, token in (
                (empty_native, "EMPTY_FEED"),
                (zero_native, "EMPTY_FEED"),
                (bad_json, "INCOMPLETE_FEEDS"),
                (stale_native, "STALE_DB"),
            ):
                res = self.run_sync(
                    "--rust-feed",
                    str(good_rust),
                    "--native-feed",
                    str(bad_feed),
                    "--policy",
                    str(policy_path),
                    "--as-of",
                    "2026-12-25",
                    "--out",
                    str(out_db),
                )
                self.assertNotEqual(res.returncode, 0, f"debe fallar con {bad_feed.name}")
                self.assertIn(token, res.stderr)
                self.assertFalse(out_db.exists(), "no debe crear salida tras fallo")

            # audit-deps.py bloquea DB incompleta (sin feed nativo)
            incomplete_db = root / "incomplete.json"
            incomplete_db.write_text(
                json.dumps(
                    {
                        "schema_version": 2,
                        "source": "fixture",
                        "updated_at": "2026-12-25",
                        "feeds": {"rust": valid_feeds("2026-12-25")["rust"]},
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )
            res = self.run_audit(
                "--lock",
                str(lock_path),
                "--policy",
                str(policy_path),
                "--advisories",
                str(incomplete_db),
                "--as-of",
                "2026-12-25",
                "--out",
                str(out_rep),
            )
            self.assertNotEqual(res.returncode, 0)
            rep = json.loads(out_rep.read_text(encoding="utf-8"))
            self.assertEqual(rep["status"], "BLOCKED")
            self.assertIn("INCOMPLETE_FEEDS", rep["reasons"])

    def test_rejects_placeholder_unverified_db_and_rel01(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            placeholder_db = root / "placeholder.json"
            placeholder_db.write_text(
                json.dumps(
                    {
                        "schema_version": 2,
                        "source": "wasos-synced-advisory-db",
                        "updated_at": "2026-12-25",
                        "feeds": {
                            "rust": {
                                "source": "rustsec-advisory-db",
                                "updated_at": "2026-12-25",
                                "record_count": 750,
                                "sha256": "0" * 64,
                            },
                            "native": {
                                "source": "debian-13-security-tracker",
                                "updated_at": "2026-12-25",
                                "record_count": 120,
                                "sha256": "0" * 64,
                            },
                        },
                        "advisories": [],
                    }
                ),
                encoding="utf-8",
            )
            out_rep = root / "rep.json"
            res = self.run_audit(
                "--advisories",
                str(placeholder_db),
                "--as-of",
                "2026-12-26",
                "--out",
                str(out_rep),
            )
            self.assertNotEqual(res.returncode, 0)
            rep = json.loads(out_rep.read_text(encoding="utf-8"))
            self.assertEqual(rep["status"], "BLOCKED")
            self.assertIn("UNVERIFIED_FEED", rep["reasons"])
            self.assertIn("MISSING_COVERAGE", rep["reasons"])

            gate = self.run_release_gate(
                "--advisories",
                str(placeholder_db),
                "--as-of",
                "2026-12-26",
            )
            self.assertNotEqual(gate.returncode, 0)
            gate_rep = json.loads(gate.stdout)
            self.assertEqual(gate_rep["status"], "BLOCKED")
            self.assertTrue(any("DEP_AUDIT_BLOCKED" in r for r in gate_rep["blocked_reasons"]))

    def test_accepts_clean_accredited_db_and_rel01(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_rep = Path(tmp) / "rep.json"
            # La base real se renueva. Las fechas fijas son solo para fixtures fechadas.
            res = self.run_audit("--out", str(out_rep))
            self.assertEqual(res.returncode, 0, f"stdout={res.stdout}\nstderr={res.stderr}")
            rep = json.loads(out_rep.read_text(encoding="utf-8"))
            self.assertEqual(rep["status"], "OK")
            cov = rep["advisory_db"]["coverage"]
            self.assertTrue(cov["cargo_lock_sha256_matched"])
            self.assertEqual(cov["rust_packages_covered"], rep["cargo_lock"]["external_packages"])
            self.assertEqual(cov["native_packages_covered"], cov["native_packages_expected"])

            gate = self.run_release_gate()
            self.assertEqual(gate.returncode, 0, f"stdout={gate.stdout}\nstderr={gate.stderr}")
            gate_rep = json.loads(gate.stdout)
            self.assertEqual(gate_rep["status"], "PASS")
            self.assertEqual(gate_rep["dependency_audit_status"], "OK")

    def test_blocks_applicable_advisory_with_accredited_coverage_and_rel01(self):
        base_db = json.loads(ADVISORIES_FILE.read_text(encoding="utf-8"))
        base_db["advisories"] = [
            {
                "id": "RUSTSEC-2026-9998",
                "ecosystem": "rust",
                "crate": "libc",
                "versions": ["*"],
                "severity": "high",
                "summary": "aviso sintético con cobertura acreditada",
            }
        ]
        with tempfile.TemporaryDirectory() as tmp:
            flagged_db = Path(tmp) / "flagged.json"
            flagged_db.write_text(json.dumps(base_db), encoding="utf-8")
            out_rep = Path(tmp) / "rep.json"
            res = self.run_audit(
                "--advisories",
                str(flagged_db),
                "--out",
                str(out_rep),
            )
            self.assertNotEqual(res.returncode, 0)
            rep = json.loads(out_rep.read_text(encoding="utf-8"))
            self.assertEqual(rep["status"], "BLOCKED")
            self.assertIn("FLAGGED", rep["reasons"])

            gate = self.run_release_gate(
                "--advisories",
                str(flagged_db),
            )
            self.assertNotEqual(gate.returncode, 0)
            gate_rep = json.loads(gate.stdout)
            self.assertEqual(gate_rep["status"], "BLOCKED")
            self.assertTrue(any("DEP_AUDIT_BLOCKED" in r for r in gate_rep["blocked_reasons"]))

    def test_rejects_native_version_or_source_drift(self):
        policy = json.loads(POLICY_FILE.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            changed = Path(tmp) / "policy.json"
            for field, value in (("debian_13_version", "0.0.1-test"), ("debian_source", "other-source")):
                obj = json.loads(json.dumps(policy))
                obj["native_dependencies"][0][field] = value
                changed.write_text(json.dumps(obj), encoding="utf-8")
                proc = self.run_audit("--policy", str(changed))
                self.assertNotEqual(proc.returncode, 0)
                report = json.loads(proc.stdout)
                self.assertIn("UNCOVERED_INVENTORY", report["reasons"])

    def test_rejects_lock_drift_coverage_mismatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            drifted_lock = Path(tmp) / "Cargo.lock"
            original = (REPO / "Cargo.lock").read_text(encoding="utf-8")
            drifted_lock.write_text(
                original
                + """
[[package]]
name = "untracked-drift-crate"
version = "0.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1111111111111111111111111111111111111111111111111111111111111111"
""",
                encoding="utf-8",
            )
            out_rep = Path(tmp) / "rep.json"
            res = self.run_audit(
                "--lock",
                str(drifted_lock),
                "--out",
                str(out_rep),
            )
            self.assertNotEqual(res.returncode, 0)
            rep = json.loads(out_rep.read_text(encoding="utf-8"))
            self.assertEqual(rep["status"], "BLOCKED")
            self.assertIn("COVERAGE_MISMATCH", rep["reasons"])
            self.assertIn("UNCOVERED_INVENTORY", rep["reasons"])

    def test_ci_workflow_syncs_and_gate_blocks_stale_incomplete_and_flagged(self):
        workflow = (REPO / ".github" / "workflows" / "deps-audit.yml").read_text(encoding="utf-8")
        self.assertIn("scripts/sync-deps-advisories.py --live-osv", workflow)
        self.assertIn("scripts/audit-deps.py --advisories target/deps-advisories-live.json", workflow)
        self.assertIn("scripts/check-release-gate.py --advisories target/deps-advisories-live.json", workflow)
        self.assertIn("cron:", workflow)

        # Base vigente actual pasa la puerta.
        ok = self.run_release_gate()
        self.assertEqual(ok.returncode, 0, ok.stdout)
        self.assertEqual(json.loads(ok.stdout)["status"], "PASS")

        base_db = json.loads(ADVISORIES_FILE.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)

            # 1. Base caducada -> BLOCKED (STALE_DB).
            stale_db = root / "stale.json"
            stale_obj = json.loads(json.dumps(base_db))
            stale_obj["updated_at"] = "2026-01-01"
            stale_obj["feeds"]["rust"]["updated_at"] = "2026-01-01"
            stale_obj["feeds"]["native"]["updated_at"] = "2026-01-01"
            stale_db.write_text(json.dumps(stale_obj), encoding="utf-8")
            res_stale = self.run_release_gate("--advisories", str(stale_db))
            self.assertNotEqual(res_stale.returncode, 0)
            rep_stale = json.loads(res_stale.stdout)
            self.assertEqual(rep_stale["status"], "BLOCKED")
            self.assertTrue(any("STALE_DB" in r for r in rep_stale["blocked_reasons"]))

            # 2. Cobertura incompleta (falta un paquete Rust y nativo) -> BLOCKED (UNCOVERED_INVENTORY).
            incomplete_db = root / "incomplete.json"
            inc_obj = json.loads(json.dumps(base_db))
            inc_obj["coverage"]["rust_packages_queried"] = inc_obj["coverage"]["rust_packages_queried"][1:]
            inc_obj["coverage"]["native_packages_queried"] = inc_obj["coverage"]["native_packages_queried"][1:]
            incomplete_db.write_text(json.dumps(inc_obj), encoding="utf-8")
            res_inc = self.run_release_gate("--advisories", str(incomplete_db))
            self.assertNotEqual(res_inc.returncode, 0)
            rep_inc = json.loads(res_inc.stdout)
            self.assertEqual(rep_inc["status"], "BLOCKED")
            self.assertTrue(any("UNCOVERED_INVENTORY" in r for r in rep_inc["blocked_reasons"]))

            # 3. Aviso aplicable (nativo o Rust) -> BLOCKED (FLAGGED).
            flagged_db = root / "flagged.json"
            flag_obj = json.loads(json.dumps(base_db))
            flag_obj["advisories"] = [
                {
                    "id": "RUSTSEC-2026-7777",
                    "ecosystem": "rust",
                    "crate": "libc",
                    "versions": ["*"],
                    "severity": "high",
                    "summary": "aviso sintético DEP03",
                }
            ]
            flagged_db.write_text(json.dumps(flag_obj), encoding="utf-8")
            res_flag = self.run_release_gate("--advisories", str(flagged_db))
            self.assertNotEqual(res_flag.returncode, 0)
            rep_flag = json.loads(res_flag.stdout)
            self.assertEqual(rep_flag["status"], "BLOCKED")
            self.assertTrue(any("FLAGGED" in r for r in rep_flag["blocked_reasons"]))


if __name__ == "__main__":
    unittest.main()
