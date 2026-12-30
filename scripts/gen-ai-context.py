#!/usr/bin/env python3
"""Genera y verifica AI_CONTEXT.md y las fronteras del microkernel WasOS.

Usa únicamente la biblioteca estándar de Python 3 (sin dependencias externas).
Es completamente retirable: ningún Cargo.toml ni prueba de Cargo depende de él
salvo crates/wasos-app/tests/ai_context.rs.
"""

from __future__ import annotations

import argparse
import difflib
import glob
import json
import re
import sys
import tomllib
from pathlib import Path

MOD_TESTS_RE = re.compile(r"\n#\[cfg\(test\)\]\s*\n\s*mod\s+tests\b")
CONST_ID_RE = re.compile(
    r"\bconst\s+([A-Z0-9_]*PROVIDER_ID)\s*:\s*u64\s*=\s*(\d+)\s*;"
)
IMPL_PROVIDER_RE = re.compile(
    r"impl(?:\s*<[^>]*>)?\s+(?:wasos_protocol::)?Provider\s+for\s+([A-Za-z0-9_]+)\s*\{"
)
FN_ID_RE = re.compile(r"fn\s+id\s*\(\s*&self\s*\)\s*->\s*u64\s*\{\s*([A-Za-z0-9_]+)\s*\}")
PUB_TYPE_RE = re.compile(
    r"^\s*pub\s+(?:struct|enum|trait)\s+([A-Za-z0-9_]+)\b", re.MULTILINE
)
PUB_FN_RE = re.compile(
    r"^\s*pub(?:\(crate\))?\s+fn\s+([A-Za-z0-9_]+)\b", re.MULTILINE
)
PUB_HOST_FN_RE = re.compile(r"^\s*pub\s+fn\s+([A-Za-z0-9_]+)\b", re.MULTILINE)
PUB_CRATE_TRAIT_RE = re.compile(
    r"^\s*pub\(crate\)\s+trait\s+([A-Za-z0-9_]+)\b", re.MULTILINE
)
VAL_TYPE_MAP = {
    "ValType::I32": "i32",
    "ValType::I64": "i64",
    "ValType::F32": "f32",
    "ValType::F64": "f64",
}


def strip_mod_tests(src: str) -> str:
    """Recorta únicamente el bloque final `#[cfg(test)] mod tests` si existe."""
    m = MOD_TESTS_RE.search(src)
    return src[: m.start()] if m else src


def strip_line_comments(src: str) -> str:
    """Elimina comentarios `//` para evitar falsos positivos al buscar `unsafe`."""
    out = []
    for line in src.splitlines():
        idx = line.find("//")
        out.append(line if idx == -1 else line[:idx])
    return "\n".join(out)


def find_balanced_paren(src: str, open_idx: int) -> int:
    """Devuelve el índice tras `)` que cierra el `(` en `open_idx`."""
    depth = 1
    i = open_idx + 1
    n = len(src)
    while i < n and depth > 0:
        ch = src[i]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        i += 1
    return i


def contains_feature_cfg(src: str) -> bool:
    """Detecta `#[cfg(...feature...)]` y `cfg!(...feature...)` incluso multilínea."""
    cleaned = strip_line_comments(src)
    for prefix in ("#[cfg(", "cfg!("):
        start = 0
        while True:
            idx = cleaned.find(prefix, start)
            if idx == -1:
                break
            open_paren = idx + len(prefix) - 1
            end_idx = find_balanced_paren(cleaned, open_paren)
            body = cleaned[open_paren + 1 : end_idx - 1]
            if re.search(r"\bfeature\b", body):
                return True
            start = end_idx
    return False


def collect_deps(data: dict, section: str) -> dict[str, object]:
    """Recoge dependencias de `[section]` y `[target.*.<section>]`."""
    deps: dict[str, object] = {}
    for k, v in data.get(section, {}).items():
        deps[k] = v
    for target_cfg in data.get("target", {}).values():
        if isinstance(target_cfg, dict):
            for k, v in target_cfg.get(section, {}).items():
                deps[k] = v
    return deps


