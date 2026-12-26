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
            (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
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
        Some("2026-12-26"),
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
