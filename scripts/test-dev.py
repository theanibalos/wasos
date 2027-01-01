"""Verifica el destino sin lanzar una compilación ni conectarse a una VM."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class Workflow(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        repo = Path(__file__).resolve().parents[1]
        for name in ("dev", "scripts/build-workflow.sh", "scripts/remote-build.sh"):
            dest = self.root / name
            dest.parent.mkdir(exist_ok=True)
            shutil.copy(repo / name, dest)
        builder = self.root / "infra/builder"
        (builder / "private").mkdir(parents=True)
        for name in ("known_hosts", "private/id_ed25519", "inventory.ini"):
            (builder / name).write_text("192.168.1.10 fake\n")
        for cmd in ("cargo", "ssh", "rsync"):
            tool = self.root / cmd
            tool.write_text(f'#!/bin/sh\necho "{cmd} $*" >> calls\n' +
                            ('exit 42\n' if cmd == 'ssh' else 'exit 0\n'))
            tool.chmod(0o755)

    def invoke(self, *args):
        env = dict(os.environ, PATH=f"{self.root}:{os.environ['PATH']}")
        result = subprocess.run(["./dev", *args], env=env, cwd=self.root, capture_output=True)
        return result.returncode, (self.root / "calls").read_text().splitlines()

    def test_local_default(self):
        self.assertEqual(self.invoke("browser"), (0, [
            "cargo build --locked -p wasos-worker --bin wasos-abi-child",
            "cargo build --locked -p wasos-gpu --bin wasos-gpu-child",
            "cargo test --locked -p wasos-app --all-features --test browser",
        ]))

    def test_stale_abi_child_build_failure_stops_tests(self):
        stale = self.root / "target/debug/wasos-abi-child"
        stale.parent.mkdir(parents=True)
        stale.write_text("obsolete")
        cargo = self.root / "cargo"
        cargo.write_text('#!/bin/sh\necho "cargo $*" >> calls\nexit 42\n')
        for args in (["browser"], ["test"], ["gate"], ["case", "wasos-app", "release_supported_profile"]):
            with self.subTest(args=args):
                (self.root / "calls").unlink(missing_ok=True)
                self.assertEqual(self.invoke(*args), (42, [
                    "cargo build --locked -p wasos-worker --bin wasos-abi-child",
                ]))

    def test_remote_failure_stays_remote(self):
        code, calls = self.invoke("--remote", "case", "wasos-app", "hyperlink_same_and_cross_origin", "--test", "browser")
        self.assertEqual(code, 42)
        self.assertEqual([line.split()[0] for line in calls if line.startswith(("rsync ", "ssh ", "cargo "))],
                         ["rsync", "ssh"])
        self.assertIn("case wasos-app hyperlink_same_and_cross_origin --test browser", " ".join(calls))

    def test_remote_build_jobs(self):
        code, calls = self.invoke("--remote", "build")
        self.assertEqual(code, 42)  # El doble de SSH registra la orden y termina.
        self.assertIn("CARGO_BUILD_JOBS=24 RUST_TEST_THREADS=2", " ".join(calls))

    def test_remote_nested_limit(self):
        for command in (["test"], ["gate"], ["case", "wasos-app", "remove_blocks"]):
            with self.subTest(command=command):
                (self.root / "calls").unlink(missing_ok=True)
                code, calls = self.invoke("--remote", *command)
                self.assertEqual(code, 42)
                self.assertIn("CARGO_BUILD_JOBS=3 RUST_TEST_THREADS=8", " ".join(calls))

    def test_empty_filter_fails(self):
        self.assertEqual(self.invoke("--local", "case", "wasos-app", "missing")[0], 1)

    def test_gate_runs_nav_and_release_together_and_propagates_failure(self):
        # La puerta local necesita python3/scripts stubs solo para no ejecutar todo el workspace real;
        # interceptamos la llamada combinada `--test nav --test release` en el doble de cargo.
        scripts_dir = self.root / "scripts"
        for name in ("check-build-profiles.py", "test-dev.py", "test-docs.py", "test-deps-audit.py", "test-release-provenance.py", "test-fuzz.py",
                     "test-ai-context.py", "check-release-gate.py", "gen-ai-context.py"):
            (scripts_dir / name).write_text("import sys; sys.exit(0)\n")
        test_cached = scripts_dir / "test-cached.sh"
        test_cached.write_text("#!/bin/sh\necho \"test-cached $*\" >> calls\nexit 0\n")
        test_cached.chmod(0o755)
        cargo = self.root / "cargo"
        cargo.write_text(
            '#!/bin/sh\n'
            'echo "cargo $*" >> calls\n'
            'if [ "${FAIL_NAV_RELEASE:-0}" = "1" ] && echo "$*" | grep -q -- "--test nav --test release"; then\n'
            '    exit 42\n'
            'fi\n'
            'exit 0\n'
        )
        cargo.chmod(0o755)

        code, calls = self.invoke("gate")
        self.assertEqual(code, 0)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test stability -- --test-threads=1", calls)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test nav --test release", calls)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test security_network -- --test-threads=1", calls)

        (self.root / "calls").unlink(missing_ok=True)
        env = dict(os.environ, PATH=f"{self.root}:{os.environ['PATH']}", FAIL_NAV_RELEASE="1")
        result = subprocess.run(["./dev", "gate"], env=env, cwd=self.root, capture_output=True)
        calls = (self.root / "calls").read_text().splitlines()
        self.assertEqual(result.returncode, 42)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test nav --test release", calls)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test security_network -- --test-threads=1", calls)
        self.assertFalse(any(line.startswith("test-cached ") for line in calls))

    def test_fast_gate_skips_test_cached(self):
        scripts_dir = self.root / "scripts"
        for name in ("check-build-profiles.py", "test-dev.py", "test-docs.py", "test-deps-audit.py", "test-release-provenance.py", "test-fuzz.py",
                     "test-ai-context.py", "check-release-gate.py", "gen-ai-context.py"):
            (scripts_dir / name).write_text("import sys; sys.exit(0)\n")
        test_cached = scripts_dir / "test-cached.sh"
        test_cached.write_text("#!/bin/sh\necho \"test-cached $*\" >> calls\nexit 0\n")
        test_cached.chmod(0o755)
        code, calls = self.invoke("fast-gate")
        self.assertEqual(code, 0)
        self.assertIn("cargo build --locked -p wasos-worker --bin wasos-abi-child", calls)
        self.assertIn("cargo build --locked -p wasos-gpu --bin wasos-gpu-child", calls)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test browser", calls)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test abi_process -- --test-threads=1", calls)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test nav --test release", calls)
        self.assertIn("cargo test --locked -p wasos-app --all-features --test security_network -- --test-threads=1", calls)
        self.assertFalse(any(line.startswith("test-cached ") for line in calls))

    def test_run_does_not_start_lab(self):
        for cmd in ("docker", "curl"):
            tool = self.root / cmd
            tool.write_text(f'#!/bin/sh\necho "{cmd} $*" >> calls\nexit 0\n')
            tool.chmod(0o755)
        desktop = self.root / "target/wasos-desktop"
        desktop.parent.mkdir()
        desktop.write_text('#!/bin/sh\necho "desktop $*" >> calls\nexit 0\n')
        desktop.chmod(0o755)
        code, calls = self.invoke("run")
        self.assertEqual(code, 0)
        self.assertEqual(calls, ["desktop --desktop https://wasos.app/index.wasm"])


if __name__ == "__main__":
    unittest.main()
