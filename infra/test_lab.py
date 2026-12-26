"""Pruebas contra el servicio local de Docker Compose."""
from contextlib import closing
from http.client import HTTPConnection
from pathlib import Path
import gzip
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]
WWW = ROOT / "www"


class Lab(unittest.TestCase):
    def get(self, path, headers=None):
        with closing(HTTPConnection("127.0.0.1", 8080, timeout=5)) as conn:
            conn.request("GET", path, headers=headers or {})
            response = conn.getresponse()
            return response.status, response.headers, response.read()

    def test_lab_apps(self):
        apps = {p.parent.name for p in (ROOT / "examples").glob("*/main.rs")}
        self.assertIn("index", apps)
        index = (WWW / "index.wasm").read_bytes()
        for name in sorted(apps | {"evil"}):
            with self.subTest(name=name):
                path = f"{name}.wasm"
                if name != "index":
                    self.assertIn(path.encode(), index)
                status, headers, body = self.get("/" + path)
                self.assertEqual(status, 200)
                self.assertEqual(headers["Content-Type"], "application/wasm")
                self.assertEqual(body, (WWW / path).read_bytes())
                status, headers, chunk = self.get("/" + path, {"Range": "bytes=0-3", "Accept-Encoding": "identity"})
                self.assertEqual(status, 206)
                self.assertEqual(headers["Content-Range"], f"bytes 0-3/{len(body)}")
                self.assertEqual(chunk, b"\0asm")

    def test_lab_compression(self):
        for path in sorted(WWW.glob("*.wasm")):
            original = path.read_bytes()
            for accept, expected in [("br, gzip", "br"), ("gzip", "gzip"),
                                     ("br;q=0, gzip", "gzip"), ("identity", None)]:
                with self.subTest(path=path.name, accept=accept):
                    status, headers, body = self.get("/" + path.name, {"Accept-Encoding": accept})
                    self.assertEqual(status, 200)
                    self.assertIn("Accept-Encoding", headers["Vary"])
                    encoding = headers.get("Content-Encoding")
                    if len(original) >= 1024:
                        self.assertEqual(encoding, expected)
                    if encoding == "br":
                        body = subprocess.check_output(["brotli", "-dc"], input=body)
                    elif encoding == "gzip":
                        body = gzip.decompress(body)
                    self.assertEqual(body, original)

    def test_player_assets(self):
        media = ROOT / "target/player-media"
        for name in ("player", "player2", "player3", "player4"):
            if not (media / f"{name}.wasm.wasman").is_file():
                self.assertEqual(self.get(f"/{name}.wasm.wasman")[0], 404)
                continue
            with self.subTest(player=name):
                self.assertEqual(self.get(f"/{name}.wasm")[2], (WWW / "player.wasm").read_bytes())
                for suffix in ("wasm.wasman", "idx"):
                    status, _, body = self.get(f"/{name}.{suffix}")
                    self.assertEqual(status, 200)
                    self.assertEqual(body, (media / f"{name}.{suffix}").read_bytes())
                pack = media / f"{name}.bao"
                status, headers, body = self.get(f"/{name}.bao", {"Range": "bytes=0-63"})
                self.assertEqual(status, 206)
                self.assertEqual(headers["Content-Range"], f"bytes 0-63/{pack.stat().st_size}")
                self.assertNotIn("Content-Encoding", headers)
                with pack.open("rb") as stream:
                    self.assertEqual(body, stream.read(64))
        for path in ("/player.mp4", "/index.wasm.wasman", "/player5.bao", "/player.idx.bak"):
            self.assertEqual(self.get(path)[0], 404)

    def test_lab_private_files(self):
        from tempfile import NamedTemporaryFile
        with NamedTemporaryFile(dir=WWW, suffix=".txt") as private:
            private.write(b"private")
            private.flush()
            Path(private.name).chmod(0o644)
            for path in ["/", "/" + Path(private.name).name, "/missing.wasm"]:
                with self.subTest(path=path):
                    self.assertEqual(self.get(path)[0], 404)


if __name__ == "__main__":
    unittest.main()
