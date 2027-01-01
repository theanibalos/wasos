//! Cliente WebSocket RFC 6455 sobre TCP loopback o TLS (`rustls`), sin dependencias nuevas.

use crate::HttpsClient;
use rustls::{ClientConnection, StreamOwned};
use rustls_pki_types::ServerName;
use std::io::{ErrorKind, Read, Write};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use wasos_protocol::{
    HttpsLimits, TransportCancel, WsConnection, WsError, WsLimits, WsMessage, WsMessageKind,
    WsTransport, WsUrl,
};

const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const IO_POLL_TIMEOUT_MS: u64 = 20;

fn secure_random_bytes(out: &mut [u8]) -> Result<(), WsError> {
    crate::tls_crypto_provider()
        .secure_random
        .fill(out)
        .map_err(|_| WsError::TransportFailed)
}

pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0x00);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn compute_accept_key(client_key: &str) -> String {
    let mut input = Vec::with_capacity(client_key.len() + WS_GUID.len());
    input.extend_from_slice(client_key.as_bytes());
    input.extend_from_slice(WS_GUID);
    base64_encode(&sha1_digest(&input))
}

/// Transporte WebSocket RFC 6455 (loopback `ws://` o TLS `wss://`) desacoplado de `HttpsService`.
#[derive(Clone)]
pub struct OwnedWsTransport {
    pub(crate) trusted_cas: Vec<Vec<u8>>,
    pub(crate) limits: HttpsLimits,
}

impl WsTransport for OwnedWsTransport {
    fn connect(
        &self,
        resolved: SocketAddr,
        url: &WsUrl,
        ws_limits: WsLimits,
        cancelled: &AtomicBool,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        self.connect_inner(resolved, url, ws_limits, cancelled, None)
    }

    fn connect_cancellable(
        &self,
        resolved: SocketAddr,
        url: &WsUrl,
        ws_limits: WsLimits,
        cancelled: &TransportCancel,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        self.connect_inner(resolved, url, ws_limits, cancelled.flag(), Some(cancelled))
    }
}

impl OwnedWsTransport {
    fn connect_inner(
        &self,
        resolved: SocketAddr,
        url: &WsUrl,
        ws_limits: WsLimits,
        cancelled: &AtomicBool,
        interrupt: Option<&TransportCancel>,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        if cancelled.load(Ordering::Acquire) {
            return Err(WsError::Cancelled);
        }
        url.validate_len(&ws_limits)?;

        let timeout_ms = ws_limits.timeout_ms.min(self.limits.timeout_ms);
        let timeout = Duration::from_millis(timeout_ms);
        let poll_timeout = Duration::from_millis(IO_POLL_TIMEOUT_MS.min(timeout_ms));
        let mut nonce = [0u8; 16];
        secure_random_bytes(&mut nonce)?;
        let client_key = base64_encode(&nonce);

        if url.is_plain_loopback() {
            if !resolved.ip().is_loopback() {
                return Err(WsError::BlockedDestination);
            }
            let mut tcp = crate::connect_cancel::connect(resolved, timeout, cancelled, interrupt)
                .map_err(|_| WsError::TransportFailed)?;
            tcp.set_read_timeout(Some(timeout))
                .map_err(|_| WsError::TransportFailed)?;
            tcp.set_write_timeout(Some(timeout))
                .map_err(|_| WsError::TransportFailed)?;
            let leftover = perform_ws_handshake(
                &mut tcp,
                url,
                self.limits.max_header_bytes,
                &client_key,
                cancelled,
            )?;
            tcp.set_read_timeout(Some(poll_timeout))
                .map_err(|_| WsError::TransportFailed)?;
            Ok(Box::new(StreamWsConnection::new(
                tcp,
                leftover,
                ws_limits.max_message_bytes,
            )))
        } else {
            if !crate::route::public(resolved) {
                return Err(WsError::BlockedDestination);
            }
            let refs: Vec<&[u8]> = self.trusted_cas.iter().map(Vec::as_slice).collect();
            let client =
                HttpsClient::new(&refs, self.limits).map_err(|_| WsError::TransportFailed)?;
            let server_name = ServerName::try_from(url.host().to_owned())
                .map_err(|_| WsError::TransportFailed)?;
            let tcp = crate::connect_cancel::connect(resolved, timeout, cancelled, interrupt)
                .map_err(|_| WsError::TransportFailed)?;
            tcp.set_read_timeout(Some(timeout))
                .map_err(|_| WsError::TransportFailed)?;
            tcp.set_write_timeout(Some(timeout))
                .map_err(|_| WsError::TransportFailed)?;
            let conn = ClientConnection::new(Arc::clone(&client.config), server_name)
                .map_err(|_| WsError::TransportFailed)?;
            let mut tls = StreamOwned::new(conn, tcp);
            let leftover = perform_ws_handshake(
                &mut tls,
                url,
                self.limits.max_header_bytes,
                &client_key,
                cancelled,
            )?;
            tls.get_ref()
                .set_read_timeout(Some(poll_timeout))
                .map_err(|_| WsError::TransportFailed)?;
            Ok(Box::new(StreamWsConnection::new(
                tls,
                leftover,
                ws_limits.max_message_bytes,
            )))
        }
    }
}

