use wasos_protocol::BlockError;

#[cfg(feature = "blocks")]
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
fn blocks_feature() {
    #[cfg(not(feature = "blocks"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&14));
        assert_eq!(host.blocks_stats(), Err(BlockError::Unavailable));
        let s = host.open_session().unwrap();
        assert_eq!(
            host.blocks_session_bytes(s.id()),
            Err(BlockError::Unavailable)
        );
    }

    #[cfg(feature = "blocks")]
    {
        use wasos_blocks::SimRangeServer;
        use wasos_protocol::{ByteRange, NetUrl, sha256};

        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("blocks", "WasOS: 1 providers\nprovider 14\n"),
            (
                "alpha,blocks",
                "WasOS: 2 providers\nprovider 1\nprovider 14\n",
            ),
            (
                "beta,blocks",
                "WasOS: 2 providers\nprovider 2\nprovider 14\n",
            ),
            (
                "alpha,beta,blocks",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 14\n",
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
            feature = "net",
            feature = "https",
            feature = "nav",
            feature = "cache"
        )) {
            assert_eq!(
                boot_output(
                    "alpha,beta,worker-process,shell,data-plane,surface,input,fs,net,https,nav,cache,blocks"
                ),
                "WasOS: 13 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\nprovider 11\nprovider 12\nprovider 13\nprovider 14\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.blocks_stats(), Err(BlockError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&14));
        assert!(host.install_blocks().is_err());

        let data: Vec<u8> = (0..128u8).collect();
        let server = SimRangeServer::new(data.clone());
        let url = NetUrl::parse_https("https://data.example/blob.bin").unwrap();
        let r = ByteRange::new(0, 63).unwrap();
        let hash = sha256(&data[0..=63]);

        let s1 = host.open_session().unwrap();
        let s1_id = s1.id();
        assert_eq!(
            host.read_block(s1_id, &url, r, hash, &server),
            Ok(data[0..=63].to_vec())
        );
        assert_eq!(
            host.blocks_stats(),
            Ok(wasos_app::BlocksStats { total_bytes: 64 })
        );
        assert_eq!(host.blocks_session_bytes(s1_id), Ok(64));

        drop(s1);
        assert_eq!(
            host.blocks_stats(),
            Ok(wasos_app::BlocksStats { total_bytes: 0 })
        );
        assert_eq!(
            host.read_block(s1_id, &url, r, hash, &server),
            Err(BlockError::Unavailable)
        );
    }
}

