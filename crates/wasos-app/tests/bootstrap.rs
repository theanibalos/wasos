use serde_json::{Value, json};
use std::collections::HashMap;
use std::process::Command;

// Ejecutar solo el binario, nunca lanzar otra suite desde esta prueba.
fn boot(features: &str) -> String {
    // Cargo sustituye el mismo ejecutable al cambiar las features entre arranques.
    static RUN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = RUN.lock().unwrap();
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--offline",
            "--locked",
            "--no-default-features",
            "--features",
            features,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn empty_boot() {
    assert_eq!(boot(""), "WasOS: 0 providers\n");
}

#[test]
fn feature_matrix() {
    assert_eq!(boot(""), "WasOS: 0 providers\n");
    assert_eq!(boot("alpha"), "WasOS: 1 providers\nprovider 1\n");
    assert_eq!(boot("beta"), "WasOS: 1 providers\nprovider 2\n");
    assert_eq!(
        boot("alpha,beta"),
        "WasOS: 2 providers\nprovider 1\nprovider 2\n"
    );
}

// Usar los IDs resueltos por Cargo evita confundir alias con nombres de paquetes.
fn forbidden_edges(metadata: &Value) -> Vec<(&str, &str)> {
    let members = metadata["workspace_members"].as_array().unwrap();
    let names: HashMap<_, _> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pkg| members.contains(&pkg["id"]))
        .map(|pkg| (pkg["id"].as_str().unwrap(), pkg["name"].as_str().unwrap()))
        .collect();
    assert_eq!(names.len(), members.len());
    let mut violations = Vec::new();
    for node in metadata["resolve"]["nodes"].as_array().unwrap() {
        let Some(&from) = names.get(node["id"].as_str().unwrap()) else {
            continue;
        };
        for dep in node["deps"].as_array().unwrap() {
            let Some(&to) = names.get(dep["pkg"].as_str().unwrap()) else {
                continue;
            };
            if from != "wasos-app"
                && (from == "wasos-protocol"
                    || (to != "wasos-protocol" && !(from == "wasos-worker" && to == "wasos-abi")))
            {
                violations.push((from, to));
            }
        }
    }
    violations
}

#[test]
fn forbidden_edge() {
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--all-features",
            "--format-version",
            "1",
        ])
        .output()
        .expect("consultar el grafo de Cargo");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let graph: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(forbidden_edges(&graph), vec![]);

    let package_id = |name: &str| {
        graph["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|pkg| pkg["name"] == name)
            .unwrap()["id"]
            .clone()
    };
    let mut altered = graph.clone();
    let kernel = altered["resolve"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["id"] == package_id("wasos-kernel"))
        .unwrap();
    kernel["deps"].as_array_mut().unwrap().push(json!({
        "name": "alias", "pkg": package_id("wasos-app")
    }));
    assert_eq!(
        forbidden_edges(&altered),
        vec![("wasos-kernel", "wasos-app")]
    );
}

#[test]
fn worker_feature() {
    for (features, ids) in [
        ("", &[][..]),
        ("alpha", &[1]),
        ("beta", &[2]),
        ("alpha,beta", &[1, 2]),
    ] {
        let providers: String = ids.iter().map(|id| format!("provider {id}\n")).collect();
        assert_eq!(
            boot(features),
            format!("WasOS: {} providers\n{providers}", ids.len())
        );
        let enabled = if features.is_empty() {
            "worker-local".to_owned()
        } else {
            format!("{features},worker-local")
        };
        assert_eq!(
            boot(&enabled),
            format!(
                "WasOS: {} providers\n{providers}provider 3\n",
                ids.len() + 1
            )
        );
    }
    if cfg!(feature = "worker-local") {
        assert_eq!(
            wasos_app::boot().unwrap().execute(b"invalid"),
            Err(wasos_protocol::WorkerError::InvalidModule)
        );
    }
}

#[test]
fn worker_unavailable() {
    let host = wasos_app::boot().unwrap();
    let empty = wasos_app::Host::default();
    let absent = if cfg!(any(feature = "worker-local", feature = "worker-process")) {
        &empty
    } else {
        &host
    };
    assert_eq!(
        absent.execute(b"invalid"),
        Err(wasos_protocol::WorkerError::Unavailable)
    );
}

