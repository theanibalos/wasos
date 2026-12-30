#!/usr/bin/env python3
"""Recuperador verbatim bajo demanda para WasOS (solo stdlib Python 3).

Evita leer archivos monoliticos enteros o documentos anchos como SECURITY.md.
Excluye estrictamente ROADMAP_DONE.md (archivo reservado a consulta humana).

Comandos:
  ctx.py outline <ruta>
  ctx.py slice <ruta> <simbolo_o_regex> [--pad N] [--max-lines M] [--all]
  ctx.py sec <consulta>
  ctx.py doc <id_o_titulo>
  ctx.py find <patron> [--path DIR] [--max N]
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

FORBIDDEN_NAME = "ROADMAP_DONE.md"
EXCLUDED_DIRS = {
    ".git",
    "target",
    "__pycache__",
    "node_modules",
    ".cargo",
    ".venv",
    "dist",
    "build",
}
EXCLUDED_SUFFIXES = {
    ".lock",
    ".wasm",
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".mp4",
    ".wav",
    ".o",
    ".a",
    ".so",
    ".rlib",
    ".rmeta",
    ".pdf",
}

RUST_DECL_RE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"(?:const\s+|static\s+|type\s+|mod\s+|struct\s+|enum\s+|trait\s+|impl\b|fn\s+)"
)
RUST_OUTLINE_RE = re.compile(
    r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"(mod|struct|enum|trait|impl|fn)\b(.*)$"
)
PY_OUTLINE_RE = re.compile(r"^(\s*)(class|def)\s+([A-Za-z0-9_]+)")


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def ensure_allowed(path: Path, root: Path) -> Path:
    resolved = path.resolve()
    if resolved.name == FORBIDDEN_NAME:
        raise ValueError(f"Acceso prohibido a {FORBIDDEN_NAME} (consulta humana exclusiva).")
    try:
        resolved.relative_to(root)
    except ValueError:
        raise ValueError(f"Ruta fuera del repositorio: {path}")
    return resolved


def strip_rust_comments_and_strings(line: str, state: dict[str, int | bool]) -> str:
    """Devuelve solo caracteres estructurales (llaves) fuera de strings/comentarios."""
    out: list[str] = []
    i = 0
    n = len(line)
    in_str = bool(state.get("in_str", False))
    block_depth = int(state.get("block_depth", 0))
    while i < n:
        ch = line[i]
        nxt = line[i + 1] if i + 1 < n else ""
        if block_depth > 0:
            if ch == "/" and nxt == "*":
                block_depth += 1
                i += 2
            elif ch == "*" and nxt == "/":
                block_depth -= 1
                i += 2
            else:
                i += 1
            continue
        if in_str:
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and nxt == "/":
            break
        if ch == "/" and nxt == "*":
            block_depth = 1
            i += 2
            continue
        if ch == '"':
            in_str = True
            i += 1
            continue
        if ch == "'" and i + 2 < n and line[i + 2] == "'":
            i += 3
            continue
        if ch == "'" and i + 3 < n and line[i + 1] == "\\" and line[i + 3] == "'":
            i += 4
            continue
        out.append(ch)
        i += 1
    state["in_str"] = in_str
    state["block_depth"] = block_depth
    return "".join(out)


def find_rust_block_end(lines: list[str], start_idx: int, max_lines: int) -> int:
    """Si start_idx abre un bloque Rust con '{', devuelve el indice de cierre."""
    limit = min(len(lines), start_idx + max_lines)
    state: dict[str, int | bool] = {"in_str": False, "block_depth": 0}
    depth = 0
    saw_open = False
    for idx in range(start_idx, limit):
        cleaned = strip_rust_comments_and_strings(lines[idx], state)
        for ch in cleaned:
            if ch == "{":
                depth += 1
                saw_open = True
            elif ch == "}":
                depth -= 1
                if saw_open and depth == 0:
                    return idx
        # Declaracion terminada en ';' antes de abrir bloque (p. ej. const/type/extern).
        if not saw_open and ";" in cleaned and idx > start_idx:
            return idx
        if not saw_open and ";" in cleaned and idx == start_idx:
            return idx
        # Solo expandir bloques si la firma abre llave en las primeras 10 lineas.
        if not saw_open and idx - start_idx >= 10:
            return min(len(lines) - 1, start_idx + 10)
    return limit - 1


def find_py_block_end(lines: list[str], start_idx: int, max_lines: int) -> int:
    base_indent = len(lines[start_idx]) - len(lines[start_idx].lstrip(" "))
    limit = min(len(lines), start_idx + max_lines)
    end = start_idx
    for idx in range(start_idx + 1, limit):
        stripped = lines[idx].strip()
        if not stripped or stripped.startswith("#"):
            continue
        indent = len(lines[idx]) - len(lines[idx].lstrip(" "))
        if indent <= base_indent:
            break
        end = idx
    return end


def cmd_outline(args: argparse.Namespace, root: Path) -> int:
    target = ensure_allowed(root / args.path, root)
    if not target.is_file():
        print(f"No existe el archivo: {args.path}", file=sys.stderr)
        return 1
    lines = target.read_text(encoding="utf-8", errors="replace").splitlines()
    rel = target.relative_to(root).as_posix()
    print(f"# {rel} ({len(lines)} lines)")
    if target.suffix == ".rs":
        for i, line in enumerate(lines):
            m = RUST_OUTLINE_RE.match(line)
            if not m:
                continue
            indent, kind, rest = m.group(1), m.group(2), m.group(3).strip()
            # Mantener items de primer nivel y metodos con indentacion <= 4.
            if len(indent) > 4:
                continue
            sig = re.split(r"\s*\{", rest, maxsplit=1)[0].strip()
            if len(sig) > 84:
                sig = sig[:81] + "..."
            prefix = "  " if len(indent) >= 2 else ""
            end = find_rust_block_end(lines, i, 2000) if kind in {"mod", "impl"} else None
            rng = f"L{i+1}-L{end+1}" if end is not None and end > i else f"L{i+1}"
            print(f"{rng:>12}  {prefix}{kind} {sig}")
    elif target.suffix == ".py":
        for i, line in enumerate(lines):
            m = PY_OUTLINE_RE.match(line)
            if not m or len(m.group(1)) > 4:
                continue
            prefix = "  " if m.group(1) else ""
            print(f"L{i+1:>5}  {prefix}{m.group(2)} {m.group(3)}")
    else:
        for i, line in enumerate(lines):
            if line.startswith("#"):
                print(f"L{i+1:>5}  {line}")
    return 0


def print_block(rel: str, lines: list[str], start_idx: int, end_idx: int) -> None:
    print(f"=== {rel}:L{start_idx+1}-L{end_idx+1} ===")
    for i in range(start_idx, end_idx + 1):
        print(f"{i+1:>5}: {lines[i]}")


def cmd_slice(args: argparse.Namespace, root: Path) -> int:
    target = ensure_allowed(root / args.path, root)
    if not target.is_file():
        print(f"No existe el archivo: {args.path}", file=sys.stderr)
        return 1
    lines = target.read_text(encoding="utf-8", errors="replace").splitlines()
    rel = target.relative_to(root).as_posix()
    pat = re.compile(args.pattern, re.IGNORECASE if args.ignore_case else 0)
    hits = [i for i, line in enumerate(lines) if pat.search(line)]
    if not hits:
        print(f"Sin coincidencias para {args.pattern!r} en {rel}", file=sys.stderr)
        return 1

    ranges: list[tuple[int, int]] = []
    for idx in hits:
        if target.suffix == ".rs" and RUST_DECL_RE.match(lines[idx]):
            start = idx
            # Incluir atributos/doc-comments inmediatos.
            while start > 0 and (
                lines[start - 1].lstrip().startswith("///")
                or lines[start - 1].lstrip().startswith("#[")
            ):
                start -= 1
            end = find_rust_block_end(lines, idx, args.max_lines)
        elif target.suffix == ".py" and PY_OUTLINE_RE.match(lines[idx]):
            start = idx
            end = find_py_block_end(lines, idx, args.max_lines)
        else:
            start = max(0, idx - args.pad)
            end = min(len(lines) - 1, idx + args.pad)
        if ranges and start <= ranges[-1][1] + 1:
            ranges[-1] = (ranges[-1][0], max(ranges[-1][1], end))
        else:
            ranges.append((start, end))

    if not args.all and len(ranges) > 3:
        print(
            f"# {len(ranges)} rangos en {rel}; mostrando los 3 primeros (usa --all para todos):"
        )
        ranges = ranges[:3]
    for s, e in ranges:
        if e - s + 1 > args.max_lines:
            e = s + args.max_lines - 1
        print_block(rel, lines, s, e)
    return 0


def cmd_sec(args: argparse.Namespace, root: Path) -> int:
    sec_path = ensure_allowed(root / "SECURITY.md", root)
    if not sec_path.is_file():
        print("No existe SECURITY.md", file=sys.stderr)
        return 1
    lines = sec_path.read_text(encoding="utf-8", errors="replace").splitlines()
    pat = re.compile(args.query, re.IGNORECASE)
    hits = [(i + 1, line) for i, line in enumerate(lines) if pat.search(line)]
    if not hits:
        print(f"Sin filas/lineas en SECURITY.md para {args.query!r}", file=sys.stderr)
        return 1
    for lineno, line in hits:
        print(f"SECURITY.md:L{lineno}: {line}")
    return 0


def extract_md_section(lines: list[str], pat: re.Pattern[str]) -> tuple[int, int] | None:
    for i, line in enumerate(lines):
        m = re.match(r"^(#{1,6})\s+(.*)$", line)
        if m and pat.search(line):
            level = len(m.group(1))
            end = len(lines) - 1
            for j in range(i + 1, len(lines)):
                m2 = re.match(r"^(#{1,6})\s+", lines[j])
                if m2 and len(m2.group(1)) <= level:
                    end = j - 1
                    break
            return i, end
    return None


def cmd_doc(args: argparse.Namespace, root: Path) -> int:
    query = args.id_or_heading.strip()
    ev_path = root / "docs" / "evidence" / f"{query}.md"
    if ev_path.is_file():
        lines = ev_path.read_text(encoding="utf-8", errors="replace").splitlines()
        print_block(ev_path.relative_to(root).as_posix(), lines, 0, len(lines) - 1)
        return 0
    pat = re.compile(re.escape(query), re.IGNORECASE)
    found = False
    for rel in ("ROADMAP_CHECKLIST.md", "docs/ENTREGAS.md"):
        p = root / rel
        if not p.is_file():
            continue
        lines = p.read_text(encoding="utf-8", errors="replace").splitlines()
        sec = extract_md_section(lines, pat)
        if sec is not None:
            print_block(rel, lines, sec[0], sec[1])
            found = True
        else:
            row_hits = [(i + 1, l) for i, l in enumerate(lines) if pat.search(l)]
            if row_hits:
                print(f"=== {rel} (filas) ===")
                for ln, txt in row_hits[:20]:
                    print(f"{ln:>5}: {txt}")
                found = True
    if not found:
        print(f"No se encontro seccion ni evidencia para {query!r}", file=sys.stderr)
        return 1
    return 0


def cmd_find(args: argparse.Namespace, root: Path) -> int:
    base = ensure_allowed(root / args.path, root) if args.path else root
    pat = re.compile(args.pattern, re.IGNORECASE if args.ignore_case else 0)
    count = 0
    truncated = False

    def iter_files(p: Path):
        if p.is_file():
            if p.name != FORBIDDEN_NAME:
                yield p
            return
        for child in sorted(p.iterdir()):
            if child.name == FORBIDDEN_NAME:
                continue
            if child.is_dir():
                if child.name in EXCLUDED_DIRS:
                    continue
                yield from iter_files(child)
            elif child.suffix.lower() not in EXCLUDED_SUFFIXES:
                yield child

    for f in iter_files(base):
        try:
            text = f.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        rel = f.relative_to(root).as_posix()
        for i, line in enumerate(text.splitlines()):
            if pat.search(line):
                snippet = line.strip()
                if len(snippet) > 140:
                    snippet = snippet[:137] + "..."
                print(f"{rel}:{i+1}: {snippet}")
                count += 1
                if count >= args.max:
                    truncated = True
                    break
        if truncated:
            break
    if count == 0:
        print(f"Sin coincidencias para {args.pattern!r}", file=sys.stderr)
        return 1
    if truncated:
        print(f"# ... truncado a {args.max} resultados (usa --path o --max)")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_out = sub.add_parser("outline", help="Esquema compacto de un archivo.")
    p_out.add_argument("path")

    p_slice = sub.add_parser("slice", help="Extrae bloques verbatim por simbolo/regex.")
    p_slice.add_argument("path")
    p_slice.add_argument("pattern")
    p_slice.add_argument("--pad", type=int, default=12)
    p_slice.add_argument("--max-lines", type=int, default=160)
    p_slice.add_argument("--all", action="store_true")
    p_slice.add_argument("-i", "--ignore-case", action="store_true")

    p_sec = sub.add_parser("sec", help="Busca filas exactas en SECURITY.md.")
    p_sec.add_argument("query")

    p_doc = sub.add_parser("doc", help="Muestra evidencia o seccion de checklist/ENTREGAS.")
    p_doc.add_argument("id_or_heading")

    p_find = sub.add_parser("find", help="Busca excluyendo siempre ROADMAP_DONE.md.")
    p_find.add_argument("pattern")
    p_find.add_argument("--path", default="")
    p_find.add_argument("--max", type=int, default=40)
    p_find.add_argument("-i", "--ignore-case", action="store_true")

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    root = repo_root()
    try:
        if args.cmd == "outline":
            return cmd_outline(args, root)
        if args.cmd == "slice":
            return cmd_slice(args, root)
        if args.cmd == "sec":
            return cmd_sec(args, root)
        if args.cmd == "doc":
            return cmd_doc(args, root)
        if args.cmd == "find":
            return cmd_find(args, root)
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 2
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
