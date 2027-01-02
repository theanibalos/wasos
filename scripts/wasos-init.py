#!/usr/bin/env python3
"""Crea una app WasOS lista para compilar desde cualquier carpeta."""

import argparse
import re
import shutil
import tempfile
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
    abi_dir = repo_root / "crates" / "wasos-abi"
    template_name = "template-gpu" if args.gpu else "template"
    template_src = repo_root / "sdk" / template_name / "src" / "lib.rs"
    agents_src = repo_root / "sdk" / "AGENTS.md"

    if not sdk_dir.is_dir() or not abi_dir.is_dir() or not template_src.is_file():
        print(f"error: no se encontró el SDK/ABI en {sdk_dir} / {abi_dir}", file=sys.stderr)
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
    vendored_sdk = dest / "wasos-sdk"
    vendored_abi = dest / "wasos-abi"
    if (
        dest.is_relative_to(sdk_dir)
        or dest.is_relative_to(abi_dir)
        or vendored_sdk == sdk_dir
        or vendored_abi == abi_dir
    ):
        parser.error("el destino se solapa con el SDK o ABI original")
    licenses = [dest / name for name in ("LICENSE-MIT", "LICENSE-APACHE")]
    targets = [cargo_toml, lib_rs, agents_md, vendored_sdk, vendored_abi, *licenses]
    if any(p.is_symlink() for p in [dest / "src", *targets]):
        parser.error("el destino contiene enlaces simbólicos")

    existing = [p for p in targets if p.exists()]
    if existing and not args.force:
        joined = ", ".join(str(p) for p in existing)
        print(f"error: ya existen archivos ({joined}); usa --force para sobrescribir", file=sys.stderr)
        return 1

    (dest / "src").mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest) as stage:
        fresh_sdk = Path(stage) / "wasos-sdk"
        fresh_abi = Path(stage) / "wasos-abi"
        shutil.copytree(sdk_dir, fresh_sdk, ignore=shutil.ignore_patterns("target", ".git"))
        shutil.copytree(abi_dir, fresh_abi, ignore=shutil.ignore_patterns("target", ".git"))
        sdk_manifest = fresh_sdk / "Cargo.toml"
        sdk_toml = sdk_manifest.read_text(encoding="utf-8")
        rewritten = sdk_toml.replace('path = "../../crates/wasos-abi"', 'path = "../wasos-abi"')
        if rewritten == sdk_toml:
            print("error: no se pudo ajustar la ruta de wasos-abi en wasos-sdk/Cargo.toml", file=sys.stderr)
            return 1
        sdk_manifest.write_text(rewritten, encoding="utf-8")
        for target_dir, fresh_dir, label in (
            (vendored_sdk, fresh_sdk, "SDK"),
            (vendored_abi, fresh_abi, "ABI"),
        ):
            if target_dir.exists():
                backup = Path(tempfile.mkdtemp(prefix=f"{label.lower()}-backup-", dir=dest))
                target_dir.rename(backup / target_dir.name)
                print(f"{label} anterior guardado en {backup}")
            fresh_dir.rename(target_dir)
    for lic in ("LICENSE-MIT", "LICENSE-APACHE"):
        lic_src = repo_root / "sdk" / lic
        if lic_src.is_file():
            shutil.copy2(lic_src, dest / lic)

    cargo_toml.write_text(
        f"""[package]
name = "{crate_name}"
version = "0.1.0"
edition = "2024"
license = "MIT OR Apache-2.0"

[lib]
crate-type = ["cdylib"]

[dependencies]
wasos-sdk = {{ path = "wasos-sdk" }}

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
        agents_text = agents_src.read_text(encoding="utf-8")
        # Ajustar enlaces relativos para que sigan siendo válidos fuera del repo.
        raw_base = "https://github.com/theanibalos/wasos/blob/main"
        agents_text = agents_text.replace("(COMPATIBILITY.md)", f"({raw_base}/sdk/COMPATIBILITY.md)")
        agents_text = agents_text.replace("(FUNCIONES.md)", f"({raw_base}/sdk/FUNCIONES.md)")
        agents_text = agents_text.replace("(../docs/GUIA_APPS.md)", f"({raw_base}/docs/GUIA_APPS.md)")
        agents_md.write_text(agents_text, encoding="utf-8")

    wasm_name = crate_name.replace("-", "_")
    print(f"App WasOS creada en: {dest} ({template_name})")
    print(f"Compilar: cargo build --manifest-path {cargo_toml} --target wasm32-unknown-unknown --release")
    print(f"Probar:   {repo_root / 'target' / 'wasos-desktop'} --check {dest / 'target' / 'wasm32-unknown-unknown' / 'release' / f'{wasm_name}.wasm'} --frames 5")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
