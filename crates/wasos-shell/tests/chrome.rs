use wasos_protocol::{Rect, SessionId, ShellError, VerifiedOrigin};
use wasos_shell::{DEFAULT_CHROME_HEIGHT, Layout, MIN_CHROME_HEIGHT, Shell};

#[test]
fn chrome_layout() {
    let layout = Layout::new(800, 600, DEFAULT_CHROME_HEIGHT).unwrap();
    assert_eq!(layout.window(), Rect::new(0, 0, 800, 600).unwrap());
    assert_eq!(layout.chrome(), Rect::new(0, 0, 800, 48).unwrap());
    assert_eq!(layout.content(), Rect::new(0, 48, 800, 552).unwrap());
    assert!(!layout.chrome().intersects(layout.content()));
    assert!(layout.window().contains(layout.chrome()));
    assert!(layout.window().contains(layout.content()));

    let mut shell = Shell::new(layout);
    let empty = shell.indicator();
    assert_eq!(empty.active_tab, None);
    assert_eq!(empty.origin, None);
    assert!(empty.untrusted_title.is_empty());
    assert_eq!(empty.bounds, layout.chrome());

    let o1 = VerifiedOrigin::https("example.com", None).unwrap();
    let o2 = VerifiedOrigin::local("answer.wasm").unwrap();
    let t1 = shell.open_tab(SessionId(1), o1.clone()).unwrap();
    let t2 = shell.open_tab(SessionId(2), o2.clone()).unwrap();

    let ind = shell.indicator();
    assert_eq!(ind.active_tab, Some(t2));
    assert_eq!(ind.origin.as_ref(), Some(&o2));
    assert_eq!(
        shell.request_surface(t2, layout.content()),
        Ok(layout.content())
    );
    let sub = Rect::new(16, 64, 400, 300).unwrap();
    assert_eq!(shell.request_surface(t2, sub), Ok(sub));

    shell.set_untrusted_title(t2, "  Mi App  ").unwrap();
    let ind = shell.indicator();
    assert_eq!(ind.untrusted_title, "Mi App");
    assert_eq!(ind.origin.as_ref(), Some(&o2));

    shell.activate_tab(t1).unwrap();
    let ind = shell.indicator();
    assert_eq!(ind.active_tab, Some(t1));
    assert_eq!(ind.origin.as_ref(), Some(&o1));
    assert_eq!(ind.untrusted_title, "");

    let resized = shell.resize(1024, 768, 56).unwrap();
    assert_eq!(resized.chrome(), Rect::new(0, 0, 1024, 56).unwrap());
    assert_eq!(resized.content(), Rect::new(0, 56, 1024, 712).unwrap());
    assert!(!resized.chrome().intersects(resized.content()));
    assert_eq!(shell.indicator().bounds, resized.chrome());
}

#[test]
fn chrome_overlap() {
    for (w, h, ch) in [
        (800, 600, 0),
        (800, 600, MIN_CHROME_HEIGHT - 1),
        (0, 600, DEFAULT_CHROME_HEIGHT),
        (800, 0, DEFAULT_CHROME_HEIGHT),
        (800, 48, 48),
        (800, 30, 48),
    ] {
        assert_eq!(
            Layout::new(w, h, ch),
            Err(ShellError::InvalidGeometry),
            "layout inválido aceptado: {w}x{h} chrome={ch}"
        );
    }

    let layout = Layout::new(800, 600, DEFAULT_CHROME_HEIGHT).unwrap();
    let mut shell = Shell::new(layout);
    assert_eq!(shell.resize(800, 48, 48), Err(ShellError::InvalidGeometry));
    assert_eq!(shell.layout(), layout);

    let o1 = VerifiedOrigin::local("app.wasm").unwrap();
    let o2 = VerifiedOrigin::https("bank.com", None).unwrap();
    let t1 = shell.open_tab(SessionId(1), o1.clone()).unwrap();
    let t2 = shell.open_tab(SessionId(2), o2).unwrap();
    shell.activate_tab(t1).unwrap();

    for overlapping in [
        Rect::new(0, 0, 800, 600).unwrap(),
        Rect::new(10, 10, 200, 20).unwrap(),
        Rect::new(0, 47, 800, 100).unwrap(),
        Rect::new(0, 0, 1, 1).unwrap(),
    ] {
        assert_eq!(
            shell.request_surface(t1, overlapping),
            Err(ShellError::ChromeOverlap),
            "solapamiento no rechazado: {overlapping:?}"
        );
    }

    for outside in [
        Rect::new(750, 48, 100, 100).unwrap(),
        Rect::new(0, 550, 100, 100).unwrap(),
    ] {
        assert_eq!(
            shell.request_surface(t1, outside),
            Err(ShellError::InvalidGeometry),
            "superficie fuera de ventana aceptada: {outside:?}"
        );
    }

    shell
        .set_untrusted_title(t1, "https://bank.com\n\u{202E}local:evil")
        .unwrap();
    let ind = shell.indicator();
    assert_eq!(ind.origin.as_ref(), Some(&o1));
    assert_eq!(ind.untrusted_title, "https://bank.com local:evil");
    assert!(!ind.untrusted_title.contains('\n'));
    assert!(!ind.untrusted_title.contains('\u{202E}'));

    shell.set_untrusted_title(t2, "https://bank.com").unwrap();
    assert_eq!(shell.indicator().active_tab, Some(t1));
    assert_eq!(shell.indicator().origin.as_ref(), Some(&o1));
    assert_eq!(
        shell.request_surface(t2, layout.content()),
        Err(ShellError::InvalidGeometry)
    );

    assert_eq!(shell.close_tab(t2), Some(SessionId(2)));
    assert_eq!(
        shell.set_untrusted_title(t2, "spoof"),
        Err(ShellError::TabClosed)
    );
    assert_eq!(
        shell.request_surface(t2, layout.content()),
        Err(ShellError::TabClosed)
    );
}
