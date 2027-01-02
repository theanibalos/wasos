#![cfg(all(
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]

use std::path::{Path, PathBuf};
use std::process::Command;

use wasos_app::Host;
use wasos_protocol::{AppRoute, GpuError, VerifiedOrigin};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn minimal_app_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "ok-rel01")
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (drop (call $log (i32.const 0) (i32.const 8)))
            )
        )"#,
    )
    .expect("wat válido")
}

fn run_release_gate(
    repo: &Path,
    profile: &Path,
    advisories: Option<&Path>,
    as_of: Option<&str>,
) -> (std::process::ExitStatus, String) {
    let script = repo.join("scripts/check-release-gate.py");
    let mut cmd = Command::new("python3");
    cmd.arg(script)
        .arg("--repo-root")
        .arg(repo)
        .arg("--profile")
        .arg(profile);
    if let Some(adv) = advisories {
        cmd.arg("--advisories").arg(adv);
    }
    if let Some(date) = as_of {
        cmd.arg("--as-of").arg(date);
    }
    let out = cmd.output().expect("ejecutar check-release-gate.py");
    let stdout = String::from_utf8(out.stdout).expect("salida UTF-8");
    (out.status, stdout)
}

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wasos-rel01-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("crear dir temporal");
    dir
}

#[test]
fn release_supported_profile() {
    let root = repo_root();
    let profile = root.join("scripts/release-profile.json");
    let (status, stdout) = run_release_gate(&root, &profile, None, None);
    assert!(
        status.success(),
        "la puerta de publicación debe pasar en el perfil admitido: {stdout}"
    );
    assert!(stdout.contains("\"status\": \"PASS\""), "{stdout}");
    assert!(stdout.contains("\"automated_gate\": \"PASS\""), "{stdout}");
    assert!(
        stdout.contains("\"human_release_approval\": \"APPROVED\""),
        "debe reflejar la firma humana en docs/DECISION_PUBLICACION.md: {stdout}"
    );
    assert!(
        stdout.contains("\"dependency_audit_status\": \"OK\""),
        "{stdout}"
    );

    // Pasar gate con un documento sin firmar sigue reportando aprobación humana PENDING.
    let pending_tmp = make_temp_dir("human-pending");
    let pending_doc = pending_tmp.join("DECISION_PENDING.md");
    std::fs::write(&pending_doc, "Estado: PENDIENTE_FIRMA_HUMANA\n").unwrap();
    let profile_text =
        std::fs::read_to_string(root.join("scripts/release-profile.json")).expect("leer perfil");
    let pending_profile = pending_tmp.join("release-pending.json");
    std::fs::write(
        &pending_profile,
        profile_text.replace(
            "docs/DECISION_PUBLICACION.md",
            pending_doc.to_str().unwrap(),
        ),
    )
    .unwrap();
    let (p_status, p_stdout) = run_release_gate(&root, &pending_profile, None, None);
    assert!(
        p_status.success(),
        "gate técnico debe seguir pasando con firma pendiente: {p_stdout}"
    );
    assert!(
        p_stdout.contains("\"automated_gate\": \"PASS\""),
        "{p_stdout}"
    );
    assert!(
        p_stdout.contains("\"human_release_approval\": \"PENDING\""),
        "pasar gate sin firma no equivale a aprobación humana: {p_stdout}"
    );
    let _ = std::fs::remove_dir_all(&pending_tmp);

    // Arranque del perfil exacto para terceros: proveedor ABI en proceso hijo (20)
    // y GPU aislada en `--gpu-child` (22), sin Vulkan en el host.
    let host = wasos_app::boot_third_party().expect("perfil de terceros");
    assert!(host.is_gpu_process());
    let gpu_budget = host.gpu_budget_stats().expect("presupuesto GPU aislado");
    assert!(!gpu_budget.host_vulkan_initialized);
    assert_eq!(gpu_budget.child_pid, None);
    let _ = GpuError::Unavailable;

    let origin = VerifiedOrigin::https("app.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    host.host_navigate(session, origin, AppRoute::parse("/").unwrap())
        .unwrap();
    let inst = host
        .spawn_abi_app(session, &minimal_app_wasm(), 32, 32)
        .expect("spawn en proceso hijo 20");
    let step = host
        .step_abi_app(session, inst, 16, 16, vec![])
        .expect("step en proceso hijo 20");
    assert_eq!(step.logs, vec!["ok-rel01".to_owned()]);
    host.shutdown();

    // Política estricta de resolución de wasos-media-helper:
    // acepta ruta absoluta explícita o binario hermano de current_exe() absoluto.
    let tmp = make_temp_dir("helper-ok");
    let exe_path = tmp.join("wasos-desktop");
    let sibling_helper = tmp.join("wasos-media-helper");
    let explicit_dir = tmp.join("explicit");
    std::fs::create_dir_all(&explicit_dir).unwrap();
    let explicit_helper = explicit_dir.join("wasos-media-helper");
    std::fs::write(&exe_path, b"exe").unwrap();
    std::fs::write(&sibling_helper, b"helper").unwrap();
    std::fs::write(&explicit_helper, b"helper-explicit").unwrap();

    assert_eq!(
        Host::resolve_media_helper_path_with(Some(&explicit_helper), None),
        Some(explicit_helper.clone())
    );
    assert_eq!(
        Host::resolve_media_helper_path_with(None, Some(&exe_path)),
        Some(sibling_helper.clone())
    );

    // Si current_exe no tiene hermano, no debe caer al cwd ("target/wasos-media-helper").
    let lonely_dir = tmp.join("lonely");
    std::fs::create_dir_all(&lonely_dir).unwrap();
    let lonely_exe = lonely_dir.join("wasos-desktop");
    std::fs::write(&lonely_exe, b"exe").unwrap();
    assert_eq!(
        Host::resolve_media_helper_path_with(None, Some(&lonely_exe)),
        None
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn release_missing_control_rejected() {
    let root = repo_root();
    let base_text =
        std::fs::read_to_string(root.join("scripts/release-profile.json")).expect("leer perfil");
    let tmp = make_temp_dir("missing");

    // (a) Falta una evidencia requerida.
    let p_ev = tmp.join("missing_evidence.json");
    std::fs::write(
        &p_ev,
        base_text.replace("docs/evidence/M33.md", "docs/evidence/NO_EXISTE.md"),
    )
    .unwrap();
    let (st, out) = run_release_gate(&root, &p_ev, None, None);
    assert!(!st.success(), "debe bloquear sin evidencia M33: {out}");
    assert!(out.contains("\"status\": \"BLOCKED\""), "{out}");
    assert!(out.contains("MISSING_EVIDENCE"), "{out}");

    // (b) Se elimina un control requerido (fuzz_campaign).
    let p_fuzz = tmp.join("missing_fuzz.json");
    std::fs::write(
        &p_fuzz,
        base_text.replace("\"fuzz_campaign\"", "\"fuzz_campaign_removed\""),
    )
    .unwrap();
    let (st, out) = run_release_gate(&root, &p_fuzz, None, None);
    assert!(!st.success(), "debe bloquear sin fuzz_campaign: {out}");
    assert!(out.contains("\"status\": \"BLOCKED\""), "{out}");
    assert!(out.contains("MISSING_CONTROL"), "{out}");

    // (c) Base de avisos caducada.
    let stale_adv = tmp.join("stale_advisories.json");
    std::fs::write(
        &stale_adv,
        r#"{"schema_version":1,"source":"test","updated_at":"2026-01-01","advisories":[]}"#,
    )
    .unwrap();
    let (st, out) = run_release_gate(
        &root,
        &root.join("scripts/release-profile.json"),
        Some(&stale_adv),
        Some("2026-12-24"),
    );
    assert!(!st.success(), "debe bloquear con DB caducada: {out}");
    assert!(out.contains("DEP_AUDIT_BLOCKED"), "{out}");

    // (d) Falta canal de incidencias / reversión.
    let p_ops = tmp.join("missing_ops.json");
    std::fs::write(
        &p_ops,
        base_text.replace(
            "\"rollback_procedure\": \"Conservar la versión previa verificada; revertir de forma atómica los binarios hermanos, revocar la versión afectada en manifiesto y limpiar sesiones activas antes de reiniciar.\"",
            "\"rollback_procedure\": \"\"",
        ),
    )
    .unwrap();
    let (st, out) = run_release_gate(&root, &p_ops, None, None);
    assert!(!st.success(), "debe bloquear sin reversión: {out}");
    assert!(out.contains("MISSING_OPERATION_CONTROL"), "{out}");

    // (e) Falta documento de decisión humana.
    let p_human = tmp.join("missing_human.json");
    std::fs::write(
        &p_human,
        base_text.replace("docs/DECISION_PUBLICACION.md", "docs/DECISION_AUSENTE.md"),
    )
    .unwrap();
    let (st, out) = run_release_gate(&root, &p_human, None, None);
    assert!(!st.success(), "debe bloquear sin decisión humana: {out}");
    assert!(out.contains("MISSING_DOC"), "{out}");

    // (f) Rutas relativas explícitas o current_exe relativo rechazados para wasos-media-helper.
    assert_eq!(
        Host::resolve_media_helper_path_with(Some(Path::new("target/wasos-media-helper")), None),
        None
    );
    assert_eq!(
        Host::resolve_media_helper_path_with(None, Some(Path::new("target/wasos-desktop"))),
        None
    );

    // (g) Base de avisos placeholder sin cobertura acreditada (IS-01: sha256=0*64, advisories=[]).
    let placeholder_adv = tmp.join("placeholder_advisories.json");
    std::fs::write(
        &placeholder_adv,
        r#"{
            "schema_version": 2,
            "source": "placeholder",
            "updated_at": "2026-12-25",
            "feeds": {
                "rust": {
                    "source": "rustsec-advisory-db",
                    "updated_at": "2026-12-25",
                    "record_count": 750,
                    "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
                },
                "native": {
                    "source": "debian-13-security-tracker",
                    "updated_at": "2026-12-25",
                    "record_count": 120,
                    "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
                }
            },
            "advisories": []
        }"#,
    )
    .unwrap();
    let (st, out) = run_release_gate(
        &root,
        &root.join("scripts/release-profile.json"),
        Some(&placeholder_adv),
        Some("2026-12-26"),
    );
    assert!(
        !st.success(),
        "debe bloquear base placeholder sin cobertura: {out}"
    );
    assert!(out.contains("DEP_AUDIT_BLOCKED"), "{out}");

    // (h) Base con cobertura acreditada pero aviso aplicable inyectado sobre libc -> bloquea REL01.
    let mut accredited: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("scripts/deps-advisories.json"))
            .expect("leer deps-advisories.json"),
    )
    .expect("json válido");
    accredited["advisories"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "RUSTSEC-2026-9998",
            "ecosystem": "rust",
            "crate": "libc",
            "versions": ["*"],
            "severity": "high",
            "summary": "aviso sintético para prueba REL01"
        }));
    let flagged_adv = tmp.join("flagged_accredited.json");
    std::fs::write(
        &flagged_adv,
        serde_json::to_vec_pretty(&accredited).unwrap(),
    )
    .unwrap();
    let (st, out) = run_release_gate(
        &root,
        &root.join("scripts/release-profile.json"),
        Some(&flagged_adv),
        None,
    );
    assert!(
        !st.success(),
        "debe bloquear aviso aplicable con cobertura acreditada: {out}"
    );
    assert!(out.contains("DEP_AUDIT_BLOCKED"), "{out}");

    let _ = std::fs::remove_dir_all(&tmp);
}

