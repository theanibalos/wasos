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
    Command::new(env!("CARGO"))
        .current_dir(root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .args(args)
        .arg("--offline")
        .output()
        .unwrap()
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
    let path = std::env::temp_dir().join(format!("wasos-{}-{case}-{removed}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let copy = CopyDir(path);
    let root = &copy.0;
    for file in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(source.join(file), root.join(file)).unwrap();
    }
    for dir in ["crates", "fixtures"] {
        copy_tree(&source.join(dir), &root.join(dir));
    }
    copy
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
    for (file, markers) in [
        (
            "Cargo.toml",
            [format!("wasos-{removed} ="), format!("{removed} =")],
        ),
        (
            "src/wiring.rs",
            [
                format!("#[cfg(feature = \"{removed}\")]"),
                format!("_kernel.register(wasos_{removed}::"),
            ],
        ),
    ] {
        let path = app.join(file);
        let text = fs::read_to_string(&path).unwrap();
        let mut lines: Vec<_> = text.lines().collect();
        for marker in markers {
            let index = lines
                .iter()
                .position(|line| line.trim_start().starts_with(&marker))
                .unwrap();
            lines.remove(index);
        }
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }
    checked(cargo(root, &["generate-lockfile"]));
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
        })
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (
            r#"    #[cfg(feature = "worker-process")]"#,
            "host.install_process()?;",
        ),
        (
            r#"    #[cfg(all(feature = "worker-local", not(feature = "worker-process")))]"#,
            "host.install_local()?;",
        ),
        (r#"    #[cfg(feature = "worker-local")]"#, "\n    }"),
        (r#"    #[cfg(feature = "worker-process")]"#, "\n    }"),
        (r#"#[cfg(feature = "worker-process")]"#, "\n}"),
        (
            r#"    #[cfg(any(feature = "worker-local", feature = "worker-process"))]"#,
            "return wasos_worker::run_child_stdio();",
        ),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (r#"    #[cfg(feature = "shell")]"#, "host.install_shell()?;"),
        (r#"    #[cfg(feature = "shell")]"#, "\n    }"),
        (r#"#[cfg(feature = "shell")]"#, "\n}"),
        (r#"#[cfg(feature = "shell")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (
            r#"    #[cfg(feature = "data-plane")]"#,
            "host.install_data_plane()?;",
        ),
        (r#"    #[cfg(feature = "data-plane")]"#, "\n    }"),
        (r#"    #[cfg(feature = "data-plane")]"#, "\n    }"),
        (r#"#[cfg(feature = "data-plane")]"#, "\n}"),
        (r#"#[cfg(feature = "data-plane")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (
            r#"    #[cfg(feature = "surface")]"#,
            "host.install_surface()?;",
        ),
        (r#"    #[cfg(feature = "surface")]"#, "\n    }"),
        (r#"    #[cfg(feature = "surface")]"#, "\n    }"),
        (r#"#[cfg(feature = "surface")]"#, "\n}"),
        (r#"#[cfg(feature = "surface")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (r#"    #[cfg(feature = "input")]"#, "host.install_input()?;"),
        (r#"    #[cfg(feature = "input")]"#, "\n    }"),
        (r#"    #[cfg(feature = "input")]"#, "\n    }"),
        (r#"#[cfg(feature = "input")]"#, "\n}"),
        (r#"#[cfg(feature = "input")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

        host.install_fs().unwrap();
        assert!(host.provider_ids().contains(&9));
        assert_eq!(host.fs_stats(), Ok(wasos_app::FsStats { active_grants: 0 }));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (r#"    #[cfg(feature = "fs")]"#, "host.install_fs()?;"),
        (r#"    #[cfg(feature = "fs")]"#, "\n    }"),
        (r#"    #[cfg(feature = "fs")]"#, "\n    }"),
        (r#"#[cfg(feature = "fs")]"#, "\n}"),
        (r#"#[cfg(feature = "fs")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (r#"    #[cfg(feature = "net")]"#, "host.install_net()?;"),
        (r#"    #[cfg(feature = "net")]"#, "\n    }"),
        (r#"    #[cfg(feature = "net")]"#, "\n    }"),
        (r#"#[cfg(feature = "net")]"#, "\n}"),
        (r#"#[cfg(feature = "net")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (r#"    #[cfg(feature = "https")]"#, "host.install_https()?;"),
        (r#"    #[cfg(feature = "https")]"#, "\n    }"),
        (r#"    #[cfg(feature = "https")]"#, "\n    }"),
        (r#"#[cfg(feature = "https")]"#, "\n}"),
        (r#"#[cfg(feature = "https")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (r#"    #[cfg(feature = "nav")]"#, "host.install_nav()?;"),
        (r#"    #[cfg(feature = "nav")]"#, "\n    }"),
        (r#"    #[cfg(feature = "nav")]"#, "\n    }"),
        (r#"#[cfg(feature = "nav")]"#, "\n}"),
        (r#"#[cfg(feature = "nav")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (r#"    #[cfg(feature = "cache")]"#, "host.install_cache()?;"),
        (r#"    #[cfg(feature = "cache")]"#, "\n    }"),
        (r#"    #[cfg(feature = "cache")]"#, "\n    }"),
        (r#"#[cfg(feature = "cache")]"#, "\n}"),
        (r#"#[cfg(feature = "cache")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for (marker, end) in [
        (
            r#"    #[cfg(feature = "blocks")]"#,
            "host.install_blocks()?;",
        ),
        (r#"    #[cfg(feature = "blocks")]"#, "\n    }"),
        (r#"    #[cfg(feature = "blocks")]"#, "\n    }"),
        (r#"#[cfg(feature = "blocks")]"#, "\n}"),
        (r#"#[cfg(feature = "blocks")]"#, "\n}"),
    ] {
        let start = text.find(marker).unwrap();
        let stop = start + text[start..].find(end).unwrap() + end.len();
        text.replace_range(start..stop, "");
    }
    fs::write(wiring, text).unwrap();
    checked(cargo(root, &["generate-lockfile"]));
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
