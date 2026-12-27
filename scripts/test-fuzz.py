"""Pruebas del arnés de fuzzing externo a producción (FZ01)."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[1]
RUNNER = REPO / "scripts" / "run-fuzz.py"
CORPUS = REPO / "scripts" / "fuzz" / "corpus"
TARGETS = ("ipc", "abi", "manifest", "url", "ws", "mp4", "h264", "aac", "gpu_cmd", "wasi_lite")


def workspace_packages(cwd: Path) -> list[str]:
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"],
        cwd=cwd,
        capture_output=True,
        text=True,
        check=True,
    )
    meta = json.loads(result.stdout)
    return sorted(pkg["name"] for pkg in meta["packages"])


class FuzzHarnessTests(unittest.TestCase):
    def run_fuzz(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(RUNNER), *args],
            cwd=REPO,
            capture_output=True,
            text=True,
        )

    def test_fuzz_seed_replay(self):
        self.assertTrue(RUNNER.is_file(), "falta scripts/run-fuzz.py")
        for target in TARGETS:
            tdir = CORPUS / target
            self.assertTrue(tdir.is_dir(), f"falta directorio de corpus para {target}: {tdir}")
            seeds = [p for p in sorted(tdir.iterdir()) if p.is_file() and p.stat().st_size > 0]
            self.assertGreaterEqual(
                len(seeds),
                2,
                f"el objetivo {target} debe tener al menos 2 semillas no vacías",
            )

        with tempfile.TemporaryDirectory() as tmp:
            report_path = Path(tmp) / "short-report.json"
            result = self.run_fuzz("--mode", "short", "--report", str(report_path))
            self.assertEqual(
                result.returncode,
                0,
                f"stdout={result.stdout}\nstderr={result.stderr}",
            )
            self.assertTrue(report_path.is_file(), "no se generó el informe JSON corto")
            report = json.loads(report_path.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "OK")
            self.assertEqual(report["failures"], 0)
            targets_report = report["targets"]
            for target in TARGETS:
                self.assertIn(target, targets_report)
                entry = targets_report[target]
                self.assertGreaterEqual(entry["seeds_replayed"], 2)
                self.assertGreater(entry["iterations_run"], 0)
                self.assertEqual(entry["failures"], 0)

    def test_fuzz_failure_capture(self):
        self.assertTrue(RUNNER.is_file(), "falta scripts/run-fuzz.py")
        token = "FZ01_SYNTH_FAULT"
        payload = b"PREFIX_PAD_" + token.encode("ascii") + b"_SUFFIX_PADDING_123456"
        self.assertEqual(len(payload), 49)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            corpus_dir = root / "corpus"
            ipc_dir = corpus_dir / "ipc"
            ipc_dir.mkdir(parents=True)
            (ipc_dir / "synthetic.bin").write_bytes(payload)
            artifacts_dir = root / "artifacts"
            report_path = root / "fail-report.json"

            result = self.run_fuzz(
                "--mode",
                "fuzz",
                "--target",
                "ipc",
                "--corpus",
                str(corpus_dir),
                "--iterations",
                "32",
                "--seed",
                "7",
                "--artifacts",
                str(artifacts_dir),
                "--report",
                str(report_path),
                "--synthetic-fault-token",
                token,
            )
            self.assertNotEqual(result.returncode, 0, "el fallo sintético debe retornar código != 0")
            self.assertTrue(report_path.is_file(), "no se generó fail-report.json")
            report = json.loads(report_path.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "FAILED")
            self.assertGreaterEqual(report["failures"], 1)

            crash_dirs = sorted(p for p in artifacts_dir.iterdir() if p.is_dir())
            self.assertGreaterEqual(len(crash_dirs), 1, "no se guardó el directorio de artefactos")
            crash_dir = crash_dirs[0]
            min_input = crash_dir / "input.bin"
            repro_file = crash_dir / "repro.json"
            self.assertTrue(min_input.is_file(), "falta input.bin minimizado")
            self.assertTrue(repro_file.is_file(), "falta repro.json")

            minimized = min_input.read_bytes()
            self.assertLess(len(minimized), len(payload))
            self.assertEqual(minimized, token.encode("ascii"))

            repro = json.loads(repro_file.read_text(encoding="utf-8"))
            for key in (
                "target",
                "seed",
                "original_len",
                "minimized_len",
                "sha256",
                "error",
                "replay_command",
            ):
                self.assertIn(key, repro)
            self.assertEqual(repro["target"], "ipc")
            self.assertEqual(repro["seed"], 7)
            self.assertEqual(repro["original_len"], len(payload))
            self.assertEqual(repro["minimized_len"], len(minimized))
            self.assertRegex(repro["sha256"], r"^[0-9a-f]{64}$")

            # Reproducir el artefacto minimizado con el token sintético debe fallar.
            replay_fail = self.run_fuzz(
                "--mode",
                "replay-file",
                "--target",
                "ipc",
                "--input",
                str(min_input),
                "--synthetic-fault-token",
                token,
            )
            self.assertNotEqual(
                replay_fail.returncode,
                0,
                f"el replay del artefacto minimizado no reprodujo el fallo:\n{replay_fail.stdout}\n{replay_fail.stderr}",
            )

            # Sin el fallo sintético, la misma entrada convertida en regresión debe pasar.
            replay_clean = self.run_fuzz(
                "--mode",
                "replay-file",
                "--target",
                "ipc",
                "--input",
                str(min_input),
            )
            self.assertEqual(
                replay_clean.returncode,
                0,
                f"stdout={replay_clean.stdout}\nstderr={replay_clean.stderr}",
            )

    def test_harness_removal_without_binary_change(self):
        root_manifest = (REPO / "Cargo.toml").read_text(encoding="utf-8")
        root_lock = (REPO / "Cargo.lock").read_text(encoding="utf-8")
        for needle in ("wasos-fuzz-harness", "scripts/fuzz"):
            self.assertNotIn(needle, root_manifest, f"Cargo.toml no debe referenciar {needle}")
            self.assertNotIn(needle, root_lock, f"Cargo.lock no debe referenciar {needle}")

        expected_packages = workspace_packages(REPO)
        with tempfile.TemporaryDirectory() as tmp:
            clean_root = Path(tmp) / "repo"
            clean_root.mkdir()
            for filename in ("Cargo.toml", "Cargo.lock"):
                shutil.copy2(REPO / filename, clean_root / filename)
            for dirname in (".cargo", "crates", "fixtures"):
                src = REPO / dirname
                if src.is_dir():
                    shutil.copytree(src, clean_root / dirname)
            removed_packages = workspace_packages(clean_root)
            self.assertEqual(removed_packages, expected_packages)


if __name__ == "__main__":
    unittest.main()