def load_members(root: Path) -> list[dict]:
    """Carga y expande todos los miembros del workspace desde Cargo.toml."""
    ws_data = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    raw_members = ws_data.get("workspace", {}).get("members", [])
    member_dirs: list[Path] = []
    for pattern in raw_members:
        matches = sorted(glob.glob(str(root / pattern)))
        for match in matches:
            p = Path(match)
            if (p / "Cargo.toml").is_file():
                member_dirs.append(p)

    members = []
    for mdir in member_dirs:
        rel = mdir.relative_to(root).as_posix()
        data = tomllib.loads((mdir / "Cargo.toml").read_text(encoding="utf-8"))
        pkg = data.get("package", {})
        name = pkg.get("name", mdir.name)
        deps = collect_deps(data, "dependencies")
        dev_deps = collect_deps(data, "dev-dependencies")
        features = data.get("features", {})
        members.append(
            {
                "name": name,
                "path": mdir,
                "rel": rel,
                "is_fixture": rel.startswith("fixtures/"),
                "deps": deps,
                "dev_deps": dev_deps,
                "features": features,
            }
        )
    return members


def format_dep_spec(spec: object) -> str:
    if isinstance(spec, str):
        return spec
    if isinstance(spec, dict):
        ver = spec.get("version")
        feats = spec.get("features")
        if ver and feats:
            return f"{ver} ({','.join(feats)})"
        if ver:
            return str(ver)
        if feats:
            return f"features={','.join(feats)}"
    return "local"


def scan_providers(members: list[dict]) -> tuple[list[dict], list[str]]:
    """Extrae proveedores reales (`impl Provider`) y detecta IDs duplicados."""
    providers: list[dict] = []
    violations: list[str] = []
    seen_ids: dict[int, str] = {}

    for m in members:
        src_dir = m["path"] / "src"
        if not src_dir.is_dir():
            continue
        rs_files = sorted(src_dir.rglob("*.rs"))
        const_ids: dict[str, int] = {}
        sources: list[tuple[Path, str]] = []
        for rs in rs_files:
            text = strip_mod_tests(rs.read_text(encoding="utf-8"))
            sources.append((rs, text))
            for cname, cval in CONST_ID_RE.findall(text):
                const_ids[cname] = int(cval)

        for rs, text in sources:
            for match in IMPL_PROVIDER_RE.finditer(text):
                struct_name = match.group(1)
                block = text[match.end() : match.end() + 400]
                id_match = FN_ID_RE.search(block)
                if not id_match:
                    continue
                token = id_match.group(1)
                if token.isdigit():
                    pid = int(token)
                elif token in const_ids:
                    pid = const_ids[token]
                else:
                    continue
                if pid in seen_ids:
                    violations.append(
                        f"ID de proveedor duplicado `{pid}` entre `{seen_ids[pid]}` y `{m['name']}::{struct_name}`"
                    )
                else:
                    seen_ids[pid] = f"{m['name']}::{struct_name}"
                providers.append(
                    {
                        "id": pid,
                        "crate": m["name"],
                        "struct": struct_name,
                        "is_fixture": m["is_fixture"],
                        "source": rs,
                    }
                )

    providers.sort(key=lambda p: p["id"])
    return providers, violations


