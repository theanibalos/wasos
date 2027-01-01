use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PAIRS: [(&str, &str, u8); 2] = [("alpha", "beta", 2), ("beta", "alpha", 1)];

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

fn cargo(root: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO"));
    cmd.current_dir(root)
        // Una ruta absoluta distinta por copia invalida la caché de dependencias.
        .env_remove("CARGO_TARGET_DIR");
    if let Some(sep) = args.iter().position(|arg| *arg == "--") {
        cmd.args(&args[..sep]).arg("--offline").args(&args[sep..]);
    } else {
        cmd.args(args).arg("--offline");
    }
    cmd.output().unwrap()
}

fn checked(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn workspace_copy(removed: &str, case: &str) -> CopyDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    // Las dependencias generadas incorporan la ruta de compilación. Repetir el
    // nombre solo tras borrar la copia completa. create_dir reserva el sitio
    // de forma exclusiva y nunca adopta un directorio ya existente.
    let pid = std::process::id();
    let slot = std::env::temp_dir().join(format!("wasos-{pid}-cache"));
    let path = if std::env::var_os("WASOS_REMOVAL_CACHE").is_some() && fs::create_dir(&slot).is_ok()
    {
        slot
    } else {
        let path = std::env::temp_dir().join(format!("wasos-{pid}-{case}-{removed}"));
        fs::create_dir(&path).unwrap();
        path
    };
    let copy = CopyDir(path);
    let root = &copy.0;
    // La ruta se resuelve desde la copia incluso en los subprocesos de cargo test.
    fs::create_dir(root.join(".cargo")).unwrap();
    fs::write(
        root.join(".cargo/config.toml"),
        "[build]\ntarget-dir = \"target\"\n",
    )
    .unwrap();
    for file in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(source.join(file), root.join(file)).unwrap();
    }
    for dir in ["crates", "fixtures", "www"] {
        copy_tree(&source.join(dir), &root.join(dir));
    }
    copy
}

fn strip_registrations(wiring_mod: &Path, targets: &[&str]) {
    let text = fs::read_to_string(wiring_mod).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for target in targets {
        let index = lines
            .iter()
            .position(|line| line.trim() == *target)
            .unwrap_or_else(|| panic!("no se encontró `{target}` en {}", wiring_mod.display()));
        let mut start = index;
        if start > 0 && lines[start - 1].trim().starts_with("#[path =") {
            start -= 1;
        }
        if start > 0 {
            let prev = lines[start - 1].trim();
            if prev.starts_with("#[cfg(") {
                start -= 1;
            } else if prev == ")]" || prev == "))]" {
                let mut attr_start = start - 1;
                while !lines[attr_start].trim().starts_with("#[cfg(") {
                    assert!(
                        attr_start > 0,
                        "#[cfg( sin cierre al preceder `{target}` en {}",
                        wiring_mod.display()
                    );
                    attr_start -= 1;
                }
                start = attr_start;
            }
        }
        lines.drain(start..=index);
    }
    fs::write(wiring_mod, lines.join("\n") + "\n").unwrap();
}

fn assert_missing_registration_fails(root: &Path, feature: &str) {
    let broken = cargo(
        root,
        &[
            "rustc",
            "--locked",
            "-p",
            "wasos-app",
            "--lib",
            "--no-default-features",
            "--",
            "-D",
            "unexpected-cfgs",
        ],
    );
    assert!(
        !broken.status.success(),
        "se esperaba fallo por registro olvidado de `{feature}`"
    );
    let stderr = String::from_utf8_lossy(&broken.stderr);
    assert!(
        stderr.contains(&format!("`{feature}`")),
        "stderr no menciona `{feature}`:\n{stderr}"
    );
}

fn without(removed: &str, case: &str) -> CopyDir {
    let copy = workspace_copy(removed, case);
    let root = &copy.0;
    fs::remove_dir_all(root.join("fixtures").join(removed)).unwrap();
    // Control negativo: Cargo debe detectar la dependencia local rota.
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains(&format!("wasos-{removed}")));

    let app = root.join("crates/wasos-app");
    let path = app.join("Cargo.toml");
    let text = fs::read_to_string(&path).unwrap();
    let mut lines: Vec<_> = text.lines().collect();
    for marker in [format!("wasos-{removed} ="), format!("{removed} =")] {
        let index = lines
            .iter()
            .position(|line| line.trim_start().starts_with(&marker))
            .unwrap();
        lines.remove(index);
    }
    fs::write(path, lines.join("\n") + "\n").unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, removed);
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &[&format!("_kernel.register(wasos_{removed}::Stub)?;")],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains(&format!("wasos-{removed}")));
    copy
}

