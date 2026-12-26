"""Comprueba los perfiles de Cargo con un paquete temporal sin dependencias."""
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest


class BuildProfiles(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        root = Path(temp.name)
        manifest = (Path(__file__).resolve().parents[1] / "Cargo.toml").read_text()
        # Sustituir solo los miembros para usar los mismos perfiles sin tocar el repositorio.
        manifest, count = re.subn(
            r"(?ms)^members\s*=\s*\[.*?\]", 'members = ["probe"]', manifest, count=1
        )
        if count != 1:
            raise ValueError("No se encontró la lista de miembros del workspace")
        (root / "Cargo.toml").write_text(manifest)
        src = root / "probe/src"
        src.mkdir(parents=True)
        (src.parent / "Cargo.toml").write_text('[package]\nname="probe"\nversion="0.1.0"\nedition.workspace=true\n')
        (src / "main.rs").write_text("""
fn main() {
    debug_assert!(cfg!(debug_assertions));
    println!("{}", std::hint::black_box(255u8) + 1);
}
#[test]
fn overflow() { main(); }
""")
        cls.artifacts = {}
        for command in (["build"], ["test", "--no-run"]):
            result = subprocess.check_output(
                ["cargo", *command, "--offline", "--message-format=json"],
                text=True, cwd=root)
            artifact, = [a for a in map(json.loads, result.splitlines())
                         if a["reason"] == "compiler-artifact" and a["executable"]]
            cls.artifacts[command[0]] = artifact

    def test_compact_profiles(self):
        for name, artifact in self.artifacts.items():
            with self.subTest(profile=name):
                self.assertIn(artifact["profile"]["debuginfo"], (0, None))
                self.assertTrue(artifact["profile"]["debug_assertions"])
                self.assertTrue(artifact["profile"]["overflow_checks"])

    def test_overflow_rejected(self):
        for name, artifact in self.artifacts.items():
            with self.subTest(profile=name):
                result = subprocess.run([artifact["executable"]], capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("attempt to add with overflow", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
