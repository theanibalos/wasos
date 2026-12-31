//! Una descarga activa y una en espera como máximo. Solo la UI puede instalar el módulo.
use super::{DesktopTab, loader};
use crate::{Host, host::DownloadCancel};
use std::{collections::BTreeMap, net::SocketAddr, sync::mpsc, time::Instant};
use wasos_protocol::{
    AbiInstanceId, ContentHash, DownloadResult, EgressMode, HttpsError, LoadError, NavGeneration,
    NetUrl, SessionId, TabId, VerifiedOrigin,
};

type Work = Box<dyn FnOnce() + Send>;
type Response = Result<(SocketAddr, Option<Result<DownloadResult, HttpsError>>), LoadError>;

#[derive(PartialEq, Eq)]
struct Owner {
    tab: TabId,
    session: SessionId,
    instance: Option<AbiInstanceId>,
    generation: Option<NavGeneration>,
    origin: VerifiedOrigin,
    egress: EgressMode,
}

impl Owner {
    fn current(host: &Host, tab: &DesktopTab) -> Result<Self, LoadError> {
        if host.tab_session(tab.tab).ok() != Some(tab.session) || tab.suspended {
            return Err(LoadError::Unavailable);
        }
        Ok(Self {
            tab: tab.tab,
            session: tab.session,
            instance: tab.instance,
            generation: host
                .nav_current(tab.session)
                .map_err(LoadError::Nav)?
                .map(|e| e.generation),
            origin: tab.origin.clone(),
            egress: host.session_egress_mode(tab.session),
        })
    }
}

