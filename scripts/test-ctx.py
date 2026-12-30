#!/usr/bin/env python3
"""Pruebas unitarias para scripts/ctx.py (stdlib Python)."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CTX = ROOT / "scripts" / "ctx.py"


def run_ctx(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(CTX), *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )


class CtxTests(unittest.TestCase):
    def test_refuses_roadmap_done_direct_and_find(self) -> None:
        r_slice = run_ctx("slice", "ROADMAP_DONE.md", "GQ01")
        self.assertEqual(r_slice.returncode, 2)
        self.assertIn("ROADMAP_DONE.md", r_slice.stderr)

        r_out = run_ctx("outline", "ROADMAP_DONE.md")
        self.assertEqual(r_out.returncode, 2)

        r_find = run_ctx("find", "GQ01", "--max", "20")
        self.assertEqual(r_find.returncode, 0)
        for line in r_find.stdout.splitlines():
            self.assertFalse(line.startswith("ROADMAP_DONE.md:"), line)

    def test_outline_and_slice_rust_block(self) -> None:
        r_out = run_ctx("outline", "crates/wasos-gpu/src/process.rs")
        self.assertEqual(r_out.returncode, 0, r_out.stderr)
        self.assertIn("ProcessGpuService", r_out.stdout)

        r_slice = run_ctx("slice", "crates/wasos-gpu/src/process/codec.rs", "fn encode_gpu_error")
        self.assertEqual(r_slice.returncode, 0, r_slice.stderr)
        self.assertIn("fn encode_gpu_error", r_slice.stdout)
        self.assertIn("}", r_slice.stdout)
        # No debe volcar el archivo entero.
        self.assertLess(len(r_slice.stdout.splitlines()), 60)

    def test_sec_and_doc_lookup(self) -> None:
        r_sec = run_ctx("sec", "Orden y cuotas")
        self.assertEqual(r_sec.returncode, 0, r_sec.stderr)
        self.assertIn("SECURITY.md:L", r_sec.stdout)
        self.assertIn("GQ11", r_sec.stdout)

        r_doc = run_ctx("doc", "GQ12")
        self.assertEqual(r_doc.returncode, 0, r_doc.stderr)
        self.assertIn("GQ12", r_doc.stdout)

    def test_refuses_outside_repo(self) -> None:
        r = run_ctx("outline", "/etc/passwd")
        self.assertEqual(r.returncode, 2)


if __name__ == "__main__":
    unittest.main()