#[test]
fn desktop_and_serve_extracted_without_cfg() {
    let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let desktop_path = src_dir.join("desktop/mod.rs");
    let loader_path = src_dir.join("desktop/loader.rs");
    let serve_path = src_dir.join("serve.rs");

    assert!(desktop_path.is_file(), "falta {}", desktop_path.display());
    let desktop = std::fs::read_to_string(&desktop_path).expect("leer desktop/mod.rs");
    assert!(
        desktop.contains("fn run_desktop_window"),
        "desktop/mod.rs debe definir run_desktop_window"
    );
    assert!(
        !desktop.contains("#[cfg(feature") && !desktop.contains("cfg!(feature"),
        "desktop/mod.rs no debe contener #[cfg(feature)] ni cfg!(feature)"
    );
    assert!(loader_path.is_file(), "falta {}", loader_path.display());
    let loader = std::fs::read_to_string(&loader_path).expect("leer desktop/loader.rs");
    assert!(
        !loader.contains("#[cfg(feature") && !loader.contains("cfg!(feature"),
        "desktop/loader.rs no debe contener #[cfg(feature)] ni cfg!(feature)"
    );

    assert!(serve_path.is_file(), "falta {}", serve_path.display());
    let serve = std::fs::read_to_string(&serve_path).expect("leer serve.rs");
    assert!(
        serve.contains("fn run_serve_dir"),
        "serve.rs debe definir run_serve_dir"
    );
    assert!(
        !serve.contains("#[cfg(feature") && !serve.contains("cfg!(feature"),
        "serve.rs no debe contener #[cfg(feature)] ni cfg!(feature)"
    );

    for name in ["lib.rs", "main.rs"] {
        let content = std::fs::read_to_string(src_dir.join(name)).expect("leer fuente");
        assert!(
            !content.contains("#[cfg(feature") && !content.contains("cfg!(feature"),
            "{name} no debe contener #[cfg(feature)] ni cfg!(feature)"
        );
    }

    assert!(
        !src_dir.join("wiring.rs").exists(),
        "wiring.rs debe haberse reemplazado por wiring/mod.rs"
    );
    let wiring =
        std::fs::read_to_string(src_dir.join("wiring/mod.rs")).expect("leer wiring/mod.rs");
    assert!(
        !wiring.contains("fn run_desktop_window"),
        "wiring/mod.rs no debe definir fn run_desktop_window"
    );
    assert!(
        !wiring.contains("fn run_serve_dir"),
        "wiring/mod.rs no debe definir fn run_serve_dir"
    );
}

#[test]
fn wiring_modules_per_provider() {
    let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(
        !src_dir.join("wiring.rs").exists(),
        "src/wiring.rs no debe existir tras dividir en src/wiring/"
    );

    let wiring_dir = src_dir.join("wiring");
    let mod_path = wiring_dir.join("mod.rs");
    assert!(mod_path.is_file(), "falta {}", mod_path.display());

    let mod_rs = std::fs::read_to_string(&mod_path).expect("leer wiring/mod.rs");
    assert!(
        !mod_rs.contains("Adapter"),
        "wiring/mod.rs no debe definir ni referenciar adaptadores *Adapter"
    );
    let mod_lines = mod_rs.lines().count();
    let provider_count = mod_rs.matches("host.install_").count();
    let max_lines = 140 + provider_count * 6;
    assert!(
        mod_lines <= max_lines,
        "wiring/mod.rs debe mantenerse compacto (<= {max_lines} líneas para {provider_count} registros), tiene {mod_lines}"
    );

    let providers = [
        "worker.rs",
        "shell.rs",
        "data.rs",
        "surface.rs",
        "input.rs",
        "fs.rs",
        "net.rs",
        "https.rs",
        "nav.rs",
        "cache.rs",
        "blocks.rs",
        "abi.rs",
        "display.rs",
        "gpu.rs",
    ];
    for file in providers {
        let path = wiring_dir.join(file);
        assert!(path.is_file(), "falta {}", path.display());
        if file != "worker.rs" {
            let content = std::fs::read_to_string(&path).expect("leer adaptador");
            assert!(
                !content.contains("#[cfg(feature") && !content.contains("cfg!(feature"),
                "src/wiring/{file} no debe contener #[cfg(feature)] ni cfg!(feature)"
            );
        }
    }

    for name in [
        "lib.rs",
        "main.rs",
        "desktop/mod.rs",
        "desktop/loader.rs",
        "serve.rs",
    ] {
        let content = std::fs::read_to_string(src_dir.join(name)).expect("leer fuente");
        assert!(
            !content.contains("#[cfg(feature") && !content.contains("cfg!(feature"),
            "{name} no debe contener #[cfg(feature)] ni cfg!(feature)"
        );
    }
}

