//! Servicio de red y política de destinos de WasOS.

mod activity;
mod async_fetch;
mod loopback;
mod ws;

pub use async_fetch::{FetchExecutor, SystemDnsResolver};
pub use loopback::LoopbackServer;
pub use ws::WsExecutor;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
pub use wasos_protocol::is_public_ip;
use wasos_protocol::{
    DnsResolver, FetchDnsResolver, FetchError, FetchLimits, FetchPoll, FetchRequest,
    FetchRequestId, FetchStats, FetchTransport, LocalConnId, LocalListenerId,
    LocalServerAcceptPoll, LocalServerError, LocalServerLimits, LocalServerRecvPoll,
    LocalServerStats, NavGeneration, NetError, NetLimits, NetRequest, NetResponse, NetTransport,
    NetUrl, Provider, RequestKind, SessionId, VerifiedOrigin, WsChannelId, WsError, WsLimits,
    WsMessage, WsPoll, WsStats, WsTransport, WsUrl,
};

pub const NET_PROVIDER_ID: u64 = 10;

enum Pin {
    Ready(SocketAddr),
    Pending(Arc<dyn FetchDnsResolver>),
}
impl Pin {
    // Solo se difiere DNS para destinos públicos sin excepción de loopback.
    fn resolve(self, host: &str, port: u16) -> Result<SocketAddr, FetchError> {
        match self {
            Self::Ready(addr) => Ok(addr),
            Self::Pending(dns) => {
                let ips = dns.resolve(host)?;
                wasos_protocol::FetchOriginPolicy::validate_public_ips(&ips)?;
                Ok(SocketAddr::new(ips[0], port))
            }
        }
    }
}

// Una operación ocupa una plaza hasta que desaparecen tanto su identificador
// lógico como el worker que posee DNS/transport/socket. La revocación retira
// el primero inmediatamente, pero no puede reutilizar la plaza del segundo.
#[derive(Default)]
struct OperationSlots(Vec<(SessionId, std::sync::Weak<()>)>);
impl OperationSlots {
    fn reserve(&mut self, owner: SessionId, total: usize, per_session: usize) -> Option<Arc<()>> {
        self.0.retain(|(_, slot)| slot.strong_count() > 0);
        if self.0.len() >= total
            || self.0.iter().filter(|(s, _)| *s == owner).count() >= per_session
        {
            return None;
        }
        let slot = Arc::new(());
        self.0.push((owner, Arc::downgrade(&slot)));
        Some(slot)
    }
}

/// Servicio de red con validación previa de esquema, política por sesión, IP fija y redirecciones.
pub struct NetService {
    limits: NetLimits,
    activity: BTreeMap<u64, activity::Activity>,
    public_sessions: BTreeMap<u64, NavGeneration>,
    grants: BTreeMap<u64, BTreeSet<(String, u16)>>,
    fetch_exec: FetchExecutor,
    dns_override: Option<Arc<dyn FetchDnsResolver>>,
    transport_override: Option<Arc<dyn FetchTransport>>,
    ws_exec: WsExecutor,
    ws_dns_override: Option<Arc<dyn FetchDnsResolver>>,
    ws_transport_override: Option<Arc<dyn WsTransport>>,
    loopback: LoopbackServer,
}

