use super::red01::{public, read, req, setup};
use wasos_protocol::{FetchError, NetUrl, NetworkAction, WsError, WsUrl};
const X: &str = "https://x.example:443";
fn fetch(h: &wasos_app::Host, s: wasos_protocol::SessionId, name: &str) {
    let id = h.start_dynamic_fetch(s, req(name)).unwrap();
    read(h, s, id, name);
}

#[test]
fn netstat01_totals() {
    let h = setup();
    let s = public(&h);
    fetch(&h, s, "x.example");
    fetch(&h, s, "x.example");
    let row = &h.network_panel(s).unwrap().origins[X];
    assert_eq!(
        (row.requests, row.sent, row.received, row.rejected),
        (2, 0, 18, 0)
    );
    h.shutdown();
}
#[test]
fn netstat01_bound() {
    let h = setup();
    let s = public(&h);
    for n in 0..68 {
        fetch(&h, s, &format!("n{n}.example"))
    }
    let snapshot = h.network_panel(s).unwrap();
    assert_eq!(snapshot.origins.len(), 64);
    assert_eq!(snapshot.other.requests, 4);
    h.nav_reload(s).unwrap();
    assert!(h.network_panel(s).is_none());
    h.enable_public_network(s).unwrap();
    assert!(h.network_panel(s).unwrap().origins.is_empty());
    assert!(h.close_tab(h.active_tab_id().unwrap().unwrap()).unwrap());
    assert!(h.network_panel(s).is_none());
    h.shutdown();
}
#[test]
fn netui01_panel() {
    let h = setup();
    let s = public(&h);
    fetch(&h, s, "x.example");
    assert!(h.network_action(s, NetworkAction::Clear));
    let p = h.network_panel(s).unwrap();
    assert!(p.origins.is_empty());
    assert_eq!(p.bytes, 0);
    h.shutdown();
}
#[test]
fn netui01_private() {
    let h = setup();
    let s = public(&h);
    let neighbor = public(&h);
    let mut r = req("x.example");
    r.url = NetUrl::parse_https("https://x.example/private?token=secret").unwrap();
    let id = h.start_dynamic_fetch(s, r).unwrap();
    read(&h, s, id, "x.example");
    let p = h.network_panel(s).unwrap();
    assert_eq!(p.origins.keys().collect::<Vec<_>>(), [X]);
    assert!(!format!("{p:?}").contains("secret"));
    assert!(h.network_panel(neighbor).unwrap().origins.is_empty());
    assert!(!h.network_action(neighbor, NetworkAction::Block(X.into(), true)));
    h.shutdown();
}
#[test]
fn netblock01_toggle() {
    let h = setup();
    let s = public(&h);
    fetch(&h, s, "x.example");
    assert!(h.network_action(s, NetworkAction::Block(X.into(), true)));
    assert!(h.network_action(s, NetworkAction::Clear));
    assert_eq!(
        h.start_dynamic_fetch(s, req("X.EXAMPLE:443")),
        Err(FetchError::BlockedDestination)
    );
    let p = h.network_panel(s).unwrap();
    assert_eq!(p.origins[X].reason, Some("Bloqueo manual"));
    assert_eq!(p.origins[X].rejected, 1);
    assert!(h.network_action(s, NetworkAction::Block(X.into(), false)));
    fetch(&h, s, "x.example");
    h.shutdown();
}
#[test]
fn netblock01_active() {
    let h = setup();
    let s = public(&h);
    let b = public(&h);
    let id = h.start_dynamic_fetch(s, req("slow.example")).unwrap();
    let keep = h.start_dynamic_fetch(s, req("x.example")).unwrap();
    assert!(h.network_action(
        s,
        NetworkAction::Block("https://slow.example:443".into(), true)
    ));
    assert!(h.poll_dynamic_fetch(s, id, 1024).is_err());
    assert_eq!(
        h.start_dynamic_fetch(s, req("slow.example")),
        Err(FetchError::BlockedDestination)
    );
    let generation = h.nav_current(s).unwrap().unwrap().generation;
    assert!(matches!(
        h.open_authorized_url_media_reader(s, generation, "https://slow.example/v.mp4"),
        Err(wasos_protocol::MediaError::WrongOwner)
    ));
    assert!(matches!(
        h.https_download(
            s,
            "93.184.216.34:443".parse().unwrap(),
            &req("slow.example").url
        ),
        Err(wasos_protocol::HttpsError::Unavailable)
    ));
    read(&h, s, keep, "x.example");
    let other = h.start_dynamic_fetch(b, req("slow.example")).unwrap();
    assert!(h.cancel_dynamic_fetch(b, other).unwrap());
    h.set_net_ws_transport(std::sync::Arc::new(super::red01::WsProbe(0.into())))
        .unwrap();
    let url = WsUrl::parse("wss://93.184.216.34/socket").unwrap();
    let ws = h.open_dynamic_ws(s, url.clone()).unwrap();
    assert!(h.network_action(
        s,
        NetworkAction::Block("wss://93.184.216.34:443".into(), true)
    ));
    assert_ne!(h.close_dynamic_ws(s, ws), Ok(true));
    assert_eq!(h.open_dynamic_ws(s, url), Err(WsError::BlockedDestination));
    h.shutdown();
}
#[test]
fn netlimit01_notice() {
    let h = setup();
    let s = public(&h);
    assert!(h.network_action(s, NetworkAction::Threshold(Some(18))));
    fetch(&h, s, "x.example");
    assert!(!h.network_notice(s));
    fetch(&h, s, "x.example");
    assert!(h.network_notice(s));
    h.shutdown();
}
#[test]
fn netlimit01_repeat() {
    let h = setup();
    let s = public(&h);
    h.network_action(s, NetworkAction::Threshold(Some(1)));
    fetch(&h, s, "x.example");
    assert!(h.network_notice(s));
    for _ in 0..4 {
        fetch(&h, s, "x.example");
        assert!(!h.network_notice(s))
    }
    assert_eq!(h.network_panel(s).unwrap().bytes, 45);
    h.shutdown();
}
