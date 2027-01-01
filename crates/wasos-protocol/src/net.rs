use crate::kernel::SessionId;
use crate::shell::{VerifiedOrigin, is_disallowed_format_or_control};
use std::collections::BTreeSet;
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EgressMode {
    #[default]
    Standard,
    LoopbackOnly,
    Airgap,
}

impl EgressMode {
    pub const fn next_cycle(self) -> Self {
        match self {
            Self::Standard => Self::LoopbackOnly,
            Self::LoopbackOnly => Self::Airgap,
            Self::Airgap => Self::Standard,
        }
    }

    pub const fn allows_internet(self) -> bool {
        matches!(self, Self::Standard)
    }

    pub const fn allows_loopback(self) -> bool {
        matches!(self, Self::Standard | Self::LoopbackOnly)
    }

    pub const fn is_airgap(self) -> bool {
        matches!(self, Self::Airgap)
    }
}

pub fn is_strict_loopback_host(host: &str) -> bool {
    host == "127.0.0.1"
}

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
    match ip {
        std::net::IpAddr::V4(v4) => is_public_ipv4(v4),
        std::net::IpAddr::V6(v6) => {
            let [a, b, ..] = v6.segments();
            // Unicast global nativo. Excluir asignaciones especiales, túneles y documentación.
            (a & 0xe000) == 0x2000
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

fn is_public_ipv4(v4: std::net::Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    let is_this_net = a == 0;
    let is_cgnat = a == 100 && (b & 0xc0) == 64;
    let is_ietf_protocol = a == 192 && b == 0 && c == 0;
    let is_relay = [a, b, c] == [192, 88, 99];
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
        && !is_relay
        && !is_test_net_1
        && !is_benchmark
        && !is_test_net_2
        && !is_test_net_3
        && !is_reserved_or_broadcast
}

pub const FETCH_MAX_URL_BYTES: usize = 4 * 1024;
pub const FETCH_MAX_HEADERS: usize = 32;
pub const FETCH_MAX_HEADER_NAME_BYTES: usize = 128;
pub const FETCH_MAX_HEADER_VALUE_BYTES: usize = 2 * 1024;
pub const FETCH_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const FETCH_MAX_INFLIGHT_PER_SESSION: usize = 16;
pub const FETCH_MAX_INFLIGHT_TOTAL: usize = 64;
pub const FETCH_MAX_TIMEOUT_MS: u64 = 30_000;

const FETCH_META_MAGIC: [u8; 4] = *b"WFN1";
pub const FETCH_META_HEADER_BYTES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FetchRequestId(pub u64);

impl FetchRequestId {
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchMethod {
    Get = 1,
    Head = 2,
    Post = 3,
    Put = 4,
    Delete = 5,
}

impl FetchMethod {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Get),
            2 => Some(Self::Head),
            3 => Some(Self::Post),
            4 => Some(Self::Put),
            5 => Some(Self::Delete),
            _ => None,
        }
    }

    pub const fn to_u32(self) -> u32 {
        self as u32
    }

    pub const fn allows_body(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Delete)
    }

    pub const fn as_http_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    InvalidLimits,
    InvalidUrl,
    InvalidMethod,
    InvalidHeader,
    ForbiddenHeader,
    InvalidResponseMeta,
    BodyNotAllowed,
    RequestTooLarge,
    ResponseTooLarge,
    UnauthorizedOrigin,
    BlockedDestination,
    QuotaExceeded,
    StaleGeneration,
    WrongOwner,
    NotFound,
    Cancelled,
    Timeout,
    TransportFailed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FetchLimits {
    pub max_url_bytes: usize,
    pub max_headers: usize,
    pub max_header_name_bytes: usize,
    pub max_header_value_bytes: usize,
    pub max_request_body_bytes: usize,
    pub max_response_body_bytes: usize,
    pub max_inflight_per_session: usize,
    pub max_inflight_total: usize,
    pub timeout_ms: u64,
}