#[test]
fn remaining_provider() {
    for (removed, kept, id) in PAIRS {
        let copy = without(removed, "run");
        let output = checked(cargo(
            &copy.0,
            &[
                "run",
                "--locked",
                "-p",
                "wasos-app",
                "--no-default-features",
                "--features",
                kept,
            ],
        ));
        assert_eq!(output, format!("WasOS: 1 providers\nprovider {id}\n"));
    }
}

#[test]
fn remove_provider() {
    for (removed, _, _) in PAIRS {
        let copy = without(removed, "build");
        checked(cargo(
            &copy.0,
            &["build", "--locked", "--workspace", "--all-features"],
        ));
    }
}

#[test]
fn remove_worker() {
    let copy = workspace_copy("worker", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-worker")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-worker"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-worker", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| {
            !line.starts_with("wasos-worker =")
                && !line.starts_with("worker-local =")
                && !line.starts_with("worker-process =")
                && !line.starts_with("abi =")
        })
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/worker.rs")).unwrap();
    fs::remove_file(app.join("src/wiring/abi.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "worker-local");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &[
            "mod worker;",
            "mod abi;",
            "host.install_process()?;",
            "host.install_local()?;",
            "host.install_abi()?;",
            "return worker::run_child_stdio();",
        ],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-worker") && !lock.contains("wasmtime"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    // Solo los casos de K10 y ausencia de worker. Nunca lanzar esta suite desde la copia.
    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[cfg(all(feature = "shell", feature = "worker-process"))]
fn live_children() -> Vec<u32> {
    let mut children = Vec::new();
    for entry in fs::read_dir("/proc/self/task").unwrap() {
        let path = entry.unwrap().path().join("children");
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => panic!("{err}"),
        };
        for pid in text.split_whitespace() {
            children.push(pid.parse().unwrap());
        }
    }
    children
}

