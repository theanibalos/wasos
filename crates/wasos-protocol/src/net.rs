use crate::shell::is_disallowed_format_or_control;

#[derive(Debug, PartialEq, Eq)]
pub enum NetError {
    InvalidLimits,
    InvalidUrl,
    UnsupportedScheme,
    UnauthorizedDestination,
    BlockedDestination,
    TooManyRedirects,
    ResponseTooLarge,
    TransportFailed,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetUrl {
    host: String,
    port: u16,
    path_and_query: String,
    plain_loopback: bool,
}

impl NetUrl {
    pub fn parse_https(raw: &str) -> Result<Self, NetError> {
        Self::parse_with_scheme(raw, false)
    }

    pub fn parse_https_or_loopback_http(raw: &str) -> Result<Self, NetError> {
        Self::parse_with_scheme(raw, true)
    }

    fn parse_with_scheme(raw: &str, allow_loopback_http: bool) -> Result<Self, NetError> {
        if raw.is_empty()
            || raw
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || is_disallowed_format_or_control(c))
        {
            return Err(NetError::InvalidUrl);
        }
        let Some((scheme, rest)) = raw.split_once("://") else {
            return Err(NetError::InvalidUrl);
        };
        let is_plain_http = if scheme.eq_ignore_ascii_case("https") {
            false
        } else if allow_loopback_http && scheme.eq_ignore_ascii_case("http") {
            true
        } else {
            return Err(NetError::UnsupportedScheme);
        };
        let default_port = if is_plain_http { 80 } else { 443 };
        let (authority, raw_tail) = match rest.find(['/', '?', '#']) {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, ""),
        };
        let without_fragment = raw_tail.split('#').next().unwrap_or("");
        if without_fragment.contains('\\') {
            return Err(NetError::InvalidUrl);
        }
        let path_and_query = if without_fragment.is_empty() {
            "/".to_owned()
        } else if without_fragment.starts_with('/') {
            without_fragment.to_owned()
        } else {
            format!("/{without_fragment}")
        };

        if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
            return Err(NetError::InvalidUrl);
        }

        let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
            let Some((ip_str, port_part)) = after_bracket.split_once(']') else {
                return Err(NetError::InvalidUrl);
            };
            let ip: std::net::Ipv6Addr = ip_str.parse().map_err(|_| NetError::InvalidUrl)?;
            let port = parse_optional_port_with_default(port_part, default_port)?;
            (ip.to_string(), port)
        } else {
            let (host_raw, port) = match authority.split_once(':') {
                Some((h, p)) => (h, parse_optional_port_digits(p)?),
                None => (authority, default_port),
            };
            if host_raw.is_empty() || host_raw.len() > 253 {
                return Err(NetError::InvalidUrl);
            }
            let normalized = if let Ok(v4) = host_raw.parse::<std::net::Ipv4Addr>() {
                v4.to_string()
            } else {
                let lower = host_raw.to_ascii_lowercase();
                for label in lower.split('.') {
                    let bytes = label.as_bytes();
                    if bytes.is_empty()
                        || bytes.len() > 63
                        || bytes[0] == b'-'
                        || bytes[bytes.len() - 1] == b'-'
                        || !bytes
                            .iter()
                            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
                    {
                        return Err(NetError::InvalidUrl);
                    }
                }
                lower
            };
            (normalized, port)
        };

        if is_plain_http && host != "localhost" && host != "127.0.0.1" {
            return Err(NetError::UnsupportedScheme);
        }

        Ok(Self {
            host,
            port,
            path_and_query,
            plain_loopback: is_plain_http,
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn path_and_query(&self) -> &str {
        &self.path_and_query
    }

    pub const fn is_plain_loopback(&self) -> bool {
        self.plain_loopback
    }

    pub fn origin_key(&self) -> (String, u16) {
        (self.host.clone(), self.port)
    }
}

fn parse_optional_port_with_default(rest: &str, default_port: u16) -> Result<u16, NetError> {
    if rest.is_empty() {
        return Ok(default_port);
    }
    let Some(digits) = rest.strip_prefix(':') else {
        return Err(NetError::InvalidUrl);
    };
    parse_optional_port_digits(digits)
}

fn parse_optional_port_digits(digits: &str) -> Result<u16, NetError> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(NetError::InvalidUrl);
    }
    let port: u16 = digits.parse().map_err(|_| NetError::InvalidUrl)?;
    if port == 0 {
        return Err(NetError::InvalidUrl);
    }
    Ok(port)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetMethod {
    Get,
    Head,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    HostNavigation,
    AppFetch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRequest {
    pub url: NetUrl,
    pub method: NetMethod,
    pub kind: RequestKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetResponse {
    pub status: u16,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetLimits {
    pub max_response_bytes: usize,
    pub max_redirects: usize,
    pub max_grants_per_session: usize,
}

impl NetLimits {
    pub const fn new(
        max_response_bytes: usize,
        max_redirects: usize,
        max_grants_per_session: usize,
    ) -> Result<Self, NetError> {
        if max_response_bytes == 0 || max_grants_per_session == 0 {
            return Err(NetError::InvalidLimits);
        }
        Ok(Self {
            max_response_bytes,
            max_redirects,
            max_grants_per_session,
        })
    }
}

impl Default for NetLimits {
    fn default() -> Self {
        Self {
            max_response_bytes: 2 * 1024 * 1024,
            max_redirects: 5,
            max_grants_per_session: 16,
        }
    }
}

pub trait DnsResolver {
    fn resolve(&self, host: &str) -> Result<Vec<std::net::IpAddr>, NetError>;
}

pub trait NetTransport {
    fn send(
        &self,
        resolved: std::net::SocketAddr,
        req: &NetRequest,
    ) -> Result<NetResponse, NetError>;
}

pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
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

fn is_public_ipv4(v4: std::net::Ipv4Addr) -> bool {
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