fn profile_command() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_wasos-app"));
    cmd.args(["--desktop", "--third-party", "--check-profile"])
        .env_remove("WASOS_ABI_LOCAL")
        .env_remove("WASOS_GPU_LOCAL");
    cmd
}

#[test]
fn release_desktop_profile() {
    let out = profile_command().output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ids: Vec<u64> = serde_json::from_slice(&out.stdout).unwrap();
    let profile: serde_json::Value = serde_json::from_slice(
        &std::fs::read(repo_root().join("scripts/release-profile.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(serde_json::json!(ids), profile["providers"]["desktop_ids"]);
    assert!(ids.contains(&20) && ids.contains(&22));
    assert!(ids.iter().all(|id| !matches!(id, 1 | 2 | 3 | 15 | 17)));
}

#[test]
fn release_desktop_override_rejected() {
    let local = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
        .args(["--desktop", "--third-party"])
        .env("WASOS_ABI_LOCAL", "1")
        .output()
        .unwrap();
    let gpu_local = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
        .args(["--desktop", "--third-party"])
        .env("WASOS_GPU_LOCAL", "1")
        .output()
        .unwrap();
    let fixture = profile_command()
        .args(["--media-fixture", "lab.mp4"])
        .output()
        .unwrap();
    // Un argumento ausente no debe consumir la selección del perfil como ruta.
    for flag in ["--media-fixture", "--storage-dir"] {
        let out = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
            .args(["--desktop", flag, "--third-party"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    for out in [local, gpu_local, fixture] {
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("perfil de terceros"));
        assert!(out.stdout.is_empty());
    }
}

fn prepare_package_bins(dir: &Path) {
    let app_bin = Path::new(env!("CARGO_BIN_EXE_wasos-app"));
    let profile_dir = app_bin.parent().expect("profile dir");
    std::fs::copy(app_bin, dir.join("wasos-desktop")).expect("copiar wasos-desktop");
    let abi_child = profile_dir.join("wasos-abi-child");
    assert!(
        abi_child.is_file(),
        "falta wasos-abi-child en {}",
        profile_dir.display()
    );
    std::fs::copy(&abi_child, dir.join("wasos-abi-child")).expect("copiar wasos-abi-child");
    let gpu_child = profile_dir.join("wasos-gpu-child");
    assert!(
        gpu_child.is_file(),
        "falta wasos-gpu-child en {}",
        profile_dir.display()
    );
    std::fs::copy(&gpu_child, dir.join("wasos-gpu-child")).expect("copiar wasos-gpu-child");
    let media_candidate = profile_dir
        .parent()
        .map(|p| p.join("wasos-media-helper"))
        .filter(|p| p.is_file());
    if let Some(real_helper) = media_candidate {
        std::fs::copy(real_helper, dir.join("wasos-media-helper"))
            .expect("copiar wasos-media-helper");
    } else {
        std::fs::write(dir.join("wasos-media-helper"), b"#!/bin/sh\nexit 0\n")
            .expect("crear fixture wasos-media-helper");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in [
            "wasos-desktop",
            "wasos-abi-child",
            "wasos-gpu-child",
            "wasos-media-helper",
        ] {
            let p = dir.join(name);
            let mut perms = std::fs::metadata(&p).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&p, perms).unwrap();
        }
    }
}

#[test]
fn release_package_profile() {
    let root = repo_root();
    let tmp = make_temp_dir("rel03-ok");
    let bins = tmp.join("bins");
    let out_dir = tmp.join("dist");
    std::fs::create_dir_all(&bins).unwrap();
    prepare_package_bins(&bins);

    let pkg = Command::new("bash")
        .arg(root.join("scripts/package-release.sh"))
        .args(["v0.2.2-test", "--skip-build", "--out-dir"])
        .arg(&out_dir)
        .arg("--bin-dir")
        .arg(&bins)
        .output()
        .expect("ejecutar package-release.sh");
    assert!(
        pkg.status.success(),
        "package-release.sh falló:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&pkg.stdout),
        String::from_utf8_lossy(&pkg.stderr)
    );

    let tarball = out_dir.join("wasos-v0.2.2-test-linux-x86_64.tar.gz");
    let sums = out_dir.join("SHA256SUMS.txt");
    let verify = Command::new("python3")
        .arg(root.join("scripts/verify-release-package.py"))
        .arg(&tarball)
        .arg("--profile")
        .arg(root.join("scripts/release-profile.json"))
        .arg("--sums")
        .arg(&sums)
        .output()
        .expect("ejecutar verify-release-package.py");
    let stdout = String::from_utf8(verify.stdout).expect("UTF-8");
    assert!(verify.status.success(), "verificador falló: {stdout}");
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("JSON válido");
    assert_eq!(report["status"], "PASS");
    assert_eq!(report["profile_id"], "linux-x86_64-third-party-v1");
    assert_eq!(report["version"], "v0.2.2-test");
    assert_eq!(report["protocol_versions"]["abi_ipc"], 2);
    assert_eq!(report["protocol_versions"]["media_helper"], 1);
    assert_eq!(report["git_revision"].as_str().unwrap().len(), 40);
    assert!(report["source_dirty"].is_boolean());
    let profile: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("scripts/release-profile.json")).unwrap())
            .unwrap();
    assert_eq!(report["provider_ids"], profile["providers"]["desktop_ids"]);
    let required_bins = profile["binaries"]["required"]
        .as_array()
        .expect("binaries.required en release-profile.json");
    for name_val in required_bins {
        let name = name_val.as_str().expect("nombre binario válido");
        let sha = report["binaries"][name]["sha256"].as_str().unwrap();
        assert_eq!(sha.len(), 64);
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn release_package_tampered() {
    let root = repo_root();
    let tmp = make_temp_dir("rel03-tamper");
    let bins = tmp.join("bins");
    let out_dir = tmp.join("dist");
    std::fs::create_dir_all(&bins).unwrap();
    prepare_package_bins(&bins);

    let pkg = Command::new("bash")
        .arg(root.join("scripts/package-release.sh"))
        .args(["v0.2.2-test", "--skip-build", "--out-dir"])
        .arg(&out_dir)
        .arg("--bin-dir")
        .arg(&bins)
        .output()
        .expect("ejecutar package-release.sh");
    assert!(
        pkg.status.success(),
        "{}",
        String::from_utf8_lossy(&pkg.stderr)
    );

    let tarball = out_dir.join("wasos-v0.2.2-test-linux-x86_64.tar.gz");
    let sums = out_dir.join("SHA256SUMS.txt");

    // (a) SHA256SUMS.txt alterado -> TARBALL_SUM_MISMATCH.
    let bad_sums = tmp.join("BAD_SHA256SUMS.txt");
    std::fs::write(
        &bad_sums,
        "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef  wasos-v0.2.2-test-linux-x86_64.tar.gz\n",
    )
    .unwrap();
    let v = Command::new("python3")
        .arg(root.join("scripts/verify-release-package.py"))
        .arg(&tarball)
        .arg("--sums")
        .arg(&bad_sums)
        .output()
        .unwrap();
    assert!(!v.status.success());
    let out_a = String::from_utf8_lossy(&v.stdout);
    assert!(out_a.contains("TARBALL_SUM_MISMATCH"), "{out_a}");

    // (b) Sustitución de wasos-media-helper, wasos-abi-child o manifest.json dentro del tarball.
    for (case, target_rel, expected_reason) in [
        (
            "media",
            "wasos-v0.2.2-test-linux-x86_64/wasos-media-helper",
            "FILE_TAMPERED",
        ),
        (
            "abi",
            "wasos-v0.2.2-test-linux-x86_64/wasos-abi-child",
            "FILE_TAMPERED",
        ),
        (
            "gpu",
            "wasos-v0.2.2-test-linux-x86_64/wasos-gpu-child",
            "FILE_TAMPERED",
        ),
        (
            "manifest",
            "wasos-v0.2.2-test-linux-x86_64/manifest.json",
            "PROFILE_ID_MISMATCH",
        ),
        (
            "unknown_revision",
            "wasos-v0.2.2-test-linux-x86_64/manifest.json",
            "INVALID_GIT_REVISION",
        ),
        (
            "missing_helper",
            "wasos-v0.2.2-test-linux-x86_64/wasos-media-helper",
            "MISSING_PACKAGE_FILE",
        ),
    ] {
        let tampered_tar = tmp.join(format!("tampered-{case}.tar.gz"));
        let py = format!(
            r#"
import json, tarfile, io
src = {src:?}
dst = {dst:?}
target = {target:?}
case = {case:?}
with tarfile.open(src, "r:gz") as tin, tarfile.open(dst, "w:gz") as tout:
    for m in tin.getmembers():
        if case == "missing_helper" and m.name == target:
            continue
        f = tin.extractfile(m) if m.isreg() else None
        data = f.read() if f is not None else b""
        if m.name == target:
            if case in ("manifest", "unknown_revision"):
                obj = json.loads(data.decode("utf-8"))
                if case == "manifest":
                    obj["profile_id"] = "fake-profile"
                else:
                    obj["git_revision"] = "unknown"
                data = json.dumps(obj).encode("utf-8")
            else:
                data = b"TAMPERED-BINARY-CONTENT"
            m.size = len(data)
        tout.addfile(m, io.BytesIO(data) if m.isreg() else None)
"#,
            src = tarball.to_str().unwrap(),
            dst = tampered_tar.to_str().unwrap(),
            target = target_rel,
            case = case,
        );
        let r = Command::new("python3").args(["-c", &py]).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));

        let v = Command::new("python3")
            .arg(root.join("scripts/verify-release-package.py"))
            .arg(&tampered_tar)
            .arg("--profile")
            .arg(root.join("scripts/release-profile.json"))
            .arg("--no-sums")
            .output()
            .unwrap();
        assert!(!v.status.success(), "caso {case} debía bloquearse");
        let stdout = String::from_utf8_lossy(&v.stdout);
        assert!(
            stdout.contains(expected_reason),
            "caso {case}: esperado {expected_reason} en {stdout}"
        );
    }

    // (c) Enlace simbólico y path traversal en tarball rechazados antes de extraer.
    let evil_tar = tmp.join("evil-symlink.tar.gz");
    let py = format!(
        r#"
import tarfile, io
dst = {dst:?}
with tarfile.open(dst, "w:gz") as tout:
    m = tarfile.TarInfo("wasos-v0.2.2-test-linux-x86_64/wasos-media-helper")
    m.type = tarfile.SYMTYPE
    m.linkname = "/bin/sh"
    tout.addfile(m)
"#,
        dst = evil_tar.to_str().unwrap(),
    );
    let r = Command::new("python3").args(["-c", &py]).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let v = Command::new("python3")
        .arg(root.join("scripts/verify-release-package.py"))
        .arg(&evil_tar)
        .arg("--no-sums")
        .output()
        .unwrap();
    assert!(!v.status.success());
    let stdout = String::from_utf8_lossy(&v.stdout);
    assert!(stdout.contains("UNSAFE_MEMBER_TYPE"), "{stdout}");

    // Confirmar que el original sigue pasando intacto.
    let v_ok = Command::new("python3")
        .arg(root.join("scripts/verify-release-package.py"))
        .arg(&tarball)
        .arg("--sums")
        .arg(&sums)
        .output()
        .unwrap();
    assert!(
        v_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&v_ok.stdout)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
fn write_exec_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).expect("escribir script fixture");
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

#[test]
fn release_helpers_compatible() {
    let tmp = make_temp_dir("rel04-ok");
    let app_bin = Path::new(env!("CARGO_BIN_EXE_wasos-app"));
    let profile_dir = app_bin.parent().expect("profile dir");
    let pkg_desktop = tmp.join("wasos-desktop");
    let pkg_abi = tmp.join("wasos-abi-child");
    let pkg_media = tmp.join("wasos-media-helper");
    std::fs::copy(app_bin, &pkg_desktop).expect("copiar wasos-desktop");
    std::fs::copy(profile_dir.join("wasos-abi-child"), &pkg_abi).expect("copiar wasos-abi-child");

    if let Some(real_media) = profile_dir
        .parent()
        .map(|p| p.join("wasos-media-helper"))
        .filter(|p| p.is_file())
    {
        std::fs::copy(real_media, &pkg_media).expect("copiar wasos-media-helper real");
    } else {
        write_exec_script(
            &pkg_media,
            r#"#!/usr/bin/env python3
import struct, sys
inp, out = sys.stdin.buffer, sys.stdout.buffer
def recv():
    hdr = inp.read(20)
    if len(hdr) < 20:
        return None
    magic = hdr[:4]
    ver, tag, _res, corr, plen = struct.unpack("<HBBQI", hdr[4:])
    if magic != b"WM01" or ver != 1:
        sys.exit(2)
    return tag, corr, inp.read(plen)
def send(tag, corr, payload):
    hdr = b"WM01" + struct.pack("<HBBQI", 1, tag, 0, corr, len(payload))
    out.write(hdr + payload)
    out.flush()
while True:
    msg = recv()
    if msg is None:
        break
    tag, corr, payload = msg
    if tag == 1:
        _ver, max_p = struct.unpack("<HI", payload[:6])
        send(2, corr, struct.pack("<HI", 1, max_p))
    elif tag == 5:
        send(6, corr, b"")
        break
"#,
        );
    }

    assert_eq!(
        wasos_app::verify_helper_compatibility(&pkg_abi, &pkg_media),
        Ok((2, 1))
    );

    let out = Command::new(&pkg_desktop)
        .args(["--desktop", "--third-party", "--check-profile"])
        .env_remove("WASOS_ABI_LOCAL")
        .env_remove("WASOS_GPU_LOCAL")
        .output()
        .expect("ejecutar wasos-desktop empaquetado");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ids: Vec<u64> = serde_json::from_slice(&out.stdout).unwrap();
    assert!(ids.contains(&20) && ids.contains(&21) && ids.contains(&22));
    assert!(!ids.contains(&15) && !ids.contains(&17));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn release_helpers_mismatch() {
    let tmp = make_temp_dir("rel04-bad");
    let app_bin = Path::new(env!("CARGO_BIN_EXE_wasos-app"));
    let profile_dir = app_bin.parent().expect("profile dir");
    let pkg_desktop = tmp.join("wasos-desktop");
    std::fs::copy(app_bin, &pkg_desktop).expect("copiar wasos-desktop");

    // (a) wasos-abi-child ausente: --third-party debe fallar cerrado sin usar ABI local (15) ni self.
    let missing_out = Command::new(&pkg_desktop)
        .args(["--desktop", "--third-party", "--check-profile"])
        .env_remove("WASOS_ABI_LOCAL")
        .env_remove("WASOS_GPU_LOCAL")
        .output()
        .expect("ejecutar sin wasos-abi-child");
    assert_eq!(missing_out.status.code(), Some(2));
    assert!(missing_out.stdout.is_empty());
    let missing_err = String::from_utf8_lossy(&missing_out.stderr);
    assert!(
        missing_err.contains("falta wasos-abi-child"),
        "esperado rechazo por ausencia: {missing_err}"
    );

    // (b) wasos-abi-child incompatible: reporta abi_ipc=1 y registra si recibe bytes de stdin.
    let abi_sentinel = tmp.join("abi-stdin-bytes.txt");
    let bad_abi = tmp.join("wasos-abi-child");
    write_exec_script(
        &bad_abi,
        &format!(
            r#"#!/bin/sh
if [ "$1" = "--abi-child" ] && [ "$2" = "--protocol-version" ]; then
  echo "abi_ipc=1"
  exit 0
fi
cat | wc -c > "{}"
exit 9
"#,
            abi_sentinel.display()
        ),
    );
    let mismatch_out = Command::new(&pkg_desktop)
        .args(["--desktop", "--third-party", "--check-profile"])
        .env_remove("WASOS_ABI_LOCAL")
        .env_remove("WASOS_GPU_LOCAL")
        .output()
        .expect("ejecutar con wasos-abi-child incompatible");
    assert_eq!(mismatch_out.status.code(), Some(2));
    assert!(mismatch_out.stdout.is_empty());
    let mismatch_err = String::from_utf8_lossy(&mismatch_out.stderr);
    assert!(
        mismatch_err.contains("wasos-abi-child incompatible"),
        "esperado rechazo por versión incompatible: {mismatch_err}"
    );
    assert!(
        !abi_sentinel.exists(),
        "no debe arrancarse ni entregar bytes del guest a un wasos-abi-child incompatible"
    );

    // (c) wasos-media-helper ausente o incompatible (HELPER_PROTOCOL_VERSION=99).
    let good_abi = tmp.join("good-abi-child");
    std::fs::copy(profile_dir.join("wasos-abi-child"), &good_abi).unwrap();
    let missing_media = tmp.join("no-media-helper");
    assert!(wasos_app::verify_helper_compatibility(&good_abi, &missing_media).is_err());

    let media_sentinel = tmp.join("media-post-hello-bytes.txt");
    let bad_media = tmp.join("bad-media-helper");
    write_exec_script(
        &bad_media,
        &format!(
            r#"#!/usr/bin/env python3
import os, struct, sys
inp, out = sys.stdin.buffer, sys.stdout.buffer
sentinel = {sentinel:?}
hdr = inp.read(20)
if len(hdr) == 20:
    _m = hdr[:4]
    _ver, _tag, _res, corr, plen = struct.unpack("<HBBQI", hdr[4:])
    _p = inp.read(plen)
    reply = struct.pack("<HI", 99, 65536)
    out.write(b"WM01" + struct.pack("<HBBQI", 99, 2, 0, corr, len(reply)) + reply)
    out.flush()
extra = 0
tmp = sentinel + ".tmp"
while True:
    chunk = inp.read1(4096)
    if not chunk:
        break
    extra += len(chunk)
    with open(tmp, "w") as fh:
        fh.write(str(extra))
        fh.flush()
    os.replace(tmp, sentinel)
if extra == 0:
    with open(tmp, "w") as fh:
        fh.write("0")
        fh.flush()
    os.replace(tmp, sentinel)
"#,
            sentinel = media_sentinel.to_str().unwrap(),
        ),
    );
    assert!(wasos_app::verify_helper_compatibility(&good_abi, &bad_media).is_err());
    if media_sentinel.exists() {
        assert_eq!(
            std::fs::read_to_string(&media_sentinel).unwrap().trim(),
            "0",
            "no deben entregarse datos del guest tras fallo de handshake TAG_HELLO"
        );
    }

    // (d) verify_helper_compatibility también rechaza wasos-abi-child incompatible o que falla.
    let real_media = profile_dir
        .parent()
        .map(|p| p.join("wasos-media-helper"))
        .filter(|p| p.is_file());
    let media_for_check = real_media.unwrap_or_else(|| bad_media.clone());
    assert!(wasos_app::verify_helper_compatibility(&bad_abi, &media_for_check).is_err());

    let crash_abi = tmp.join("crash-abi-child");
    write_exec_script(&crash_abi, "#!/bin/sh\nexit 17\n");
    assert!(wasos_app::verify_helper_compatibility(&crash_abi, &media_for_check).is_err());

    let _ = std::fs::remove_dir_all(&tmp);
}

fn package_version_fast(root: &Path, version: &str, bins: &Path, out_dir: &Path) -> PathBuf {
    let pkg = Command::new("bash")
        .env("GZIP", "-1")
        .arg(root.join("scripts/package-release.sh"))
        .args([version, "--skip-build", "--out-dir"])
        .arg(out_dir)
        .arg("--bin-dir")
        .arg(bins)
        .output()
        .expect("ejecutar package-release.sh");
    assert!(
        pkg.status.success(),
        "package-release.sh ({version}) falló:\n{}",
        String::from_utf8_lossy(&pkg.stderr)
    );
    out_dir.join(format!("wasos-{version}-linux-x86_64.tar.gz"))
}

fn generate_ed25519_keypair(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let priv_key = dir.join(format!("{name}-priv.pem"));
    let pub_key = dir.join(format!("{name}-pub.pem"));
    let keygen = Command::new("openssl")
        .args(["genpkey", "-algorithm", "ED25519", "-out"])
        .arg(&priv_key)
        .output()
        .expect("ejecutar openssl genpkey");
    assert!(
        keygen.status.success(),
        "openssl genpkey falló: {}",
        String::from_utf8_lossy(&keygen.stderr)
    );
    let pub_out = Command::new("openssl")
        .args(["pkey", "-in"])
        .arg(&priv_key)
        .args(["-pubout", "-out"])
        .arg(&pub_key)
        .output()
        .expect("ejecutar openssl pkey");
    assert!(
        pub_out.status.success(),
        "openssl pkey falló: {}",
        String::from_utf8_lossy(&pub_out.stderr)
    );
    (priv_key, pub_key)
}

fn sign_sums(priv_key: &Path, sums_path: &Path) -> PathBuf {
    let sig_path = PathBuf::from(format!("{}.sig", sums_path.display()));
    let sign = Command::new("openssl")
        .args(["pkeyutl", "-sign", "-inkey"])
        .arg(priv_key)
        .args(["-rawin", "-in"])
        .arg(sums_path)
        .args(["-out"])
        .arg(&sig_path)
        .output()
        .expect("ejecutar openssl pkeyutl -sign");
    assert!(
        sign.status.success(),
        "openssl pkeyutl -sign falló: {}",
        String::from_utf8_lossy(&sign.stderr)
    );
    sig_path
}

#[test]
fn release_clean_upgrade() {
    let root = repo_root();
    let tmp = make_temp_dir("rel05-upgrade");
    let bins = tmp.join("bins");
    let dist_prev = tmp.join("dist-prev");
    let dist_next = tmp.join("dist-next");
    let prefix = tmp.join("install-prefix");
    let data_dir = tmp.join("user-data");
    std::fs::create_dir_all(&bins).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();
    prepare_package_bins(&bins);

    let (priv_key, pub_key) = generate_ed25519_keypair(&tmp, "rel05");
    let user_file = data_dir.join("origin-state.bin");
    std::fs::write(&user_file, b"datos-usuario-persistentes-rel05").unwrap();

    let prev_tar = package_version_fast(&root, "v0.2.1-prev", &bins, &dist_prev);
    let next_tar = package_version_fast(&root, "v0.2.2-beta", &bins, &dist_next);
    sign_sums(&priv_key, &dist_prev.join("SHA256SUMS.txt"));
    sign_sums(&priv_key, &dist_next.join("SHA256SUMS.txt"));
    let installer = root.join("scripts/install-release.py");
    let profile = root.join("scripts/release-profile.json");

    // 1. Instalación limpia en prefix vacío.
    let ins1 = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&prev_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    let out1 = String::from_utf8_lossy(&ins1.stdout);
    assert!(ins1.status.success(), "install prev falló: {out1}");
    assert!(out1.contains("\"version\": \"v0.2.1-prev\""), "{out1}");

    // 2. Actualización a la nueva versión.
    let ins2 = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&next_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    let out2 = String::from_utf8_lossy(&ins2.stdout);
    assert!(ins2.status.success(), "upgrade falló: {out2}");
    assert!(out2.contains("\"version\": \"v0.2.2-beta\""), "{out2}");
    assert!(out2.contains("v0.2.1-prev"), "{out2}");

    // 3. Verificar instalación activa, compatibilidad y conservación de datos.
    let ver = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let ver_out = String::from_utf8_lossy(&ver.stdout);
    assert!(ver.status.success(), "verify falló: {ver_out}");
    assert!(ver_out.contains("\"status\": \"PASS\""), "{ver_out}");
    assert!(
        ver_out.contains("\"version\": \"v0.2.2-beta\""),
        "{ver_out}"
    );
    assert_eq!(
        std::fs::read(&user_file).unwrap(),
        b"datos-usuario-persistentes-rel05"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn release_interrupted_recovery() {
    let root = repo_root();
    let tmp = make_temp_dir("rel05-recovery");
    let bins = tmp.join("bins");
    let dist_prev = tmp.join("dist-prev");
    let dist_next = tmp.join("dist-next");
    let prefix = tmp.join("install-prefix");
    let data_dir = tmp.join("user-data");
    std::fs::create_dir_all(&bins).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();
    prepare_package_bins(&bins);

    let (priv_key, pub_key) = generate_ed25519_keypair(&tmp, "rel05-rec");
    let user_file = data_dir.join("origin-state.bin");
    std::fs::write(&user_file, b"datos-usuario-tras-interrupcion").unwrap();

    let prev_tar = package_version_fast(&root, "v0.2.1-prev", &bins, &dist_prev);
    let next_tar = package_version_fast(&root, "v0.2.2-beta", &bins, &dist_next);
    sign_sums(&priv_key, &dist_prev.join("SHA256SUMS.txt"));
    sign_sums(&priv_key, &dist_next.join("SHA256SUMS.txt"));
    let installer = root.join("scripts/install-release.py");
    let profile = root.join("scripts/release-profile.json");

    // 1. Instalar base sana v0.2.1-prev.
    let base = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&prev_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    assert!(
        base.status.success(),
        "{}",
        String::from_utf8_lossy(&base.stdout)
    );

    // 2. Interrumpir durante la fase de extracción (staging) antes de conmutar `current`.
    let mid_stage = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&next_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .args(["--fail-after-phase", "stage"])
        .output()
        .unwrap();
    assert_eq!(mid_stage.status.code(), Some(11));

    let ver_after_stage = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let v_out = String::from_utf8_lossy(&ver_after_stage.stdout);
    assert!(ver_after_stage.status.success(), "{v_out}");
    assert!(v_out.contains("\"version\": \"v0.2.1-prev\""), "{v_out}");

    // 3. Interrumpir justo tras conmutar `current` y corromper un binario en la nueva versión;
    // `rollback` debe restaurar atómicamente el conjunto compatible de v0.2.1-prev.
    let post_switch = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&next_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .args(["--fail-after-phase", "post_switch"])
        .output()
        .unwrap();
    assert_eq!(post_switch.status.code(), Some(12));

    std::fs::write(
        prefix.join("versions/v0.2.2-beta/wasos-abi-child"),
        b"CORRUPTED-HALF-UPGRADE",
    )
    .unwrap();
    let ver_broken = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    assert!(!ver_broken.status.success());

    let rb = Command::new("python3")
        .arg(&installer)
        .args(["rollback", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let rb_out = String::from_utf8_lossy(&rb.stdout);
    assert!(rb.status.success(), "rollback falló: {rb_out}");
    assert!(rb_out.contains("\"status\": \"ROLLED_BACK\""), "{rb_out}");
    assert!(rb_out.contains("\"version\": \"v0.2.1-prev\""), "{rb_out}");

    let ver_recovered = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let vr_out = String::from_utf8_lossy(&ver_recovered.stdout);
    assert!(ver_recovered.status.success(), "{vr_out}");
    assert!(vr_out.contains("\"status\": \"PASS\""), "{vr_out}");
    assert!(vr_out.contains("\"version\": \"v0.2.1-prev\""), "{vr_out}");
    assert_eq!(
        std::fs::read(&user_file).unwrap(),
        b"datos-usuario-tras-interrupcion"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn release_signature_verified_install() {
    let root = repo_root();
    let tmp = make_temp_dir("rel07-valid");
    let bins = tmp.join("bins");
    let dist = tmp.join("dist");
    let prefix = tmp.join("install-prefix");
    std::fs::create_dir_all(&bins).unwrap();
    prepare_package_bins(&bins);

    let (priv_key, pub_key) = generate_ed25519_keypair(&tmp, "trusted");
    let tar = package_version_fast(&root, "v0.2.7-signed", &bins, &dist);
    let sums = dist.join("SHA256SUMS.txt");
    let sig = sign_sums(&priv_key, &sums);
    assert_eq!(std::fs::metadata(&sig).unwrap().len(), 64);

    let profile = root.join("scripts/release-profile.json");
    let verifier = root.join("scripts/verify-release-package.py");
    let ver = Command::new("python3")
        .arg(&verifier)
        .arg(&tar)
        .arg("--profile")
        .arg(&profile)
        .arg("--sums")
        .arg(&sums)
        .arg("--pubkey")
        .arg(&pub_key)
        .arg("--require-signature")
        .output()
        .unwrap();
    let stdout = String::from_utf8(ver.stdout).unwrap();
    assert!(ver.status.success(), "verify firmado falló: {stdout}");
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["status"], "PASS");
    assert_eq!(report["signature_verified"], true);

    let installer = root.join("scripts/install-release.py");
    let ins = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    let ins_out = String::from_utf8_lossy(&ins.stdout);
    assert!(ins.status.success(), "install firmado falló: {ins_out}");
    assert!(ins_out.contains("\"status\": \"INSTALLED\""), "{ins_out}");
    assert!(
        ins_out.contains("\"version\": \"v0.2.7-signed\""),
        "{ins_out}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn release_signature_attack_rejected() {
    let root = repo_root();
    let tmp = make_temp_dir("rel07-attack");
    let bins = tmp.join("bins");
    let dist_base = tmp.join("dist-base");
    let dist_bad = tmp.join("dist-bad");
    let prefix = tmp.join("install-prefix");
    std::fs::create_dir_all(&bins).unwrap();
    prepare_package_bins(&bins);

    let (trusted_priv, trusted_pub) = generate_ed25519_keypair(&tmp, "trusted");
    let (rogue_priv, _rogue_pub) = generate_ed25519_keypair(&tmp, "rogue");
    let profile = root.join("scripts/release-profile.json");
    let installer = root.join("scripts/install-release.py");

    // 1. Instalar una base sana firmada por la clave de confianza.
    let base_tar = package_version_fast(&root, "v0.2.1-base", &bins, &dist_base);
    sign_sums(&trusted_priv, &dist_base.join("SHA256SUMS.txt"));
    let base_ins = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&base_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&trusted_pub)
        .output()
        .unwrap();
    assert!(base_ins.status.success());

    let assert_base_intact = |label: &str| {
        let check = Command::new("python3")
            .arg(&installer)
            .args(["verify", "--prefix"])
            .arg(&prefix)
            .arg("--profile")
            .arg(&profile)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&check.stdout);
        assert!(check.status.success(), "{label}: base dañada: {out}");
        assert!(
            out.contains("\"version\": \"v0.2.1-base\""),
            "{label}: versión inesperada: {out}"
        );
    };

    let bad_tar = package_version_fast(&root, "v0.2.9-evil", &bins, &dist_bad);
    let bad_sums = dist_bad.join("SHA256SUMS.txt");
    let bad_sig = PathBuf::from(format!("{}.sig", bad_sums.display()));
    let orig_sums = std::fs::read(&bad_sums).unwrap();
    let orig_tar = std::fs::read(&bad_tar).unwrap();

    // (a) Sin --pubkey -> MISSING_SIGNING_KEY.
    sign_sums(&trusted_priv, &bad_sums);
    let r = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&bad_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert!(
        !r.status.success() && out.contains("MISSING_SIGNING_KEY"),
        "{out}"
    );
    assert_base_intact("no-pubkey");

    // (b) Firma ausente -> MISSING_SIGNATURE.
    std::fs::remove_file(&bad_sig).unwrap();
    let r = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&bad_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&trusted_pub)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert!(
        !r.status.success() && out.contains("MISSING_SIGNATURE"),
        "{out}"
    );
    assert_base_intact("missing-sig");

    // (c) Firma con clave ajena -> INVALID_SIGNATURE.
    sign_sums(&rogue_priv, &bad_sums);
    let r = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&bad_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&trusted_pub)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert!(
        !r.status.success() && out.contains("INVALID_SIGNATURE"),
        "{out}"
    );
    assert_base_intact("rogue-key");

    // (d) Firma truncada -> INVALID_SIGNATURE_SIZE.
    std::fs::write(&bad_sig, b"short").unwrap();
    let r = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&bad_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&trusted_pub)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert!(
        !r.status.success() && out.contains("INVALID_SIGNATURE_SIZE"),
        "{out}"
    );
    assert_base_intact("short-sig");

    // (e) SHA256SUMS.txt alterado tras firmar -> INVALID_SIGNATURE.
    sign_sums(&trusted_priv, &bad_sums);
    let mut altered_sums = orig_sums.clone();
    altered_sums.push(b' ');
    std::fs::write(&bad_sums, &altered_sums).unwrap();
    let r = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&bad_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&trusted_pub)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert!(
        !r.status.success() && out.contains("INVALID_SIGNATURE"),
        "{out}"
    );
    assert_base_intact("tampered-sums");

    // (f) Tarball alterado con SHA256SUMS.txt y firma válidos -> TARBALL_SUM_MISMATCH.
    std::fs::write(&bad_sums, &orig_sums).unwrap();
    sign_sums(&trusted_priv, &bad_sums);
    let mut altered_tar = orig_tar.clone();
    let last = altered_tar.len() - 1;
    altered_tar[last] ^= 0x01;
    std::fs::write(&bad_tar, &altered_tar).unwrap();
    let r = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&bad_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&trusted_pub)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&r.stdout);
    assert!(
        !r.status.success() && out.contains("TARBALL_SUM_MISMATCH"),
        "{out}"
    );
    assert_base_intact("tampered-tar");

    assert!(!prefix.join("versions/v0.2.9-evil").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn rel08_atomic_upgrade_interrupted_phases() {
    let root = repo_root();
    let tmp = make_temp_dir("rel08-phases");
    let bins = tmp.join("bins");
    let dist_prev = tmp.join("dist-prev");
    let dist_next = tmp.join("dist-next");
    let prefix = tmp.join("install-prefix");
    let data_dir = tmp.join("user-data");
    std::fs::create_dir_all(&bins).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();
    prepare_package_bins(&bins);

    let user_file = data_dir.join("prefs.bin");
    std::fs::write(&user_file, b"datos-usuario-rel08").unwrap();

    let (priv_key, pub_key) = generate_ed25519_keypair(&tmp, "rel08");
    let prev_tar = package_version_fast(&root, "v0.2.1-prev", &bins, &dist_prev);
    let next_tar = package_version_fast(&root, "v0.2.2-next", &bins, &dist_next);
    sign_sums(&priv_key, &dist_prev.join("SHA256SUMS.txt"));
    sign_sums(&priv_key, &dist_next.join("SHA256SUMS.txt"));

    let installer = root.join("scripts/install-release.py");
    let profile = root.join("scripts/release-profile.json");

    // 1. Instalar base firmada v0.2.1-prev.
    let base = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&prev_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    assert!(
        base.status.success(),
        "{}",
        String::from_utf8_lossy(&base.stdout)
    );

    // 2. Rechazar reinstalación sobre la versión actualmente activa.
    let same = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&prev_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    let same_out = String::from_utf8_lossy(&same.stdout);
    assert!(
        !same.status.success() && same_out.contains("VERSION_ALREADY_ACTIVE"),
        "{same_out}"
    );

    // 3. Interrumpir cada fase de la actualización y comprobar que el arranque
    //    resuelve a la versión anterior o la nueva completa, sin mezclar binarios.
    let phases = [
        ("verify", 10, "v0.2.1-prev"),
        ("stage", 11, "v0.2.1-prev"),
        ("replace_target", 13, "v0.2.1-prev"),
        ("update_previous", 14, "v0.2.1-prev"),
        ("post_switch", 12, "v0.2.2-next"),
    ];
    for (phase, expected_code, expected_version) in phases {
        let step = Command::new("python3")
            .arg(&installer)
            .args(["install"])
            .arg(&next_tar)
            .arg("--prefix")
            .arg(&prefix)
            .arg("--profile")
            .arg(&profile)
            .arg("--pubkey")
            .arg(&pub_key)
            .args(["--fail-after-phase", phase])
            .output()
            .unwrap();
        assert_eq!(
            step.status.code(),
            Some(expected_code),
            "fase {phase}: stdout={} stderr={}",
            String::from_utf8_lossy(&step.stdout),
            String::from_utf8_lossy(&step.stderr)
        );

        let check = Command::new("python3")
            .arg(&installer)
            .args(["verify", "--auto-recover", "--prefix"])
            .arg(&prefix)
            .arg("--profile")
            .arg(&profile)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&check.stdout);
        assert!(check.status.success(), "fase {phase}: {out}");
        let report: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["status"], "PASS", "fase {phase}: {out}");
        assert_eq!(report["version"], expected_version, "fase {phase}: {out}");
        assert_eq!(
            std::fs::read(&user_file).unwrap(),
            b"datos-usuario-rel08",
            "fase {phase} alteró datos del usuario"
        );
    }

    // 4. Siguiente instalación limpia directorios `.staging-*` huérfanos.
    let stale_stage = prefix.join("versions/.staging-stale-9999");
    std::fs::create_dir_all(&stale_stage).unwrap();
    let final_tar = package_version_fast(&root, "v0.2.3-final", &bins, &tmp.join("dist-final"));
    sign_sums(&priv_key, &tmp.join("dist-final/SHA256SUMS.txt"));
    let fin = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&final_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    assert!(
        fin.status.success(),
        "{}",
        String::from_utf8_lossy(&fin.stdout)
    );
    assert!(!stale_stage.exists(), "debe limpiar staging huérfano");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn rel08_mixed_binaries_auto_recovery_attack() {
    let root = repo_root();
    let tmp = make_temp_dir("rel08-mixed");
    let bins = tmp.join("bins");
    let dist_prev = tmp.join("dist-prev");
    let dist_next = tmp.join("dist-next");
    let prefix = tmp.join("install-prefix");
    std::fs::create_dir_all(&bins).unwrap();
    prepare_package_bins(&bins);

    let (priv_key, pub_key) = generate_ed25519_keypair(&tmp, "rel08-mix");
    let prev_tar = package_version_fast(&root, "v0.2.1-prev", &bins, &dist_prev);
    let next_tar = package_version_fast(&root, "v0.2.2-next", &bins, &dist_next);
    sign_sums(&priv_key, &dist_prev.join("SHA256SUMS.txt"));
    sign_sums(&priv_key, &dist_next.join("SHA256SUMS.txt"));

    let installer = root.join("scripts/install-release.py");
    let profile = root.join("scripts/release-profile.json");

    // 1. Instalar v0.2.1-prev y actualizar a v0.2.2-next (ambas firmadas y válidas).
    for tar in [&prev_tar, &next_tar] {
        let r = Command::new("python3")
            .arg(&installer)
            .args(["install"])
            .arg(tar)
            .arg("--prefix")
            .arg(&prefix)
            .arg("--profile")
            .arg(&profile)
            .arg("--pubkey")
            .arg(&pub_key)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stdout));
    }

    // 2. Simular mezcla/alteración de un binario en la versión activa.
    std::fs::write(
        prefix.join("versions/v0.2.2-next/wasos-gpu-child"),
        b"MIXED-BINARY-FROM-ANOTHER-VERSION",
    )
    .unwrap();

    // Sin --auto-recover debe rechazar la instalación corrupta/mezclada.
    let raw_check = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let raw_out = String::from_utf8_lossy(&raw_check.stdout);
    assert!(
        !raw_check.status.success() && raw_out.contains("BINARY_TAMPERED"),
        "{raw_out}"
    );

    // Con --auto-recover (arranque), conmuta atómicamente a v0.2.1-prev intacta sin intervención manual.
    let auto = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--auto-recover", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let auto_out = String::from_utf8_lossy(&auto.stdout);
    assert!(auto.status.success(), "auto-recover falló: {auto_out}");
    let report: serde_json::Value = serde_json::from_str(&auto_out).unwrap();
    assert_eq!(report["status"], "PASS");
    assert_eq!(report["version"], "v0.2.1-prev");
    assert_eq!(report["recovered_from_previous"], true);

    // Comprobar que `current` ahora apunta realmente a `versions/v0.2.1-prev` sin reparación manual.
    let final_check = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let final_out = String::from_utf8_lossy(&final_check.stdout);
    assert!(final_check.status.success(), "{final_out}");
    assert!(
        final_out.contains("\"version\": \"v0.2.1-prev\""),
        "{final_out}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn rel08_security_hardening_attacks() {
    let root = repo_root();
    let tmp = make_temp_dir("rel08-sec-hardening");
    let bins = tmp.join("bins");
    let dist_prev = tmp.join("dist-prev");
    let dist_next = tmp.join("dist-next");
    let prefix = tmp.join("prefix");
    std::fs::create_dir_all(&bins).unwrap();
    prepare_package_bins(&bins);

    let (priv_key, pub_key) = generate_ed25519_keypair(&tmp, "rel08-sec");
    let prev_tar = package_version_fast(&root, "v0.2.1-prev", &bins, &dist_prev);
    let next_tar = package_version_fast(&root, "v0.2.2-next", &bins, &dist_next);
    sign_sums(&priv_key, &dist_prev.join("SHA256SUMS.txt"));
    sign_sums(&priv_key, &dist_next.join("SHA256SUMS.txt"));

    let verifier = root.join("scripts/verify-release-package.py");
    let installer = root.join("scripts/install-release.py");
    let profile = root.join("scripts/release-profile.json");

    // Helper: repacks tarball after running Python snippet against the extracted pkg_dir.
    let repack = |src_tar: &Path, dst_tar: &Path, py_mut: &str| {
        let script = r#"
import pathlib, shutil, sys, tarfile, tempfile
src, dst, code = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3]
with tempfile.TemporaryDirectory() as td:
    td = pathlib.Path(td)
    with tarfile.open(src, "r:gz") as tf:
        tf.extractall(td)
    pkg = next(p for p in td.iterdir() if p.is_dir())
    exec(code, {"pkg": pkg, "pathlib": pathlib})
    with tarfile.open(dst, "w:gz") as tf:
        tf.add(pkg, arcname=pkg.name)
"#;
        let st = Command::new("python3")
            .args(["-c", script])
            .arg(src_tar)
            .arg(dst_tar)
            .arg(py_mut)
            .status()
            .expect("repack tarball");
        assert!(st.success(), "repack falló");
    };

    // 1. Archivo inesperado sin bit +x en el tarball -> UNEXPECTED_FILE.
    let extra_tar = tmp.join("wasos-v0.2.2-next-extra.tar.gz");
    repack(
        &next_tar,
        &extra_tar,
        r#"(pkg / "sneaky.conf").write_text("evil=1\n"); (pkg / "sneaky.conf").chmod(0o644)"#,
    );
    let v_extra = Command::new("python3")
        .arg(&verifier)
        .arg(&extra_tar)
        .args(["--no-sums", "--profile"])
        .arg(&profile)
        .output()
        .unwrap();
    let extra_out = String::from_utf8_lossy(&v_extra.stdout);
    assert!(
        !v_extra.status.success() && extra_out.contains("UNEXPECTED_FILE"),
        "debía rechazar archivo extra no ejecutable: {extra_out}"
    );

    // 2. Path traversal en manifest.json `version` -> INVALID_MANIFEST_VERSION.
    let trav_tar = tmp.join("wasos-v0.2.2-next-trav.tar.gz");
    repack(
        &next_tar,
        &trav_tar,
        r#"
import json
mp = pkg / "manifest.json"
m = json.loads(mp.read_text(encoding="utf-8"))
m["version"] = "../escape"
mp.write_text(json.dumps(m), encoding="utf-8")
"#,
    );
    let v_trav = Command::new("python3")
        .arg(&verifier)
        .arg(&trav_tar)
        .args(["--no-sums", "--profile"])
        .arg(&profile)
        .output()
        .unwrap();
    let trav_out = String::from_utf8_lossy(&v_trav.stdout);
    assert!(
        !v_trav.status.success() && trav_out.contains("INVALID_MANIFEST_VERSION"),
        "debía rechazar version con traversal: {trav_out}"
    );

    // Instalar v0.2.1-prev y actualizar a v0.2.2-next.
    for tar in [&prev_tar, &next_tar] {
        let r = Command::new("python3")
            .arg(&installer)
            .args(["install"])
            .arg(tar)
            .arg("--prefix")
            .arg(&prefix)
            .arg("--profile")
            .arg(&profile)
            .arg("--pubkey")
            .arg(&pub_key)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stdout));
    }

    // 3. Alterar run-wasos.sh en disco -> FILE_TAMPERED y recuperación automática.
    let active_run = prefix.join("versions/v0.2.2-next/run-wasos.sh");
    let orig_run = std::fs::read(&active_run).unwrap();
    std::fs::write(&active_run, b"#!/bin/sh\necho PWNED\n").unwrap();
    let v_run = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let run_out = String::from_utf8_lossy(&v_run.stdout);
    assert!(
        !v_run.status.success() && run_out.contains("FILE_TAMPERED"),
        "debía detectar run-wasos.sh alterado: {run_out}"
    );
    let rec_run = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--auto-recover", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let rec_out = String::from_utf8_lossy(&rec_run.stdout);
    assert!(rec_run.status.success(), "auto-recover falló: {rec_out}");
    assert!(
        rec_out.contains("\"version\": \"v0.2.1-prev\""),
        "debía volver a v0.2.1-prev: {rec_out}"
    );
    // Restaurar run-wasos.sh de v0.2.2-next para probar el resto de escenarios.
    std::fs::write(&active_run, orig_run).unwrap();

    // 4. Symlink escape en `previous`/`current` fuera de prefix/versions -> INVALID_SYMLINK_TARGET.
    let outside = tmp.join("outside-dir");
    std::fs::create_dir_all(&outside).unwrap();
    let current = prefix.join("current");
    let previous = prefix.join("previous");
    let orig_prev = std::fs::read_link(&previous).unwrap();
    let orig_cur = std::fs::read_link(&current).unwrap();
    std::fs::remove_file(&previous).unwrap();
    std::os::unix::fs::symlink(&outside, &previous).unwrap();
    let rb_esc = Command::new("python3")
        .arg(&installer)
        .args(["rollback", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let rb_out = String::from_utf8_lossy(&rb_esc.stdout);
    assert!(
        !rb_esc.status.success() && rb_out.contains("INVALID_SYMLINK_TARGET"),
        "rollback debía rechazar symlink externo: {rb_out}"
    );
    std::fs::remove_file(&previous).unwrap();
    std::os::unix::fs::symlink(&orig_prev, &previous).unwrap();

    std::fs::remove_file(&current).unwrap();
    std::os::unix::fs::symlink(&outside, &current).unwrap();
    let cur_esc = Command::new("python3")
        .arg(&installer)
        .args(["verify", "--prefix"])
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    let cur_out = String::from_utf8_lossy(&cur_esc.stdout);
    assert!(
        !cur_esc.status.success() && cur_out.contains("INVALID_SYMLINK_TARGET"),
        "verify debía rechazar current externo: {cur_out}"
    );
    std::fs::remove_file(&current).unwrap();
    std::os::unix::fs::symlink(&orig_cur, &current).unwrap();

    // 5. Ataque de downgrade: v0.2.1-prev firmada sobre v0.2.2-next activa -> DOWNGRADE_BLOCKED.
    let up_next = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&next_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    assert!(
        up_next.status.success(),
        "{}",
        String::from_utf8_lossy(&up_next.stdout)
    );
    let dg_block = Command::new("python3")
        .arg(&installer)
        .args(["install"])
        .arg(&prev_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    let dg_out = String::from_utf8_lossy(&dg_block.stdout);
    assert!(
        !dg_block.status.success() && dg_out.contains("DOWNGRADE_BLOCKED"),
        "debía bloquear downgrade: {dg_out}"
    );
    let dg_allow = Command::new("python3")
        .arg(&installer)
        .args(["install", "--allow-downgrade"])
        .arg(&prev_tar)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--profile")
        .arg(&profile)
        .arg("--pubkey")
        .arg(&pub_key)
        .output()
        .unwrap();
    assert!(
        dg_allow.status.success(),
        "con --allow-downgrade debía permitir rollback: {}",
        String::from_utf8_lossy(&dg_allow.stdout)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn gpu_adapter_list_and_select() {
    let bin = env!("CARGO_BIN_EXE_wasos-app");
    let list = Command::new(bin)
        .arg("--list-gpus")
        .env_remove("WASOS_GPU_ADAPTER")
        .output()
        .unwrap();
    assert!(
        list.status.success(),
        "list-gpus falló: {}",
        String::from_utf8_lossy(&list.stderr)
    );
    let stdout = String::from_utf8_lossy(&list.stdout);
    assert!(
        stdout.contains("gpu index=0 id=") || stdout.contains("No se encontraron adaptadores"),
        "salida inesperada de --list-gpus: {stdout}"
    );
    let listed_id = stdout.lines().find_map(|line| {
        line.split_whitespace()
            .find_map(|tok| tok.strip_prefix("id="))
    });
    for selector in ["performance", "eco"].into_iter().chain(listed_id) {
        let check = Command::new(bin)
            .args([
                "--desktop",
                "--third-party",
                "--check-profile",
                "--gpu-adapter",
                selector,
            ])
            .env_remove("WASOS_ABI_LOCAL")
            .env_remove("WASOS_GPU_LOCAL")
            .output()
            .unwrap();
        assert!(
            check.status.success(),
            "--check-profile con --gpu-adapter {selector} falló: {}",
            String::from_utf8_lossy(&check.stderr)
        );
        let check_out = String::from_utf8_lossy(&check.stdout);
        assert!(
            check_out.trim() == "[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 19, 20, 21, 22]",
            "IDs inesperados: {check_out}"
        );
    }
}

#[test]
fn gpu_adapter_invalid_rejected() {
    let bin = env!("CARGO_BIN_EXE_wasos-app");
    for bad in [
        "performance;auto",
        "eco:1",
        "invalid;rm",
        "index:99",
        "0000:0000",
        "name:",
        "foo",
    ] {
        let out = Command::new(bin)
            .args([
                "--desktop",
                "--third-party",
                "--check-profile",
                "--gpu-adapter",
                bad,
            ])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "debe rechazar --gpu-adapter {bad:?} con código 2"
        );
    }
    let env_bad = Command::new(bin)
        .args(["--desktop", "--third-party", "--check-profile"])
        .env("WASOS_GPU_ADAPTER", "bad;value")
        .output()
        .unwrap();
    assert_eq!(
        env_bad.status.code(),
        Some(2),
        "debe rechazar WASOS_GPU_ADAPTER inválido"
    );
    let dup = Command::new(bin)
        .args([
            "--desktop",
            "--third-party",
            "--check-profile",
            "--gpu-adapter",
            "0",
            "--gpu-adapter",
            "1",
        ])
        .output()
        .unwrap();
    assert_eq!(dup.status.code(), Some(2));
}

#[test]
fn gpu_child_invalid_args_fail_closed_attack() {
    let app_bin = Path::new(env!("CARGO_BIN_EXE_wasos-app"));
    let profile_dir = app_bin.parent().expect("profile dir");
    let gpu_child = profile_dir.join("wasos-gpu-child");
    assert!(
        gpu_child.is_file(),
        "falta wasos-gpu-child en {}",
        profile_dir.display()
    );
    for args in [
        &[][..],
        &["--desktop"][..],
        &["--abi-child"][..],
        &["--gpu-child", "extra"][..],
        &["--list-gpus", "extra"][..],
    ] {
        let out = Command::new(&gpu_child).args(args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "wasos-gpu-child debe rechazar args {args:?} con código 2"
        );
    }
}
