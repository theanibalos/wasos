//! Servicio de red y política de destinos de WasOS.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use wasos_protocol::{
    DnsResolver, NetError, NetLimits, NetRequest, NetResponse, NetTransport, NetUrl, Provider,
    RequestKind, SessionId,
};

pub const NET_PROVIDER_ID: u64 = 10;

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ipv4(v4);
            }
            let segs = v6.segments();
            if segs[0..6] == [0, 0, 0, 0, 0, 0] {
                let v4 = Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    segs[6] as u8,
                    (segs[7] >> 8) as u8,
                    segs[7] as u8,
                );
                return !v6.is_unspecified() && !v6.is_loopback() && is_public_ipv4(v4);
            }
            if segs[0] == 0x0064
                && segs[1] == 0xff9b
                && segs[2] == 0
                && segs[3] == 0
                && segs[4] == 0
                && segs[5] == 0
            {
                let v4 = Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    segs[6] as u8,
                    (segs[7] >> 8) as u8,
                    segs[7] as u8,
                );
                return is_public_ipv4(v4);
            }
            let is_ula = (segs[0] & 0xfe00) == 0xfc00;
            let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
            let is_doc = segs[0] == 0x2001 && segs[1] == 0x0db8;
            !v6.is_unspecified()
                && !v6.is_loopback()
                && !v6.is_multicast()
                && !is_ula
                && !is_link_local
                && !is_doc
        }
    }
}

fn is_public_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    let is_this_net = a == 0;
    let is_cgnat = a == 100 && (b & 0xc0) == 64;
    let is_ietf_protocol = a == 192 && b == 0 && c == 0;
    let is_test_net_1 = a == 192 && b == 0 && c == 2;
    let is_benchmark = a == 198 && (b & 0xfe) == 18;
    let is_test_net_2 = a == 198 && b == 51 && c == 100;
    let is_test_net_3 = a == 203 && b == 0 && c == 113;
    let is_reserved_or_broadcast = a >= 240;

    !v4.is_private()
        && !v4.is_loopback()
        && !v4.is_link_local()
        && !v4.is_multicast()
        && !v4.is_broadcast()
        && !is_this_net
        && !is_cgnat
        && !is_ietf_protocol
        && !is_test_net_1
        && !is_benchmark
        && !is_test_net_2
        && !is_test_net_3
        && !is_reserved_or_broadcast
}

/// Servicio de red con validación previa de esquema, política por sesión, IP fija y redirecciones.
pub struct NetService {
    limits: NetLimits,
    grants: BTreeMap<u64, BTreeSet<(String, u16)>>,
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
            grants: BTreeMap::new(),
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
            grants: BTreeMap::new(),
        })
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

    pub fn close_session(&mut self, session: SessionId) {
        self.grants.remove(&session.0);
    }

    pub fn clear_all(&mut self) {
        self.grants.clear();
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
