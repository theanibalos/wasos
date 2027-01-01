use super::stream_tests::*;
use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};
use wasos_app::Host;
use wasos_protocol::*;

const ROOT: &str = "https://lists.example/main.m3u8";
const VOD: &str =
    "#EXTM3U\n#EXTINF:2,\nhttps://video.example/a.mp4\n#EXTINF:2,\nb.mp4\n#EXT-X-ENDLIST";
struct Server {
    root: Vec<u8>,
    clip: Vec<u8>,
    calls: Mutex<Vec<String>>,
}
impl FetchDnsResolver for Server {
    fn resolve(&self, _: &str) -> Result<Vec<IpAddr>, FetchError> {
        Ok(vec!["93.184.216.34".parse().unwrap()])
    }
}
impl FetchTransport for Server {
    fn send_fetch(
        &self,
        _: SocketAddr,
        r: &FetchRequest,
        _: FetchLimits,
        _: &AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        let mut calls = self.calls.lock().unwrap();
        let path = r.url.path_and_query();
        calls.push(format!("{}{path}", r.url.host()));
        let body = match path {
            "/main.m3u8" if self.root == b"live" => {
                let n = calls.iter().filter(|v| v.ends_with(".m3u8")).count();
                format!("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:{n}\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\n/{n}.mp4").into_bytes()
            }
            "/main.m3u8" => self.root.clone(),
            "/second.m3u8" => b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nthird.m3u8".to_vec(),
            "/child.m3u8" => VOD.as_bytes().to_vec(),
            "/init.mp4" | "/clip.m4s" => {
                let pos = self.clip.windows(4).position(|w| w == b"moof").unwrap() - 4;
                if path == "/init.mp4" {
                    self.clip[..pos].to_vec()
                } else {
                    self.clip[pos..].to_vec()
                }
            }
            "/bad.mp4" => b"0000ftypinvalid".to_vec(),
            _ => self.clip.clone(),
        };
        Ok((200, None, body))
    }
}
fn tab(h: &Host) -> SessionId {
    let o = VerifiedOrigin::https("player.example", None).unwrap();
    let s = h.tab_session(h.open_tab(o.clone()).unwrap()).unwrap();
    h.host_navigate(s, o, AppRoute::parse("/").unwrap())
        .unwrap();
    h.enable_public_network(s).unwrap();
    s
}
fn start(root: &str, clip: Vec<u8>) -> (Host, Arc<Server>, SessionId, AbiInstanceId) {
    let h = host_with_helper();
    let srv = Arc::new(Server {
        root: root.as_bytes().to_vec(),
        clip,
        calls: Mutex::default(),
    });
    h.set_net_fetch_dns_resolver(srv.clone()).unwrap();
    h.set_net_fetch_transport(srv.clone()).unwrap();
    let s = tab(&h);
    let id = h.spawn_abi_app(s, &opener_url(ROOT, true), 64, 64).unwrap();
    (h, srv, s, id)
}
fn run(
    h: &Host,
    s: SessionId,
    id: AbiInstanceId,
    slot: u64,
    done: impl Fn(&wasos_app::MediaPlaybackSnapshot) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(10);
    for t in 0.. {
        h.step_abi_app(s, id, 16, 16 * t, vec![]).unwrap();
        let info = h.media_playback_info(s, slot).unwrap();
        if done(&info) {
            return;
        }
        assert!(
            Instant::now() < end && info.state != MediaStreamState::Failed,
            "{info:?}"
        );
        std::thread::sleep(Duration::from_millis(3));
    }
}
fn rejected(list: &str, expected: usize) {
    let (h, srv, s, id) = start(list, vec![]);
    run(&h, s, id, 1, |i| i.state == MediaStreamState::Failed);
    assert_eq!(srv.calls.lock().unwrap().len(), expected);
    assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
}
#[test]
fn stream01_remote() {
    stream_real_mp4_seek_and_revoke();
    let h = wasos_app::boot().unwrap();
    let s = tab(&h);
    let id = h
        .spawn_abi_app(s, &opener_url("https://video.example/a.mp4", true), 64, 64)
        .unwrap();
    assert_eq!(h.media_playback_stats().active_playbacks, 1);
    h.set_session_airgap(s, true);
    assert_eq!(h.media_playback_stats().active_playbacks, 0);
    let _ = id;
}
#[test]
fn stream01_stop() {
    stream_stale_reply_rejected()
}
#[test]
fn stream02_parse() {
    let (h, srv, s, id) = start(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2,\nclip.m4s\n#EXT-X-ENDLIST",
        sample_mp4(),
    );
    run(&h, s, id, 1, |i| i.frames_presented > 0);
    assert_eq!(
        *srv.calls.lock().unwrap(),
        [
            "lists.example/main.m3u8",
            "lists.example/init.mp4",
            "lists.example/clip.m4s"
        ]
    );
}
#[test]
fn stream02_limits() {
    rejected("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nmain.m3u8", 1);
    rejected(
        &format!(
            "#EXTM3U\n{}#EXT-X-ENDLIST",
            "#EXTINF:1,\nx.mp4\n".repeat(33)
        ),
        1,
    );
    rejected(&"x".repeat(32769), 1);
    rejected("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nsecond.m3u8", 2);
}
#[test]
fn stream03_segments() {
    let (h, srv, s, id) = start(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhttps://cdn.example/child.m3u8",
        sample_mp4(),
    );
    run(&h, s, id, 1, |i| i.state == MediaStreamState::Ended);
    assert_eq!(
        *srv.calls.lock().unwrap(),
        [
            "lists.example/main.m3u8",
            "cdn.example/child.m3u8",
            "video.example/a.mp4",
            "cdn.example/b.mp4"
        ]
    );
}
#[test]
fn stream03_private() {
    for uri in [
        "https://10.0.0.1/a.mp4",
        "https://[::1]/a.mp4",
        "http://127.0.0.1/a.mp4",
        "file:///tmp/a.mp4",
        "a.ts",
    ] {
        rejected(
            &format!("#EXTM3U\n#EXTINF:1,\na.mp4\n#EXTINF:1,\n{uri}\n#EXT-X-ENDLIST"),
            1,
        );
    }
    rejected(
        "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"secret\"\n#EXTINF:1,\na.mp4\n#EXT-X-ENDLIST",
        1,
    );
}
#[test]
fn stream04_vod() {
    let (h, _, s, id) = start(VOD, sample_mp4());
    run(&h, s, id, 1, |i| i.state == MediaStreamState::Ended);
    assert!(h.media_playback_info(s, 1).unwrap().frames_presented > 60);
}
#[test]
fn stream04_corrupt() {
    let (h, _, s, id) = start("#EXTM3U\n#EXTINF:1,\nbad.mp4\n#EXT-X-ENDLIST", sample_mp4());
    let b = tab(&h);
    let other = h
        .spawn_abi_app(
            b,
            &opener_url("https://cdn.example/child.m3u8", true),
            64,
            64,
        )
        .unwrap();
    run(&h, s, id, 1, |i| i.state == MediaStreamState::Failed);
    run(&h, b, other, 2, |i| i.frames_presented > 1);
}
#[test]
fn stream05_live() {
    let (h, srv, s, id) = start("live", sample_mp4());
    run(&h, s, id, 1, |_| {
        srv.calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.ends_with("/2.mp4"))
    });
    assert_eq!(srv.calls.lock().unwrap().len(), 4);
    h.set_session_airgap(s, true);
    assert_eq!(h.media_playback_stats().active_playbacks, 0);
}
#[test]
fn stream05_cancel() {
    let (h, srv, s, id) = start(
        "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\na.mp4",
        sample_mp4(),
    );
    run(&h, s, id, 1, |i| i.state == MediaStreamState::Failed);
    assert_eq!(srv.calls.lock().unwrap().len(), 5);
    assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
    drop(h);
    let (h, srv, s, id) = start("live", sample_mp4());
    run(&h, s, id, 1, |i| i.frames_presented > 0);
    assert!(h.network_action(
        s,
        NetworkAction::Block("https://lists.example:443".into(), true)
    ));
    for t in 0..10 {
        h.step_abi_app(s, id, 16, 1000 + t * 16, vec![]).unwrap();
    }
    assert_eq!(h.media_playback_stats().active_playbacks, 0);
    assert_eq!(h.fetch_stats().unwrap().inflight_requests, 0);
    assert_eq!(srv.calls.lock().unwrap().len(), 2);
}
