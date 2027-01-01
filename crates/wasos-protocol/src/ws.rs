use crate::kernel::SessionId;
use crate::net::is_public_ip;
use crate::shell::{VerifiedOrigin, is_disallowed_format_or_control};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::AtomicBool;

pub const WS_MAX_URL_BYTES: usize = 4096;
pub const WS_MAX_MESSAGE_BYTES: usize = 256 * 1024;
pub const WS_MAX_CHANNELS_PER_SESSION: usize = 8;
pub const WS_MAX_CHANNELS_TOTAL: usize = 32;
pub const WS_MAX_QUEUE_MESSAGES: usize = 64;
pub const WS_MAX_QUEUE_BYTES: usize = 1024 * 1024;
pub const WS_MAX_TIMEOUT_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WsChannelId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum WsMessageKind {
    Text = 1,
    Binary = 2,
}

impl WsMessageKind {
    pub const fn from_i32(value: i32) -> Result<Self, WsError> {
        match value {
            1 => Ok(Self::Text),
            2 => Ok(Self::Binary),
            _ => Err(WsError::InvalidMessage),
        }
    }

    pub const fn from_u8(value: u8) -> Result<Self, WsError> {
        match value {
            1 => Ok(Self::Text),
            2 => Ok(Self::Binary),
            _ => Err(WsError::InvalidMessage),
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WsMessage {
    pub kind: WsMessageKind,
    pub payload: Vec<u8>,
}

impl WsMessage {
    pub fn text(payload: Vec<u8>) -> Self {
        Self {
            kind: WsMessageKind::Text,
            payload,
        }
    }

    pub fn binary(payload: Vec<u8>) -> Self {
        Self {
            kind: WsMessageKind::Binary,
            payload,
        }
    }

    pub fn validate(&self, limits: &WsLimits) -> Result<(), WsError> {
        if self.payload.len() > limits.max_message_bytes {
            return Err(WsError::MessageTooLarge);
        }
        if self.kind == WsMessageKind::Text && std::str::from_utf8(&self.payload).is_err() {
            return Err(WsError::InvalidMessage);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsError {
    InvalidLimits,
    InvalidUrl,
    InvalidFrame,
    InvalidMessage,
    MessageTooLarge,
    QueueFull,
    QuotaExceeded,
    UnauthorizedOrigin,
    BlockedDestination,
    WrongOwner,
    NotFound,
    NotOpen,
    StaleGeneration,
    Cancelled,
    Timeout,
    Unavailable,
    TransportFailed,
    HandshakeFailed,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WsLimits {
    pub max_url_bytes: usize,
    pub max_message_bytes: usize,
    pub max_channels_per_session: usize,
    pub max_channels_total: usize,
    pub max_rx_queue_messages: usize,
    pub max_rx_queue_bytes: usize,
    pub max_tx_queue_messages: usize,
    pub max_tx_queue_bytes: usize,
    pub timeout_ms: u64,
}

impl WsLimits {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        max_url_bytes: usize,
        max_message_bytes: usize,
        max_channels_per_session: usize,
        max_channels_total: usize,
        max_rx_queue_messages: usize,
        max_rx_queue_bytes: usize,
        max_tx_queue_messages: usize,
        max_tx_queue_bytes: usize,
        timeout_ms: u64,
    ) -> Result<Self, WsError> {
        if max_url_bytes == 0
            || max_url_bytes > WS_MAX_URL_BYTES
            || max_message_bytes == 0
            || max_message_bytes > WS_MAX_MESSAGE_BYTES
            || max_channels_per_session == 0
            || max_channels_total == 0
            || max_channels_per_session > max_channels_total
            || max_channels_per_session > WS_MAX_CHANNELS_PER_SESSION
            || max_channels_total > WS_MAX_CHANNELS_TOTAL
            || max_rx_queue_messages == 0
            || max_rx_queue_messages > WS_MAX_QUEUE_MESSAGES
            || max_rx_queue_bytes == 0
            || max_rx_queue_bytes > WS_MAX_QUEUE_BYTES
            || max_tx_queue_messages == 0
            || max_tx_queue_messages > WS_MAX_QUEUE_MESSAGES
            || max_tx_queue_bytes == 0
            || max_tx_queue_bytes > WS_MAX_QUEUE_BYTES
            || timeout_ms == 0
            || timeout_ms > WS_MAX_TIMEOUT_MS
        {
            return Err(WsError::InvalidLimits);
        }
        Ok(Self {
            max_url_bytes,
            max_message_bytes,
            max_channels_per_session,
            max_channels_total,
            max_rx_queue_messages,
            max_rx_queue_bytes,
            max_tx_queue_messages,
            max_tx_queue_bytes,
            timeout_ms,
        })
    }
}

impl Default for WsLimits {
    fn default() -> Self {
        Self {
            max_url_bytes: 1024,
            max_message_bytes: 64 * 1024,
            max_channels_per_session: 4,
            max_channels_total: 16,
            max_rx_queue_messages: 32,
            max_rx_queue_bytes: 256 * 1024,
            max_tx_queue_messages: 32,
            max_tx_queue_bytes: 256 * 1024,
            timeout_ms: 5_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WsStats {
    pub active_channels: usize,
    pub rx_queued_bytes: usize,
    pub tx_queued_bytes: usize,
    pub total_sent: u64,
    pub total_received: u64,
    pub total_failed: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsPoll {
    Pending,
    Message(WsMessage),
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WsUrl {
    host: String,
    port: u16,
    path_and_query: String,
    plain_loopback: bool,
}

impl WsUrl {
    pub fn parse(raw: &str) -> Result<Self, WsError> {
        if raw.is_empty()
            || raw.len() > WS_MAX_URL_BYTES
            || raw
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || is_disallowed_format_or_control(c))
        {
            return Err(WsError::InvalidUrl);
        }
        let Some((scheme, rest)) = raw.split_once("://") else {
            return Err(WsError::InvalidUrl);
        };
        let is_plain_ws = if scheme.eq_ignore_ascii_case("wss") {
            false
        } else if scheme.eq_ignore_ascii_case("ws") {
            true
        } else {
            return Err(WsError::InvalidUrl);
        };
        let default_port = if is_plain_ws { 80 } else { 443 };
        let (authority, raw_tail) = match rest.find(['/', '?', '#']) {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, ""),
        };
        if raw_tail.contains('#') || raw_tail.contains('\\') {
            return Err(WsError::InvalidUrl);
        }
        let path_and_query = if raw_tail.is_empty() {
            "/".to_owned()
        } else if raw_tail.starts_with('/') {
            raw_tail.to_owned()
        } else {
            format!("/{raw_tail}")
        };
        if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
            return Err(WsError::InvalidUrl);
        }

        let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
            let Some((ip_str, port_part)) = after_bracket.split_once(']') else {
                return Err(WsError::InvalidUrl);
            };
            let ip: Ipv6Addr = ip_str.parse().map_err(|_| WsError::InvalidUrl)?;
            let port = parse_optional_port(port_part, default_port)?;
            (ip.to_string(), port)
        } else {
            let (host_raw, port) = match authority.split_once(':') {
                Some((h, p)) => (h, parse_port_digits(p)?),
                None => (authority, default_port),
            };
            if host_raw.is_empty() || host_raw.len() > 253 {
                return Err(WsError::InvalidUrl);
            }
            let normalized = if let Ok(v4) = host_raw.parse::<Ipv4Addr>() {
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
                        return Err(WsError::InvalidUrl);
                    }
                }
                lower
            };
            (normalized, port)
        };

        if is_plain_ws && host != "localhost" && host != "127.0.0.1" {
            return Err(WsError::InvalidUrl);
        }

        Ok(Self {
            host,
            port,
            path_and_query,
            plain_loopback: is_plain_ws,
        })
    }

    pub fn validate_len(&self, limits: &WsLimits) -> Result<(), WsError> {
        let scheme_len: usize = if self.plain_loopback { 5 } else { 6 };
        let default_port = if self.plain_loopback { 80 } else { 443 };
        let port_len = if self.port == default_port {
            0
        } else {
            1 + self.port.to_string().len()
        };
        let approx_len = scheme_len
            .saturating_add(self.host.len())
            .saturating_add(port_len)
            .saturating_add(self.path_and_query.len());
        if approx_len > limits.max_url_bytes {
            return Err(WsError::InvalidUrl);
        }
        Ok(())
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

fn parse_optional_port(rest: &str, default_port: u16) -> Result<u16, WsError> {
    if rest.is_empty() {
        return Ok(default_port);
    }
    let Some(digits) = rest.strip_prefix(':') else {
        return Err(WsError::InvalidUrl);
    };
    parse_port_digits(digits)
}

fn parse_port_digits(digits: &str) -> Result<u16, WsError> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(WsError::InvalidUrl);
    }
    let port: u16 = digits.parse().map_err(|_| WsError::InvalidUrl)?;
    if port == 0 {
        return Err(WsError::InvalidUrl);
    }
    Ok(port)
}

pub struct WsOriginPolicy;

impl WsOriginPolicy {
    pub fn resolve_url(raw: &str, origin: &VerifiedOrigin) -> Result<WsUrl, WsError> {
        let candidate;
        let full = if raw.starts_with('/') {
            let origin_str = origin.as_str();
            if let Some(rest) = origin_str.strip_prefix("https://") {
                candidate = format!("wss://{rest}{raw}");
                &candidate
            } else if let Some(rest) = origin_str.strip_prefix("http://") {
                candidate = format!("ws://{rest}{raw}");
                &candidate
            } else {
                return Err(WsError::UnauthorizedOrigin);
            }
        } else {
            raw
        };
        WsUrl::parse(full)
    }

    pub fn is_same_origin(origin: &VerifiedOrigin, url: &WsUrl) -> bool {
        let target = if url.is_plain_loopback() {
            VerifiedOrigin::http_loopback(url.host(), Some(url.port()))
        } else {
            VerifiedOrigin::https(url.host(), Some(url.port()))
        };
        target.is_ok_and(|t| &t == origin)
    }

    pub fn authorize_public(origin: &VerifiedOrigin, url: &WsUrl) -> Result<(), WsError> {
        if origin.is_local() || url.is_plain_loopback() {
            return Err(WsError::UnauthorizedOrigin);
        }
        Self::validate_destination(url)
    }

    pub fn authorize(
        origin: &VerifiedOrigin,
        grants: &BTreeSet<(String, u16)>,
        url: &WsUrl,
    ) -> Result<(), WsError> {
        let same_origin = Self::is_same_origin(origin, url);
        if same_origin {
            if url.is_plain_loopback() {
                return Ok(());
            }
        } else {
            if url.is_plain_loopback() {
                return Err(WsError::UnauthorizedOrigin);
            }
            if !grants.contains(&url.origin_key()) {
                return Err(WsError::UnauthorizedOrigin);
            }
        }
        Self::validate_destination(url)
    }

    fn validate_destination(url: &WsUrl) -> Result<(), WsError> {
        if let Ok(ip) = url.host().parse::<IpAddr>()
            && !is_public_ip(ip)
        {
            return Err(WsError::BlockedDestination);
        }
        Ok(())
    }

    pub fn validate_resolved_ips(
        origin: &VerifiedOrigin,
        url: &WsUrl,
        ips: &[IpAddr],
    ) -> Result<(), WsError> {
        if ips.is_empty() {
            return Err(WsError::BlockedDestination);
        }
        if url.is_plain_loopback() {
            if !Self::is_same_origin(origin, url) || !ips.iter().all(IpAddr::is_loopback) {
                return Err(WsError::BlockedDestination);
            }
            return Ok(());
        }
        if ips.iter().any(|ip| !is_public_ip(*ip)) {
            return Err(WsError::BlockedDestination);
        }
        Ok(())
    }
}

pub trait WsConnection: Send {
    fn send_message(&mut self, msg: &WsMessage) -> Result<(), WsError>;
    fn recv_message(&mut self, max_bytes: usize) -> Result<Option<WsMessage>, WsError>;
    fn close(&mut self);
}

pub trait WsTransport: Send + Sync {
    fn connect(
        &self,
        resolved: SocketAddr,
        url: &WsUrl,
        limits: WsLimits,
        cancelled: &AtomicBool,
    ) -> Result<Box<dyn WsConnection>, WsError>;

    fn connect_cancellable(
        &self,
        resolved: SocketAddr,
        url: &WsUrl,
        limits: WsLimits,
        cancelled: &crate::net::TransportCancel,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        self.connect(resolved, url, limits, cancelled.flag())
    }
}

pub trait WsBridge {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<WsUrl, WsError> {
        WsUrl::parse(raw)
    }
    fn open_ws(&mut self, session: SessionId, url: WsUrl) -> Result<WsChannelId, WsError>;
    fn send_ws(
        &mut self,
        session: SessionId,
        channel: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError>;
    fn recv_ws(
        &mut self,
        session: SessionId,
        channel: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError>;
    fn close_ws(&mut self, session: SessionId, channel: WsChannelId) -> Result<bool, WsError>;
}
