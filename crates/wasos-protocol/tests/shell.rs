use wasos_protocol::{
    MAX_UNTRUSTED_LABEL, Rect, ShellError, TabId, VerifiedOrigin, sanitize_untrusted_label,
};

#[test]
fn shell_types() {
    assert!(TabId(1) < TabId(2));
    assert_eq!(TabId(1), TabId(1));

    for ((host, port), expected) in [
        (("example.com", None), "https://example.com"),
        (("example.com", Some(443)), "https://example.com"),
        (("example.com", Some(8443)), "https://example.com:8443"),
        (("sub-1.example.org", None), "https://sub-1.example.org"),
        (("127.0.0.1", Some(8080)), "https://127.0.0.1:8080"),
    ] {
        let origin = VerifiedOrigin::https(host, port).unwrap();
        assert_eq!(origin.as_str(), expected);
        assert!(!origin.is_local());
    }

    for (label, expected) in [
        ("answer.wasm", "local:answer.wasm"),
        ("tool_1-v2.wasm", "local:tool_1-v2.wasm"),
    ] {
        let origin = VerifiedOrigin::local(label).unwrap();
        assert_eq!(origin.as_str(), expected);
        assert!(origin.is_local());
    }

    let window = Rect::new(0, 0, 800, 600).unwrap();
    let chrome = Rect::new(0, 0, 800, 48).unwrap();
    let content = Rect::new(0, 48, 800, 552).unwrap();
    assert!(window.contains(chrome));
    assert!(window.contains(content));
    assert!(!chrome.intersects(content));
    assert_eq!(chrome.bottom(), content.y);
    assert_eq!(content.right(), 800);
    assert_eq!(content.bottom(), 600);

    assert_eq!(sanitize_untrusted_label("  Hola   WasOS  "), "Hola WasOS");
    assert_eq!(sanitize_untrusted_label("Gráfico café ñ"), "Gráfico café ñ");
}

#[test]
fn spoofed_origin() {
    let label_64 = "a".repeat(64);
    let host_254 = format!(
        "{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(62)
    );
    assert_eq!(host_254.len(), 254);

    for bad_host in [
        "",
        "Example.com",
        ".example.com",
        "example.com.",
        "a..b",
        "-a.com",
        "a-.com",
        "bank.com/login",
        "bank.com@evil.com",
        "bank.com?x=1",
        "bank.com#frag",
        "bank.com:443",
        "bank.com ",
        "bank.com\n",
        "bank\u{202E}com",
        "b\u{0430}nk.com",
        label_64.as_str(),
        host_254.as_str(),
    ] {
        assert_eq!(
            VerifiedOrigin::https(bad_host, None),
            Err(ShellError::InvalidOrigin),
            "host aceptado: {bad_host:?}"
        );
    }
    assert_eq!(
        VerifiedOrigin::https("example.com", Some(0)),
        Err(ShellError::InvalidOrigin)
    );

    let local_65 = "a".repeat(65);
    for bad_local in [
        "",
        "../secret.wasm",
        "/etc/passwd",
        "dir/app.wasm",
        "dir\\app.wasm",
        ".hidden",
        "https://bank.com",
        "a b.wasm",
        "app\n.wasm",
        "app\u{202E}.wasm",
        local_65.as_str(),
    ] {
        assert_eq!(
            VerifiedOrigin::local(bad_local),
            Err(ShellError::InvalidOrigin),
            "etiqueta local aceptada: {bad_local:?}"
        );
    }

    for (x, y, w, h) in [
        (0, 0, 0, 10),
        (0, 0, 10, 0),
        (u32::MAX, 0, 1, 10),
        (0, u32::MAX, 10, 1),
    ] {
        assert_eq!(Rect::new(x, y, w, h), None);
    }

    let chrome = Rect::new(0, 0, 800, 48).unwrap();
    let overlapping = Rect::new(10, 47, 50, 50).unwrap();
    assert!(chrome.intersects(overlapping));

    let dirty =
        " \x1b[31mBa\nnk\r\0\u{202E}\u{2066}o\u{2067}k\u{2068}!\u{2069}\u{200F}\u{FEFF}\u{061C}  ";
    assert_eq!(sanitize_untrusted_label(dirty), "[31mBa nk ok!");

    let long_utf8 = "é".repeat(4096);
    let sanitized = sanitize_untrusted_label(&long_utf8);
    assert_eq!(sanitized.chars().count(), MAX_UNTRUSTED_LABEL);
    assert_eq!(sanitized, "é".repeat(MAX_UNTRUSTED_LABEL));
}