impl FetchLimits {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        max_url_bytes: usize,
        max_headers: usize,
        max_header_name_bytes: usize,
        max_header_value_bytes: usize,
        max_request_body_bytes: usize,
        max_response_body_bytes: usize,
        max_inflight_per_session: usize,
        max_inflight_total: usize,
        timeout_ms: u64,
    ) -> Result<Self, FetchError> {
        if max_url_bytes == 0
            || max_url_bytes > FETCH_MAX_URL_BYTES
            || max_headers > FETCH_MAX_HEADERS
            || max_header_name_bytes == 0
            || max_header_name_bytes > FETCH_MAX_HEADER_NAME_BYTES
            || max_header_value_bytes == 0
            || max_header_value_bytes > FETCH_MAX_HEADER_VALUE_BYTES
            || max_request_body_bytes > FETCH_MAX_BODY_BYTES
            || max_response_body_bytes == 0
            || max_response_body_bytes > FETCH_MAX_BODY_BYTES
            || max_inflight_per_session == 0
            || max_inflight_total == 0
            || max_inflight_per_session > max_inflight_total
            || max_inflight_per_session > FETCH_MAX_INFLIGHT_PER_SESSION
            || max_inflight_total > FETCH_MAX_INFLIGHT_TOTAL
            || timeout_ms == 0
            || timeout_ms > FETCH_MAX_TIMEOUT_MS
        {
            return Err(FetchError::InvalidLimits);
        }
        Ok(Self {
            max_url_bytes,
            max_headers,
            max_header_name_bytes,
            max_header_value_bytes,
            max_request_body_bytes,
            max_response_body_bytes,
            max_inflight_per_session,
            max_inflight_total,
            timeout_ms,
        })
    }
}

