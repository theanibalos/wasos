"""Contratos verificables de los manuales vigentes, sin red ni historial."""
from functools import lru_cache
import json
from pathlib import Path
import re
import subprocess
import tomllib
import unittest
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
_FENCE_RE = re.compile(r"^\s*(`{3,}|~{3,})")
_HEADING_RE = re.compile(r"^#{1,6}\s+(.+?)\s*#*\s*$")
_INLINE_LINK_RE = re.compile(r"\[([^\]]+)\]\([^)]+\)")
_CODE_SPAN_RE = re.compile(r"`([^`]+)`")
_SLUG_STRIP_RE = re.compile(r"[^\w\s-]", re.UNICODE)


def _iter_prose_lines(text: str):
    fence_char = None
    fence_len = 0
    for number, line in enumerate(text.splitlines(), 1):
        match = _FENCE_RE.match(line)
        if match:
            marker = match.group(1)
            if fence_char is None:
                fence_char, fence_len = marker[0], len(marker)
            elif marker[0] == fence_char and len(marker) >= fence_len:
                fence_char, fence_len = None, 0
            continue
        if fence_char is None:
            yield number, line


def _markdown_section(text: str, prefix: str) -> str | None:
    lines: list[str] = []
    in_section = False
    for _, line in _iter_prose_lines(text):
        if line.startswith("## "):
            if in_section:
                break
            if line[3:].strip().startswith(prefix):
                in_section = True
            continue
        if in_section:
            lines.append(line)
    return "\n".join(lines) if in_section else None


def _heading_slug(raw: str) -> str:
    text = _INLINE_LINK_RE.sub(r"\1", raw)
    text = _CODE_SPAN_RE.sub(r"\1", text)
    text = text.replace("*", "").replace("~", "")
    text = text.strip().lower()
    text = _SLUG_STRIP_RE.sub("", text)
    return re.sub(r"\s+", "-", text).strip("-")


@lru_cache(maxsize=None)
def _markdown_anchors(path: Path) -> set[str]:
    anchors: set[str] = set()
    counts: dict[str, int] = {}
    for _, line in _iter_prose_lines(path.read_text()):
        match = _HEADING_RE.match(line)
        if not match:
            continue
        base = _heading_slug(match.group(1))
        if not base:
            continue
        seen = counts.get(base, 0)
        counts[base] = seen + 1
        anchors.add(base if seen == 0 else f"{base}-{seen}")
    return anchors


class Documentation(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.profile = json.loads((ROOT / "scripts/release-profile.json").read_text())
        cls.publication = (DOCS / "PUBLICACION.md").read_text()

    def test_release_binaries(self):
        binaries = self.profile["binaries"]
        section = _markdown_section(self.publication, "7.")
        self.assertIsNotNone(section, "PUBLICACION.md debe contener la sección '## 7.'")
        self.assertCountEqual(
            re.findall(r"`(wasos-[\w-]+)`", section),
            binaries["required"],
        )
        # El mapa generado usa helpers, mientras el paquete usa required.
        helpers = binaries["helpers"]
        self.assertCountEqual(
            ["wasos-desktop", *(h["name"] for h in helpers)],
            binaries["required"],
        )
        for helper in helpers:
            with self.subTest(helper=helper["name"]):
                self.assertTrue((ROOT / helper["resolver"]).is_file(), helper["resolver"])

    def test_critical_versions(self):
        section = _markdown_section(self.publication, "1.")
        self.assertIsNotNone(section, "PUBLICACION.md debe contener la sección '## 1.'")
        lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
        locked = {(p["name"], p["version"]) for p in lock["package"]}
        documented = re.findall(r"^\s*-\s+`([\w-]+)\s+([0-9][^`\n]*)`\s*$", section, re.M)
        self.assertTrue(documented, "no se encontraron versiones críticas en '## 1.'")
        self.assertCountEqual(documented, self.profile["versions"]["critical_crates"].items())
        self.assertFalse(set(documented) - locked, set(documented) - locked)

    def test_dev_commands(self):
        help_text = subprocess.check_output(["./dev", "--help"], cwd=ROOT, text=True)
        commands = set(re.findall(r"^  ([\w-]+) ", help_text, re.M))
        manual = (DOCS / "DESARROLLO.md").read_text()
        self.assertTrue(commands)
        documented = {
            match
            for match in re.findall(
                r"(?:^|[`\s])\./dev (?:--(?:local|remote) )?([a-z][\w-]*)(?=[`\s]|$)",
                manual,
                re.M,
            )
            if match not in {"help", "local", "remote"}
        }
        self.assertEqual(documented, commands)

    def test_abi_v1_documented_signatures(self):
        context = (ROOT / "AI_CONTEXT.md").read_text()
        section = _markdown_section(context, "Contrato guest `wasos_v1`")
        self.assertIsNotNone(section, "AI_CONTEXT.md debe contener el contrato generado v1")
        expected = re.findall(r"^  - `(\w+)` `(\([^`]*\) -> i\d+)`$", section, re.M)
        self.assertEqual(len(expected), 22, expected)
        manual = (DOCS / "GUIA_APPS.md").read_text()
        imports = _markdown_section(manual, "2. Imports permitidos")
        self.assertIsNotNone(imports)
        documented = re.findall(
            r"^\| [^|]+ \| `(\w+)` \| `(\([^`]*\) -> i\d+)` \|$", imports, re.M,
        )
        self.assertCountEqual(documented, expected)
        # Los nombres del segundo campo en FUNCIONES son imports reales, con
        # mecanismo de cola u operación media opcional; Unsupported no es un import.
        sdk = (ROOT / "sdk/FUNCIONES.md").read_text()
        valid = {name for name, _ in expected}
        for line in sdk.splitlines():
            match = re.match(r"^\| `[^`]+` \| `([^`]+)` \|", line)
            if match:
                mechanism = match[1]
                if mechanism == "Sin import (Unsupported)":
                    continue
                self.assertIn(mechanism.split(" / ")[0], valid, line)

    def test_relative_links(self):
        pages = [
            *ROOT.glob("*.md"), *DOCS.glob("*.md"), *(DOCS / "archive").glob("*.md"),
            *(ROOT / "sdk").glob("*.md"), *(ROOT / "sdk").glob("*/README.md"),
            ROOT / "examples/README.md",
        ]
        for page in pages:
            if page.name == "ROADMAP_DONE.md":
                continue
            for number, line in _iter_prose_lines(page.read_text()):
                for dest in re.findall(r"\]\(([^\s)]+)\)", line):
                    url = urlsplit(dest)
                    if url.scheme or url.netloc:
                        continue
                    if not url.path and not url.fragment:
                        continue
                    target = (
                        page
                        if not url.path
                        else (page.parent / unquote(url.path)).resolve()
                    )
                    with self.subTest(page=page.name, line=number, dest=dest):
                        self.assertTrue(
                            target.is_relative_to(ROOT) and target.exists(),
                            dest,
                        )
                        if url.fragment and target.suffix.lower() == ".md":
                            anchor = unquote(url.fragment)
                            self.assertIn(
                                anchor,
                                _markdown_anchors(target),
                                f"ancla #{anchor} ausente en {target.relative_to(ROOT)}",
                            )


if __name__ == "__main__":
    unittest.main()
