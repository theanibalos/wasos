use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("raíz del workspace")
        .to_path_buf()
}

struct CopyDir(PathBuf);

impl Drop for CopyDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let target = dst.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            assert!(kind.is_file(), "no seguir enlaces en la copia");
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn workspace_copy() -> CopyDir {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let root = repo_root();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dst = std::env::temp_dir().join(format!("wasos-ai-context-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dst);
    fs::create_dir(&dst).unwrap();
    let copy = CopyDir(dst);
    fs::copy(root.join("Cargo.toml"), copy.0.join("Cargo.toml")).unwrap();
    fs::copy(root.join("AI_CONTEXT.md"), copy.0.join("AI_CONTEXT.md")).unwrap();
    fs::create_dir(copy.0.join("scripts")).unwrap();
    fs::copy(
        root.join("scripts/gen-ai-context.py"),
        copy.0.join("scripts/gen-ai-context.py"),
    )
    .unwrap();
    fs::copy(
        root.join("scripts/release-profile.json"),
        copy.0.join("scripts/release-profile.json"),
    )
    .unwrap();
    copy_tree(&root.join("crates"), &copy.0.join("crates"));
    copy_tree(&root.join("fixtures"), &copy.0.join("fixtures"));
    copy
}

fn run_check(root: &Path) -> Output {
    Command::new("python3")
        .arg(root.join("scripts/gen-ai-context.py"))
        .arg("--root")
        .arg(root)
        .arg("--check")
        .output()
        .expect("ejecutar python3 scripts/gen-ai-context.py --check")
}

#[test]
fn ai_context_up_to_date_and_boundaries() {
    let root = repo_root();
    let script = root.join("scripts/gen-ai-context.py");
    let doc = root.join("AI_CONTEXT.md");
    assert!(script.is_file(), "falta {}", script.display());
    assert!(doc.is_file(), "falta {}", doc.display());

    let agents = fs::read_to_string(root.join("AGENTS.md")).expect("leer AGENTS.md");
    assert!(
        agents.contains("AI_CONTEXT.md"),
        "AGENTS.md debe enlazar AI_CONTEXT.md"
    );
    assert!(
        agents.contains("scripts/gen-ai-context.py --check"),
        "AGENTS.md debe mencionar scripts/gen-ai-context.py --check"
    );

    let out = Command::new("python3")
        .current_dir(&root)
        .args(["scripts/gen-ai-context.py", "--check"])
        .output()
        .expect("ejecutar scripts/gen-ai-context.py --check");
    assert!(
        out.status.success(),
        "gen-ai-context.py --check falló:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let content = fs::read_to_string(&doc).expect("leer AI_CONTEXT.md");
    let line_count = content.lines().count();
    assert!(
        line_count < 450,
        "AI_CONTEXT.md debe mantenerse compacto (< 450 líneas), tiene {line_count}"
    );

    for (domain, path) in [
        ("kernel", "crates/wasos-kernel/tests/"),
        ("net", "crates/wasos-net/tests/"),
        ("media", "crates/wasos-protocol/tests/media.rs"),
        ("abi", "crates/wasos-app/tests/abi_process/"),
        ("abi", "crates/wasos-worker/src/abi/tests.rs"),
    ] {
        assert!(root.join(path).exists());
        assert!(
            content.lines().any(|line| {
                line.starts_with(&format!("| `{domain}` |")) && line.contains(&format!("`{path}`"))
            }),
            "falta {path} en el dominio {domain}"
        );
    }

    for feature in [
        "worker-local",
        "worker-process",
        "shell",
        "data-plane",
        "surface",
        "input",
        "fs",
        "net",
        "https",
        "nav",
        "cache",
        "blocks",
        "abi",
        "display",
        "gpu",
        "alpha",
        "beta",
    ] {
        assert!(
            content.contains(&format!("`{feature}`")),
            "AI_CONTEXT.md debe documentar la feature `{feature}`"
        );
    }

    for id in 1..=17 {
        assert!(
            content.contains(&format!("| `{id}` |")),
            "AI_CONTEXT.md debe documentar el proveedor con ID {id}"
        );
    }

    for path in [
        "crates/wasos-protocol/src/",
        "crates/wasos-app/src/wiring/",
        "crates/wasos-app/src/host/",
    ] {
        assert!(
            content.contains(path),
            "AI_CONTEXT.md debe referenciar {path}"
        );
    }

    for import in [
        "surface_present",
        "input_poll",
        "time_now_ms",
        "log",
        "nav_request",
        "gpu_create_buffer",
        "gpu_submit",
        "resource_info",
        "resource_read_start",
        "resource_read_poll",
        "resource_read_cancel",
    ] {
        assert!(
            content.contains(&format!("`{import}`")),
            "AI_CONTEXT.md debe listar el import wasos_v0 `{import}`"
        );
    }

    for dep in ["wasmtime", "rustls", "bao", "wgpu"] {
        assert!(
            content.contains(&format!("`{dep}`")),
            "AI_CONTEXT.md debe documentar la dependencia confinada `{dep}`"
        );
    }

    assert!(
        content.contains("Plantilla mínima"),
        "AI_CONTEXT.md debe incluir la plantilla mínima para añadir un servicio"
    );

    let mut manifests = vec![root.join("Cargo.toml")];
    for group in ["crates", "fixtures"] {
        for entry in fs::read_dir(root.join(group)).unwrap() {
            let cargo_toml = entry.unwrap().path().join("Cargo.toml");
            if cargo_toml.is_file() {
                manifests.push(cargo_toml);
            }
        }
    }
    for manifest in manifests {
        let text = fs::read_to_string(&manifest).unwrap();
        assert!(
            !text.contains("gen-ai-context.py") && !text.contains("AI_CONTEXT.md"),
            "{} no debe depender de gen-ai-context.py ni AI_CONTEXT.md",
            manifest.display()
        );
    }
}

#[test]
fn ai_context_detects_drift_and_coupling() {
    let copy = workspace_copy();
    let root = &copy.0;

    let baseline = run_check(root);
    assert!(
        baseline.status.success(),
        "la copia limpia debe pasar --check:\n{}",
        String::from_utf8_lossy(&baseline.stderr)
    );

    // Un cambio interno debe dejar el mapa estable, perder una ruta de prueba debe invalidarlo.
    let kernel = root.join("crates/wasos-kernel/src/lib.rs");
    let original = fs::read_to_string(&kernel).unwrap();
    fs::write(&kernel, format!("{original}\n// detalle privado\n")).unwrap();
    assert!(run_check(root).status.success());
    fs::write(&kernel, original).unwrap();
    let suite = root.join("crates/wasos-app/tests/abi_process.rs");
    let moved = suite.with_extension("bak");
    fs::rename(&suite, &moved).unwrap();
    let missing = run_check(root);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("abi_process.rs"));
    fs::rename(moved, suite).unwrap();

    // Ataque 1: deriva documental en AI_CONTEXT.md.
    let ai_path = root.join("AI_CONTEXT.md");
    let ai_orig = fs::read_to_string(&ai_path).unwrap();
    fs::write(&ai_path, format!("{ai_orig}\n<!-- deriva -->\n")).unwrap();
    let out = run_check(root);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "debe fallar con deriva documental");
    assert!(
        stderr.contains("AI_CONTEXT.md") || stderr.contains("deriva") || stderr.contains("drift"),
        "stderr inesperado para deriva: {stderr}"
    );
    fs::write(&ai_path, &ai_orig).unwrap();

    // Ataque 2: acoplamiento lateral entre servicios (wasos-shell -> wasos-net).
    let shell_toml = root.join("crates/wasos-shell/Cargo.toml");
    let shell_orig = fs::read_to_string(&shell_toml).unwrap();
    fs::write(
        &shell_toml,
        format!("{shell_orig}wasos-net = {{ path = \"../wasos-net\" }}\n"),
    )
    .unwrap();
    let out = run_check(root);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "debe fallar con acoplamiento lateral"
    );
    assert!(
        stderr.contains("wasos-shell") && stderr.contains("wasos-net"),
        "stderr inesperado para acoplamiento lateral: {stderr}"
    );
    fs::write(&shell_toml, &shell_orig).unwrap();

    // Ataque 3: dependencia externa en wasos-protocol.
    let proto_toml = root.join("crates/wasos-protocol/Cargo.toml");
    let proto_orig = fs::read_to_string(&proto_toml).unwrap();
    fs::write(
        &proto_toml,
        format!("{proto_orig}\n[dependencies]\nserde = \"1\"\n"),
    )
    .unwrap();
    let out = run_check(root);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "debe fallar con dependencia externa en wasos-protocol"
    );
    assert!(
        stderr.contains("wasos-protocol"),
        "stderr inesperado para dependencia en wasos-protocol: {stderr}"
    );
    fs::write(&proto_toml, &proto_orig).unwrap();

    // Ataque 4: wasos-kernel tocando un servicio (wasos-kernel -> wasos-shell).
    let kernel_toml = root.join("crates/wasos-kernel/Cargo.toml");
    let kernel_orig = fs::read_to_string(&kernel_toml).unwrap();
    fs::write(
        &kernel_toml,
        format!("{kernel_orig}wasos-shell = {{ path = \"../wasos-shell\" }}\n"),
    )
    .unwrap();
    let out = run_check(root);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "debe fallar con wasos-kernel dependiendo de un servicio"
    );
    assert!(
        stderr.contains("wasos-kernel") && stderr.contains("wasos-shell"),
        "stderr inesperado para violación en wasos-kernel: {stderr}"
    );
    fs::write(&kernel_toml, &kernel_orig).unwrap();

    // Ataque 5: #[cfg(feature = "...")] fuera de crates/wasos-app/src/wiring/.
    let host_shell = root.join("crates/wasos-app/src/host/shell.rs");
    let host_shell_orig = fs::read_to_string(&host_shell).unwrap();
    fs::write(
        &host_shell,
        format!("{host_shell_orig}\n#[cfg(feature = \"shell\")]\nfn leaked() {{}}\n"),
    )
    .unwrap();
    let out = run_check(root);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "debe fallar con #[cfg(feature)] fuera de wiring/"
    );
    assert!(
        stderr.contains("crates/wasos-app/src/host/shell.rs") && stderr.contains("wiring/"),
        "stderr inesperado para cfg(feature) filtrado: {stderr}"
    );
    fs::write(&host_shell, &host_shell_orig).unwrap();

    // Restaurado todo, debe volver a pasar.
    let restored = run_check(root);
    assert!(
        restored.status.success(),
        "tras restaurar los 5 archivos debe volver a pasar --check:\n{}",
        String::from_utf8_lossy(&restored.stderr)
    );
}