impl Default for FetchLimits {
    fn default() -> Self {
        Self {
            max_url_bytes: 1024,
            max_headers: 16,
            max_header_name_bytes: 64,
            max_header_value_bytes: 512,
            max_request_body_bytes: 64 * 1024,
            max_response_body_bytes: 256 * 1024,
            max_inflight_per_session: 4,
            max_inflight_total: 16,
            timeout_ms: 5_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchHeader {
    name: String,
    value: String,
}

impl FetchHeader {
    pub fn new(name: &str, value: &str, limits: &FetchLimits) -> Result<Self, FetchError> {
        validate_header_name(name, limits)?;
        validate_header_value(value, limits)?;
        Ok(Self {
            name: name.to_owned(),
            value: value.to_owned(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn validate(&self, limits: &FetchLimits) -> Result<(), FetchError> {
        validate_header_name(&self.name, limits)?;
        validate_header_value(&self.value, limits)
    }
}

fn validate_header_name(name: &str, limits: &FetchLimits) -> Result<(), FetchError> {
    if name.is_empty() || name.len() > limits.max_header_name_bytes {
        return Err(FetchError::InvalidHeader);
    }
    if !name.bytes().all(is_http_token_byte) {
        return Err(FetchError::InvalidHeader);
    }
    if is_forbidden_fetch_header(name) {
        return Err(FetchError::ForbiddenHeader);
    }
    Ok(())
}

fn validate_header_value(value: &str, limits: &FetchLimits) -> Result<(), FetchError> {
    if value.len() > limits.max_header_value_bytes
        || value
            .chars()
            .any(|c| c.is_control() || is_disallowed_format_or_control(c))
    {
        return Err(FetchError::InvalidHeader);
    }
    Ok(())
}

fn is_http_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn is_forbidden_fetch_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "host"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "keep-alive"
            | "upgrade"
            | "cookie"
            | "set-cookie"
            | "origin"
            | "referer"
            | "te"
            | "trailer"
    ) || lower.starts_with("proxy-")
        || lower.starts_with("sec-")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchRequest {
    pub url: NetUrl,
    pub method: FetchMethod,
    pub headers: Vec<FetchHeader>,
    pub body: Vec<u8>,
}

impl FetchRequest {
    pub fn new(url: NetUrl, method: FetchMethod, headers: Vec<FetchHeader>, body: Vec<u8>) -> Self {
        Self {
            url,
            method,
            headers,
            body,
        }
    }

    pub fn validate(&self, limits: &FetchLimits) -> Result<(), FetchError> {
        let scheme_len: usize = if self.url.is_plain_loopback() { 7 } else { 8 };
        let default_port = if self.url.is_plain_loopback() {
            80
        } else {
            443
        };
        let port_len = if self.url.port() == default_port {
            0
        } else {
            1 + self.url.port().to_string().len()
        };
        let approx_url_len = scheme_len
            .saturating_add(self.url.host().len())
            .saturating_add(port_len)
            .saturating_add(self.url.path_and_query().len());
        if approx_url_len > limits.max_url_bytes {
            return Err(FetchError::InvalidUrl);
        }
        if self.headers.len() > limits.max_headers {
            return Err(FetchError::QuotaExceeded);
        }
        for header in &self.headers {
            header.validate(limits)?;
        }
        if !self.method.allows_body() && !self.body.is_empty() {
            return Err(FetchError::BodyNotAllowed);
        }
        if self.body.len() > limits.max_request_body_bytes {
            return Err(FetchError::RequestTooLarge);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchResponseMeta {
    status: u16,
    content_type: Option<String>,
    body_len: u64,
}

impl FetchResponseMeta {
    pub fn new(
        status: u16,
        content_type: Option<String>,
        body_len: u64,
        limits: &FetchLimits,
    ) -> Result<Self, FetchError> {
        if !(100..=599).contains(&status) {
            return Err(FetchError::InvalidResponseMeta);
        }
        if body_len > limits.max_response_body_bytes as u64 {
            return Err(FetchError::ResponseTooLarge);
        }
        if let Some(ct) = content_type.as_deref() {
            if ct.is_empty() {
                return Err(FetchError::InvalidHeader);
            }
            validate_header_value(ct, limits)?;
        }
        Ok(Self {
            status,
            content_type,
            body_len,
        })
    }

    pub const fn status(&self) -> u16 {
        self.status
    }

    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    pub const fn body_len(&self) -> u64 {
        self.body_len
    }

    pub fn encode(&self) -> Result<Vec<u8>, FetchError> {
        let ct_bytes = self.content_type.as_deref().map_or(&[][..], str::as_bytes);
        let ct_len = u16::try_from(ct_bytes.len()).map_err(|_| FetchError::InvalidResponseMeta)?;
        let mut out = Vec::with_capacity(FETCH_META_HEADER_BYTES + ct_bytes.len());
        out.extend_from_slice(&FETCH_META_MAGIC);
        out.extend_from_slice(&self.status.to_le_bytes());
        out.extend_from_slice(&ct_len.to_le_bytes());
        out.extend_from_slice(&self.body_len.to_le_bytes());
        out.extend_from_slice(ct_bytes);
        Ok(out)
    }

    pub fn decode(bytes: &[u8], limits: &FetchLimits) -> Result<Self, FetchError> {
        if bytes.len() < FETCH_META_HEADER_BYTES || bytes[..4] != FETCH_META_MAGIC {
            return Err(FetchError::InvalidResponseMeta);
        }
        let status = u16::from_le_bytes([bytes[4], bytes[5]]);
        let ct_len = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
        let body_len = u64::from_le_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);
        let expected_len = FETCH_META_HEADER_BYTES
            .checked_add(ct_len)
            .ok_or(FetchError::InvalidResponseMeta)?;
        if bytes.len() != expected_len {
            return Err(FetchError::InvalidResponseMeta);
        }
        let content_type = if ct_len == 0 {
            None
        } else {
            let ct = std::str::from_utf8(&bytes[FETCH_META_HEADER_BYTES..])
                .map_err(|_| FetchError::InvalidResponseMeta)?;
            Some(ct.to_owned())
        };
        Self::new(status, content_type, body_len, limits)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchPoll {
    Pending,
    Ready {
        status: u16,
        content_type: Option<String>,
        body: Vec<u8>,
    },
    Failed(FetchError),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FetchStats {
    pub inflight_requests: usize,
    pub reserved_bytes: usize,
    pub total_completed: u64,
    pub total_failed: u64,
}

pub struct FetchOriginPolicy;

impl FetchOriginPolicy {
    pub fn resolve_url(raw: &str, origin: &VerifiedOrigin) -> Result<NetUrl, FetchError> {
        let candidate;
        let full = if raw.starts_with('/') {
            if origin.is_local() && !origin.as_str().starts_with("http://") {
                return Err(FetchError::UnauthorizedOrigin);
            }
            candidate = format!("{}{raw}", origin.as_str());
            &candidate
        } else {
            raw
        };
        NetUrl::parse_https_or_loopback_http(full).map_err(|_| FetchError::InvalidUrl)
    }

    pub fn is_same_origin(origin: &VerifiedOrigin, url: &NetUrl) -> bool {
        let target = if url.is_plain_loopback() {
            VerifiedOrigin::http_loopback(url.host(), Some(url.port()))
        } else {
            VerifiedOrigin::https(url.host(), Some(url.port()))
        };
        target.is_ok_and(|t| &t == origin)
    }

    pub fn authorize_resource(
        origin: &VerifiedOrigin,
        url: &NetUrl,
        public: bool,
    ) -> Result<(), FetchError> {
        if public && !origin.is_local() && !url.is_plain_loopback() {
            return Self::validate_destination(url);
        }
        Self::authorize(origin, &BTreeSet::new(), url)
    }

    pub fn authorize(
        origin: &VerifiedOrigin,
        grants: &BTreeSet<(String, u16)>,
        url: &NetUrl,
    ) -> Result<(), FetchError> {
        let same_origin = Self::is_same_origin(origin, url);
        if same_origin {
            if url.is_plain_loopback() {
                return Ok(());
            }
        } else {
            if url.is_plain_loopback() {
                return Err(FetchError::UnauthorizedOrigin);
            }
            if !grants.contains(&url.origin_key()) {
                return Err(FetchError::UnauthorizedOrigin);
            }
        }
        Self::validate_destination(url)
    }

    fn validate_destination(url: &NetUrl) -> Result<(), FetchError> {
        if let Ok(ip) = url.host().parse::<IpAddr>()
            && !is_public_ip(ip)
        {
            return Err(FetchError::BlockedDestination);
        }
        Ok(())
    }

    pub fn validate_resolved_ips(
        origin: &VerifiedOrigin,
        url: &NetUrl,
        ips: &[IpAddr],
    ) -> Result<(), FetchError> {
        if ips.is_empty() {
            return Err(FetchError::BlockedDestination);
        }
        if url.is_plain_loopback() {
            if !Self::is_same_origin(origin, url) || !ips.iter().all(IpAddr::is_loopback) {
                return Err(FetchError::BlockedDestination);
            }
            return Ok(());
        }
        Self::validate_public_ips(ips)
    }

    pub fn validate_public_ips(ips: &[IpAddr]) -> Result<(), FetchError> {
        if ips.is_empty() || ips.iter().any(|ip| !is_public_ip(*ip)) {
            return Err(FetchError::BlockedDestination);
        }
        Ok(())
    }
}

pub trait FetchDnsResolver: Send + Sync {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError>;
}

/// Cancellation shared between an executor and its transport. The interrupt hook
/// lets a transport wake blocked I/O without exposing native sockets in the protocol.
#[derive(Default)]
pub struct TransportCancel {
    cancelled: std::sync::atomic::AtomicBool,
    interrupt: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl TransportCancel {
    pub fn flag(&self) -> &std::sync::atomic::AtomicBool {
        &self.cancelled
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn cancel(&self) {
        let mut interrupt = self.interrupt.lock().unwrap_or_else(|e| e.into_inner());
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(interrupt) = interrupt.take() {
            interrupt();
        }
    }

    /// Register the interrupt and start nonblocking I/O atomically with respect
    /// to cancellation. The start closure must never block on I/O.
    pub fn start_interruptible<T>(
        &self,
        interrupt: impl FnOnce() + Send + 'static,
        start: impl FnOnce() -> T,
    ) -> Option<T> {
        let mut slot = self.interrupt.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_cancelled() || slot.is_some() {
            return None;
        }
        *slot = Some(Box::new(interrupt));
        Some(start())
    }

    /// Release any transport resource retained by the interruption hook.
    pub fn clear_interrupt(&self) {
        self.interrupt
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }

    /// Ensure the hook is removed on every exit (including unwinding).
    pub fn finish_on_drop(&self) -> impl Drop + '_ {
        struct Finish<'a>(&'a TransportCancel);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.clear_interrupt();
            }
        }
        Finish(self)
    }
}

pub trait FetchTransport: Send + Sync {
    fn send_fetch(
        &self,
        resolved: std::net::SocketAddr,
        req: &FetchRequest,
        limits: FetchLimits,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError>;

    fn send_fetch_cancellable(
        &self,
        resolved: std::net::SocketAddr,
        req: &FetchRequest,
        limits: FetchLimits,
        cancelled: &TransportCancel,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        self.send_fetch(resolved, req, limits, cancelled.flag())
    }
}

pub trait FetchBridge {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<NetUrl, FetchError> {
        NetUrl::parse_https_or_loopback_http(raw).map_err(|_| FetchError::InvalidUrl)
    }
    fn start_fetch(
        &mut self,
        session: SessionId,
        req: FetchRequest,
    ) -> Result<FetchRequestId, FetchError>;
    fn poll_fetch(
        &mut self,
        session: SessionId,
        request: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError>;
    fn cancel_fetch(
        &mut self,
        session: SessionId,
        request: FetchRequestId,
    ) -> Result<bool, FetchError>;
}

// ---------------------------------------------------------------------------
// Servicios locales efímeros (SRV01): strictly `127.0.0.1:<port >= 1024>`.
// ---------------------------------------------------------------------------

pub const LOCAL_PORT_MIN: u16 = 1024;
pub const LOCAL_SERVER_MAX_BIND_HOST_BYTES: usize = 64;
pub const LOCAL_SERVER_MAX_LISTENERS_PER_SESSION: usize = 2;
pub const LOCAL_SERVER_MAX_LISTENERS_TOTAL: usize = 8;
pub const LOCAL_SERVER_MAX_CONNS_PER_LISTENER: usize = 8;
pub const LOCAL_SERVER_MAX_CONNS_TOTAL: usize = 32;
pub const LOCAL_SERVER_MAX_CHUNK_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalListenerId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalConnId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalServerError {
    InvalidLimits,
    ForbiddenBindHost,
    ForbiddenPort,
    ConsentRequired,
    AirgapBlocked,
    QuotaExceeded,
    BindFailed,
    NotFound,
    WrongOwner,
    StaleGeneration,
    ChunkTooLarge,
    Closed,
    IoFailed,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalBindAddr {
    port: u16,
}

impl LocalBindAddr {
    /// Valida estrictamente que el host sea exactamente `"127.0.0.1"` y el puerto `>= 1024`.
    pub fn parse(host: &str, port: u16) -> Result<Self, LocalServerError> {
        if host.is_empty() || host.len() > LOCAL_SERVER_MAX_BIND_HOST_BYTES || host != "127.0.0.1" {
            return Err(LocalServerError::ForbiddenBindHost);
        }
        if port < LOCAL_PORT_MIN {
            return Err(LocalServerError::ForbiddenPort);
        }
        Ok(Self { port })
    }

    pub fn port(self) -> u16 {
        self.port
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalServerLimits {
    pub max_listeners_per_session: usize,
    pub max_listeners_total: usize,
    pub max_conns_per_listener: usize,
    pub max_conns_total: usize,
    pub max_chunk_bytes: usize,
}

impl Default for LocalServerLimits {
    fn default() -> Self {
        Self {
            max_listeners_per_session: LOCAL_SERVER_MAX_LISTENERS_PER_SESSION,
            max_listeners_total: LOCAL_SERVER_MAX_LISTENERS_TOTAL,
            max_conns_per_listener: LOCAL_SERVER_MAX_CONNS_PER_LISTENER,
            max_conns_total: LOCAL_SERVER_MAX_CONNS_TOTAL,
            max_chunk_bytes: LOCAL_SERVER_MAX_CHUNK_BYTES,
        }
    }
}

impl LocalServerLimits {
    pub fn new(
        max_listeners_per_session: usize,
        max_listeners_total: usize,
        max_conns_per_listener: usize,
        max_conns_total: usize,
        max_chunk_bytes: usize,
    ) -> Result<Self, LocalServerError> {
        if max_listeners_per_session == 0
            || max_listeners_total == 0
            || max_listeners_per_session > max_listeners_total
            || max_conns_per_listener == 0
            || max_conns_total == 0
            || max_conns_per_listener > max_conns_total
            || max_chunk_bytes == 0
            || max_chunk_bytes > LOCAL_SERVER_MAX_CHUNK_BYTES
        {
            return Err(LocalServerError::InvalidLimits);
        }
        Ok(Self {
            max_listeners_per_session,
            max_listeners_total,
            max_conns_per_listener,
            max_conns_total,
            max_chunk_bytes,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalServerStats {
    pub active_listeners: usize,
    pub active_conns: usize,
    pub total_bytes_rx: u64,
    pub total_bytes_tx: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalServerAcceptPoll {
    None,
    Accepted(LocalConnId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalServerRecvPoll {
    Empty,
    Data(Vec<u8>),
    Closed,
}

pub trait LocalServerBridge {
    fn listen(
        &mut self,
        session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<LocalListenerId, LocalServerError>;
    fn accept(
        &mut self,
        session: SessionId,
        listener: LocalListenerId,
    ) -> Result<LocalServerAcceptPoll, LocalServerError>;
    fn recv(
        &mut self,
        session: SessionId,
        conn: LocalConnId,
        max_len: usize,
    ) -> Result<LocalServerRecvPoll, LocalServerError>;
    fn send(
        &mut self,
        session: SessionId,
        conn: LocalConnId,
        data: &[u8],
    ) -> Result<usize, LocalServerError>;
    fn close_conn(
        &mut self,
        session: SessionId,
        conn: LocalConnId,
    ) -> Result<bool, LocalServerError>;
    fn close_listener(
        &mut self,
        session: SessionId,
        listener: LocalListenerId,
    ) -> Result<bool, LocalServerError>;
}

/// Instantánea de actividad de aplicación para el host. Sin rutas ni cabeceras.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkRow {
    pub requests: u64,
    pub channels: u64,
    pub sent: u64,
    pub received: u64,
    pub rejected: u64,
    pub reason: Option<&'static str>,
    pub blocked: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkPanel {
    pub origins: std::collections::BTreeMap<String, NetworkRow>,
    pub other: NetworkRow,
    pub threshold: Option<u64>,
    pub bytes: u64,
}
#[derive(Clone, Debug)]
pub enum NetworkAction {
    Clear,
    Threshold(Option<u64>),
    Block(String, bool),
}

pub fn network_origin_key(scheme: &str, host: &str, port: u16) -> String {
    let host = host.trim_end_matches('.');
    if host.contains(':') {
        format!("{scheme}://[{host}]:{port}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

impl NetUrl {
    pub fn network_origin(&self) -> String {
        network_origin_key(
            if self.is_plain_loopback() {
                "http"
            } else {
                "https"
            },
            self.host(),
            self.port(),
        )
    }
}
