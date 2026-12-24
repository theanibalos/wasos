"""Pruebas de auditoría de dependencias Rust y nativas (DEP01)."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[1]
AUDIT_SCRIPT = REPO / "scripts" / "audit-deps.py"
POLICY_FILE = REPO / "scripts" / "deps-audit-policy.json"
ADVISORIES_FILE = REPO / "scripts" / "deps-advisories.json"


class DepsAuditTests(unittest.TestCase):
    def run_audit(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(AUDIT_SCRIPT), *args],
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
                        "schema_version": 1,
                        "source": "fixture",
                        "updated_at": "2026-11-01",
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
                        "schema_version": 1,
                        "source": "fixture",
                        "updated_at": "2026-12-20",
                        "advisories": [
                            {
                                "id": "RUSTSEC-2026-9999",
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


if __name__ == "__main__":
    unittest.main()