def check_boundaries(root: Path, members: list[dict]) -> list[str]:
    """Verifica las fronteras arquitectónicas del microkernel WasOS."""
    violations: list[str] = []
    ws_names = {m["name"] for m in members}

    for m in members:
        name = m["name"]
        deps = m["deps"]
        dev_deps = m["dev_deps"]

        if name == "wasos-protocol":
            for dep in sorted(deps):
                violations.append(
                    f"wasos-protocol no puede tener dependencias: `{dep}` en {m['rel']}/Cargo.toml"
                )
            for dep in sorted(dev_deps):
                if dep in ws_names:
                    violations.append(
                        f"wasos-protocol no puede tener dev-dependencia del workspace: `{dep}`"
                    )
            proto_src = m["path"] / "src"
            if proto_src.is_dir():
                for rs in sorted(proto_src.rglob("*.rs")):
                    body = strip_line_comments(rs.read_text(encoding="utf-8"))
                    if re.search(r"\bunsafe\b", body):
                        rel_rs = rs.relative_to(root).as_posix()
                        violations.append(f"wasos-protocol contiene `unsafe`: {rel_rs}")

        elif name == "wasos-kernel":
            for dep in sorted(deps):
                if dep != "wasos-protocol":
                    violations.append(
                        f"wasos-kernel solo puede depender de wasos-protocol, encontró `{dep}`"
                    )
            for dep in sorted(dev_deps):
                if dep in ws_names and dep != "wasos-protocol":
                    violations.append(
                        f"wasos-kernel dev-dependencies no puede referenciar `{dep}`"
                    )

        elif name != "wasos-app":
            for section_name, table in (("dependencies", deps), ("dev-dependencies", dev_deps)):
                for dep in sorted(table):
                    if dep in ws_names and dep != "wasos-protocol":
                        violations.append(
                            f"acoplamiento prohibido: `{name}` -> `{dep}` en [{section_name}]"
                        )

    wiring_prefix = "crates/wasos-app/src/wiring/"
    for group in ("crates", "fixtures"):
        gdir = root / group
        if not gdir.is_dir():
            continue
        for rs in sorted(gdir.rglob("*.rs")):
            rel = rs.relative_to(root).as_posix()
            parts = rel.split("/")
            if len(parts) < 4 or parts[2] != "src":
                continue
            if rel.startswith(wiring_prefix):
                continue
            content = rs.read_text(encoding="utf-8")
            if contains_feature_cfg(content):
                violations.append(
                    f"cfg de feature fuera de `{wiring_prefix}`: {rel}"
                )

    return violations


def parse_wasos_v0(root: Path) -> tuple[list[tuple[str, str]], list[tuple[str, str]]]:
    """Extrae los imports y exports requeridos de `wasos_v0` en crates/wasos-worker/src/abi."""
    candidates = [
        root / "crates/wasos-worker/src/abi/validate.rs",
        root / "crates/wasos-worker/src/abi/mod.rs",
        root / "crates/wasos-worker/src/abi.rs",
    ]
    abi_path = next((p for p in candidates if p.is_file()), None)
    if abi_path is None:
        return [], []
    text = abi_path.read_text(encoding="utf-8")
    imports: list[tuple[str, str]] = []
    match_start = text.find("let valid_sig = match name {")
    if match_start != -1:
        block_end = text.find("\n                _ => false,", match_start)
        if block_end != -1:
            block = text[match_start:block_end]
            for arm in re.finditer(r'"([a-z0-9_]+)"\s*=>\s*\{?(.*?)(?=\n\s*"|\Z)', block, re.S):
                fname = arm.group(1)
                body = arm.group(2)
                if "params().is_empty()" in body:
                    params = "()"
                else:
                    pm = re.search(r"params\(\)\s*==\s*\[([^\]]*)\]", body)
                    pitems = (
                        [VAL_TYPE_MAP.get(x.strip(), x.strip()) for x in pm.group(1).split(",") if x.strip()]
                        if pm
                        else []
                    )
                    params = f"({', '.join(pitems)})"
                if "results().is_empty()" in body:
                    results = "()"
                else:
                    rm = re.search(r"results\(\)\s*==\s*\[([^\]]*)\]", body)
                    ritems = (
                        [VAL_TYPE_MAP.get(x.strip(), x.strip()) for x in rm.group(1).split(",") if x.strip()]
                        if rm
                        else []
                    )
                    results = ", ".join(ritems) if ritems else "()"
                imports.append((fname, f"{params} -> {results}"))

    exports: list[tuple[str, str]] = []
    exp_start = text.find("core_exports()")
    if exp_start != -1:
        exp_end = text.find("if !(has_memory", exp_start)
        exp_block = text[exp_start:exp_end] if exp_end != -1 else text[exp_start : exp_start + 800]
        if '("memory", EntityType::Memory(_))' in exp_block:
            exports.append(("memory", "memory"))
        if '("wasos_init", EntityType::Func(' in exp_block:
            exports.append(("wasos_init", "(i32, i32) -> ()"))
        if '("wasos_frame", EntityType::Func(' in exp_block:
            exports.append(("wasos_frame", "(i32) -> ()"))

    return imports, exports