impl Default for NetService {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for NetService {
    fn id(&self) -> u64 {
        NET_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl NetService {
    pub fn new() -> Self {
        Self {
            limits: NetLimits::default(),
            activity: BTreeMap::new(),
            public_sessions: BTreeMap::new(),
            grants: BTreeMap::new(),
            fetch_exec: FetchExecutor::default(),
            dns_override: None,
            transport_override: None,
            ws_exec: WsExecutor::default(),
            ws_dns_override: None,
            ws_transport_override: None,
            loopback: LoopbackServer::default(),
        }
    }

    pub fn with_limits(limits: NetLimits) -> Result<Self, NetError> {
        let validated = NetLimits::new(
            limits.max_response_bytes,
            limits.max_redirects,
            limits.max_grants_per_session,
        )?;
        Ok(Self {
            limits: validated,
            activity: BTreeMap::new(),
            public_sessions: BTreeMap::new(),
            grants: BTreeMap::new(),
            fetch_exec: FetchExecutor::default(),
            dns_override: None,
            transport_override: None,
            ws_exec: WsExecutor::default(),
            ws_dns_override: None,
            ws_transport_override: None,
            loopback: LoopbackServer::default(),
        })
    }

    pub fn set_fetch_limits(&mut self, limits: FetchLimits) -> Result<(), FetchError> {
        self.fetch_exec.set_limits(limits)
    }

    pub fn set_fetch_dns_resolver(&mut self, resolver: Arc<dyn FetchDnsResolver>) {
        self.dns_override = Some(resolver);
    }

    pub fn fetch_dns_resolver(&self) -> Arc<dyn FetchDnsResolver> {
        self.dns_override
            .clone()
            .unwrap_or_else(|| Arc::new(SystemDnsResolver))
    }

    pub fn set_fetch_transport(&mut self, transport: Arc<dyn FetchTransport>) {
        self.transport_override = Some(transport);
    }

    pub fn fetch_stats(&self) -> FetchStats {
        self.fetch_exec.stats()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_fetch(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        req: FetchRequest,
        default_transport: Option<Arc<dyn FetchTransport>>,
    ) -> Result<FetchRequestId, FetchError> {
        let transport = self
            .transport_override
            .clone()
            .or(default_transport)
            .ok_or(FetchError::Unavailable)?;
        let empty = BTreeSet::new();
        let grants = self.grants.get(&session.0).unwrap_or(&empty);
        let public = !origin.is_local()
            && self.public_enabled(session, generation)
            && !req.url.is_plain_loopback();
        let resolver = self.dns_override.as_deref().unwrap_or(&SystemDnsResolver);
        let deferred = public.then(|| {
            self.dns_override
                .clone()
                .unwrap_or_else(|| Arc::new(SystemDnsResolver))
        });
        let mut record = self
            .activity
            .get_mut(&session.0)
            .filter(|_| !req.url.is_plain_loopback())
            .map(|a| (a, activity::https(&req.url)));
        if let Some((a, name)) = &mut record
            && !a.begin(name)
        {
            return Err(FetchError::BlockedDestination);
        }
        let size = req.body.len();
        let result = self.fetch_exec.start_fetch_with_dns(
            session, origin, generation, grants, req, resolver, transport, deferred,
        );
        if let Some((a, name)) = record {
            match &result {
                Ok(id) => {
                    if size > 0 {
                        a.account(&name, size, 0);
                    }
                    a.fetch.insert(id.0, name);
                }
                Err(_) => a.reject(&name, "Política o límite"),
            }
        }
        result
    }

    pub fn poll_fetch(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError> {
        let result = self
            .fetch_exec
            .poll_fetch(caller, origin, generation, id, max_len);
        if !matches!(result, Ok(FetchPoll::Pending))
            && let Some(a) = self.activity.get_mut(&caller.0)
            && (result.is_ok() || !self.fetch_exec.active(id))
            && let Some(name) = a.fetch.remove(&id.0)
        {
            match &result {
                Ok(FetchPoll::Ready { body, .. }) => a.account(&name, 0, body.len()),
                Ok(FetchPoll::Failed(FetchError::BlockedDestination)) => {
                    a.reject(&name, "Destino restringido")
                }
                _ => {}
            }
        }
        result
    }

    pub fn cancel_fetch(
        &mut self,
        caller: SessionId,
        id: FetchRequestId,
    ) -> Result<bool, FetchError> {
        let result = self.fetch_exec.cancel_fetch(caller, id);
        if result == Ok(true)
            && let Some(a) = self.activity.get_mut(&caller.0)
        {
            a.fetch.remove(&id.0);
        }
        result
    }

    pub fn invalidate_fetch_generation(
        &mut self,
        session: SessionId,
        new_generation: NavGeneration,
    ) {
        self.activity.remove(&session.0);
        self.fetch_exec
            .invalidate_generation(session, new_generation);
    }

    pub fn clear_inflight_fetches(&mut self) {
        for a in self.activity.values_mut() {
            a.fetch.clear()
        }
        self.fetch_exec.clear_all();
    }

    pub fn set_ws_limits(&mut self, limits: WsLimits) -> Result<(), WsError> {
        self.ws_exec.set_limits(limits)
    }

    pub fn set_ws_dns_resolver(&mut self, resolver: Arc<dyn FetchDnsResolver>) {
        self.ws_dns_override = Some(resolver);
    }

    pub fn set_ws_transport(&mut self, transport: Arc<dyn WsTransport>) {
        self.ws_transport_override = Some(transport);
    }

    pub fn ws_stats(&self) -> WsStats {
        self.ws_exec.stats()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_ws(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        url: WsUrl,
        default_transport: Option<Arc<dyn WsTransport>>,
    ) -> Result<WsChannelId, WsError> {
        let transport = self
            .ws_transport_override
            .clone()
            .or(default_transport)
            .ok_or(WsError::Unavailable)?;
        let empty = BTreeSet::new();
        let grants = self.grants.get(&session.0).unwrap_or(&empty);
        let public = !origin.is_local()
            && self.public_enabled(session, generation)
            && !url.is_plain_loopback();
        let mut record = self
            .activity
            .get_mut(&session.0)
            .filter(|_| !url.is_plain_loopback())
            .map(|a| (a, activity::wss(&url)));
        if let Some((a, name)) = &mut record
            && !a.begin(name)
        {
            return Err(WsError::BlockedDestination);
        }
        let result = self.ws_exec.open_ws_with_dns(
            session,
            origin,
            generation,
            grants,
            url,
            self.ws_dns_override.as_deref(),
            transport,
            public.then(|| {
                self.ws_dns_override
                    .clone()
                    .unwrap_or_else(|| Arc::new(SystemDnsResolver))
            }),
        );
        if let Some((a, name)) = record {
            match &result {
                Ok(id) => {
                    a.opened(name, id.0);
                }
                Err(_) => a.reject(&name, "Política o límite"),
            }
        }
        result
    }

    pub fn send_ws(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError> {
        let size = msg.payload.len();
        let result = self.ws_exec.send_ws(caller, origin, generation, id, msg);
        if let Some(a) = self.activity.get_mut(&caller.0) {
            if result.is_ok() {
                a.ws_bytes(id.0, size, 0)
            } else if !self.ws_exec.active(id) {
                a.ws.remove(&id.0);
            }
        }
        result
    }

    pub fn recv_ws(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        id: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError> {
        let result = self
            .ws_exec
            .recv_ws(caller, origin, generation, id, max_len);
        if !matches!(result, Ok(WsPoll::Pending))
            && let Some(a) = self.activity.get_mut(&caller.0)
        {
            if let Ok(WsPoll::Message(m)) = &result {
                a.ws_bytes(id.0, 0, m.payload.len())
            } else if !self.ws_exec.active(id)
                && let Some(name) = a.ws.remove(&id.0)
                && matches!(result, Err(WsError::BlockedDestination))
            {
                a.reject(&name, "Destino restringido")
            }
        }
        result
    }

    pub fn close_ws(&mut self, caller: SessionId, id: WsChannelId) -> Result<bool, WsError> {
        let result = self.ws_exec.close_ws(caller, id);
        if result == Ok(true)
            && let Some(a) = self.activity.get_mut(&caller.0)
        {
            a.ws.remove(&id.0);
        }
        result
    }

    pub fn invalidate_ws_generation(&mut self, session: SessionId, new_generation: NavGeneration) {
        self.ws_exec.invalidate_generation(session, new_generation);
    }

    pub fn clear_active_ws(&mut self) {
        for a in self.activity.values_mut() {
            a.ws.clear()
        }
        self.ws_exec.clear_all();
    }

    pub fn limits(&self) -> NetLimits {
        self.limits
    }

    pub fn grant_count(&self, session: SessionId) -> usize {
        self.grants.get(&session.0).map_or(0, BTreeSet::len)
    }

    pub fn total_grants(&self) -> usize {
        self.grants.values().map(BTreeSet::len).sum()
    }

    pub fn enable_public(&mut self, session: SessionId, generation: NavGeneration) {
        self.start_activity(session);
        self.public_sessions.insert(session.0, generation);
    }
    pub fn public_enabled(&self, session: SessionId, generation: NavGeneration) -> bool {
        self.public_sessions.get(&session.0) == Some(&generation)
    }

    pub fn allow_destination(
        &mut self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<(), NetError> {
        let probe = if host.contains(':') && !host.starts_with('[') {
            format!("https://[{host}]:{port}")
        } else {
            format!("https://{host}:{port}")
        };
        let parsed = NetUrl::parse_https(&probe)?;
        let key = parsed.origin_key();
        let entry = self.grants.entry(session.0).or_default();
        if !entry.contains(&key) && entry.len() >= self.limits.max_grants_per_session {
            return Err(NetError::UnauthorizedDestination);
        }
        entry.insert(key);
        Ok(())
    }

    pub fn revoke_destination(&mut self, session: SessionId, host: &str, port: u16) -> bool {
        let Some(set) = self.grants.get_mut(&session.0) else {
            return false;
        };
        let key = (host.to_ascii_lowercase(), port);
        let removed = set.remove(&key);
        if set.is_empty() {
            self.grants.remove(&session.0);
        }
        removed
    }

    pub fn set_local_server_limits(
        &mut self,
        limits: LocalServerLimits,
    ) -> Result<(), LocalServerError> {
        self.loopback.set_limits(limits)
    }

    pub fn local_server_stats(&self) -> LocalServerStats {
        self.loopback.stats()
    }

    pub fn active_local_ports(&self, session: SessionId) -> Vec<u16> {
        self.loopback.active_ports(session)
    }

    pub fn allow_local_port(
        &mut self,
        session: SessionId,
        port: u16,
    ) -> Result<(), LocalServerError> {
        self.loopback.allow_port(session, port)
    }

    pub fn revoke_local_port(&mut self, session: SessionId, port: u16) -> bool {
        self.loopback.revoke_port(session, port)
    }

    pub fn local_listen(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        host: &str,
        port: u16,
    ) -> Result<LocalListenerId, LocalServerError> {
        self.loopback
            .listen(session, origin, generation, host, port)
    }

    pub fn local_accept(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        listener_id: LocalListenerId,
    ) -> Result<LocalServerAcceptPoll, LocalServerError> {
        self.loopback
            .accept(caller, origin, generation, listener_id)
    }

    pub fn local_recv(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        conn_id: LocalConnId,
        max_len: usize,
    ) -> Result<LocalServerRecvPoll, LocalServerError> {
        self.loopback
            .recv(caller, origin, generation, conn_id, max_len)
    }

    pub fn local_send(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        conn_id: LocalConnId,
        data: &[u8],
    ) -> Result<usize, LocalServerError> {
        self.loopback
            .send(caller, origin, generation, conn_id, data)
    }

    pub fn local_close_conn(
        &mut self,
        caller: SessionId,
        conn_id: LocalConnId,
    ) -> Result<bool, LocalServerError> {
        self.loopback.close_conn(caller, conn_id)
    }

    pub fn local_close_listener(
        &mut self,
        caller: SessionId,
        listener_id: LocalListenerId,
    ) -> Result<bool, LocalServerError> {
        self.loopback.close_listener(caller, listener_id)
    }

    pub fn invalidate_local_server_generation(
        &mut self,
        session: SessionId,
        new_generation: NavGeneration,
    ) {
        self.loopback.invalidate_generation(session, new_generation);
    }

    pub fn close_internet_session(&mut self, session: SessionId) {
        if let Some(a) = self.activity.get_mut(&session.0) {
            a.fetch.clear();
            a.ws.clear();
        }
        self.public_sessions.remove(&session.0);
        self.grants.remove(&session.0);
        self.fetch_exec.close_session(session);
        self.ws_exec.close_session(session);
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.activity.remove(&session.0);
        self.close_internet_session(session);
        self.loopback.close_session(session);
    }

    pub fn clear_all(&mut self) {
        self.activity.clear();
        self.public_sessions.clear();
        self.grants.clear();
        self.fetch_exec.clear_all();
        self.ws_exec.clear_all();
        self.loopback.clear_all();
    }

    pub fn fetch(
        &self,
        session: SessionId,
        req: &NetRequest,
        resolver: &dyn DnsResolver,
        transport: &dyn NetTransport,
    ) -> Result<NetResponse, NetError> {
        let mut current = req.clone();
        for hop in 0..=self.limits.max_redirects {
            if self.blocked(session, &current.url) {
                return Err(NetError::BlockedDestination);
            }
            let literal_ip = current.url.host().parse::<IpAddr>().ok();
            if literal_ip.is_some_and(|ip| !is_public_ip(ip)) {
                return Err(NetError::BlockedDestination);
            }
            if current.kind == RequestKind::AppFetch {
                let allowed = self
                    .grants
                    .get(&session.0)
                    .is_some_and(|set| set.contains(&current.url.origin_key()));
                if !allowed {
                    return Err(NetError::UnauthorizedDestination);
                }
            }

            let ips = match literal_ip {
                Some(ip) => vec![ip],
                None => resolver.resolve(current.url.host())?,
            };
            if ips.is_empty() || ips.iter().any(|ip| !is_public_ip(*ip)) {
                return Err(NetError::BlockedDestination);
            }

            let target = SocketAddr::new(ips[0], current.url.port());
            let resp = transport.send(target, &current)?;
            if resp.body.len() > self.limits.max_response_bytes {
                return Err(NetError::ResponseTooLarge);
            }

            if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                if hop == self.limits.max_redirects {
                    return Err(NetError::TooManyRedirects);
                }
                let Some(loc) = resp.location.as_deref() else {
                    return Err(NetError::InvalidUrl);
                };
                current.url = NetUrl::parse_https(loc)?;
                continue;
            }

            return Ok(resp);
        }
        Err(NetError::TooManyRedirects)
    }
}

/// Simulador de red auditable para pruebas sin relajar controles de `NetService`.
#[derive(Default)]
pub struct SimNetwork {
    dns: RefCell<BTreeMap<String, Vec<Vec<IpAddr>>>>,
    routes: RefCell<BTreeMap<(String, u16, String), NetResponse>>,
    connections: RefCell<Vec<SocketAddr>>,
}

impl SimNetwork {
    pub fn set_dns(&self, host: &str, ips: Vec<IpAddr>) {
        self.dns
            .borrow_mut()
            .insert(host.to_ascii_lowercase(), vec![ips]);
    }

    pub fn set_dns_sequence(&self, host: &str, sequence: Vec<Vec<IpAddr>>) {
        self.dns
            .borrow_mut()
            .insert(host.to_ascii_lowercase(), sequence);
    }

    pub fn add_route(&self, host: &str, port: u16, path_and_query: &str, response: NetResponse) {
        self.routes.borrow_mut().insert(
            (host.to_ascii_lowercase(), port, path_and_query.to_owned()),
            response,
        );
    }

    pub fn connections(&self) -> Vec<SocketAddr> {
        self.connections.borrow().clone()
    }
}

impl DnsResolver for SimNetwork {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, NetError> {
        let mut dns = self.dns.borrow_mut();
        let Some(seq) = dns.get_mut(&host.to_ascii_lowercase()) else {
            return Err(NetError::TransportFailed);
        };
        if seq.len() > 1 {
            Ok(seq.remove(0))
        } else {
            Ok(seq.first().cloned().unwrap_or_default())
        }
    }
}

impl NetTransport for SimNetwork {
    fn send(&self, resolved: SocketAddr, req: &NetRequest) -> Result<NetResponse, NetError> {
        self.connections.borrow_mut().push(resolved);
        let key = (
            req.url.host().to_owned(),
            req.url.port(),
            req.url.path_and_query().to_owned(),
        );
        self.routes
            .borrow()
            .get(&key)
            .cloned()
            .ok_or(NetError::TransportFailed)
    }
}

/// Resuelve y fija una dirección autorizada para el origen y modo de salida antes de abrir red.
///
/// Verifica modo de salida (`Airgap` / `LoopbackOnly`) y autorización de origen antes de invocar
/// el resolver DNS, valida todas las IP devueltas (rechaza mezclas) y prefiere IPv4 de forma
/// determinista.
pub fn resolve_authorized_origin_addr(
    resolver: &dyn FetchDnsResolver,
    origin: &VerifiedOrigin,
    mode: wasos_protocol::EgressMode,
    url: &NetUrl,
) -> Result<SocketAddr, FetchError> {
    resolve_origin_with_policy(resolver, origin, mode, url, false)
}

pub fn resolve_origin_with_policy(
    resolver: &dyn FetchDnsResolver,
    origin: &VerifiedOrigin,
    mode: wasos_protocol::EgressMode,
    url: &NetUrl,
    public: bool,
) -> Result<SocketAddr, FetchError> {
    if mode.is_airgap() {
        return Err(FetchError::BlockedDestination);
    }
    if mode == wasos_protocol::EgressMode::LoopbackOnly
        && !(url.is_plain_loopback() && wasos_protocol::is_strict_loopback_host(url.host()))
    {
        return Err(FetchError::BlockedDestination);
    }
    wasos_protocol::FetchOriginPolicy::authorize_resource(origin, url, public)?;
    let ips = resolver.resolve(url.host())?;
    wasos_protocol::FetchOriginPolicy::validate_resolved_ips(origin, url, &ips)?;
    let ip = ips
        .iter()
        .copied()
        .min_by_key(|ip| ip.is_ipv6())
        .ok_or(FetchError::BlockedDestination)?;
    Ok(SocketAddr::new(ip, url.port()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wasos_protocol::EgressMode;

    struct CountingDnsResolver {
        ips: Vec<IpAddr>,
        queries: AtomicUsize,
    }

    impl CountingDnsResolver {
        fn new(ips: Vec<IpAddr>) -> Self {
            Self {
                ips,
                queries: AtomicUsize::new(0),
            }
        }

        fn queries(&self) -> usize {
            self.queries.load(Ordering::SeqCst)
        }
    }

    impl FetchDnsResolver for CountingDnsResolver {
        fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, FetchError> {
            self.queries.fetch_add(1, Ordering::SeqCst);
            Ok(self.ips.clone())
        }
    }

    #[test]
    fn resolve_authorized_origin_pins_ipv4_and_allows_valid() {
        let origin = VerifiedOrigin::https("media.example", None).unwrap();
        let url = NetUrl::parse_https("https://media.example/video.mp4").unwrap();
        let v6 = IpAddr::V6(Ipv6Addr::new(0x2606, 0x2800, 0x0220, 0x0001, 0, 0, 0, 1));
        let v4 = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
        let resolver = CountingDnsResolver::new(vec![v6, v4]);

        let addr =
            resolve_authorized_origin_addr(&resolver, &origin, EgressMode::Standard, &url).unwrap();
        assert_eq!(addr, SocketAddr::new(v4, 443));
        assert_eq!(resolver.queries(), 1);
    }

    #[test]
    fn resolve_authorized_origin_rejects_mixed_ips_and_airgap_zero_dns() {
        let origin = VerifiedOrigin::https("media.example", None).unwrap();
        let url = NetUrl::parse_https("https://media.example/video.mp4").unwrap();
        let public = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
        let private = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));

        let mixed_public = CountingDnsResolver::new(vec![public, private]);
        assert_eq!(
            resolve_authorized_origin_addr(&mixed_public, &origin, EgressMode::Standard, &url),
            Err(FetchError::BlockedDestination)
        );
        assert_eq!(mixed_public.queries(), 1);

        let loop_origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(8080)).unwrap();
        let loop_url =
            NetUrl::parse_https_or_loopback_http("http://127.0.0.1:8080/video.mp4").unwrap();
        let mixed_loopback =
            CountingDnsResolver::new(vec![IpAddr::V4(Ipv4Addr::LOCALHOST), private]);
        assert_eq!(
            resolve_authorized_origin_addr(
                &mixed_loopback,
                &loop_origin,
                EgressMode::LoopbackOnly,
                &loop_url
            ),
            Err(FetchError::BlockedDestination)
        );
        assert_eq!(mixed_loopback.queries(), 1);

        let airgap_dns = CountingDnsResolver::new(vec![public]);
        assert_eq!(
            resolve_authorized_origin_addr(&airgap_dns, &origin, EgressMode::Airgap, &url),
            Err(FetchError::BlockedDestination)
        );
        assert_eq!(airgap_dns.queries(), 0);
    }
}
