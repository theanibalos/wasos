"""Regressions for exact native coverage and reviewed release artifact identity."""
from datetime import datetime, timedelta, timezone
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("provenance", REPO / "scripts/release-provenance.py")
p = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(p)


def clean_query(queries):
    answers = [{} for _ in queries]
    return answers, json.dumps({"results": answers}).encode()


def inventory():
    libraries = {
        "libavcodec.so.59": {"needed": [], "package": {"status": "MAPPED", "ecosystem": "Debian:12",
                               "source_package": "ffmpeg", "version": "7:5.1.1-1"}},
        "libSDL3.so.0": {"needed": [], "package": {"status": "MAPPED", "ecosystem": "Git", **p.SDL_SOURCE}},
    }
    return {"libraries": libraries, "binaries": {name: {"needed": list(libraries), "resolved": list(libraries)}
                                                  for name in p.BINARIES}}


class ReleaseProvenanceTests(unittest.TestCase):
    def test_native_actual_versions_and_upstream_commit(self):
        inv = inventory()
        audit = p.query_native(inv, clean_query)
        self.assertEqual(audit["status"], "PASS")
        self.assertIn({"package": {"name": "ffmpeg", "ecosystem": "Debian:12"}, "version": "7:5.1.1-1"}, audit["queries"])
        self.assertIn({"commit": p.SDL_SOURCE["commit"]}, audit["queries"])
        p.validate_native_audit({"native_inventory": inv, "native_audit": audit})
        inv["libraries"]["libavcodec.so.59"]["package"]["version"] = "7:5.1.2-1"
        with self.assertRaisesRegex(ValueError, "NATIVE_COVERAGE_MISMATCH"):
            p.validate_native_audit({"native_inventory": inv, "native_audit": audit})

    def test_missing_package_and_advisory_fail_closed(self):
        inv = inventory()
        inv["libraries"]["libSDL3.so.0"]["package"] = {"status": "UNVERIFIED", "reason": "unknown source"}
        audit = p.query_native(inv, clean_query)
        self.assertEqual(audit["status"], "BLOCKED")
        self.assertTrue(any("UNCOVERED_NATIVE" in r for r in audit["reasons"]))

        def flagged(queries):
            entries = [{"vulns": [{"id": "FIXTURE-NATIVE"}]} for _ in queries]
            return entries, json.dumps({"results": entries}).encode()

        audit = p.query_native(inventory(), flagged)
        self.assertEqual(audit["status"], "BLOCKED")
        self.assertIn("FLAGGED_NATIVE", audit["reasons"])
        self.assertEqual(p.query_native(inventory(), lambda _: ([], b"{}"))["status"], "BLOCKED")

        # DSA-* and DLA-* on Debian:12 block; non-Debian advisories always block.
        for adv_id in ("DSA-9999-1", "DLA-9999-1"):
            def debian_blocking(queries, adv_id=adv_id):
                entries = [{"vulns": [{"id": adv_id}]} if "package" in q else {} for q in queries]
                return entries, json.dumps({"results": entries}).encode()
            b_audit = p.query_native(inventory(), debian_blocking)
            self.assertEqual(b_audit["status"], "BLOCKED")
            self.assertIn("FLAGGED_NATIVE", b_audit["reasons"])

        # DEBIAN-CVE-* tracker entries on Debian:12 are recorded as informational only.
        def debian_cve_only(queries):
            entries = [{"vulns": [{"id": "DEBIAN-CVE-2017-7475"}]} if "package" in q else {} for q in queries]
            return entries, json.dumps({"results": entries}).encode()
        info_audit = p.query_native(inventory(), debian_cve_only)
        self.assertEqual(info_audit["status"], "PASS")
        self.assertEqual(info_audit["findings"], [])
        self.assertEqual(len(info_audit["informational_findings"]), 1)
        p.validate_native_audit({"native_inventory": inventory(), "native_audit": info_audit})

        # Forging a blocking DSA-* into validated responses must fail validate_native_audit.
        forged_answers = [{"vulns": [{"id": "DSA-1234-1"}]} if "package" in q else {} for q in info_audit["queries"]]
        forged_raw = json.dumps({"results": forged_answers})
        forged_audit = {
            **info_audit,
            "responses": forged_answers,
            "raw_response": forged_raw,
            "response_sha256": __import__("hashlib").sha256(forged_raw.encode()).hexdigest(),
        }
        with self.assertRaisesRegex(ValueError, "NATIVE_COVERAGE_MISMATCH"):
            p.validate_native_audit({"native_inventory": inventory(), "native_audit": forged_audit})

    def test_old_sdl_source_record_cannot_cover_changed_library(self):
        with tempfile.TemporaryDirectory() as tmp:
            lib = Path(tmp) / "libSDL3.so.0"
            lib.write_bytes(b"first build")
            source = {**p.SDL_SOURCE, "path": str(lib), "sha256": p.digest(lib)}
            mapped = p.native_package(lib, {}, source)
            self.assertEqual(mapped["commit"], p.SDL_SOURCE["commit"])
            lib.write_bytes(b"other build")
            with self.assertRaisesRegex(ValueError, "SDL_SOURCE_MISMATCH"):
                p.native_package(lib, {}, source)

    def fixture(self, root, *, now=None, native_status="PASS"):
        now = now or datetime.now(timezone.utc)
        rev, version = "ab" * 20, "v0.2.2-test"
        tar, appimage = f"wasos-{version}-linux-x86_64.tar.gz", f"WasOS-{version}-x86_64.AppImage"
        for name in (tar, appimage, "release-advisories.json"):
            (root / name).write_bytes((name + " fixture").encode())
        (root / "SHA256SUMS.txt").write_text(f"{p.digest(root/tar)}  {tar}\n{p.digest(root/appimage)}  {appimage}\n")
        inv = inventory()
        audit = p.query_native(inv, clean_query)
        audit["status"] = native_status
        build = {"native_inventory": inv, "native_audit": audit, "baseline_gate": {"status": "PASS"},
                 "git_revision": rev, "version": version, "profile_id": "fixture", "evidence": p.evidence_digests(),
                 "captured_at": now.isoformat(), "advisories_sha256": p.digest(root / "release-advisories.json"),
                 "build_run_id": "123", "build_run_attempt": "1"}
        p.dump(root / "release-build.json", build)
        p.dump(root / "appimage-native-inventory.json", {"build_record_sha256": p.digest(root / "release-build.json")})
        files = (tar, appimage, "SHA256SUMS.txt", "release-advisories.json", "release-build.json", "appimage-native-inventory.json")
        record = {"version": version, "git_revision": rev, "profile_id": "fixture", "approval": "PENDING",
                  "build_run_id": "123", "build_run_attempt": "1", "native_gate": native_status, "automated_gate": "PASS",
                  "build_record": "release-build.json", "appimage_inventory": "appimage-native-inventory.json",
                  "advisories": "release-advisories.json", "artifacts": {name: p.digest(root / name) for name in files}}
        candidate = root / "release-candidate.json"
        p.dump(candidate, record)
        return candidate, rev, version, tar, appimage

    def approval(self, candidate, revision, version, *, expected=None, candidate_run_id="123"):
        out = candidate.parent / "release-approval.json"
        return p.approve(candidate, expected or p.digest(candidate), revision, version, "fixture-operator", "456", out,
                         candidate_run_id=candidate_run_id)

    def test_approval_is_bound_to_both_artifacts_and_commit(self):
        with tempfile.TemporaryDirectory() as tmp:
            candidate, rev, version, tar, image = self.fixture(Path(tmp))
            result = self.approval(candidate, rev, version)
            self.assertEqual(result["decision"], "APPROVED")
            self.assertEqual(result["candidate_sha256"], p.digest(candidate))
            for name in (tar, image):
                file = candidate.parent / name
                original = file.read_bytes()
                file.write_bytes(original + b"modified")
                with self.assertRaisesRegex(ValueError, "ARTIFACT_CHANGED"):
                    self.approval(candidate, rev, version)
                file.write_bytes(original)
            with self.assertRaisesRegex(ValueError, "APPROVAL_DIGEST_MISMATCH"):
                self.approval(candidate, rev, version, expected="0" * 64)
            with self.assertRaisesRegex(ValueError, "APPROVAL_CANDIDATE_MISMATCH"):
                self.approval(candidate, "cd" * 20, version)
            with self.assertRaisesRegex(ValueError, "BUILD_RUN_MISMATCH"):
                self.approval(candidate, rev, version, candidate_run_id="124")

    def test_blocked_or_stale_candidate_cannot_be_approved(self):
        with tempfile.TemporaryDirectory() as tmp:
            candidate, rev, version, _, _ = self.fixture(Path(tmp), native_status="BLOCKED")
            with self.assertRaisesRegex(ValueError, "CANDIDATE_GATES_BLOCKED"):
                self.approval(candidate, rev, version)
            old = datetime.now(timezone.utc) - timedelta(days=p.MAX_AGE_DAYS + 1)
            candidate, rev, version, _, _ = self.fixture(Path(tmp), now=old)
            with self.assertRaisesRegex(ValueError, "STALE_CANDIDATE_AUDIT"):
                self.approval(candidate, rev, version)

    def test_release_workflow_requires_review_and_exact_hash(self):
        build = (REPO / ".github/workflows/release.yml").read_text()
        publish = (REPO / ".github/workflows/release-publish.yml").read_text()
        self.assertNotIn("-X POST", build)
        self.assertNotIn("GITHUB_TOKEN:", build)
        self.assertIn("contents: read", build)
        self.assertIn("workflow_dispatch:", publish)
        self.assertIn("--candidate-sha256", publish)
        self.assertIn("--candidate-run-id", publish)
        self.assertIn("release-approval.json", publish)


if __name__ == "__main__":
    unittest.main()
