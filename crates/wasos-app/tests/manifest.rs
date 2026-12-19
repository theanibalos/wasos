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
        "/../x",
        "/%2e%2e/x",
    ] {
        reject(&manifest(&row("x", url, 1, "/i")));
        reject(&manifest(&row("x", "/a", 1, url)));
    }
    assert_eq!(host.nav_current(sid).unwrap().unwrap().origin, nav.origin);
    host.nav_reload(sid).unwrap();
    reject(&valid);
}
