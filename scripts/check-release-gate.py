#!/usr/bin/env python3
"""Validador fail-closed de la puerta de publicación para terceros (REL01)."""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import subprocess
import sys

REPO = Path(__file__).resolve().parents[1]
DEFAULT_PROFILE = REPO / "scripts" / "release-profile.json"
REQUIRED_FUZZ_TARGETS = ("ipc", "abi", "manifest", "url", "ws", "mp4", "h264", "aac")
REQUIRED_CONTROL_KEYS = (
    "evidence_files",
    "dependency_audit",
    "fuzz_campaign",
    "security_doc",
    "release_manual",
    "human_decision_doc",
    "media_helper_no_cwd_fallback",
)
REQUIRED_OPERATIONS_KEYS = (
    "incident_channel",
    "update_procedure",
    "rollback_procedure",
)


def parse_human_approval(path: Path) -> str:
    if not path.is_file():
        return "MISSING"
    text = path.read_text(encoding="utf-8")
    for line in text.splitlines():
        if line.startswith("Estado:"):
            raw = line.split(":", 1)[1].strip()
            if "APROBADA" in raw and "PENDIENTE" not in raw:
                return "APPROVED"
            return "PENDING"
    return "PENDING"


def check_release_gate(
    repo_root: Path,
    profile_path: Path,
    advisories_override: Path | None,
    as_of: str | None,
) -> dict:
    reasons: list[str] = []

    if not profile_path.is_file():
        return {
            "status": "BLOCKED",
            "automated_gate": "BLOCKED",
            "human_release_approval": "MISSING",
            "profile_id": None,
            "blocked_reasons": [f"MISSING_PROFILE: {profile_path}"],
        }

    try:
        profile = json.loads(profile_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return {
            "status": "BLOCKED",
            "automated_gate": "BLOCKED",
            "human_release_approval": "MISSING",
            "profile_id": None,
            "blocked_reasons": [f"INVALID_PROFILE_JSON: {exc}"],
        }

    profile_id = profile.get("profile_id")
    if not isinstance(profile_id, str) or not profile_id.strip():
        reasons.append("INVALID_PROFILE: falta profile_id")

    platform = profile.get("platform")
    if not isinstance(platform, dict) or platform.get("os") != "linux" or platform.get("arch") != "x86_64":
        reasons.append("UNSUPPORTED_PLATFORM: solo se admite linux/x86_64 en este perfil")

    if not isinstance(profile.get("versions"), dict) or not profile["versions"].get("critical_crates"):
        reasons.append("MISSING_VERSIONS: falta versions.critical_crates")

    if not isinstance(profile.get("mitigations"), dict) or not profile["mitigations"]:
        reasons.append("MISSING_MITIGATIONS: faltan mitigaciones JIT/canal lateral")

    providers = profile.get("providers")
    if not isinstance(providers, dict) or not providers.get("enabled") or not providers.get("disabled_for_third_party"):
        reasons.append("MISSING_PROVIDERS: faltan listas de proveedores habilitados/deshabilitados")

    if not isinstance(profile.get("measured_resources"), dict) or not profile["measured_resources"]:
        reasons.append("MISSING_RESOURCES: faltan recursos medidos")

    ops = profile.get("operations")
    if not isinstance(ops, dict):
        reasons.append("MISSING_OPERATIONS: falta sección operations")
    else:
        for key in REQUIRED_OPERATIONS_KEYS:
            val = ops.get(key)
            if not isinstance(val, str) or not val.strip():
                reasons.append(f"MISSING_OPERATION_CONTROL: operations.{key}")

    exposed_routes = profile.get("exposed_routes")
    if not isinstance(exposed_routes, list) or not exposed_routes:
        reasons.append("MISSING_EXPOSED_ROUTES: no hay rutas expuestas verificadas")
    else:
        for idx, route in enumerate(exposed_routes):
            ev = route.get("evidence") if isinstance(route, dict) else None
            if not isinstance(ev, str) or not (repo_root / ev).is_file():
                reasons.append(f"UNVERIFIED_ROUTE: exposed_routes[{idx}] sin evidencia válida ({ev!r})")

    controls = profile.get("required_controls")
    human_approval = "MISSING"
    audit_status = "NOT_RUN"

    if not isinstance(controls, dict):
        reasons.append("MISSING_REQUIRED_CONTROLS: falta required_controls")
    else:
        for key in REQUIRED_CONTROL_KEYS:
            if key not in controls or not controls[key]:
                reasons.append(f"MISSING_CONTROL: required_controls.{key}")

        ev_files = controls.get("evidence_files")
        if isinstance(ev_files, list) and ev_files:
            for rel in ev_files:
                if not isinstance(rel, str) or not (repo_root / rel).is_file():
                    reasons.append(f"MISSING_EVIDENCE: {rel}")
        else:
            reasons.append("MISSING_CONTROL: evidence_files vacío")

        for doc_key in ("security_doc", "release_manual", "human_decision_doc"):
            rel = controls.get(doc_key)
            if isinstance(rel, str) and rel.strip():
                full = repo_root / rel
                if not full.is_file():
                    reasons.append(f"MISSING_DOC: {doc_key} ({rel})")
                elif doc_key == "human_decision_doc":
                    human_approval = parse_human_approval(full)
            else:
                reasons.append(f"MISSING_DOC: {doc_key}")

        fuzz_cfg = controls.get("fuzz_campaign")
        if isinstance(fuzz_cfg, dict):
            runner = fuzz_cfg.get("runner")
            corpus_rel = fuzz_cfg.get("corpus_dir")
            targets = fuzz_cfg.get("targets")
            if not isinstance(runner, str) or not (repo_root / runner).is_file():
                reasons.append(f"MISSING_FUZZ_RUNNER: {runner!r}")
            if not isinstance(corpus_rel, str) or not (repo_root / corpus_rel).is_dir():
                reasons.append(f"MISSING_FUZZ_CORPUS_DIR: {corpus_rel!r}")
            else:
                corpus_dir = repo_root / corpus_rel
                target_list = targets if isinstance(targets, list) else []
                for req_t in REQUIRED_FUZZ_TARGETS:
                    if req_t not in target_list:
                        reasons.append(f"MISSING_FUZZ_TARGET_CONFIG: {req_t}")
                    elif not (corpus_dir / req_t).is_dir() or not any((corpus_dir / req_t).iterdir()):
                        reasons.append(f"MISSING_FUZZ_CORPUS: {req_t}")

        media_check = controls.get("media_helper_no_cwd_fallback")
        if isinstance(media_check, dict):
            rel = media_check.get("file")
            pat = media_check.get("forbidden_pattern")
            if not isinstance(rel, str) or not isinstance(pat, str) or not pat:
                reasons.append("INVALID_MEDIA_HELPER_CHECK")
            else:
                target_file = repo_root / rel
                if not target_file.is_file():
                    reasons.append(f"MISSING_MEDIA_HELPER_SOURCE: {rel}")
                elif pat in target_file.read_text(encoding="utf-8"):
                    reasons.append(f"FORBIDDEN_CWD_FALLBACK: encontrado {pat!r} en {rel}")

        audit_cfg = controls.get("dependency_audit")
        if isinstance(audit_cfg, dict):
            script_rel = audit_cfg.get("script")
            policy_rel = audit_cfg.get("policy")
            adv_rel = audit_cfg.get("advisories")
            script_path = repo_root / script_rel if isinstance(script_rel, str) else None
            policy_path = repo_root / policy_rel if isinstance(policy_rel, str) else None
            adv_path = advisories_override if advisories_override is not None else (
                repo_root / adv_rel if isinstance(adv_rel, str) else None
            )
            if not (script_path and script_path.is_file() and policy_path and policy_path.is_file() and adv_path and adv_path.is_file()):
                reasons.append("MISSING_DEP_AUDIT_INPUTS")
                audit_status = "BLOCKED"
            else:
                cmd = [
                    sys.executable,
                    str(script_path),
                    "--lock",
                    str(repo_root / "Cargo.lock"),
                    "--policy",
                    str(policy_path),
                    "--advisories",
                    str(adv_path),
                ]
                if as_of:
                    cmd.extend(["--as-of", as_of])
                try:
                    res = subprocess.run(cmd, capture_output=True, text=True, timeout=15)
                except (OSError, subprocess.SubprocessError) as exc:
                    reasons.append(f"DEP_AUDIT_EXEC_FAILED: {exc}")
                    audit_status = "BLOCKED"
                else:
                    try:
                        audit_json = json.loads(res.stdout) if res.stdout.strip() else {}
                    except json.JSONDecodeError:
                        audit_json = {}
                    audit_status = str(audit_json.get("status", "BLOCKED"))
                    if res.returncode != 0 or audit_status != "OK":
                        audit_reasons = audit_json.get("reasons", [])
                        reasons.append(f"DEP_AUDIT_BLOCKED: {audit_reasons or res.stderr.strip() or res.returncode}")

    automated_gate = "PASS" if not reasons else "BLOCKED"
    return {
        "schema_version": 1,
        "checked_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "profile_id": profile_id,
        "status": automated_gate,
        "automated_gate": automated_gate,
        "dependency_audit_status": audit_status,
        "human_release_approval": human_approval,
        "human_approval_scope": "historical profile decision, not a candidate or artifact approval",
        "publication_authorized": False,
        "note": "Pasar la puerta automática no constituye aprobación humana de publicación; se exige decisión para las huellas de la candidata.",
        "blocked_reasons": reasons,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Validador de puerta de publicación REL01")
    parser.add_argument("--profile", type=Path, default=DEFAULT_PROFILE)
    parser.add_argument("--repo-root", type=Path, default=REPO)
    parser.add_argument("--advisories", type=Path, default=None)
    parser.add_argument("--as-of", type=str, default=None)
    parser.add_argument("--quiet", action="store_true")
    args = parser.parse_args()

    result = check_release_gate(
        repo_root=args.repo_root.resolve(),
        profile_path=args.profile.resolve(),
        advisories_override=args.advisories.resolve() if args.advisories else None,
        as_of=args.as_of,
    )
    if not args.quiet or result["status"] != "PASS":
        sys.stdout.write(json.dumps(result, indent=2, ensure_ascii=False) + "\n")
    return 0 if result["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