pub fn perform_ws_handshake<S: Read + Write>(
    stream: &mut S,
    url: &WsUrl,
    max_header_bytes: usize,
    client_key: &str,
    cancelled: &AtomicBool,
) -> Result<Vec<u8>, WsError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(WsError::Cancelled);
    }
    let is_default_port = (!url.is_plain_loopback() && url.port() == 443)
        || (url.is_plain_loopback() && url.port() == 80);
    let host_hdr = if is_default_port {
        url.host().to_owned()
    } else {
        format!("{}:{}", url.host(), url.port())
    };
    let req = format!(
        "GET {} HTTP/1.1\r\n\
         Host: {host_hdr}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {client_key}\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n",
        url.path_and_query()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|_| WsError::TransportFailed)?;
    stream.flush().map_err(|_| WsError::TransportFailed)?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(WsError::Cancelled);
        }
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() >= max_header_bytes {
            return Err(WsError::HandshakeFailed);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(WsError::HandshakeFailed),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                return Err(WsError::Timeout);
            }
            Err(_) => return Err(WsError::TransportFailed),
        }
    };
    if header_end > max_header_bytes {
        return Err(WsError::HandshakeFailed);
    }

    let text = std::str::from_utf8(&buf[..header_end]).map_err(|_| WsError::HandshakeFailed)?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().ok_or(WsError::HandshakeFailed)?;
    let mut status_parts = status_line.splitn(3, ' ');
    let version = status_parts.next().ok_or(WsError::HandshakeFailed)?;
    let status = status_parts.next().ok_or(WsError::HandshakeFailed)?;
    if version != "HTTP/1.1" || status != "101" {
        return Err(WsError::HandshakeFailed);
    }

    let expected_accept = compute_accept_key(client_key);
    let mut upgrade_ok = false;
    let mut connection_ok = false;
    let mut accept_ok = false;

    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(WsError::HandshakeFailed);
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("upgrade") {
            upgrade_ok = value.eq_ignore_ascii_case("websocket");
        } else if name.eq_ignore_ascii_case("connection") {
            connection_ok = value
                .split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("upgrade"));
        } else if name.eq_ignore_ascii_case("sec-websocket-accept") {
            accept_ok = value == expected_accept;
        }
    }

    if !upgrade_ok || !connection_ok || !accept_ok {
        return Err(WsError::HandshakeFailed);
    }

    Ok(buf[header_end + 4..].to_vec())
}

