#!/usr/bin/env python3
"""Crea una app WasOS lista para compilar desde cualquier carpeta."""

import argparse
import os
import re
import sys
from pathlib import Path


def sanitize_crate_name(raw: str) -> str:
    name = re.sub(r"[^a-zA-Z0-9_-]", "-", raw.strip()).strip("-_").lower()
    if not name:
        raise ValueError("nombre de crate inválido")
    if name[0].isdigit():
        name = f"app-{name}"
    return name


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Genera un proyecto WasOS (.wasm) usando wasos-sdk."
    )
    parser.add_argument("dest", type=Path, help="Carpeta destino para la nueva app")
    parser.add_argument("--name", help="Nombre del paquete Cargo (por defecto: nombre de la carpeta)")
    parser.add_argument("--gpu", action="store_true", help="Usar sdk/template-gpu en lugar de sdk/template")
    parser.add_argument("--force", action="store_true", help="Sobrescribir archivos existentes")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    sdk_dir = repo_root / "sdk" / "wasos-sdk"
    template_name = "template-gpu" if args.gpu else "template"
    template_src = repo_root / "sdk" / template_name / "src" / "lib.rs"
    agents_src = repo_root / "sdk" / "AGENTS.md"

    if not sdk_dir.is_dir() or not template_src.is_file():
        print(f"error: no se encontró el SDK en {sdk_dir}", file=sys.stderr)
        return 1

    dest = args.dest.resolve()
    try:
        crate_name = sanitize_crate_name(args.name or dest.name)
    except ValueError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1

    cargo_toml = dest / "Cargo.toml"
    lib_rs = dest / "src" / "lib.rs"
    agents_md = dest / "AGENTS.md"
    targets = [cargo_toml, lib_rs, agents_md]

    existing = [p for p in targets if p.exists()]
    if existing and not args.force:
        joined = ", ".join(str(p) for p in existing)
        print(f"error: ya existen archivos ({joined}); usa --force para sobrescribir", file=sys.stderr)
        return 1

    (dest / "src").mkdir(parents=True, exist_ok=True)
    cargo_toml.write_text(
        f"""[package]
name = "{crate_name}"
version = "0.1.0"
edition = "2024"
license = "MIT OR Apache-2.0"

[lib]
crate-type = ["cdylib"]

[dependencies]
wasos-sdk = {{ path = "{sdk_dir}" }}

[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
strip = "symbols"
""",
        encoding="utf-8",
    )
    lib_rs.write_text(template_src.read_text(encoding="utf-8"), encoding="utf-8")
    if agents_src.is_file():
        agents_md.write_text(agents_src.read_text(encoding="utf-8"), encoding="utf-8")

    wasm_name = crate_name.replace("-", "_")
    print(f"App WasOS creada en: {dest} ({template_name})")
    print(f"Compilar: cargo build --manifest-path {cargo_toml} --target wasm32-unknown-unknown --release")
    print(f"Probar:   {repo_root / 'target' / 'wasos-desktop'} --check {dest / 'target' / 'wasm32-unknown-unknown' / 'release' / f'{wasm_name}.wasm'} --frames 5")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
