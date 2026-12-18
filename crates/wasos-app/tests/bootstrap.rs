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
            if from != "wasos-app" && (from == "wasos-protocol" || to != "wasos-protocol") {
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
