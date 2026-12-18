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
        .filter(|line| !line.starts_with("wasos-worker =") && !line.starts_with("worker-local ="))
        .collect();
    fs::write(manifest, kept.join("\n") + "\n").unwrap();

    let wiring = app.join("src/wiring.rs");
    let mut text = fs::read_to_string(&wiring).unwrap();
    for end in [
        "host.install_local()?;",
        "\n    }",
        "return wasos_worker::run_child_stdio();",
    ] {
        let start = text
            .find(r#"    #[cfg(feature = "worker-local")]"#)
            .unwrap();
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

    // Solo los dos casos de K10. Nunca lanzar esta suite desde la copia.
    for (package, suite, case) in [
        ("wasos-app", "bootstrap", "feature_matrix"),
        ("wasos-kernel", "providers", "duplicate_provider"),
    ] {
        let output = checked(cargo(
            root,
            &["test", "--locked", "-p", package, "--test", suite, case],
        ));
        assert!(output.contains(&format!("test {case} ... ok")), "{output}");
    }
}