#[cfg(feature = "blocks")]
#[test]
fn partial_dataset() {
    use wasos_blocks::SimRangeServer;
    use wasos_protocol::{ByteRange, NetUrl, sha256};

    let dataset: Vec<u8> = (0..262_144u32)
        .map(|i| ((i.wrapping_mul(17) ^ (i >> 3)) & 0xFF) as u8)
        .collect();
    let header = ByteRange::new(0, 1023).unwrap();
    let index = ByteRange::new(32_768, 33_791).unwrap();
    let footer = ByteRange::new(261_120, 262_143).unwrap();

    let server = SimRangeServer::new(dataset.clone());
    let host = wasos_app::boot().unwrap();
    let s1 = host.open_session().unwrap();
    let url = NetUrl::parse_https("https://datasets.example/corpus.bin").unwrap();

    let got_header = host
        .read_block(s1.id(), &url, header, sha256(&dataset[0..=1023]), &server)
        .unwrap();
    let got_index = host
        .read_block(
            s1.id(),
            &url,
            index,
            sha256(&dataset[32_768..=33_791]),
            &server,
        )
        .unwrap();
    let got_footer = host
        .read_block(
            s1.id(),
            &url,
            footer,
            sha256(&dataset[261_120..=262_143]),
            &server,
        )
        .unwrap();

    assert_eq!(got_header, &dataset[0..=1023]);
    assert_eq!(got_index, &dataset[32_768..=33_791]);
    assert_eq!(got_footer, &dataset[261_120..=262_143]);

    // Registra únicamente los 3 rangos consultados (3072 B de 256 KiB; >253 KiB jamás descargados).
    assert_eq!(server.requests(), vec![header, index, footer]);
    assert_eq!(server.served_bytes(), 3072);
    assert_eq!(
        host.blocks_stats(),
        Ok(wasos_app::BlocksStats { total_bytes: 3072 })
    );

    drop(s1);
    assert_eq!(
        host.blocks_stats(),
        Ok(wasos_app::BlocksStats { total_bytes: 0 })
    );
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(feature = "blocks")]
#[test]
fn invalid_range() {
    use wasos_blocks::SimRangeServer;
    use wasos_protocol::{BlockLimits, ByteRange, NetUrl, RangeResponse, sha256};

    let host = wasos_app::boot().unwrap();
    assert!(host.remove_blocks());
    host.install_blocks_with_limits(BlockLimits::new(128, 256, 512).unwrap())
        .unwrap();

    let dataset = vec![0x5Au8; 4096];
    let r = ByteRange::new(128, 255).unwrap();
    let expected_hash = sha256(&dataset[128..=255]);
    let server = SimRangeServer::new(dataset.clone());
    let url = NetUrl::parse_https("https://datasets.example/corpus.bin").unwrap();

    let s_bad = host.open_session().unwrap();
    let s_good = host.open_session().unwrap();
    let bad_id = s_bad.id();
    let good_id = s_good.id();

    // 1. Respuesta HTTP 200 en vez de 206 Partial Content.
    server.set_next_override(RangeResponse {
        status: 200,
        content_range: "bytes 128-255/4096".to_owned(),
        body: vec![0x5A; 128],
    });
    assert_eq!(
        host.read_block(bad_id, &url, r, expected_hash, &server),
        Err(BlockError::InvalidContentRange)
    );

    // 2. Content-Range que no coincide con el rango solicitado.
    server.set_next_override(RangeResponse {
        status: 206,
        content_range: "bytes 129-256/4096".to_owned(),
        body: vec![0x5A; 128],
    });
    assert_eq!(
        host.read_block(bad_id, &url, r, expected_hash, &server),
        Err(BlockError::InvalidContentRange)
    );

    // 3. Longitud de cuerpo menor o mayor a la esperada.
    server.set_next_override(RangeResponse {
        status: 206,
        content_range: "bytes 128-255/4096".to_owned(),
        body: vec![0x5A; 64],
    });
    assert_eq!(
        host.read_block(bad_id, &url, r, expected_hash, &server),
        Err(BlockError::SizeMismatch)
    );
    server.set_next_override(RangeResponse {
        status: 206,
        content_range: "bytes 128-255/4096".to_owned(),
        body: vec![0x5A; 129],
    });
    assert_eq!(
        host.read_block(bad_id, &url, r, expected_hash, &server),
        Err(BlockError::SizeMismatch)
    );

    // 4. Hash SHA-256 adulterado rechazado antes de entregar datos.
    let mut bad_body = vec![0x5A; 128];
    bad_body[0] = 0x11;
    server.set_next_override(RangeResponse {
        status: 206,
        content_range: "bytes 128-255/4096".to_owned(),
        body: bad_body,
    });
    assert_eq!(
        host.read_block(bad_id, &url, r, expected_hash, &server),
        Err(BlockError::HashMismatch)
    );

    // 5. Bloque por encima de max_block_bytes rechazado antes de tocar transporte.
    let reqs_before = server.requests().len();
    let too_big = ByteRange::new(0, 255).unwrap();
    assert_eq!(
        host.read_block(bad_id, &url, too_big, expected_hash, &server),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(server.requests().len(), reqs_before);

    // 6. Cierre de sesión rechaza lecturas posteriores antes de tocar transporte.
    drop(s_bad);
    assert_eq!(
        host.read_block(bad_id, &url, r, expected_hash, &server),
        Err(BlockError::Unavailable)
    );
    assert_eq!(server.requests().len(), reqs_before);
    assert_eq!(
        host.blocks_stats(),
        Ok(wasos_app::BlocksStats { total_bytes: 0 })
    );

    // Control sano posterior en s_good funciona limpiamente.
    let valid_range = ByteRange::new(0, 63).unwrap();
    let valid_hash = sha256(&dataset[0..=63]);
    assert_eq!(
        host.read_block(good_id, &url, valid_range, valid_hash, &server),
        Ok(dataset[0..=63].to_vec())
    );
    assert_eq!(
        host.blocks_stats(),
        Ok(wasos_app::BlocksStats { total_bytes: 64 })
    );

    drop(s_good);
    assert_eq!(
        host.blocks_stats(),
        Ok(wasos_app::BlocksStats { total_bytes: 0 })
    );
    assert_eq!(host.active_sessions(), 0);
}