pub struct StreamWsConnection<S: Read + Write + Send> {
    stream: S,
    leftover: Vec<u8>,
    leftover_pos: usize,
    max_message_bytes: usize,
    closed: bool,
    frag_kind: Option<WsMessageKind>,
    frag_buf: Vec<u8>,
}

impl<S: Read + Write + Send> StreamWsConnection<S> {
    pub fn new(stream: S, leftover: Vec<u8>, max_message_bytes: usize) -> Self {
        Self {
            stream,
            leftover,
            leftover_pos: 0,
            max_message_bytes,
            closed: false,
            frag_kind: None,
            frag_buf: Vec::new(),
        }
    }

    fn read_bytes_or_none(
        &mut self,
        buf: &mut [u8],
        allow_block_none: bool,
    ) -> Result<bool, WsError> {
        let mut filled = 0;
        let mut stalls = 0u32;
        while filled < buf.len() {
            if self.leftover_pos < self.leftover.len() {
                let avail = &self.leftover[self.leftover_pos..];
                let take = avail.len().min(buf.len() - filled);
                buf[filled..filled + take].copy_from_slice(&avail[..take]);
                self.leftover_pos += take;
                filled += take;
                if self.leftover_pos == self.leftover.len() {
                    self.leftover.clear();
                    self.leftover_pos = 0;
                }
                continue;
            }
            match self.stream.read(&mut buf[filled..]) {
                Ok(0) => return Err(WsError::Closed),
                Ok(n) => {
                    filled += n;
                    stalls = 0;
                }
                Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                    if allow_block_none && filled == 0 {
                        return Ok(false);
                    }
                    stalls = stalls.saturating_add(1);
                    if stalls >= 250 {
                        self.closed = true;
                        return Err(WsError::Timeout);
                    }
                }
                Err(_) => return Err(WsError::TransportFailed),
            }
        }
        Ok(true)
    }

    fn send_masked_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), WsError> {
        let mut mask = [0u8; 4];
        secure_random_bytes(&mut mask)?;

        let mut header = Vec::with_capacity(14);
        header.push(0x80 | (opcode & 0x0f));
        let len = payload.len();
        if len <= 125 {
            header.push(0x80 | (len as u8));
        } else if len <= u16::MAX as usize {
            header.push(0x80 | 126);
            header.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            header.push(0x80 | 127);
            header.extend_from_slice(&(len as u64).to_be_bytes());
        }
        header.extend_from_slice(&mask);

        self.stream
            .write_all(&header)
            .map_err(|_| WsError::TransportFailed)?;
        if !payload.is_empty() {
            let mut masked = Vec::with_capacity(payload.len());
            for (i, &b) in payload.iter().enumerate() {
                masked.push(b ^ mask[i & 3]);
            }
            self.stream
                .write_all(&masked)
                .map_err(|_| WsError::TransportFailed)?;
        }
        self.stream.flush().map_err(|_| WsError::TransportFailed)?;
        Ok(())
    }
}

impl<S: Read + Write + Send> WsConnection for StreamWsConnection<S> {
    fn send_message(&mut self, msg: &WsMessage) -> Result<(), WsError> {
        if self.closed {
            return Err(WsError::Closed);
        }
        if msg.payload.len() > self.max_message_bytes {
            return Err(WsError::MessageTooLarge);
        }
        if msg.kind == WsMessageKind::Text && std::str::from_utf8(&msg.payload).is_err() {
            return Err(WsError::InvalidMessage);
        }
        let opcode = match msg.kind {
            WsMessageKind::Text => 0x1,
            WsMessageKind::Binary => 0x2,
        };
        self.send_masked_frame(opcode, &msg.payload)
    }