#[test]
fn remove_shell() {
    #[cfg(feature = "shell")]
    {
        #[cfg(feature = "worker-process")]
        {
            use std::time::{Duration, Instant};
            use wasos_protocol::{ShellError, VerifiedOrigin};
            use wasos_worker::{ChildRunner, ProcessWorker};

            assert!(live_children().is_empty());
            let host = wasos_app::boot_with_worker(|| {
                ProcessWorker::new(
                    ChildRunner::new("/bin/sh", ["-c", "while :; do :; done"])
                        .with_timeout(Duration::from_secs(4)),
                )
            })
            .unwrap();
            host.install_shell().unwrap();
            let (_tab, job) = host
                .open_tab_job(VerifiedOrigin::local("hang.wasm").unwrap())
                .unwrap();
            let task = std::thread::spawn(move || job.run(b""));
            let deadline = Instant::now() + Duration::from_secs(1);
            while live_children().is_empty() {
                assert!(Instant::now() < deadline, "el hijo no arrancó a tiempo");
                std::thread::sleep(Duration::from_millis(5));
            }
            let start = Instant::now();
            assert!(host.remove_shell());
            assert!(!task.join().unwrap());
            assert!(start.elapsed() < Duration::from_secs(1));
            assert!(!host.provider_ids().contains(&5));
            assert_eq!(host.active_sessions(), 0);
            assert!(live_children().is_empty());
            assert_eq!(
                host.open_tab(VerifiedOrigin::local("a.wasm").unwrap()),
                Err(ShellError::Unavailable)
            );
            host.install_shell().unwrap();
            let clean = host
                .open_tab(VerifiedOrigin::local("clean.wasm").unwrap())
                .unwrap();
            assert_eq!(host.close_tab(clean), Ok(true));
            assert_eq!(host.active_sessions(), 0);
        }

        use wasos_protocol::{ShellError, VerifiedOrigin};
        let host = wasos_app::boot().unwrap();
        let _t1 = host
            .open_tab(VerifiedOrigin::local("a.wasm").unwrap())
            .unwrap();
        let _t2 = host
            .open_tab(VerifiedOrigin::https("example.com", None).unwrap())
            .unwrap();
        assert_eq!(host.active_sessions(), 2);
        assert!(host.remove_shell());
        assert!(!host.remove_shell());
        assert_eq!(host.active_sessions(), 0);
        assert!(!host.provider_ids().contains(&5));
        assert_eq!(
            host.open_tab(VerifiedOrigin::local("c.wasm").unwrap()),
            Err(ShellError::Unavailable)
        );
        host.install_shell().unwrap();
        let _t3 = host
            .open_tab(VerifiedOrigin::local("d.wasm").unwrap())
            .unwrap();
        assert_eq!(host.active_sessions(), 1);
    }

    let copy = workspace_copy("shell", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-shell")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-shell"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-shell", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-shell =") && !line.starts_with("shell ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/shell.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "shell");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod shell;", "host.install_shell()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-shell"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_data() {
    #[cfg(feature = "data-plane")]
    {
        use wasos_protocol::{BufferError, BufferRange, BufferRights};

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let handle = host
            .allocate_buffer(s1.id(), 64, BufferRights::ReadWrite)
            .unwrap();
        host.write_buffer(s1.id(), handle, 0, b"data-plane")
            .unwrap();
        host.seal_buffer(s1.id(), handle).unwrap();
        let lease = host.lease_buffer(s1.id(), handle, s2.id()).unwrap();

        assert!(host.remove_data_plane());
        assert!(!host.remove_data_plane());
        assert!(!host.provider_ids().contains(&6));
        assert_eq!(host.data_plane_stats(), Err(BufferError::Unavailable));
        assert_eq!(
            host.read_lease(s2.id(), lease, BufferRange { offset: 0, len: 4 }),
            Err(BufferError::Unavailable)
        );

        host.install_data_plane().unwrap();
        assert!(host.provider_ids().contains(&6));
        assert_eq!(
            host.data_plane_stats(),
            Ok(wasos_app::DataPlaneStats {
                active_buffers: 0,
                active_leases: 0,
                total_bytes: 0,
            })
        );
        assert_eq!(
            host.read_buffer(s1.id(), handle, BufferRange { offset: 0, len: 4 }),
            Err(BufferError::StaleHandle)
        );
    }

    let copy = workspace_copy("data", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-data")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-data"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-data", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-data =") && !line.starts_with("data-plane ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/data.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "data-plane");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod data;", "host.install_data_plane()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-data"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "data", "data_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_surface() {
    #[cfg(feature = "surface")]
    {
        use wasos_protocol::{ColorRgba, DrawCommand, SurfaceError};

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let surf = host.create_surface(s1.id(), 16, 8).unwrap();
        assert_eq!(
            host.present_surface(
                s1.id(),
                surf,
                &[DrawCommand::Clear(ColorRgba::new(10, 20, 30, 255))],
            ),
            Ok(1)
        );
        assert_eq!(
            host.surface_stats(),
            Ok(wasos_app::SurfaceStats {
                active_surfaces: 1,
                allocated_bytes: 16 * 8 * 4,
            })
        );

        assert!(host.remove_surface());
        assert!(!host.remove_surface());
        assert!(!host.provider_ids().contains(&7));
        assert_eq!(host.surface_stats(), Err(SurfaceError::Unavailable));

        host.install_surface().unwrap();
        assert!(host.provider_ids().contains(&7));
        assert_eq!(
            host.surface_stats(),
            Ok(wasos_app::SurfaceStats {
                active_surfaces: 0,
                allocated_bytes: 0,
            })
        );
        assert_eq!(
            host.surface_pixel(s1.id(), surf, 0, 0),
            Err(SurfaceError::SurfaceNotFound)
        );
    }

    let copy = workspace_copy("surface", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-surface")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-surface"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-surface", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-surface =") && !line.starts_with("surface ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/surface.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "surface");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod surface;", "host.install_surface()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-surface"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "surface", "surface_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_input() {
    #[cfg(feature = "input")]
    {
        use wasos_protocol::{FocusTarget, InputError, InputEvent, KeyAction};

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        host.focus_session(s1.id()).unwrap();
        let ev = InputEvent::key(65, KeyAction::Down).unwrap();
        assert_eq!(host.dispatch_input(ev), Ok(s1.id()));

        assert!(host.remove_input());
        assert!(!host.remove_input());
        assert!(!host.provider_ids().contains(&8));
        assert_eq!(host.input_stats(), Err(InputError::Unavailable));

        host.install_input().unwrap();
        assert!(host.provider_ids().contains(&8));
        assert_eq!(
            host.input_stats(),
            Ok(wasos_app::InputStats {
                focus: FocusTarget::None,
                total_queued: 0,
            })
        );
    }

    let copy = workspace_copy("input", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-input")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-input"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-input", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-input =") && !line.starts_with("input ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/input.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "input");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod input;", "host.install_input()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-input"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "input", "input_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_fs() {
    #[cfg(feature = "fs")]
    {
        use wasos_protocol::{FileError, FileRights};

        let host = wasos_app::boot().unwrap();
        let dir = std::env::temp_dir().join(format!("wasos-remove-fs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("chosen.txt"), b"ok").unwrap();

        let s1 = host.open_session().unwrap();
        let handle = host
            .grant_file(s1.id(), &dir, "chosen.txt", FileRights::Read)
            .unwrap();

        assert!(host.remove_fs());
        assert!(!host.remove_fs());
        assert!(!host.provider_ids().contains(&9));
        assert_eq!(host.fs_stats(), Err(FileError::Unavailable));
        assert_eq!(host.fs_active_dir_grants(), Err(FileError::Unavailable));

        host.install_fs().unwrap();
        assert!(host.provider_ids().contains(&9));
        assert_eq!(host.fs_stats(), Ok(wasos_app::FsStats { active_grants: 0 }));
        assert_eq!(host.fs_active_dir_grants(), Ok(0));
        assert_eq!(host.read_file(s1.id(), handle), Err(FileError::Revoked));
        let _ = fs::remove_dir_all(&dir);
    }

    let copy = workspace_copy("fs", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-fs")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-fs"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-fs", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-fs =") && !line.starts_with("fs ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/fs.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "fs");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod fs;", "host.install_fs()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-fs"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "fs", "fs_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_net() {
    #[cfg(feature = "net")]
    {
        use wasos_protocol::NetError;

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        host.allow_net_destination(s1.id(), "api.example", 443)
            .unwrap();
        assert_eq!(host.net_grant_count(s1.id()), Ok(1));

        assert!(host.remove_net());
        assert!(!host.remove_net());
        assert!(!host.provider_ids().contains(&10));
        assert_eq!(host.net_stats(), Err(NetError::Unavailable));
        assert_eq!(
            host.local_server_stats(),
            Err(wasos_protocol::LocalServerError::Unavailable)
        );

        host.install_net().unwrap();
        assert!(host.provider_ids().contains(&10));
        assert_eq!(
            host.net_stats(),
            Ok(wasos_app::NetStats { total_grants: 0 })
        );
        assert_eq!(host.net_grant_count(s1.id()), Ok(0));
    }

    let copy = workspace_copy("net", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-net")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-net"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-net", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-net =") && !line.starts_with("net ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/net.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "net");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod net;", "host.install_net()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-net"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "net", "net_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_https() {
    #[cfg(feature = "https")]
    {
        use wasos_https::test_support::TestPki;
        use wasos_protocol::HttpsError;

        let host = wasos_app::boot().unwrap();
        let pki = TestPki::generate("rm.example");
        host.add_https_trusted_ca(pki.ca_der).unwrap();

        assert!(host.remove_https());
        assert!(!host.remove_https());
        assert!(!host.provider_ids().contains(&11));
        assert_eq!(host.https_stats(), Err(HttpsError::Unavailable));

        host.install_https().unwrap();
        assert!(host.provider_ids().contains(&11));
        assert_eq!(
            host.https_stats(),
            Ok(wasos_app::HttpsStats {
                trusted_cas: 0,
                total_ok: 0,
                total_rejected: 0,
            })
        );
    }

    let copy = workspace_copy("https", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-https")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-https"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-https", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-https =") && !line.starts_with("https ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/https.rs")).unwrap();
    fs::remove_file(app.join("src/serve.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "https");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &[
            "mod https;",
            "mod serve;",
            "host.install_https()?;",
            "return serve::run_serve_dir(dir, port);",
        ],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-https") && !lock.contains("rustls"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "https", "https_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_nav() {
    #[cfg(feature = "nav")]
    {
        use wasos_protocol::{AppRoute, NavError, VerifiedOrigin};

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        host.host_navigate(
            s1.id(),
            VerifiedOrigin::https("blog.example", None).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();

        assert!(host.remove_nav());
        assert!(!host.remove_nav());
        assert!(!host.provider_ids().contains(&12));
        assert_eq!(host.nav_stats(), Err(NavError::Unavailable));

        host.install_nav().unwrap();
        assert!(host.provider_ids().contains(&12));
        assert_eq!(
            host.nav_stats(),
            Ok(wasos_app::NavStats { active_sessions: 0 })
        );
    }

    let copy = workspace_copy("nav", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-nav")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-nav"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-nav", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-nav =") && !line.starts_with("nav ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/nav.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "nav");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod nav;", "host.install_nav()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-nav"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "nav", "nav_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_cache() {
    #[cfg(feature = "cache")]
    {
        use wasos_protocol::{CacheError, VerifiedOrigin, sha256};

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
        let data = b"cached-payload".to_vec();
        host.cache_put_verified(s1.id(), &origin, sha256(&data), data)
            .unwrap();

        assert!(host.remove_cache());
        assert!(!host.remove_cache());
        assert!(!host.provider_ids().contains(&13));
        assert_eq!(host.cache_stats(), Err(CacheError::Unavailable));

        host.install_cache().unwrap();
        assert!(host.provider_ids().contains(&13));
        assert_eq!(
            host.cache_stats(),
            Ok(wasos_app::CacheStats {
                entries: 0,
                total_bytes: 0,
                staged: 0,
            })
        );
    }

    let copy = workspace_copy("cache", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-cache")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-cache"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-cache", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-cache =") && !line.starts_with("cache ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/cache.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "cache");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod cache;", "host.install_cache()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-cache"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "cache", "cache_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_blocks() {
    #[cfg(feature = "blocks")]
    {
        use wasos_blocks::SimRangeServer;
        use wasos_protocol::{BlockError, ByteRange, NetUrl, sha256};

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let data = vec![0x7Au8; 128];
        let server = SimRangeServer::new(data.clone());
        let url = NetUrl::parse_https("https://data.example/rm.bin").unwrap();
        host.read_block(
            s1.id(),
            &url,
            ByteRange::new(0, 63).unwrap(),
            sha256(&data[0..=63]),
            &server,
        )
        .unwrap();

        assert!(host.remove_blocks());
        assert!(!host.remove_blocks());
        assert!(!host.provider_ids().contains(&14));
        assert_eq!(host.blocks_stats(), Err(BlockError::Unavailable));

        host.install_blocks().unwrap();
        assert!(host.provider_ids().contains(&14));
        assert_eq!(
            host.blocks_stats(),
            Ok(wasos_app::BlocksStats { total_bytes: 0 })
        );
    }

    let copy = workspace_copy("blocks", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-blocks")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-blocks"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-blocks", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-blocks =") && !line.starts_with("blocks ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/blocks.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "blocks");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod blocks;", "host.install_blocks()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-blocks"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "blocks", "blocks_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
#[cfg(not(feature = "abi"))]
fn release_without_abi_is_rejected() {
    assert!(wasos_app::boot_third_party().is_err());
}

#[test]
fn remove_abi() {
    #[cfg(feature = "abi")]
    {
        use wasos_protocol::AbiError;

        let minimal_wasm: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x0a, 0x02, 0x60, 0x02, 0x7f,
            0x7f, 0x00, 0x60, 0x01, 0x7f, 0x00, 0x03, 0x03, 0x02, 0x00, 0x01, 0x05, 0x03, 0x01,
            0x00, 0x01, 0x07, 0x25, 0x03, 0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
            0x0a, b'w', b'a', b's', b'o', b's', b'_', b'i', b'n', b'i', b't', 0x00, 0x00, 0x0b,
            b'w', b'a', b's', b'o', b's', b'_', b'f', b'r', b'a', b'm', b'e', 0x00, 0x01, 0x0a,
            0x07, 0x02, 0x02, 0x00, 0x0b, 0x02, 0x00, 0x0b,
        ];

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let _inst = host.spawn_abi_app(s1.id(), minimal_wasm, 16, 16).unwrap();

        assert!(host.remove_abi());
        assert!(!host.remove_abi());
        assert!(!host.provider_ids().contains(&15));
        assert_eq!(host.abi_stats(), Err(AbiError::Unavailable));

        host.install_abi().unwrap();
        assert!(host.provider_ids().contains(&15));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 0
            })
        );
    }

    let copy = workspace_copy("abi", "build");
    let root = &copy.0;
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("abi ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/abi.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "abi");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod abi;", "host.install_abi()?;"],
    );
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "abi", "abi_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_display() {
    #[cfg(feature = "display")]
    {
        use wasos_protocol::DisplayError;

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&16));
        assert!(host.remove_display());
        assert!(!host.remove_display());
        assert!(!host.provider_ids().contains(&16));
        assert_eq!(host.display_stats(), Err(DisplayError::Unavailable));

        host.install_display().unwrap();
        assert!(host.provider_ids().contains(&16));
        assert_eq!(
            host.display_stats(),
            Ok(wasos_app::DisplayStats { active: true })
        );
    }

    let copy = workspace_copy("display", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-display")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-display"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-display", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-display =") && !line.starts_with("display ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/display.rs")).unwrap();
    fs::remove_dir_all(app.join("src/desktop")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "display");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &[
            "mod display;",
            "mod desktop;",
            "host.install_display()?;",
            "return desktop::run_desktop_window(path, fixture_path, storage_dir, gpu_adapter, profile);",
        ],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-display"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "display", "display_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_gpu() {
    #[cfg(feature = "gpu")]
    {
        use wasos_protocol::GpuError;

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&17));
        assert!(host.remove_gpu());
        assert!(!host.remove_gpu());
        assert!(!host.provider_ids().contains(&17));
        assert_eq!(host.gpu_stats(), Err(GpuError::Unavailable));

        host.install_gpu().unwrap();
        assert!(host.provider_ids().contains(&17));
        assert_eq!(
            host.gpu_stats(),
            Ok(wasos_app::GpuStats {
                active_buffers: 0,
                active_shaders: 0,
                active_pipelines: 0,
                total_vram_bytes: 0,
            })
        );
    }

    let copy = workspace_copy("gpu", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-gpu")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-gpu"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-gpu", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-gpu =") && !line.starts_with("gpu ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/gpu.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "gpu");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod gpu;", "host.install_gpu()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-gpu") && !lock.contains("wgpu"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "gpu", "gpu_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_audio() {
    #[cfg(feature = "audio")]
    {
        use wasos_protocol::AudioError;

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&18));
        assert!(host.remove_audio());
        assert!(!host.remove_audio());
        assert!(!host.provider_ids().contains(&18));
        assert_eq!(host.audio_stats(), Err(AudioError::Unavailable));

        host.install_audio().unwrap();
        assert!(host.provider_ids().contains(&18));
        assert_eq!(host.audio_stats(), Ok(wasos_app::AudioStats::default()));
    }

    let copy = workspace_copy("audio", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-audio")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-audio"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-audio", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-audio =") && !line.starts_with("audio ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/audio.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "audio");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod audio;", "host.install_audio()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-audio") && !lock.contains("cpal"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "audio", "audio_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_storage() {
    #[cfg(feature = "storage")]
    {
        use wasos_protocol::StorageError;

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&19));
        assert!(host.remove_storage());
        assert!(!host.remove_storage());
        assert!(!host.provider_ids().contains(&19));
        assert_eq!(host.storage_stats(), Err(StorageError::Unavailable));

        host.install_storage().unwrap();
        assert!(host.provider_ids().contains(&19));
        assert_eq!(host.storage_stats(), Ok(wasos_app::StorageStats::default()));
    }

    let copy = workspace_copy("storage", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-storage")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-storage"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-storage", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-storage =") && !line.starts_with("storage ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/storage.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "storage");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod storage;", "host.install_storage()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-storage"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "storage", "storage_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[test]
fn remove_media() {
    #[cfg(feature = "media")]
    {
        use wasos_protocol::MediaError;

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&21));
        assert!(host.remove_media());
        assert!(!host.remove_media());
        assert!(!host.provider_ids().contains(&21));
        assert_eq!(host.media_stats(), Err(MediaError::Unavailable));

        host.install_media().unwrap();
        assert!(host.provider_ids().contains(&21));
        assert_eq!(host.media_stats(), Ok(wasos_app::MediaStats::default()));
    }

    let copy = workspace_copy("media", "build");
    let root = &copy.0;
    fs::remove_dir_all(root.join("crates/wasos-media")).unwrap();
    let broken = cargo(root, &["generate-lockfile"]);
    assert!(!broken.status.success());
    assert!(String::from_utf8_lossy(&broken.stderr).contains("wasos-media"));

    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, text.replace(r#""crates/wasos-media", "#, "")).unwrap();
    let app = root.join("crates/wasos-app");
    let manifest = app.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    let kept: Vec<_> = text
        .lines()
        .filter(|line| !line.starts_with("wasos-media =") && !line.starts_with("media ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    fs::remove_file(app.join("src/wiring/media.rs")).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
    assert_missing_registration_fails(root, "media");
    strip_registrations(
        &app.join("src/wiring/mod.rs"),
        &["mod media;", "host.install_media()?;"],
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).unwrap();
    assert!(!lock.contains("wasos-media"));
    checked(cargo(
        root,
        &["build", "--locked", "--workspace", "--all-features"],
    ));

    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-app", "bootstrap", "worker_unavailable"),
        ("wasos-kernel", "providers", "duplicate_provider"),
        ("wasos-app", "media", "media_feature"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}

#[cfg(all(
    feature = "media",
    feature = "https",
    feature = "fs",
    feature = "abi",
    feature = "worker-local",
    feature = "nav",
    feature = "shell",
    feature = "gpu",
    feature = "audio"
))]
mod media_https_independence {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::thread;
    use std::time::{Duration, Instant};
    use wasos_protocol::{AppRoute, MediaError, VerifiedOrigin};

    fn build_media_helper() -> PathBuf {
        let output = Command::new("bash")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .arg("scripts/build-media-helper.sh")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        PathBuf::from(stdout.trim().strip_prefix("build-media-helper: ").unwrap())
    }

    fn make_mp4_bytes() -> Vec<u8> {
        let output = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x64:rate=30",
                "-t",
                "2",
                "-c:v",
                "libx264",
                "-threads:v",
                "1",
                "-g",
                "5",
                "-movflags",
                "frag_keyframe+empty_moov",
                "-f",
                "mp4",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        output.stdout
    }

    fn minimal_guest() -> Vec<u8> {
        wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        )
        .unwrap()
    }

    fn url_opener_guest(url: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 0) "{url}")
                (global $h (mut i64) (i64.const 0))
                (func $open (param $ptr i32) (param $len i32) (result i64)
                  (local $rc i32)
                  (memory.fill (i32.const 1024) (i32.const 0) (i32.const 96))
                  (i64.store (i32.const 1024) (i64.const 1))
                  (i32.store16 (i32.const 1032) (i32.const 41))
                  (i32.store (i32.const 1072) (local.get $ptr))
                  (i32.store (i32.const 1076) (local.get $len))
                  (local.set $rc (call $io_submit (i32.const 1024) (i32.const 1)))
                  (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
                  (local.set $rc (call $io_poll (i32.const 1088) (i32.const 1)))
                  (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i64.const -5))))
                  (local.set $rc (i32.load (i32.const 1096)))
                  (if (local.get $rc) (then (return (i64.extend_i32_s (local.get $rc)))))
                  (i64.load (i32.const 1104)))
                (func (export "wasos_init") (param i32 i32)
                  (global.set $h (call $open (i32.const 0) (i32.const {})))
                  (if (i64.le_s (global.get $h) (i64.const 0)) (then unreachable)))
                (func (export "wasos_frame") (param i32)))"#,
            url.len()
        ))
        .unwrap()
    }

    fn read_http_req(sock: &mut TcpStream) -> Option<String> {
        let mut req = Vec::with_capacity(256);
        while !req.ends_with(b"\r\n\r\n") && req.len() < 8192 {
            let mut b = [0];
            sock.read_exact(&mut b).ok()?;
            req.push(b[0]);
        }
        String::from_utf8(req).ok()
    }

    fn parse_range(req: &str, total: usize) -> (usize, usize) {
        let last = total.saturating_sub(1);
        for line in req.lines() {
            let lower = line.to_ascii_lowercase();
            if let Some(spec) = lower.strip_prefix("range: bytes=") {
                let mut parts = spec.trim().splitn(2, '-');
                let start = parts
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0)
                    .min(last);
                let end = parts
                    .next()
                    .filter(|s| !s.is_empty())
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(last)
                    .min(last);
                return (start, end.max(start));
            }
        }
        (0, last)
    }

    struct LoopbackRangeServer {
        port: u16,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl LoopbackRangeServer {
        fn start(data: Arc<Vec<u8>>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_bg = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                let mut workers = Vec::new();
                while !stop_bg.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut sock, _)) => {
                            let data = Arc::clone(&data);
                            workers.push(thread::spawn(move || {
                                let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
                                let _ = sock.set_write_timeout(Some(Duration::from_secs(3)));
                                let Some(req) = read_http_req(&mut sock) else {
                                    return;
                                };
                                let (start, end) = parse_range(&req, data.len());
                                let len = end - start + 1;
                                let _ = write!(
                                    sock,
                                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                                    data.len()
                                );
                                let _ = sock.write_all(&data[start..=end]);
                            }));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
                for w in workers {
                    let _ = w.join();
                }
            });
            Self {
                port,
                stop,
                handle: Some(handle),
            }
        }

        fn stop_and_join(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                h.join().unwrap();
            }
        }
    }

    #[test]
    fn local_video_without_https() {
        let host = wasos_app::boot().unwrap();
        let helper = build_media_helper();
        let mp4_bytes = make_mp4_bytes();
        let mp4_path =
            std::env::temp_dir().join(format!("wasos-rh08-local-{}.mp4", std::process::id()));
        fs::write(&mp4_path, &mp4_bytes).unwrap();

        assert!(host.remove_https());
        assert!(!host.provider_ids().contains(&11));
        assert!(host.https_stats().is_err());

        let origin = VerifiedOrigin::local("rh08-local.wasm").unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let app = host
            .load_local_wasm(sid, origin, &minimal_guest(), 64, 64, None)
            .unwrap();
        let nav_gen = host.nav_current(sid).unwrap().unwrap().generation;
        let (pb_id, _tok) = host
            .media_open_mp4_fixture(sid, nav_gen, &mp4_path, &helper)
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut tick = 0u64;
        loop {
            assert!(
                Instant::now() < deadline,
                "{:?}",
                host.media_playback_info(sid, pb_id)
            );
            host.step_abi_app(sid, app.instance, 16, tick, Vec::new())
                .unwrap();
            tick += 16;
            if host
                .media_playback_info(sid, pb_id)
                .unwrap()
                .frames_presented
                >= 2
            {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }

        // Verificar también que la navegación sigue funcionando sin Media.
        assert!(host.remove_media());
        assert!(!host.provider_ids().contains(&21));
        assert_eq!(host.media_stats(), Err(MediaError::Unavailable));
        assert!(
            host.host_navigate(
                sid,
                VerifiedOrigin::https("nav-without-media.example", None).unwrap(),
                AppRoute::parse("/docs").unwrap(),
            )
            .is_ok()
        );
        let _ = fs::remove_file(&mp4_path);
    }

    #[test]
    fn remote_video_after_https_removal() {
        let host = wasos_app::boot().unwrap();
        let helper = build_media_helper();
        host.configure_media_helper(&helper, Duration::from_secs(5), 2 * 1024 * 1024)
            .unwrap();
        let mp4_bytes = make_mp4_bytes();
        let mp4_path =
            std::env::temp_dir().join(format!("wasos-rh08-remote-{}.mp4", std::process::id()));
        fs::write(&mp4_path, &mp4_bytes).unwrap();
        let server = LoopbackRangeServer::start(Arc::new(mp4_bytes));

        // Sesión A: archivo local autorizado.
        let origin_a = VerifiedOrigin::local("rh08-a.wasm").unwrap();
        let tab_a = host.open_tab(origin_a.clone()).unwrap();
        let sid_a = host.tab_session(tab_a).unwrap();
        let app_a = host
            .load_local_wasm(sid_a, origin_a, &minimal_guest(), 64, 64, None)
            .unwrap();
        let nav_a = host.nav_current(sid_a).unwrap().unwrap().generation;
        let (pb_a, _) = host
            .media_open_mp4_fixture(sid_a, nav_a, &mp4_path, &helper)
            .unwrap();

        // Sesión B: fuente remota por URL loopback.
        let session_b = host.open_session().unwrap();
        let sid_b = session_b.id();
        host.host_navigate(
            sid_b,
            VerifiedOrigin::http_loopback("127.0.0.1", Some(server.port)).unwrap(),
            AppRoute::parse("/").unwrap(),
        )
        .unwrap();
        let url = format!("http://127.0.0.1:{}/clip.mp4", server.port);
        let app_b = host
            .spawn_abi_app(sid_b, &url_opener_guest(&url), 64, 64)
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(6);
        let mut tick = 0u64;
        loop {
            assert!(
                Instant::now() < deadline,
                "a={:?} total={:?}",
                host.media_playback_info(sid_a, pb_a),
                host.media_playback_stats()
            );
            host.step_abi_app(sid_a, app_a.instance, 16, tick, Vec::new())
                .unwrap();
            host.step_abi_app(sid_b, app_b, 16, tick, Vec::new())
                .unwrap();
            tick += 16;
            let a_frames = host
                .media_playback_info(sid_a, pb_a)
                .unwrap()
                .frames_presented;
            let total_frames = host.media_playback_stats().frames_presented;
            if a_frames >= 1 && total_frames > a_frames {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }

        assert!(host.remove_https());
        assert_eq!(host.media_playback_stats().active_playbacks, 1);

        // El archivo local de la sesión A sigue avanzando tras retirar HTTPS.
        let a_before = host
            .media_playback_info(sid_a, pb_a)
            .unwrap()
            .frames_presented;
        let cont_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(
                Instant::now() < cont_deadline,
                "a_frames={} before={}",
                host.media_playback_info(sid_a, pb_a)
                    .unwrap()
                    .frames_presented,
                a_before
            );
            host.step_abi_app(sid_a, app_a.instance, 16, tick, Vec::new())
                .unwrap();
            tick += 16;
            if host
                .media_playback_info(sid_a, pb_a)
                .unwrap()
                .frames_presented
                >= a_before + 2
            {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }

        // Abrir una nueva fuente remota tras retirar HTTPS debe fallar.
        let nav_b = host.nav_current(sid_b).unwrap().unwrap().generation;
        let reopen = host.open_authorized_url_media_reader(sid_b, nav_b, &url);
        assert!(reopen.is_err());

        server.stop_and_join();
        let _ = fs::remove_file(&mp4_path);
    }
}