struct Pending {
    owner: Owner,
    target: String,
    parsed: NetUrl,
    known: Option<ContentHash>,
    started: Instant,
    cancel: DownloadCancel,
    rx: mpsc::Receiver<Response>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) struct Navigation {
    tx: mpsc::SyncSender<Work>,
    pending: Option<Pending>,
}
impl Navigation {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel::<Work>(1);
        // Si no se puede arrancar el hilo, try_send falla sin bloquear la UI.
        let _ = std::thread::Builder::new()
            .name("wasos-navigation".into())
            .spawn(move || {
                for work in rx {
                    work();
                }
            });
        Self { tx, pending: None }
    }

    pub(super) fn active(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
    pub(super) fn progress(&self) -> Option<f32> {
        self.pending
            .as_ref()
            .map(|p| (p.started.elapsed().as_secs_f32() / 1.4).fract())
    }
    pub(super) fn loading_info(&self) -> Option<(String, u64)> {
        self.pending.as_ref().map(|p| {
            let label = p
                .target
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(p.parsed.host())
                .to_owned();
            (label, p.started.elapsed().as_millis() as u64 / 100 * 100)
        })
    }

    pub(super) fn start(
        &mut self,
        host: &Host,
        tab: &mut DesktopTab,
        target: String,
        known: Option<ContentHash>,
    ) {
        self.cancel();
        match self.prepare(host, tab, target, known) {
            Ok(p) => self.pending = Some(p),
            Err(err) => tab.alert = Some(format!("BLOQUEADO: {err:?}")),
        }
    }

    fn prepare(
        &self,
        host: &Host,
        tab: &DesktopTab,
        target: String,
        known: Option<ContentHash>,
    ) -> Result<Pending, LoadError> {
        let owner = Owner::current(host, tab)?;
        let parsed =
            NetUrl::parse_https_or_loopback_http(&target).map_err(|_| LoadError::InvalidUrl)?;
        let (cancel, task) = match host.navigation_download(tab.session, &parsed, known)? {
            Some((cancel, task)) => (cancel, Some(task)),
            None => (DownloadCancel::default(), None),
        };
        let signal = cancel.clone();
        let url = parsed.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Box::new(move || {
                if signal.check().is_err() {
                    return;
                }
                let result = loader::resolve_target(&url).and_then(|addr| {
                    signal.check().map_err(LoadError::Https)?;
                    let body = task.map(|fetch| fetch(addr, &url));
                    Ok((addr, body))
                });
                let _ = tx.send(result);
            }))
            .map_err(|_| LoadError::Unavailable)?;
        Ok(Pending {
            owner,
            target,
            parsed,
            known,
            started: Instant::now(),
            cancel,
            rx,
        })
    }

    pub(super) fn poll(
        &mut self,
        host: &Host,
        tab: &mut DesktopTab,
        size: (u32, u32),
        hashes: &mut BTreeMap<String, ContentHash>,
    ) -> bool {
        let Some(p) = self.pending.as_ref() else {
            return false;
        };
        if Owner::current(host, tab).as_ref().ok() != Some(&p.owner) {
            self.cancel();
            return false;
        }
        let response = match p.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(LoadError::Unavailable),
        };
        match response {
            Ok((addr, downloaded)) => loader::finish_url_load(
                host, size, tab, hashes, &p.target, true, p.known, &p.parsed, addr, downloaded,
            ),
            Err(err) => tab.alert = Some(format!("BLOQUEADO: {err:?}")),
        }
        self.cancel();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::Duration,
    };

    fn tab(host: &Host, port: u16) -> DesktopTab {
        let origin = VerifiedOrigin::http_loopback("localhost", Some(port)).unwrap();
        let tab = loader::open_desktop_tab(
            host,
            wasos_protocol::DisplayConfig::new(800, 532, 68, 1).unwrap(),
            origin.clone(),
            "test".into(),
            format!("http://localhost:{port}/a.wasm"),
        )
        .unwrap();
        host.host_navigate(
            tab.session,
            origin,
            wasos_protocol::AppRoute::parse("/a.wasm").unwrap(),
        )
        .unwrap();
        tab
    }

    fn accept_request(listener: TcpListener) -> std::net::TcpStream {
        listener.set_nonblocking(true).unwrap();
        let start = Instant::now();
        let mut socket = loop {
            if let Ok((s, _)) = listener.accept() {
                break s;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(1));
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut req = vec![];
        while !req.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            socket.read_exact(&mut b).unwrap();
            req.push(b[0]);
        }
        assert!(req.starts_with(b"GET /b.wasm "));
        socket
    }

    #[test]
    fn desktop_navigation_download_and_commit() {
        let host = crate::boot().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut a = tab(&host, port);
        let mut nav = Navigation::new();
        let target = format!("http://localhost:{port}/b.wasm");
        nav.start(&host, &mut a, target.clone(), None);
        assert!(nav.progress().is_some());
        let mut socket = accept_request(listener);
        let mut hashes = BTreeMap::new();
        assert!(!nav.poll(&host, &mut a, (160, 100), &mut hashes));
        assert!(a.url.ends_with("/a.wasm"));
        let module = wat::parse_str(
            r#"(module (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)))"#,
        )
        .unwrap();
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/wasm\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",module.len()).unwrap();
        socket.write_all(&module).unwrap();
        drop(socket);
        let started = Instant::now();
        while !nav.poll(&host, &mut a, (160, 100), &mut hashes) {
            assert!(started.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(a.url, target, "{:?}", a.alert);
        assert!(a.instance.is_some() && hashes.contains_key(&target));
        assert_eq!(host.nav_history_len(a.session), Ok(2));
        assert!(!nav.active());
        host.close_tab(a.tab).unwrap();
    }

    #[test]
    fn desktop_navigation_cancel_switch_and_revoke() {
        for action in [
            "cancel",
            "switch",
            "close",
            "generation",
            "egress",
            "instance",
        ] {
            let host = crate::boot().unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let mut a = tab(&host, port);
            let mut b = tab(&host, port);
            let mut nav = Navigation::new();
            nav.start(
                &host,
                &mut a,
                format!("http://localhost:{port}/b.wasm"),
                None,
            );
            let mut socket = accept_request(listener);
            match action {
                "cancel" => nav.cancel(),
                "close" => {
                    host.close_tab(a.tab).unwrap();
                }
                "generation" => {
                    host.nav_reload(a.session).unwrap();
                }
                "egress" => {
                    host.set_session_egress_mode(a.session, EgressMode::Airgap);
                }
                "instance" => a.instance = Some(AbiInstanceId(42)),
                _ => {}
            }
            let mut hashes = BTreeMap::new();
            let active = if action == "switch" { &mut b } else { &mut a };
            assert!(!nav.poll(&host, active, (160, 100), &mut hashes));
            assert!(!nav.active(), "{action}");
            assert!(hashes.is_empty() && b.url.ends_with("/a.wasm"));
            assert_eq!(host.nav_history_len(b.session), Ok(1));
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
            host.close_tab(b.tab).unwrap();
            if action != "close" {
                host.close_tab(a.tab).unwrap();
            }
        }
    }
}