fn contains_feature_cfg(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &src[i..];
        let after_open = if let Some(s) = rest.strip_prefix("#[cfg(") {
            Some(s)
        } else if let Some(s) = rest.strip_prefix("cfg!(") {
            Some(s)
        } else {
            None
        };
        if let Some(body) = after_open {
            let mut depth = 1usize;
            let mut end = body.len();
            for (idx, ch) in body.char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = idx;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if body[..end].contains("feature") {
                return true;
            }
            i += (rest.len() - body.len()) + end;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        i += ch.len_utf8();
    }
    false
}

#[test]
fn host_modules_split_without_cfg() {
    assert!(contains_feature_cfg("#[cfg(feature = \"gpu\")]"));
    assert!(contains_feature_cfg(
        "#[cfg(all(feature = \"a\", feature = \"b\"))]"
    ));
    assert!(contains_feature_cfg("cfg!(feature = \"blocks\")"));
    assert!(contains_feature_cfg("#[cfg(\n    feature = \"x\"\n)]"));
    assert!(!contains_feature_cfg("#[cfg(test)]"));
    assert!(!contains_feature_cfg("let cfg = 1;"));

    let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let lib_rs = std::fs::read_to_string(src_dir.join("lib.rs")).expect("leer lib.rs");
    let lib_lines = lib_rs.lines().count();
    assert!(
        lib_lines < 60,
        "src/lib.rs debe ser una fachada compacta (< 60 líneas), tiene {lib_lines}"
    );
    assert!(
        lib_rs.contains("mod host;"),
        "src/lib.rs debe declarar mod host;"
    );
    assert!(
        lib_rs.contains("mod wiring;"),
        "src/lib.rs debe declarar mod wiring;"
    );
    assert!(
        !lib_rs.contains("pub struct Host"),
        "src/lib.rs no debe definir pub struct Host"
    );
    assert!(
        !lib_rs.contains("pub(crate) trait "),
        "src/lib.rs no debe definir traits pub(crate)"
    );

    let host_dir = src_dir.join("host");
    let host_mod_path = host_dir.join("mod.rs");
    assert!(host_mod_path.is_file(), "falta {}", host_mod_path.display());
    let host_mod = std::fs::read_to_string(&host_mod_path).expect("leer host/mod.rs");
    assert!(
        host_mod.contains("pub struct Host"),
        "src/host/mod.rs debe definir pub struct Host"
    );
    assert!(
        host_mod.contains("impl Drop for Host"),
        "src/host/mod.rs debe implementar Drop for Host"
    );
    assert!(
        host_mod.contains("pub fn shutdown(&self)"),
        "src/host/mod.rs debe definir pub fn shutdown(&self)"
    );

    let expected = [
        "worker.rs",
        "shell.rs",
        "data.rs",
        "surface.rs",
        "input.rs",
        "fs.rs",
        "net.rs",
        "https.rs",
        "nav.rs",
        "cache.rs",
        "blocks.rs",
        "abi.rs",
        "display.rs",
        "gpu.rs",
        "browser.rs",
    ];
    for file in expected {
        let path = host_dir.join(file);
        assert!(path.is_file(), "falta {}", path.display());
    }

    for entry in std::fs::read_dir(&src_dir).expect("listar src/") {
        let path = entry.expect("entrada en src/").path();
        if path.is_file() && path.extension().is_some_and(|e| e == "rs") {
            let content = std::fs::read_to_string(&path).expect("leer fuente en src/");
            assert!(
                !contains_feature_cfg(&content),
                "{} no debe contener cfg de feature",
                path.display()
            );
        }
    }

    for entry in std::fs::read_dir(&host_dir).expect("listar src/host/") {
        let path = entry.expect("entrada en src/host/").path();
        if path.is_file() && path.extension().is_some_and(|e| e == "rs") {
            let content = std::fs::read_to_string(&path).expect("leer fuente en src/host/");
            assert!(
                !contains_feature_cfg(&content),
                "{} no debe contener cfg de feature",
                path.display()
            );
        }
    }
}