def infer_domain(crate_name: str, struct_name: str, is_fixture: bool) -> str | None:
    if is_fixture:
        return None
    if crate_name == "wasos-worker":
        return "abi" if struct_name == "AbiManager" else "worker"
    return crate_name.removeprefix("wasos-")


def features_for_provider(
    crate_name: str, struct_name: str, app_features: dict[str, list[str]]
) -> list[str]:
    if crate_name == "wasos-worker":
        if struct_name == "LocalWorker":
            return ["worker-local"]
        if struct_name == "ProcessWorker":
            return ["worker-process"]
        if struct_name == "AbiManager":
            return ["abi"]
    dep_ref = f"dep:{crate_name}"
    return [f for f, vals in app_features.items() if dep_ref in vals]


def domain_test_paths(root: Path, providers: list[dict], domains: set[str]) -> dict[str, list[str]]:
    """Asocia rutas explícitas por dominio sin inferirlas de nombres parecidos."""
    found = {domain: [] for domain in domains}
    for domain in domains:
        # Contrato y fachada tienen nombres de prueba exactos.
        for crate in ("wasos-protocol", "wasos-app"):
            tests_dir = root / "crates" / crate / "tests"
            for path in tests_dir.glob(f"{domain}*.rs"):
                # Exigir frontera de nombre para evitar, por ejemplo, `netx.rs`.
                if path.stem == domain or path.stem.startswith(domain + "_"):
                    found[domain].append(path.relative_to(root).as_posix())
                    modules = path.with_suffix("")
                    if any(modules.glob("*.rs")):
                        found[domain].append(modules.relative_to(root).as_posix() + "/")

        # Los tests del crate proveedor pueden cubrir varios archivos; el crate
        # se obtiene del proveedor y la carpeta de tests se enlaza como unidad.
        provider_crates = {
            p["crate"]
            for p in providers
            if infer_domain(p["crate"], p["struct"], p["is_fixture"]) == domain
        }
        provider_crates.add(f"wasos-{domain}")
        for crate in sorted(provider_crates):
            test_dir = root / "crates" / crate / "tests"
            if test_dir.is_dir() and any(test_dir.glob("*.rs")):
                found[domain].append(test_dir.relative_to(root).as_posix() + "/")

        # Algunos contratos, como ABI, usan módulos de pruebas bajo src/.
        if domain == "abi":
            for path in sorted((root / "crates/wasos-worker/src/abi").rglob("tests.rs")):
                found[domain].append(path.relative_to(root).as_posix())
        found[domain] = sorted(set(found[domain]))
    return found


