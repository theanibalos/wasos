use wasos_protocol::{DownloadResult, HttpsError, HttpsLimits};

#[test]
fn https_types() {
    let def = HttpsLimits::default();
    assert_eq!(def.max_download_bytes, 1024 * 1024);
    assert_eq!(def.max_header_bytes, 16 * 1024);
    assert_eq!(def.timeout_ms, 5_000);

    let custom = HttpsLimits::new(4096, 2048, 1000).unwrap();
    assert_eq!(custom.max_download_bytes, 4096);
    assert_eq!(custom.max_header_bytes, 2048);
    assert_eq!(custom.timeout_ms, 1000);

    let res = DownloadResult {
        status: 200,
        content_type: Some("application/wasm".to_owned()),
        body: b"\0asm\x01\0\0\0".to_vec(),
    };
    assert_eq!(res.status, 200);
    assert_eq!(res.content_type.as_deref(), Some("application/wasm"));
    assert_eq!(res.body, b"\0asm\x01\0\0\0");
    assert_ne!(
        HttpsError::InvalidCertificate,
        HttpsError::IncompleteDownload
    );
}

#[test]
fn malformed_https() {
    assert_eq!(
        HttpsLimits::new(0, 1024, 1000),
        Err(HttpsError::InvalidLimits)
    );
    assert_eq!(
        HttpsLimits::new(1024, 0, 1000),
        Err(HttpsError::InvalidLimits)
    );
    assert_eq!(
        HttpsLimits::new(1024, 1024, 0),
        Err(HttpsError::InvalidLimits)
    );
    assert_eq!(HttpsLimits::new(0, 0, 0), Err(HttpsError::InvalidLimits));
}
