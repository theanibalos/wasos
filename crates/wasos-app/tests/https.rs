use wasos_protocol::HttpsError;

#[cfg(feature = "https")]
fn boot_output(features: &str) -> String {
    let output = std::process::Command::new(env!("CARGO"))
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
fn https_feature() {
    #[cfg(not(feature = "https"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&11));
        assert_eq!(host.https_stats(), Err(HttpsError::Unavailable));
        assert_eq!(
            host.add_https_trusted_ca(vec![1]),
            Err(HttpsError::Unavailable)
        );
    }

    #[cfg(feature = "https")]
    {
        use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
        use wasos_protocol::NetUrl;

        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("https", "WasOS: 1 providers\nprovider 11\n"),
            (
                "alpha,https",
                "WasOS: 2 providers\nprovider 1\nprovider 11\n",
            ),
            (
                "beta,https",
                "WasOS: 2 providers\nprovider 2\nprovider 11\n",
            ),
            (
                "alpha,beta,https",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 11\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface",
            feature = "input",
            feature = "fs",
            feature = "net"
        )) {
            assert_eq!(
                boot_output(
                    "alpha,beta,worker-process,shell,data-plane,surface,input,fs,net,https"
                ),
                "WasOS: 10 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\nprovider 11\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.https_stats(), Err(HttpsError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&11));
        assert!(host.install_https().is_err());

        let pki = TestPki::generate("app.example");
        let server = TestTlsServer::start(
            &pki,
            vec![TestHttpResponse::Ok {
                content_type: "application/wasm".to_owned(),
                body: b"\0asm-tls-feature".to_vec(),
            }],
        );
        host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();

        let s1 = host.open_session().unwrap();
        let s1_id = s1.id();
        let url = NetUrl::parse_https(&format!(
            "https://app.example:{}/mod.wasm",
            server.addr().port()
        ))
        .unwrap();
        let dl = host.https_download(s1_id, server.addr(), &url).unwrap();
        assert_eq!(dl.body, b"\0asm-tls-feature");
        assert_eq!(
            host.https_stats(),
            Ok(wasos_app::HttpsStats {
                trusted_cas: 1,
                total_ok: 1,
                total_rejected: 0,
            })
        );

        drop(s1);
        assert_eq!(
            host.https_stats(),
            Ok(wasos_app::HttpsStats {
                trusted_cas: 1,
                total_ok: 0,
                total_rejected: 0,
            })
        );
        assert_eq!(
            host.https_download(s1_id, server.addr(), &url),
            Err(HttpsError::Unavailable)
        );
    }
}

#[cfg(all(feature = "https", feature = "worker-process"))]
#[test]
fn direct_wasm_url() {
    use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
    use wasos_protocol::NetUrl;

    let wasm_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("answer.wasm");
    let wasm_bytes = std::fs::read(&wasm_path).unwrap();

    let pki = TestPki::generate("apps.example");
    let server = TestTlsServer::start(
        &pki,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: wasm_bytes.clone(),
        }],
    );

    let host = wasos_app::boot().unwrap();
    let ids = host.provider_ids();
    assert!(ids.contains(&4) && ids.contains(&11));
    host.add_https_trusted_ca(pki.ca_der.clone()).unwrap();

    let s = host.open_session().unwrap();
    let url = NetUrl::parse_https(&format!(
        "https://apps.example:{}/answer.wasm",
        server.addr().port()
    ))
    .unwrap();
    let downloaded = host.https_download(s.id(), server.addr(), &url).unwrap();
    assert_eq!(downloaded.status, 200);
    assert_eq!(downloaded.body, wasm_bytes);

    let value = host.execute(&downloaded.body).unwrap();
    assert_eq!(value, 42);

    drop(s);
    assert_eq!(
        host.https_stats(),
        Ok(wasos_app::HttpsStats {
            trusted_cas: 1,
            total_ok: 0,
            total_rejected: 0,
        })
    );
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(all(feature = "https", feature = "worker-process"))]
#[test]
fn invalid_download() {
    use wasos_https::test_support::{TestHttpResponse, TestPki, TestTlsServer};
    use wasos_protocol::NetUrl;

    let wasm_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("answer.wasm");
    let wasm_bytes = std::fs::read(&wasm_path).unwrap();

    let pki_trusted = TestPki::generate("apps.example");
    let pki_untrusted = TestPki::generate("apps.example");
    let pki_wrong = TestPki::generate("evil.example");

    let host = wasos_app::boot().unwrap();
    host.add_https_trusted_ca(pki_trusted.ca_der.clone())
        .unwrap();
    host.add_https_trusted_ca(pki_wrong.ca_der.clone()).unwrap();

    let s = host.open_session().unwrap();
    let wasm_executions = std::sync::atomic::AtomicUsize::new(0);
    let download_and_run = |addr, url: &NetUrl| -> Result<i32, HttpsError> {
        let dl = host.https_download(s.id(), addr, url)?;
        wasm_executions.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(host.execute(&dl.body).expect("ejecutar módulo sano"))
    };

    // 1. Certificado firmado por CA no confiable.
    let srv_untrusted = TestTlsServer::start(
        &pki_untrusted,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: wasm_bytes.clone(),
        }],
    );
    let url_untrusted = NetUrl::parse_https(&format!(
        "https://apps.example:{}/bad-ca.wasm",
        srv_untrusted.addr().port()
    ))
    .unwrap();
    assert_eq!(
        download_and_run(srv_untrusted.addr(), &url_untrusted),
        Err(HttpsError::InvalidCertificate)
    );
    assert_eq!(
        wasm_executions.load(std::sync::atomic::Ordering::Relaxed),
        0
    );

    // 2. Certificado con SAN/SNI distinto al destino solicitado.
    let srv_wrong = TestTlsServer::start(
        &pki_wrong,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: wasm_bytes.clone(),
        }],
    );
    let url_wrong = NetUrl::parse_https(&format!(
        "https://apps.example:{}/wrong-san.wasm",
        srv_wrong.addr().port()
    ))
    .unwrap();
    assert_eq!(
        download_and_run(srv_wrong.addr(), &url_wrong),
        Err(HttpsError::InvalidCertificate)
    );
    assert_eq!(
        wasm_executions.load(std::sync::atomic::Ordering::Relaxed),
        0
    );

    // 3. Respuesta que declara tamaño por encima del presupuesto por defecto (1 MiB).
    let srv_oversized = TestTlsServer::start(
        &pki_trusted,
        vec![TestHttpResponse::OversizedDeclared {
            declared_len: 2 * 1024 * 1024,
        }],
    );
    let url_oversized = NetUrl::parse_https(&format!(
        "https://apps.example:{}/huge.wasm",
        srv_oversized.addr().port()
    ))
    .unwrap();
    assert_eq!(
        download_and_run(srv_oversized.addr(), &url_oversized),
        Err(HttpsError::TooLarge)
    );
    assert_eq!(
        wasm_executions.load(std::sync::atomic::Ordering::Relaxed),
        0
    );

    // 4. Descarga truncada con fin de flujo prematuro antes de completar Content-Length.
    let srv_truncated = TestTlsServer::start(
        &pki_trusted,
        vec![TestHttpResponse::Truncated {
            declared_len: 512,
            partial_body: wasm_bytes[..16.min(wasm_bytes.len())].to_vec(),
        }],
    );
    let url_truncated = NetUrl::parse_https(&format!(
        "https://apps.example:{}/partial.wasm",
        srv_truncated.addr().port()
    ))
    .unwrap();
    assert_eq!(
        download_and_run(srv_truncated.addr(), &url_truncated),
        Err(HttpsError::IncompleteDownload)
    );
    assert_eq!(
        wasm_executions.load(std::sync::atomic::Ordering::Relaxed),
        0
    );

    // 5. Tras los rechazos, una descarga TLS válida sí se ejecuta en worker aislado y devuelve 42.
    let srv_ok = TestTlsServer::start(
        &pki_trusted,
        vec![TestHttpResponse::Ok {
            content_type: "application/wasm".to_owned(),
            body: wasm_bytes,
        }],
    );
    let url_ok = NetUrl::parse_https(&format!(
        "https://apps.example:{}/answer.wasm",
        srv_ok.addr().port()
    ))
    .unwrap();
    assert_eq!(download_and_run(srv_ok.addr(), &url_ok), Ok(42));
    assert_eq!(
        wasm_executions.load(std::sync::atomic::Ordering::Relaxed),
        1
    );

    drop(s);
    assert_eq!(
        host.https_stats(),
        Ok(wasos_app::HttpsStats {
            trusted_cas: 2,
            total_ok: 0,
            total_rejected: 0,
        })
    );
    assert_eq!(host.active_sessions(), 0);
}