#[test]
fn profile_media_present() {
    let host = wasos_app::boot().expect("boot()");
    let ids = host.provider_ids();
    if cfg!(feature = "media") {
        assert!(
            ids.contains(&21),
            "con feature `media`, boot() debe incluir el proveedor 21; ids={ids:?}"
        );
        let content =
            fs::read_to_string(repo_root().join("AI_CONTEXT.md")).expect("leer AI_CONTEXT.md");
        assert!(
            content.contains("| `21` | `wasos-media` | `MediaService` |"),
            "AI_CONTEXT.md debe listar | `21` | `wasos-media` | `MediaService` |"
        );
    } else {
        assert!(
            !ids.contains(&21),
            "sin feature `media`, boot() no debe incluir el proveedor 21; ids={ids:?}"
        );
    }
}

#[test]
fn profile_unexpected_provider() {
    let copy = workspace_copy();
    let root = &copy.0;
    let wiring_mod = root.join("crates/wasos-app/src/wiring/mod.rs");
    let orig = fs::read_to_string(&wiring_mod).expect("leer wiring/mod.rs");
    let expected = "if ids != [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 19, 20, 21, 22]";
    let tampered = "if ids != [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 19, 20, 22, 99]";
    assert!(
        orig.contains(expected),
        "no se encontró la lista esperada de proveedores en wiring/mod.rs"
    );
    fs::write(&wiring_mod, orig.replace(expected, tampered)).expect("escribir wiring/mod.rs");
    let out = run_check(root);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "gen-ai-context.py --check debe fallar con proveedor inesperado (99) u omisión (21)"
    );
    assert!(
        stderr.contains("RH21") && stderr.contains("99"),
        "stderr inesperado para profile_unexpected_provider: {stderr}"
    );
}