def render_context(root: Path, members: list[dict], providers: list[dict]) -> str:
    member_by_name = {m["name"]: m for m in members}
    ws_names = set(member_by_name)
    app = member_by_name.get("wasos-app", {"features": {}})
    app_features: dict[str, list[str]] = app.get("features", {})

    proto_dir = root / "crates/wasos-protocol/src"
    wiring_dir = root / "crates/wasos-app/src/wiring"
    host_dir = root / "crates/wasos-app/src/host"
    kernel_dir = root / "crates/wasos-kernel/src"

    lines: list[str] = []
    lines.append("# AI_CONTEXT — Mapa vivo del microkernel WasOS")
    lines.append("")
    lines.append(
        "> Generado automáticamente por `scripts/gen-ai-context.py` (Python stdlib, retirable)."
    )
    lines.append(
        "> Regenerar tras cambios estructurales: `python3 scripts/gen-ai-context.py` · Verificar deriva y fronteras: `python3 scripts/gen-ai-context.py --check`."
    )
    lines.append("")
    lines.append("## Fronteras invariantes")
    lines.append("")
    lines.append("- `wasos-protocol`: 0 dependencias externas o del workspace y 0 `unsafe`.")
    lines.append("- `wasos-kernel`: solo depende de `wasos-protocol`.")
    lines.append(
        "- Servicios y fixtures: sin acoplamiento lateral entre sí; solo dependen de `wasos-protocol` (+ deps externas confinadas)."
    )
    lines.append(
        "- `#[cfg(feature = ...)]` y `cfg!(feature = ...)` confinados exclusivamente a `crates/wasos-app/src/wiring/`."
    )
    lines.append("- `Provider::id()` único por proveedor.")
    lines.append("")

    # Tabla maestra de proveedores
    lines.append("## Servicios y proveedores")
    lines.append("")
    lines.append("| ID | Crate | Proveedor | Feature(s) | Contrato | Wiring | Host | Deps externas |")
    lines.append("| --- | --- | --- | --- | --- | --- | --- | --- |")
    for p in providers:
        cname = p["crate"]
        sname = p["struct"]
        dom = infer_domain(cname, sname, p["is_fixture"])
        feats = features_for_provider(cname, sname, app_features)
        feat_str = ", ".join(f"`{f}`" for f in feats) if feats else "—"
        proto_path = f"crates/wasos-protocol/src/{dom}.rs" if dom and (proto_dir / f"{dom}.rs").is_file() else "—"
        wiring_path = (
            f"crates/wasos-app/src/wiring/{dom}.rs"
            if dom and (wiring_dir / f"{dom}.rs").is_file()
            else ("crates/wasos-app/src/wiring/mod.rs" if p["is_fixture"] else "—")
        )
        if dom and (host_dir / f"{dom}.rs").is_file():
            host_path = f"crates/wasos-app/src/host/{dom}.rs"
        elif dom and (host_dir / dom / "mod.rs").is_file():
            host_path = f"crates/wasos-app/src/host/{dom}/"
        else:
            host_path = "—"
        ext_deps = sorted(d for d in member_by_name[cname]["deps"] if d not in ws_names)
        ext_str = ", ".join(f"`{d}`" for d in ext_deps) if ext_deps else "—"
        proto_cell = f"`{proto_path}`" if proto_path != "—" else "—"
        wiring_cell = f"`{wiring_path}`" if wiring_path != "—" else "—"
        host_cell = f"`{host_path}`" if host_path != "—" else "—"
        lines.append(
            f"| `{p['id']}` | `{cname}` | `{sname}` | {feat_str} | {proto_cell} | {wiring_cell} | {host_cell} | {ext_str} |"
        )
    lines.append("")

    # Binarios auxiliares (fuente única en scripts/release-profile.json)
    profile_path = root / "scripts/release-profile.json"
    if profile_path.is_file():
        try:
            profile_data = json.loads(profile_path.read_text(encoding="utf-8"))
            helpers = profile_data.get("binaries", {}).get("helpers", [])
        except (OSError, json.JSONDecodeError):
            helpers = []
        if isinstance(helpers, list) and helpers:
            lines.append("## Binarios auxiliares")
            lines.append("")
            lines.append(
                "Fuente única: `scripts/release-profile.json` (`binaries.required` / `binaries.helpers`)."
            )
            lines.append("")
            lines.append("| Binario | Origen / Build | Resolución en host |")
            lines.append("| --- | --- | --- |")
            for item in helpers:
                if not isinstance(item, dict):
                    continue
                bname = item.get("name", "—")
                bsource = item.get("source", "—")
                bresolver = item.get("resolver", "—")
                lines.append(f"| `{bname}` | `{bsource}` | `{bresolver}` |")
            lines.append("")

    domains = {
        dom
        for p in providers
        if (dom := infer_domain(p["crate"], p["struct"], p["is_fixture"]))
    }
    domains.update(path.stem for path in proto_dir.glob("*.rs") if path.name != "lib.rs")
    tests_by_domain = domain_test_paths(root, providers, domains)
    lines.append("## Pruebas por dominio")
    lines.append("")
    lines.append("Puntos de entrada por nombre de dominio o prefijo `dominio_` y suites del proveedor. Para casos transversales consultar la ficha del ID.")
    lines.append("")
    lines.append("| Dominio | Pruebas |")
    lines.append("| --- | --- |")
    for dom in sorted(domains):
        paths = tests_by_domain[dom]
        paths_cell = ", ".join(f"`{path}`" for path in paths) if paths else "—"
        lines.append(f"| `{dom}` | {paths_cell} |")
    lines.append("")

    # Núcleo
    lines.append("## Núcleo (`wasos-kernel`)")
    lines.append("")
    if kernel_dir.is_dir():
        for rs in sorted(kernel_dir.glob("*.rs")):
            text = strip_mod_tests(rs.read_text(encoding="utf-8"))
            types = list(dict.fromkeys(PUB_TYPE_RE.findall(text)))
            fns = list(dict.fromkeys(PUB_FN_RE.findall(text)))
            rel = rs.relative_to(root).as_posix()
            lines.append(
                f"- `{rel}` — tipos: {', '.join(f'`{t}`' for t in types) or '—'}; métodos: {', '.join(f'`{f}`' for f in fns[:10]) or '—'}"
            )
    lines.append("")

    # Contratos en wasos-protocol
    lines.append("## Contratos por dominio (`crates/wasos-protocol/src/`)")
    lines.append("")
    if proto_dir.is_dir():
        for rs in sorted(proto_dir.glob("*.rs")):
            if rs.name == "lib.rs":
                continue
            text = rs.read_text(encoding="utf-8")
            sub_dir = proto_dir / rs.stem
            if sub_dir.is_dir():
                for sub_rs in sorted(sub_dir.rglob("*.rs")):
                    text += "\n" + sub_rs.read_text(encoding="utf-8")
            types = list(dict.fromkeys(PUB_TYPE_RE.findall(text)))
            summary = ", ".join(f"`{t}`" for t in types[:8])
            if len(types) > 8:
                summary += f" (+{len(types) - 8})"
            lines.append(f"- `{rs.name}`: {summary or '—'}")
    lines.append("")

    # Ensamblaje y fachada Host
    lines.append("## Ensamblaje y fachada `Host` (`crates/wasos-app/src/`)")
    lines.append("")
    lib_rs = root / "crates/wasos-app/src/lib.rs"
    if lib_rs.is_file():
        lines.append("- `crates/wasos-app/src/lib.rs`: fachada pública y re-exportaciones.")
    if wiring_dir.is_dir():
        w_items = [
            f"`{rs.name}`"
            for rs in sorted(wiring_dir.glob("*.rs"))
        ]
        lines.append(f"- `crates/wasos-app/src/wiring/`: {', '.join(w_items)}")
    for extra in ("desktop", "serve", "main"):
        ep_file = root / "crates/wasos-app/src" / f"{extra}.rs"
        ep_dir = root / "crates/wasos-app/src" / extra
        if ep_file.is_file():
            lines.append(f"- `crates/wasos-app/src/{extra}.rs`")
        elif (ep_dir / "mod.rs").is_file():
            lines.append(f"- `crates/wasos-app/src/{extra}/`")
    if host_dir.is_dir():
        lines.append("- `crates/wasos-app/src/host/`:")
        entries: list[tuple[str, list[Path], str]] = []
        for rs in sorted(host_dir.glob("*.rs")):
            entries.append((rs.name, [rs], rs.name))
        for sub in sorted(p for p in host_dir.iterdir() if p.is_dir() and (p / "mod.rs").is_file()):
            entries.append((sub.name, sorted(sub.rglob("*.rs")), f"{sub.name}/"))
        entries.sort(key=lambda item: item[0])
        for _key, rs_files, label in entries:
            combined = "\n".join(rs.read_text(encoding="utf-8") for rs in rs_files)
            traits = list(dict.fromkeys(PUB_CRATE_TRAIT_RE.findall(combined)))
            fns = list(dict.fromkeys(PUB_HOST_FN_RE.findall(combined)))
            trait_part = f"trait {', '.join(f'`{t}`' for t in traits)}; " if traits else ""
            fn_part = ", ".join(f"`{f}`" for f in fns[:6])
            if len(fns) > 6:
                fn_part += f" (+{len(fns) - 6})"
            lines.append(
                f"  - `{label}`: {trait_part}pub fn {fn_part or '—'}"
            )
    lines.append("")

    # Contrato wasos_v0
    imports, exports = parse_wasos_v0(root)
    abi_label = (
        "crates/wasos-worker/src/abi/"
        if (root / "crates/wasos-worker/src/abi").is_dir()
        else "crates/wasos-worker/src/abi.rs"
    )
    lines.append(f"## Contrato guest `wasos_v0` (`{abi_label}`)")
    lines.append("")
    if exports:
        exp_str = ", ".join(f"`{n}` `{sig}`" for n, sig in exports)
        lines.append(f"- Exports requeridos: {exp_str}")
    lines.append("- Imports permitidos:")
    for fname, fsig in imports:
        lines.append(f"  - `{fname}` `{fsig}`")
    lines.append("")

    # Dependencias externas confinadas
    lines.append("## Dependencias externas confinadas")
    lines.append("")
    lines.append("| Crate | Sección | Dependencia | Especificación |")
    lines.append("| --- | --- | --- | --- |")
    for m in sorted(members, key=lambda x: x["name"]):
        for section_name, table in (("dependencies", m["deps"]), ("dev-dependencies", m["dev_deps"])):
            for dep, spec in sorted(table.items()):
                if dep in ws_names:
                    continue
                lines.append(
                    f"| `{m['name']}` | `{section_name}` | `{dep}` | `{format_dep_spec(spec)}` |"
                )
    lines.append("")

    # Plantilla mínima
    lines.append("## Plantilla mínima para añadir un servicio nuevo")
    lines.append("")
    lines.append("1. **Contrato**: añadir `crates/wasos-protocol/src/<svc>.rs` (0 deps, 0 `unsafe`) y re-exportarlo en `crates/wasos-protocol/src/lib.rs`.")
    lines.append("2. **Crate proveedor**: crear `crates/wasos-<svc>/` dependiendo únicamente de `wasos-protocol` (+ deps externas confinadas), definir `<SVC>_PROVIDER_ID: u64` único e implementar `Provider`.")
    lines.append("3. **Workspace**: añadir `\"crates/wasos-<svc>\"` en `Cargo.toml` y la dependencia/feature opcional en `crates/wasos-app/Cargo.toml`.")
    lines.append("4. **Host**: añadir `crates/wasos-app/src/host/<svc>.rs` (trait `<Svc>Backend`, `*Stats`, métodos públicos y `remove_<svc>`) sin `#[cfg(feature)]`, y declararlo en `host/mod.rs` y `lib.rs`.")
    lines.append("5. **Wiring**: crear `crates/wasos-app/src/wiring/<svc>.rs` y registrar `#[cfg(feature = \"<svc>\")] mod <svc>;` + `host.install_<svc>()?;` en `crates/wasos-app/src/wiring/mod.rs`.")
    lines.append("6. **Pruebas y mapa**: añadir pruebas válida/adversarial y retirada física en `crates/wasos-app/tests/removal.rs`, regenerar con `python3 scripts/gen-ai-context.py` y validar con `python3 scripts/gen-ai-context.py --check`.")
    lines.append("")

    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Genera y verifica AI_CONTEXT.md y fronteras del microkernel WasOS."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Comprueba fronteras y que AI_CONTEXT.md esté al día sin modificarlo.",
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Raíz del workspace (por defecto, el directorio padre de scripts/).",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=None,
        help="Ruta de salida (por defecto, <root>/AI_CONTEXT.md).",
    )
    args = parser.parse_args(argv)

    root = args.root.resolve()
    output = args.output.resolve() if args.output else (root / "AI_CONTEXT.md")

    members = load_members(root)
    providers, id_violations = scan_providers(members)
    violations = check_boundaries(root, members) + id_violations

    if violations:
        print("Violaciones de frontera detectadas:", file=sys.stderr)
        for v in violations:
            print(f"  - {v}", file=sys.stderr)
        return 1

    expected = render_context(root, members, providers)

    if args.check:
        if not output.is_file():
            print(
                f"deriva documental: falta {output.name}; ejecuta python3 scripts/gen-ai-context.py",
                file=sys.stderr,
            )
            return 1
        actual = output.read_text(encoding="utf-8")
        if actual != expected:
            diff = list(
                difflib.unified_diff(
                    actual.splitlines(keepends=True),
                    expected.splitlines(keepends=True),
                    fromfile=f"{output.name} (actual)",
                    tofile=f"{output.name} (esperado)",
                    n=2,
                )
            )
            print(
                f"deriva documental en {output.name}; ejecuta python3 scripts/gen-ai-context.py:",
                file=sys.stderr,
            )
            sys.stderr.writelines(diff[:60])
            if len(diff) > 60:
                print(f"... ({len(diff) - 60} líneas de diff omitidas)\n", file=sys.stderr)
            return 1
        return 0

    output.write_text(expected, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
