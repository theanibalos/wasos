#![cfg(feature = "nav")]

use wasos_protocol::{AppRoute, Blake3Hash, VerifiedOrigin};

fn entry(host: &wasos_app::Host, sid: wasos_protocol::SessionId) -> wasos_protocol::HistoryEntry {
    host.host_navigate(
        sid,
        VerifiedOrigin::https("media.example", None).unwrap(),
        AppRoute::parse("/app.wasm").unwrap(),
    )
    .unwrap()
}

fn row(name: &str, url: &str, size: u64, index: &str) -> String {
    format!("{name}\t{url}\t{}\t{size}\t{index}\n", "ab".repeat(32))
}

fn manifest(rows: &str) -> Vec<u8> {
    format!("WASMAN01\t{}\tMedia\n{rows}", rows.lines().count()).into_bytes()
}

#[test]
fn manifest_parse_and_bind() {
    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let generation = wasos_protocol::NavGeneration(0);
    assert!(host.bind_manifest(sid, generation, None).unwrap().is_none());
    assert!(
        host.bind_manifest(sid, generation, Some(&manifest(&row("x", "/a", 1, "/i"))))
            .is_err()
    );
    let nav = entry(&host, sid);
    assert!(
        host.bind_manifest(sid, nav.generation, None)
            .unwrap()
            .is_none()
    );
    let bytes = manifest(
        &(row(
            "video",
            "https://media.example:443/video.bin",
            12,
            "/video.idx",
        ) + &row("poster", "/poster.png", 1, "/poster.idx")),
    );
    let parsed = host
        .bind_manifest(sid, nav.generation, Some(&bytes))
        .unwrap()
        .unwrap();
    assert_eq!(parsed.origin(), &nav.origin);
    assert_eq!(parsed.generation(), nav.generation);
    assert_eq!(parsed.title(), "Media");
    assert_eq!(parsed.resources().len(), 2);
    let video = &parsed.resources()[0];
    assert_eq!(video.name, "video");
    assert_eq!(video.url.path_and_query(), "/video.bin");
    assert_eq!(video.index_url.host(), "media.example");
    assert_eq!(video.root_blake3, Blake3Hash([0xab; 32]));
    assert_eq!(video.size, 12);
    assert_eq!(parsed.resources()[1].name, "poster");
    assert_eq!(host.nav_current(sid).unwrap().unwrap(), nav);

    // Repartir el espacio de las 16 KiB entre las 32 rutas.
    let mut full = format!("WASMAN01\t16\t{}\n", "á".repeat(128));
    for n in 0..16 {
        full.push_str(&row(&format!("{n:064}"), "/v", 1 << 32, "/i"));
    }
    let padding = 16 * 1024 - full.len();
    let mut paths = 0;
    let mut padded = String::new();
    for c in full.chars() {
        padded.push(c);
        if c == '/' {
            padded.push_str(&"a".repeat(padding / 32 + usize::from(paths < padding % 32)));
            paths += 1;
        }
    }
    assert_eq!(padded.len(), 16 * 1024);
    let bind = |data: &str| host.bind_manifest(sid, nav.generation, Some(data.as_bytes()));
    assert_eq!(bind(&padded).unwrap().unwrap().resources().len(), 16);
    assert_eq!(
        bind(&padded.replacen("/a", "/aa", 1)).unwrap_err(),
        wasos_protocol::ManifestError::LimitExceeded
    );

    let local = host
        .host_navigate(
            sid,
            VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap(),
            AppRoute::parse("/app.wasm").unwrap(),
        )
        .unwrap();
    let data = manifest(&row("x", "/v", 1, "http://localhost:8080/i"));
    let app = host
        .bind_manifest(sid, local.generation, Some(&data))
        .unwrap()
        .unwrap();
    assert!(app.resources()[0].url.is_plain_loopback());
    assert_eq!(app.resources()[0].url.port(), 8080);
    let wrong = manifest(&row("x", "https://localhost:8080/v", 1, "/i"));
    assert!(
        host.bind_manifest(sid, local.generation, Some(&wrong))
            .is_err()
    );
}

#[test]
fn malformed_manifest_and_origin_spoof() {
    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let sid = session.id();
    let nav = entry(&host, sid);
    let line = row("a", "/media.bin", 1, "/a.idx");
    let valid = manifest(&line);
    let reject =
        |data: &[u8]| assert!(host.bind_manifest(sid, nav.generation, Some(data)).is_err());
    for end in 0..valid.len() {
        reject(&valid[..end]);
    }
    reject(&[valid.as_slice(), b"x"].concat());
    reject(&[0xff]);
    reject(&vec![b'x'; 16 * 1024 + 1]);
    for title in ["", "a\u{202e}b", "a\0b", "a\tb", &"a".repeat(129)] {
        reject(format!("WASMAN01\t1\t{title}\n{line}").as_bytes());
    }
    for name in ["", "../x", "a\tb", &"x".repeat(65)] {
        reject(&manifest(&row(name, "/a", 1, "/i")));
    }
    reject(format!("WASMAN01\t2\tMedia\n{line}").as_bytes());
    reject(format!("WASMAN01\t1\tMedia\torigin=evil\n{line}").as_bytes());
    reject(&manifest(&line.replace("ab", "AB")));
    reject(&manifest(
        &line.replace("\t1\t", "\t18446744073709551616\t"),
    ));
    reject(&manifest(&line.repeat(2)));
    reject(&manifest(&line.replace("ab", "gg")));
    reject(&manifest(&format!("{line}permissions\tall\n")));
    let rows: String = (0..17)
        .map(|i| row(&format!("r{i}"), "/a", 1, "/i"))
        .collect();
    reject(&manifest(&rows));
    for size in [0, (1u64 << 32) + 1] {
        reject(&manifest(&row("x", "/a", size, "/i")));
    }
    for url in [
        "https://media.example.evil/x",
        "https://media.example:444/x",
        "https://user@media.example/x",
        "//evil.test/x",
        "http://localhost/x",
        "file:///tmp/x",
        "/x?token=secret",
        "/x#fragment",
        "/%252e%252e/x",
        "/../x",
        "/%2e%2e/x",
    ] {
        reject(&manifest(&row("x", url, 1, "/i")));
        reject(&manifest(&row("x", "/a", 1, url)));
    }
    assert_eq!(host.nav_current(sid).unwrap().unwrap().origin, nav.origin);
    host.nav_reload(sid).unwrap();
    reject(&valid);
    let file = host
        .host_navigate(
            sid,
            VerifiedOrigin::local("app.wasm").unwrap(),
            AppRoute::parse("/app.wasm").unwrap(),
        )
        .unwrap();
    assert!(
        host.bind_manifest(sid, file.generation, Some(&valid))
            .is_err()
    );
}
