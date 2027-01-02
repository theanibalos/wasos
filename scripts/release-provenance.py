#!/usr/bin/env python3
"""Inventory trusted release builds and require a decision for their exact artifacts.

This is not a signature, nor an audit of libraries on the eventual user's host.
Unsupported/unidentified native dependencies are recorded and block publication.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile

REPO = Path(__file__).resolve().parents[1]
BINARIES = ("wasos-desktop", "wasos-abi-child", "wasos-gpu-child", "wasos-media-helper")
REVISION_RE = re.compile(r"[0-9a-f]{40}")
DIGEST_RE = re.compile(r"[0-9a-f]{64}")
VERSION_RE = re.compile(r"v[0-9][A-Za-z0-9._+-]{0,80}")
MAX_AGE_DAYS = 14
# SDL 3.2.8 release tag and archive pin used by the Bookworm builder.
SDL_SOURCE = {"repository": "https://github.com/libsdl-org/SDL", "version": "3.2.8",
              "commit": "f6864924f76e1a0b4abaefc76ae2ed22b1a8916e",
              "archive_sha256": "13388fabb361de768ecdf2b65e52bb27d1054cae6ccb6942ba926e378e00db03"}



def digest(path):
    with Path(path).open("rb") as fh:
        h = hashlib.sha256()
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def dump(path, obj):
    Path(path).write_text(json.dumps(obj, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def load(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def run(*args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, text=True, stderr=subprocess.PIPE, timeout=60)


def git(*args, repo=REPO):
    return run("git", "-c", f"safe.directory={repo}", *args, cwd=repo).strip()


def revision(repo=REPO):
    value = git("rev-parse", "--verify", "HEAD", repo=repo)
    if not REVISION_RE.fullmatch(value):
        raise ValueError("INVALID_GIT_REVISION: el commit debe ser completo")
    return value


def clean_source(repo=REPO):
    # No leer el historial humano; git sólo consulta el estado de trabajo.
    return not git("--no-optional-locks", "status", "--porcelain", "--untracked-files=normal", repo=repo)


def validate_version(version):
    if not VERSION_RE.fullmatch(version):
        raise ValueError("INVALID_RELEASE_VERSION")


def needed(path):
    """DT_NEEDED (no ejecutar binarios para examinar su formato ELF)."""
    out = run("readelf", "-d", str(path))
    return sorted(set(re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", out)))


def resolved_libraries(path):
    # Only for binaries built locally in the trusted release job, never user downloads.
    # Check ELF first, and reject unresolved rather than dropping lines silently.
    required = needed(path)
    result = {}
    for line in run("ldd", str(path)).splitlines():
        line = line.strip()
        if line.startswith("linux-vdso"):
            continue
        m = re.fullmatch(r"(\S+)\s+=>\s+(\S+)\s+\(0x[0-9a-fA-F]+\)", line)
        direct = re.fullmatch(r"(/\S+)\s+\(0x[0-9a-fA-F]+\)", line)
        if m:
            soname, filename = m.groups()
            if soname.startswith("/"):
                soname = Path(soname).name
        elif direct:
            filename = direct[1]
            soname = Path(filename).name
        else:
            raise ValueError(f"UNRESOLVED_LIBRARY: {path.name}: {line}")
        if not Path(filename).is_file() or not filename.startswith("/"):
            raise ValueError(f"UNRESOLVED_LIBRARY: {soname}")
        result[soname] = Path(filename)
    missing = set(required) - set(result)
    if missing:
        raise ValueError(f"UNRESOLVED_LIBRARY: {path.name}: {sorted(missing)}")
    return result


def os_identity():
    values = {}
    for line in Path("/etc/os-release").read_text().splitlines():
        if "=" in line:
            k, val = line.split("=", 1)
            if k in {"ID", "VERSION_ID", "PRETTY_NAME"}:
                values[k] = val.strip('"')
    return values


def record_sdl_source(archive, out):
    if digest(archive) != SDL_SOURCE["archive_sha256"] or run("pkg-config", "--modversion", "sdl3").strip() != SDL_SOURCE["version"]:
        raise ValueError("SDL_SOURCE_MISMATCH")
    matches = re.findall(r"^\s*libSDL3\.so\.0\s+\([^\n)]*x86-64[^\n)]*\)\s+=>\s+(\S+)$", run("ldconfig", "-p"), re.M)
    if len(set(matches)) != 1:
        raise ValueError("SDL_SOURCE_LIBRARY_AMBIGUOUS")
    path = Path(matches[0]).resolve()
    dump(out, {**SDL_SOURCE, "path": str(path), "sha256": digest(path)})


def native_package(path, system, sdl_source=None):
    if sdl_source and path.resolve() == Path(sdl_source.get("path", "")):
        if any(sdl_source.get(k) != v for k, v in SDL_SOURCE.items()) or digest(path) != sdl_source.get("sha256"):
            raise ValueError("SDL_SOURCE_MISMATCH")
        return {"status": "MAPPED", "ecosystem": "Git", "source_package": "SDL3", **SDL_SOURCE}
    # Debian's source package and version are the identity queried in OSV.
    # /lib and /usr/lib can be aliases in merged-usr installs.
    if system.get("ID") == "debian" and system.get("VERSION_ID") in ("12", "13"):
        paths = {str(path), str(path.resolve())}
        for name in tuple(paths):
            if name.startswith("/usr/lib/") or name.startswith("/usr/lib64/"):
                paths.add(name.removeprefix("/usr"))
            elif name.startswith("/lib/") or name.startswith("/lib64/"):
                paths.add("/usr" + name)
        for filename in sorted(paths):
            try:
                owner = run("dpkg-query", "-S", filename).splitlines()[0].split(": ", 1)[0]
                vals = run("dpkg-query", "-W", "-f=${binary:Package}\t${Version}\t${source:Package}\t${source:Version}", owner).split("\t")
                if len(vals) == 4 and all(vals):
                    # Confirm the library contents still match the installed package's
                    # recorded checksum. Do not silently attribute replaced libraries.
                    verify = subprocess.run(["dpkg", "--verify", owner], text=True, capture_output=True, timeout=60)
                    if verify.returncode != 0 or verify.stdout.strip() or verify.stderr.strip():
                        return {"status": "UNVERIFIED", "reason": "dpkg verification failed", "binary_package": owner}
                    binary, binary_version, source, version = vals
                    return {"status": "MAPPED", "ecosystem": f"Debian:{system['VERSION_ID']}",
                            "binary_package": binary, "binary_version": binary_version,
                            "source_package": source, "version": version}
            except (OSError, subprocess.SubprocessError, IndexError):
                continue
    elif system.get("ID") in ("arch", "cachyos"):
        # Useful inventory in local development, but not a Debian advisory query.
        try:
            owner = run("pacman", "-Qoq", str(path.resolve())).strip()
            name, version = run("pacman", "-Q", owner).strip().split(None, 1)
            return {"status": "UNVERIFIED", "reason": "unsupported advisory ecosystem", "binary_package": name, "binary_version": version}
        except (OSError, subprocess.SubprocessError, ValueError):
            pass
    return {"status": "UNVERIFIED", "reason": "no verified package source/version"}


def collect_native(bin_dir, system, sdl_source=None):
    binaries = {}
    libraries = {}
    package_cache = {}

    def add_library(name, path):
        resolved = str(path.resolve())
        if name in libraries:
            if libraries[name]["path"] != resolved:
                raise ValueError(f"AMBIGUOUS_LIBRARY: {name}")
            return
        if resolved not in package_cache:
            package_cache[resolved] = native_package(path, system, sdl_source)
        libraries[name] = {"path": resolved, "sha256": digest(path), "needed": needed(path),
                           "package": package_cache[resolved]}

    for name in BINARIES:
        path = bin_dir / name
        libs = resolved_libraries(path)
        binaries[name] = {"sha256": digest(path), "needed": needed(path), "resolved": sorted(libs)}
        for soname, library in libs.items():
            add_library(soname, library)

    # wgpu dynamically loads Vulkan, so it may not appear in desktop DT_NEEDED.
    matches = re.findall(r"^\s*libvulkan\.so\.1\s+\([^\n)]*x86-64[^\n)]*\)\s+=>\s+(\S+)$", run("ldconfig", "-p"), re.M)
    if len(set(matches)) == 1:
        loader = Path(matches[0])
        add_library("libvulkan.so.1", loader)
        for soname, library in resolved_libraries(loader).items():
            add_library(soname, library)
        dynamic_loads = {"libvulkan.so.1": sorted(resolved_libraries(loader))}
    else:
        raise ValueError("UNRESOLVED_LIBRARY: libvulkan.so.1 (dynamic loader)")
    return {"system": system, "binaries": binaries, "libraries": libraries, "dynamic_loads": dynamic_loads,
            "scope": "ELF link closure plus Vulkan loader in build environment; hardware drivers and user host libraries remain runtime dependencies"}


def native_queries(inventory):
    pairs = set()
    commits = set()
    reasons = []
    for name, obj in inventory["libraries"].items():
        pkg = obj["package"]
        if pkg["status"] != "MAPPED":
            reasons.append(f"UNCOVERED_NATIVE: {name}: {pkg.get('reason')}")
            continue
        if pkg["ecosystem"] == "Git":
            commits.add(pkg["commit"])
        else:
            pairs.add((pkg["ecosystem"], pkg["source_package"], pkg["version"]))
    ordered = sorted(pairs)
    queries = [{"package": {"ecosystem": eco, "name": name}, "version": ver} for eco, name, ver in ordered]
    queries.extend({"commit": rev} for rev in sorted(commits))
    return queries, reasons


def is_blocking_native_advisory(query, vuln_id):
    ecosystem = query.get("package", {}).get("ecosystem", "")
    if isinstance(ecosystem, str) and ecosystem.startswith("Debian:"):
        return vuln_id.startswith(("DSA-", "DLA-"))
    return True


def query_native(inventory, query_func):
    queries, reasons = native_queries(inventory)
    result = {"source": "https://api.osv.dev/v1/querybatch", "queries": queries, "response_sha256": None,
              "findings": [], "informational_findings": [], "reasons": reasons, "status": "BLOCKED"}
    if not queries:
        reasons.append("EMPTY_NATIVE_QUERIES")
        return result
    try:
        entries, raw = query_func(queries)
        if len(entries) != len(queries) or not raw:
            raise ValueError("INCOMPLETE_NATIVE_RESPONSES")
        result["response_sha256"] = hashlib.sha256(raw).hexdigest()
        result["responses"] = entries
        result["raw_response"] = raw.decode("utf-8")
        for query, answer in zip(queries, entries):
            if not isinstance(answer, dict) or set(answer) - {"vulns"}:
                raise ValueError("INCOMPLETE_NATIVE_RESPONSES")
            for vuln in answer.get("vulns", []):
                if not isinstance(vuln, dict) or not isinstance(vuln.get("id"), str) or not vuln["id"]:
                    raise ValueError("INCOMPLETE_NATIVE_RESPONSES")
                entry = {"query": query, "id": vuln["id"]}
                if is_blocking_native_advisory(query, vuln["id"]):
                    result["findings"].append(entry)
                else:
                    result["informational_findings"].append(entry)
        if result["findings"]:
            reasons.append("FLAGGED_NATIVE")
    except (OSError, ValueError, TypeError, KeyError) as exc:
        reasons.append(f"NATIVE_QUERY_FAILED: {exc}")
    if not reasons:
        result["status"] = "PASS"
    return result


def evidence_digests(repo=REPO):
    profile = load(repo / "scripts/release-profile.json")
    controls = profile["required_controls"]
    paths = {"Cargo.lock", "scripts/release-profile.json", "scripts/deps-audit-policy.json"}
    paths.update(controls["evidence_files"])
    paths.update(e["evidence"] for e in profile["exposed_routes"])
    paths.update(controls[k] for k in ("security_doc", "release_manual", "human_decision_doc"))
    return {p: digest(repo / p) for p in sorted(paths)}


def capture(bin_dir, version, advisories, out, sdl_source_path=None):
    validate_version(version)
    if not clean_source():
        raise ValueError("DIRTY_BUILD_SOURCE: la candidata requiere un checkout limpio")
    import importlib.util
    spec = importlib.util.spec_from_file_location("sync_advisories", REPO / "scripts/sync-deps-advisories.py")
    sync = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(sync)
    inventory = collect_native(bin_dir, os_identity(), load(sdl_source_path) if sdl_source_path else None)
    native = query_native(inventory, sync.osv_querybatch)
    baseline = json.loads(run(sys.executable, str(REPO / "scripts/check-release-gate.py"), "--advisories", str(advisories)))
    record = {"schema_version": 1, "version": version, "git_revision": revision(),
              "profile_id": load(REPO / "scripts/release-profile.json")["profile_id"],
              "captured_at": datetime.now(timezone.utc).isoformat(), "rustc": run("rustc", "--version").strip(),
              "build_run_id": os.environ.get("GITHUB_RUN_ID"), "build_run_attempt": os.environ.get("GITHUB_RUN_ATTEMPT"),
              "evidence": evidence_digests(), "advisories_sha256": digest(advisories),
              "baseline_gate": baseline, "native_inventory": inventory, "native_audit": native}
    dump(out, record)
    return record


def verify_build_binaries(build, bin_dir):
    expected = build["native_inventory"]["binaries"]
    if set(expected) != set(BINARIES):
        raise ValueError("MISSING_BUILD_BINARY")
    if any(digest(bin_dir / name) != expected[name]["sha256"] for name in BINARIES):
        raise ValueError("BUILD_BINARY_MISMATCH")


def stage_appimage(build_path, appdir, bin_dir, out):
    build = load(build_path)
    verify_build_binaries(build, bin_dir)
    original_libs = build["native_inventory"]["libraries"]
    # The stage manifest records the actual distributed (RPATH-patched) ELF hashes
    # and direct dependencies. Every bundled library must have a resolved build origin.
    staged = {}
    for path in sorted((appdir / "usr/lib").iterdir()):
        if not path.is_file() or path.name not in original_libs:
            raise ValueError(f"UNRECORDED_BUNDLED_LIBRARY: {path.name}")
        source = original_libs[path.name]
        if digest(source["path"]) != source["sha256"] or needed(path) != source["needed"]:
            raise ValueError(f"BUNDLED_LIBRARY_SOURCE_MISMATCH: {path.name}")
        staged[path.name] = {"sha256": digest(path), "needed": needed(path), "source_sha256": source["sha256"]}
    binaries = {}
    for name in BINARIES:
        path = appdir / "usr/bin" / name
        source = build["native_inventory"]["binaries"][name]
        if needed(path) != source["needed"]:
            raise ValueError(f"STAGED_BINARY_NEEDED_MISMATCH: {name}")
        binaries[name] = {"sha256": digest(path), "needed": needed(path), "source_sha256": source["sha256"]}
    result = {"build_record_sha256": digest(build_path), "binaries": binaries, "bundled_libraries": staged}
    dump(out, result)
    dump(appdir / "native-inventory.json", result)


def candidate(build_path, stage_path, advisory_path, dist, out):
    build = load(build_path)
    version = build["version"]
    validate_version(version)
    if build["git_revision"] != revision() or not clean_source():
        raise ValueError("CANDIDATE_SOURCE_MISMATCH")
    stage = load(stage_path)
    if stage["build_record_sha256"] != digest(build_path) or build["advisories_sha256"] != digest(advisory_path):
        raise ValueError("CANDIDATE_EVIDENCE_MISMATCH")
    tar_name = f"wasos-{version}-linux-x86_64.tar.gz"
    image_name = f"WasOS-{version}-x86_64.AppImage"
    with tarfile.open(dist / tar_name, "r:gz") as tar:
        manifest = json.load(tar.extractfile(f"wasos-{version}-linux-x86_64/manifest.json"))
    if (manifest["git_revision"] != build["git_revision"] or manifest["version"] != version or
        manifest["profile_id"] != build["profile_id"] or manifest["source_dirty"] or
        any(manifest["binaries"][name]["sha256"] != build["native_inventory"]["binaries"][name]["sha256"] for name in BINARIES)):
        raise ValueError("CANDIDATE_TAR_MISMATCH")
    names = (tar_name, image_name, "SHA256SUMS.txt", build_path.name, stage_path.name, advisory_path.name)
    # Sidecars travel with the exact two artifacts and are hashed by the decision.
    for src in (build_path, stage_path, advisory_path):
        if src.resolve() != (dist / src.name).resolve():
            raise ValueError("CANDIDATE_SIDECAR_LOCATION")
    record = {"schema_version": 1, "version": version, "git_revision": build["git_revision"],
              "profile_id": build["profile_id"], "created_at": datetime.now(timezone.utc).isoformat(),
              "build_run_id": build["build_run_id"], "build_run_attempt": build["build_run_attempt"],
              "artifacts": {name: digest(dist / name) for name in names}, "build_record": build_path.name,
              "appimage_inventory": stage_path.name, "advisories": advisory_path.name,
              "native_gate": build["native_audit"]["status"], "automated_gate": build["baseline_gate"]["status"],
              "approval": "PENDING"}
    dump(out, record)
    return record


def validate_native_audit(build):
    inventory = build["native_inventory"]
    audit = build["native_audit"]
    expected, reasons = native_queries(inventory)
    if (reasons or not expected or audit["queries"] != expected or audit["findings"] or audit["reasons"] or
            audit["response_sha256"] != hashlib.sha256(audit["raw_response"].encode()).hexdigest()):
        raise ValueError("NATIVE_COVERAGE_MISMATCH")
    answers = audit["responses"]
    if len(answers) != len(expected):
        raise ValueError("NATIVE_COVERAGE_MISMATCH")
    for query, answer in zip(expected, answers):
        if not isinstance(answer, dict) or set(answer) - {"vulns"}:
            raise ValueError("NATIVE_COVERAGE_MISMATCH")
        for vuln in answer.get("vulns", []):
            if not isinstance(vuln, dict) or not isinstance(vuln.get("id"), str) or not vuln["id"]:
                raise ValueError("NATIVE_COVERAGE_MISMATCH")
            if is_blocking_native_advisory(query, vuln["id"]):
                raise ValueError("NATIVE_COVERAGE_MISMATCH")
    # Parse the exact OSV response stream; the separately rendered responses must
    # match it (including batches and the absence of pagination/vulnerability IDs).
    raw = audit["raw_response"].lstrip()
    unpacked = []
    decoder = json.JSONDecoder()
    while raw:
        obj, end = decoder.raw_decode(raw)
        if set(obj) != {"results"} or not isinstance(obj["results"], list):
            raise ValueError("NATIVE_COVERAGE_MISMATCH")
        unpacked.extend(obj["results"])
        raw = raw[end:].lstrip()
    if unpacked != answers:
        raise ValueError("NATIVE_COVERAGE_MISMATCH")
    libraries = inventory["libraries"]
    for binary in inventory["binaries"].values():
        if set(binary["needed"]) - set(binary["resolved"]) or set(binary["resolved"]) - set(libraries):
            raise ValueError("NATIVE_COVERAGE_MISMATCH")
    for library in libraries.values():
        if set(library["needed"]) - set(libraries):
            raise ValueError("NATIVE_COVERAGE_MISMATCH")


def approve(candidate_path, expected_digest, expected_revision, expected_version, actor, run_id, out, *, candidate_run_id, now=None, repo=REPO):
    if not DIGEST_RE.fullmatch(expected_digest) or digest(candidate_path) != expected_digest:
        raise ValueError("APPROVAL_DIGEST_MISMATCH")
    candidate_obj = load(candidate_path)
    validate_version(expected_version)
    if (candidate_obj.get("version") != expected_version or candidate_obj.get("git_revision") != expected_revision or
            not REVISION_RE.fullmatch(expected_revision) or candidate_obj.get("approval") != "PENDING"):
        raise ValueError("APPROVAL_CANDIDATE_MISMATCH")
    if candidate_obj.get("build_run_id") != candidate_run_id or not candidate_run_id.isdecimal():
        raise ValueError("BUILD_RUN_MISMATCH")
    if not actor.strip() or not run_id.strip():
        raise ValueError("MISSING_APPROVAL_ACTOR")
    artifacts = candidate_obj["artifacts"]
    expected_names = {f"wasos-{expected_version}-linux-x86_64.tar.gz", f"WasOS-{expected_version}-x86_64.AppImage",
                      "SHA256SUMS.txt", candidate_obj["build_record"], candidate_obj["appimage_inventory"], candidate_obj["advisories"]}
    if set(artifacts) != expected_names or any(Path(name).name != name or not DIGEST_RE.fullmatch(sha) for name, sha in artifacts.items()):
        raise ValueError("INVALID_ARTIFACT_SET")
    for name, sha in artifacts.items():
        if digest(candidate_path.parent / name) != sha:
            raise ValueError(f"ARTIFACT_CHANGED: {name}")
    sums = (candidate_path.parent / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()
    expected_sums = {f"{artifacts[name]}  {name}" for name in expected_names if name.endswith((".tar.gz", ".AppImage"))}
    if set(sums) != expected_sums or len(sums) != len(expected_sums):
        raise ValueError("CANDIDATE_SUMS_MISMATCH")
    build = load(candidate_path.parent / candidate_obj["build_record"])
    stage = load(candidate_path.parent / candidate_obj["appimage_inventory"])
    if (build["native_audit"]["status"] != "PASS" or build["baseline_gate"]["status"] != "PASS" or
            candidate_obj["native_gate"] != "PASS" or candidate_obj["automated_gate"] != "PASS"):
        raise ValueError("CANDIDATE_GATES_BLOCKED")
    validate_native_audit(build)
    if (build["git_revision"] != expected_revision or build["version"] != expected_version or
            build["build_run_id"] != candidate_run_id or build["build_run_attempt"] != candidate_obj["build_run_attempt"] or
            build["profile_id"] != candidate_obj["profile_id"] or build["evidence"] != evidence_digests(repo) or
            build["advisories_sha256"] != artifacts[candidate_obj["advisories"]] or
            stage["build_record_sha256"] != artifacts[candidate_obj["build_record"]]):
        raise ValueError("APPROVAL_EVIDENCE_MISMATCH")
    now = now or datetime.now(timezone.utc)
    age = now - datetime.fromisoformat(build["captured_at"])
    if age.total_seconds() < 0 or age.total_seconds() > MAX_AGE_DAYS * 86400:
        raise ValueError("STALE_CANDIDATE_AUDIT")
    result = {"schema_version": 1, "decision": "APPROVED", "actor": actor, "approval_run_id": run_id,
              "approved_at": now.isoformat(), "candidate_sha256": expected_digest, "candidate_run_id": candidate_run_id,
              "version": expected_version, "git_revision": expected_revision, "artifacts": artifacts}
    dump(out, result)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    inv = sub.add_parser("inventory")
    inv.add_argument("--bin-dir", type=Path, required=True)
    inv.add_argument("--out", type=Path, required=True)
    cap = sub.add_parser("capture")
    cap.add_argument("--bin-dir", type=Path, required=True)
    cap.add_argument("--version", required=True)
    cap.add_argument("--advisories", type=Path, required=True)
    cap.add_argument("--out", type=Path, required=True)
    cap.add_argument("--sdl-source", type=Path)
    sdl = sub.add_parser("record-sdl-source")
    sdl.add_argument("--archive", type=Path, required=True)
    sdl.add_argument("--out", type=Path, required=True)
    app = sub.add_parser("appimage-stage")
    for option in ("build-record", "appdir", "bin-dir", "out"):
        app.add_argument("--" + option, type=Path, required=True)
    cand = sub.add_parser("candidate")
    for option in ("build-record", "appimage-inventory", "advisories", "dist", "out"):
        cand.add_argument("--" + option, type=Path, required=True)
    pub = sub.add_parser("approve")
    pub.add_argument("--candidate", type=Path, required=True)
    pub.add_argument("--candidate-sha256", required=True)
    pub.add_argument("--version", required=True)
    pub.add_argument("--actor", required=True)
    pub.add_argument("--run-id", required=True)
    pub.add_argument("--candidate-run-id", required=True)
    pub.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "inventory":
            dump(args.out, collect_native(args.bin_dir, os_identity()))
        elif args.command == "capture":
            record = capture(args.bin_dir, args.version, args.advisories, args.out, args.sdl_source)
            print("Native gate:", record["native_audit"]["status"], record["native_audit"]["reasons"])
        elif args.command == "record-sdl-source":
            record_sdl_source(args.archive, args.out)
        elif args.command == "appimage-stage":
            stage_appimage(args.build_record, args.appdir, args.bin_dir, args.out)
        elif args.command == "candidate":
            record = candidate(args.build_record, args.appimage_inventory, args.advisories, args.dist, args.out)
            print("Candidate SHA-256:", digest(args.out), "native gate:", record["native_gate"])
        elif args.command == "approve":
            approve(args.candidate, args.candidate_sha256, revision(), args.version, args.actor, args.run_id, args.out, candidate_run_id=args.candidate_run_id)
        return 0
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError, tarfile.TarError) as exc:
        print(f"BLOCKED: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