    fn recv_message(&mut self, max_bytes: usize) -> Result<Option<WsMessage>, WsError> {
        if self.closed {
            return Err(WsError::Closed);
        }
        let cap = max_bytes.min(self.max_message_bytes);
        loop {
            let mut hdr = [0u8; 2];
            if !self.read_bytes_or_none(&mut hdr, true)? {
                return Ok(None);
            }
            let fin = (hdr[0] & 0x80) != 0;
            let rsv = hdr[0] & 0x70;
            let opcode = hdr[0] & 0x0f;
            let masked = (hdr[1] & 0x80) != 0;
            let len7 = hdr[1] & 0x7f;

            // RFC 6455: sin extensiones negociadas RSV debe ser 0 y el servidor nunca enmascara.
            if rsv != 0 || masked {
                self.closed = true;
                return Err(WsError::InvalidFrame);
            }

            let is_control = (opcode & 0x08) != 0;
            if is_control && (!fin || len7 > 125) {
                self.closed = true;
                return Err(WsError::InvalidFrame);
            }

            let payload_len: u64 = match len7 {
                0..=125 => u64::from(len7),
                126 => {
                    let mut ext = [0u8; 2];
                    let _ = self.read_bytes_or_none(&mut ext, false)?;
                    let v = u16::from_be_bytes(ext);
                    if v < 126 {
                        self.closed = true;
                        return Err(WsError::InvalidFrame);
                    }
                    u64::from(v)
                }
                127 => {
                    let mut ext = [0u8; 8];
                    let _ = self.read_bytes_or_none(&mut ext, false)?;
                    let v = u64::from_be_bytes(ext);
                    if (v >> 63) != 0 || v < 65_536 {
                        self.closed = true;
                        return Err(WsError::InvalidFrame);
                    }
                    v
                }
                _ => unreachable!(),
            };

            if payload_len > cap as u64 {
                self.closed = true;
                return Err(WsError::MessageTooLarge);
            }
            let len = payload_len as usize;
            let mut payload = vec![0u8; len];
            if len > 0 {
                let _ = self.read_bytes_or_none(&mut payload, false)?;
            }

            match opcode {
                0x8 => {
                    // Close frame
                    let _ = self.send_masked_frame(0x8, &[]);
                    self.closed = true;
                    return Err(WsError::Closed);
                }
                0x9 => {
                    // Ping -> Pong
                    let _ = self.send_masked_frame(0xA, &payload);
                }
                0xA => {
                    // Pong -> ignorar
                }
                0x1 | 0x2 => {
                    if self.frag_kind.is_some() {
                        self.closed = true;
                        return Err(WsError::InvalidFrame);
                    }
                    let kind = if opcode == 0x1 {
                        WsMessageKind::Text
                    } else {
                        WsMessageKind::Binary
                    };
                    if fin {
                        if kind == WsMessageKind::Text && std::str::from_utf8(&payload).is_err() {
                            self.closed = true;
                            return Err(WsError::InvalidMessage);
                        }
                        return Ok(Some(WsMessage { kind, payload }));
                    }
                    self.frag_kind = Some(kind);
                    self.frag_buf = payload;
                }
                0x0 => {
                    let Some(kind) = self.frag_kind else {
                        self.closed = true;
                        return Err(WsError::InvalidFrame);
                    };
                    let next_len = self.frag_buf.len().saturating_add(payload.len());
                    if next_len > cap {
                        self.closed = true;
                        return Err(WsError::MessageTooLarge);
                    }
                    self.frag_buf.extend_from_slice(&payload);
                    if fin {
                        let complete = std::mem::take(&mut self.frag_buf);
                        self.frag_kind = None;
                        if kind == WsMessageKind::Text && std::str::from_utf8(&complete).is_err() {
                            self.closed = true;
                            return Err(WsError::InvalidMessage);
                        }
                        return Ok(Some(WsMessage {
                            kind,
                            payload: complete,
                        }));
                    }
                }
                _ => {
                    self.closed = true;
                    return Err(WsError::InvalidFrame);
                }
            }
        }
    }

    fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.send_masked_frame(0x8, &[]);
        }
    }
}
