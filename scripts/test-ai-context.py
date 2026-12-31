#!/usr/bin/env python3
"""Pruebas unitarias para scripts/gen-ai-context.py (stdlib Python)."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GEN = ROOT / "scripts" / "gen-ai-context.py"


def load_gen_module():
    spec = importlib.util.spec_from_file_location("gen_ai_context", GEN)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def write_file(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def build_minimal_workspace(root: Path, extra_members: list[str] | None = None) -> None:
    members = ["crates/wasos-protocol", "crates/wasos-demo"] + (extra_members or [])
    members_toml = ", ".join(f'"{m}"' for m in members)
    write_file(
        root / "Cargo.toml",
        f'[workspace]\nresolver = "2"\nmembers = [{members_toml}]\n',
    )
    write_file(
        root / "crates/wasos-protocol/Cargo.toml",
        '[package]\nname = "wasos-protocol"\nversion = "0.1.0"\nedition = "2021"\n',
    )
    write_file(
        root / "crates/wasos-protocol/src/lib.rs",
        "pub trait Provider { fn id(&self) -> u64; }\n"
        "pub const DEMO_PROVIDER_ID_RESERVED: u64 = 21;\n",
    )
    write_file(
        root / "crates/wasos-demo/Cargo.toml",
        '[package]\nname = "wasos-demo"\nversion = "0.1.0"\nedition = "2021"\n'
        '[dependencies]\nwasos-protocol = { path = "../wasos-protocol" }\n',
    )


def run_gen(root: Path, *extra_args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(GEN), "--root", str(root), *extra_args],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )


class GenAiContextTests(unittest.TestCase):
    def test_provider_alias_listed(self) -> None:
        gen = load_gen_module()
        members = gen.load_members(ROOT)
        providers, violations = gen.scan_providers(members)
        self.assertEqual(violations, [])
        media = [p for p in providers if p["id"] == 21]
        self.assertEqual(len(media), 1)
        self.assertEqual(media[0]["crate"], "wasos-media")
        self.assertEqual(media[0]["struct"], "MediaService")

        rendered = gen.render_context(ROOT, members, providers)
        self.assertIn("| `21` | `wasos-media` | `MediaService` |", rendered)

        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-demo/src/lib.rs",
                "use wasos_protocol::{Provider, DEMO_PROVIDER_ID_RESERVED};\n"
                "pub const DEMO_PROVIDER_ID: u64 = DEMO_PROVIDER_ID_RESERVED;\n"
                "pub struct DemoService;\n"
                "impl Provider for DemoService {\n"
                "    fn id(&self) -> u64 {\n"
                "        DEMO_PROVIDER_ID\n"
                "    }\n"
                "}\n",
            )
            r = run_gen(ws)
            self.assertEqual(r.returncode, 0, r.stderr)
            out = (ws / "AI_CONTEXT.md").read_text(encoding="utf-8")
            self.assertIn("| `21` | `wasos-demo` | `DemoService` |", out)

    def test_provider_alias_collision_or_unknown(self) -> None:
        # 1. ID desconocido / no resuelto
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-demo/src/lib.rs",
                "use wasos_protocol::Provider;\n"
                "pub struct DemoService;\n"
                "impl Provider for DemoService {\n"
                "    fn id(&self) -> u64 {\n"
                "        UNKNOWN_PROVIDER_ID\n"
                "    }\n"
                "}\n",
            )
            r = run_gen(ws, "--check")
            self.assertEqual(r.returncode, 1)
            self.assertIn("UNKNOWN_PROVIDER_ID", r.stderr)
            self.assertIn("DemoService", r.stderr)

        # 2. Ciclo de alias
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-demo/src/lib.rs",
                "use wasos_protocol::Provider;\n"
                "pub const A_PROVIDER_ID: u64 = B_PROVIDER_ID;\n"
                "pub const B_PROVIDER_ID: u64 = A_PROVIDER_ID;\n"
                "pub struct DemoService;\n"
                "impl Provider for DemoService {\n"
                "    fn id(&self) -> u64 {\n"
                "        A_PROVIDER_ID\n"
                "    }\n"
                "}\n",
            )
            r = run_gen(ws, "--check")
            self.assertEqual(r.returncode, 1)
            self.assertIn("A_PROVIDER_ID", r.stderr)

        # 3. Colisión por alias con otro proveedor en el mismo ID (21)
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws, extra_members=["crates/wasos-dup"])
            write_file(
                ws / "crates/wasos-demo/src/lib.rs",
                "use wasos_protocol::{Provider, DEMO_PROVIDER_ID_RESERVED};\n"
                "pub const DEMO_PROVIDER_ID: u64 = DEMO_PROVIDER_ID_RESERVED;\n"
                "pub struct DemoService;\n"
                "impl Provider for DemoService {\n"
                "    fn id(&self) -> u64 {\n"
                "        DEMO_PROVIDER_ID\n"
                "    }\n"
                "}\n",
            )
            write_file(
                ws / "crates/wasos-dup/Cargo.toml",
                '[package]\nname = "wasos-dup"\nversion = "0.1.0"\nedition = "2021"\n'
                '[dependencies]\nwasos-protocol = { path = "../wasos-protocol" }\n',
            )
            write_file(
                ws / "crates/wasos-dup/src/lib.rs",
                "use wasos_protocol::Provider;\n"
                "pub const DUP_PROVIDER_ID: u64 = 21;\n"
                "pub struct DupService;\n"
                "impl Provider for DupService {\n"
                "    fn id(&self) -> u64 {\n"
                "        DUP_PROVIDER_ID\n"
                "    }\n"
                "}\n",
            )
            r = run_gen(ws, "--check")
            self.assertEqual(r.returncode, 1)
            self.assertIn("duplicado", r.stderr)
            self.assertIn("21", r.stderr)

    def test_profile_media_present(self) -> None:
        ai_context = (ROOT / "AI_CONTEXT.md").read_text(encoding="utf-8")
        self.assertIn("| `21` | `wasos-media` | `MediaService` |", ai_context)

        gen = load_gen_module()
        self.assertIn(21, gen.EXPECTED_THIRD_PARTY_IDS)
        members = gen.load_members(ROOT)
        providers, violations = gen.scan_providers(members)
        self.assertEqual(violations, [])
        self.assertEqual(gen.check_profile_inventory(ROOT, providers), [])

        # En un workspace sintético sin wasos-media y sin 21 en el perfil, debe pasar.
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-demo/src/lib.rs",
                "use wasos_protocol::Provider;\n"
                "pub const DEMO_PROVIDER_ID: u64 = 5;\n"
                "pub struct DemoService;\n"
                "impl Provider for DemoService {\n"
                "    fn id(&self) -> u64 {\n"
                "        DEMO_PROVIDER_ID\n"
                "    }\n"
                "}\n",
            )
            r_gen = run_gen(ws)
            self.assertEqual(r_gen.returncode, 0, r_gen.stderr)
            r_check = run_gen(ws, "--check")
            self.assertEqual(r_check.returncode, 0, r_check.stderr)
            out = (ws / "AI_CONTEXT.md").read_text(encoding="utf-8")
            self.assertNotIn("wasos-media", out)
            self.assertNotIn("| `21` |", out)

    def test_profile_unexpected_provider(self) -> None:
        gen = load_gen_module()
        base_ids = list(gen.EXPECTED_THIRD_PARTY_IDS)

        # 1. Omitir ID 21 en boot_third_party_with_gpu_adapter
        omitted = [pid for pid in base_ids if pid != 21]
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-app/src/wiring/mod.rs",
                "pub fn boot_third_party_with_gpu_adapter(_adapter: Option<&str>) {\n"
                f"    if ids != {omitted} {{\n"
                "        return;\n"
                "    }\n"
                "}\n",
            )
            r = run_gen(ws, "--check")
            self.assertEqual(r.returncode, 1)
            self.assertIn("RH21", r.stderr)

        # 2. Añadir ID inesperado 99 en boot_third_party_with_gpu_adapter
        unexpected = base_ids + [99]
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-app/src/wiring/mod.rs",
                "pub fn boot_third_party_with_gpu_adapter(_adapter: Option<&str>) {\n"
                f"    if ids != {unexpected} {{\n"
                "        return;\n"
                "    }\n"
                "}\n",
            )
            r = run_gen(ws, "--check")
            self.assertEqual(r.returncode, 1)
            self.assertIn("RH21", r.stderr)
            self.assertIn("99", r.stderr)

    def test_boundary_authorized_reader(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-app/src/host/media/reader.rs",
                "pub trait AuthorizedReader {\n"
                "    fn read_chunk(&mut self, buf: &mut [u8]) -> Result<usize, ()>;\n"
                "}\n"
                "pub fn pull(reader: &mut dyn AuthorizedReader, out: &mut [u8]) -> Result<usize, ()> {\n"
                "    reader.read_chunk(out)\n"
                "}\n",
            )
            r_gen = run_gen(ws)
            self.assertEqual(r_gen.returncode, 0, r_gen.stderr)
            r_check = run_gen(ws, "--check", "--enforce-rule", "WAS-ARCH002")
            self.assertEqual(r_check.returncode, 0, r_check.stderr)

    def test_boundary_media_dns(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-app/src/host/media/bad.rs",
                "use std::net::{TcpStream, ToSocketAddrs};\n"
                "pub fn resolve_and_connect(host: &str) {\n"
                "    let _ = host.to_socket_addrs();\n"
                "    let _ = TcpStream::connect(host);\n"
                "}\n",
            )
            r_check = run_gen(ws, "--check", "--enforce-rule", "WAS-ARCH002")
            self.assertEqual(r_check.returncode, 1)
            self.assertIn("WAS-ARCH002", r_check.stderr)
            self.assertIn("crates/wasos-app/src/host/media/bad.rs", r_check.stderr)

    def test_boundary_host_https_active_by_default(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-app/src/host/https.rs",
                "use std::net::TcpStream;\n"
                "pub fn hold(_socket: TcpStream) {}\n",
            )
            r_check = run_gen(ws, "--check")
            self.assertEqual(r_check.returncode, 1)
            self.assertIn("WAS-ARCH002", r_check.stderr)
            self.assertIn("crates/wasos-app/src/host/https.rs", r_check.stderr)

    def test_boundary_host_media_active_by_default(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            build_minimal_workspace(ws)
            write_file(
                ws / "crates/wasos-app/src/host/media/http_range.rs",
                "use std::net::{TcpStream, ToSocketAddrs};\n"
                "pub fn connect(host: &str) {\n"
                "    let _ = host.to_socket_addrs();\n"
                "    let _ = TcpStream::connect(host);\n"
                "}\n",
            )
            r_check = run_gen(ws, "--check")
            self.assertEqual(r_check.returncode, 1)
            self.assertIn("WAS-ARCH002", r_check.stderr)
            self.assertIn("crates/wasos-app/src/host/media/http_range.rs", r_check.stderr)

    def test_boundary_host_media_streaming_arch004_active_by_default(self) -> None:
        for rel in (
            "crates/wasos-app/src/host/media/streaming.rs",
            "crates/wasos-app/src/host/media/fixture.rs",
        ):
            with tempfile.TemporaryDirectory() as tmp:
                ws = Path(tmp)
                build_minimal_workspace(ws)
                write_file(
                    ws / rel,
                    "pub fn spawn_bg() {\n"
                    '    let _ = std::thread::Builder::new().name("bad".into());\n'
                    "}\n",
                )
                r_check = run_gen(ws, "--check")
                self.assertEqual(r_check.returncode, 1)
                self.assertIn("WAS-ARCH004", r_check.stderr)
                self.assertIn(rel, r_check.stderr)

    def test_boundary_arch004_remaining_paths_active_by_default(self) -> None:
        gen = load_gen_module()
        expected = (
            "crates/wasos-app/src/host/media/images.rs",
            "crates/wasos-app/src/host/media/playback.rs",
            "crates/wasos-app/src/wiring/audio.rs",
        )
        for rel in expected:
            self.assertIn(rel, gen.ACTIVE_ARCH004_PATHS)

        cases = (
            (
                "crates/wasos-app/src/host/media/images.rs",
                "pub fn spawn_bg() {\n"
                '    let _ = std::thread::Builder::new().name("img".into());\n'
                "}\n",
            ),
            (
                "crates/wasos-app/src/wiring/audio.rs",
                "pub fn spawn_bg() {\n"
                '    let _ = std::thread::Builder::new().name("aud".into());\n'
                "}\n",
            ),
            (
                "crates/wasos-app/src/host/media/playback.rs",
                'pub const WGSL: &str = "@vertex fn vs_main() {} @fragment fn fs_main() {}";\n',
            ),
        )
        for rel, body in cases:
            with tempfile.TemporaryDirectory() as tmp:
                ws = Path(tmp)
                build_minimal_workspace(ws)
                write_file(ws / rel, body)
                r_check = run_gen(ws, "--check")
                self.assertEqual(r_check.returncode, 1, rel)
                self.assertIn("WAS-ARCH004", r_check.stderr)
                self.assertIn(rel, r_check.stderr)

    def test_map_local_media_without_https(self) -> None:
        gen = load_gen_module()
        local_entries = [
            c for c in gen.FUNCTIONAL_CONTRACTS if c["operation"] == "media.local"
        ]
        self.assertEqual(len(local_entries), 1)
        local = local_entries[0]
        self.assertNotIn("https", local["required"])

        # Sin proveedor https, media.local debe seguir siendo válida.
        errors = gen.check_required_contracts(local_entries, {"fs"})
        self.assertEqual(errors, [])

        # Vista acotada por dominio vía CLI.
        r = run_gen(ROOT, "--domain", "media")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("media.local", r.stdout)
        self.assertIn("sin https", r.stdout)
        self.assertNotIn("## Dependencias externas confinadas", r.stdout)

    def test_map_missing_required_contract(self) -> None:
        gen = load_gen_module()
        contracts = (
            {
                "operation": "media.local",
                "domain": "media",
                "offers": ("media.decode.local",),
                "required": ("fs",),
                "optional": ("audio", "gpu"),
                "when_absent": "sin https sigue reproduciendo archivos autorizados",
            },
            {
                "operation": "https.client",
                "domain": "https",
                "offers": ("https",),
                "required": ("net",),
                "optional": (),
                "when_absent": "sin net no opera",
            },
        )
        errors = gen.check_required_contracts(contracts, {"fs"})
        self.assertEqual(len(errors), 1)
        self.assertIn("https.client", errors[0])
        self.assertIn("net", errors[0])


if __name__ == "__main__":
    unittest.main()
