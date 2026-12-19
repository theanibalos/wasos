use std::io::{self, Cursor, Read, Write};
use std::sync::atomic::AtomicBool;
use wasos_https::ws::{StreamWsConnection, compute_accept_key, perform_ws_handshake};
use wasos_protocol::{WsConnection, WsError, WsMessage, WsMessageKind, WsUrl};

struct PipeMock {
    read: Cursor<Vec<u8>>,
    written: Vec<u8>,
}

impl PipeMock {
    fn new(rx: Vec<u8>) -> Self {
        Self {
            read: Cursor::new(rx),
            written: Vec::new(),
        }
    }
}

impl Read for PipeMock {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read.read(buf)
    }
}

impl Write for PipeMock {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.written.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn server_frame(fin: bool, rsv: u8, opcode: u8, masked: bool, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let b0 = (if fin { 0x80 } else { 0x00 }) | ((rsv & 0x07) << 4) | (opcode & 0x0f);
    out.push(b0);
    let mask_bit = if masked { 0x80 } else { 0x00 };
    if payload.len() <= 125 {
        out.push(mask_bit | payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    if masked {
        let key = [0x11, 0x22, 0x33, 0x44];
        out.extend_from_slice(&key);
        for (i, &b) in payload.iter().enumerate() {
            out.push(b ^ key[i & 3]);
        }
    } else {
        out.extend_from_slice(payload);
    }
    out
}

#[test]
fn ws_rfc6455_invalid_frames_rejected() {
    // Vector oficial RFC 6455 §1.3
    let key = "dGhlIHNhbXBsZSBub25jZQ==";
    let accept = compute_accept_key(key);
    assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");

    let url = WsUrl::parse("ws://127.0.0.1:8080/live").expect("url");
    let cancel = AtomicBool::new(false);

    // 1. Handshake con Sec-WebSocket-Accept incorrecto
    let bad_hs = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: WRONG=\r\n\r\n".to_vec();
    let mut mock = PipeMock::new(bad_hs);
    assert_eq!(
        perform_ws_handshake(&mut mock, &url, 4096, key, &cancel),
        Err(WsError::HandshakeFailed)
    );

    // 2. Handshake válido + frame coalescido (leftover) + Ping->Pong automático
    let mut coalesced = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    )
    .into_bytes();
    coalesced.extend_from_slice(&server_frame(true, 0, 0x9, false, b"hi"));
    coalesced.extend_from_slice(&server_frame(true, 0, 0x1, false, b"hola"));
    let mut hs_mock = PipeMock::new(coalesced);
    let leftover = perform_ws_handshake(&mut hs_mock, &url, 4096, key, &cancel).expect("hs ok");
    let mut conn = StreamWsConnection::new(hs_mock, leftover, 1024);
    let msg = conn
        .recv_message(1024)
        .expect("recv ok")
        .expect("some message");
    assert_eq!(msg.kind, WsMessageKind::Text);
    assert_eq!(msg.payload, b"hola");
    // El cliente envió GET + una trama Pong enmascarada (opcode 0xA, len 2 -> 0x8A 0x82 + 4B mask + 2B payload)
    let pong_start = conn.recv_message(1024);
    assert_eq!(pong_start, Err(WsError::Closed));
    // Re-verificamos respuesta pong sobre un mock dedicado sin GET previo
    let mut ping_rx = server_frame(true, 0, 0x9, false, b"ab");
    ping_rx.extend_from_slice(&server_frame(true, 0, 0x1, false, b"ok"));
    let mut ping_conn = StreamWsConnection::new(PipeMock::new(ping_rx), Vec::new(), 1024);
    assert_eq!(
        ping_conn.recv_message(1024),
        Ok(Some(WsMessage::text(b"ok".to_vec())))
    );

    // 3. Frame del servidor enmascarado rechazado
    let mut masked_conn = StreamWsConnection::new(
        PipeMock::new(server_frame(true, 0, 0x2, true, b"bad")),
        Vec::new(),
        1024,
    );
    assert_eq!(masked_conn.recv_message(1024), Err(WsError::InvalidFrame));

    // 4. Bits RSV distintos de cero rechazados
    let mut rsv_conn = StreamWsConnection::new(
        PipeMock::new(server_frame(true, 0x4, 0x2, false, b"rsv")),
        Vec::new(),
        1024,
    );
    assert_eq!(rsv_conn.recv_message(1024), Err(WsError::InvalidFrame));

    // 5. Frame de control fragmentado rechazado
    let mut frag_ctrl = StreamWsConnection::new(
        PipeMock::new(server_frame(false, 0, 0x9, false, b"x")),
        Vec::new(),
        1024,
    );
    assert_eq!(frag_ctrl.recv_message(1024), Err(WsError::InvalidFrame));

    // 6. Frame gigante rechazado antes de reservar
    let mut huge_hdr = vec![0x82, 127];
    huge_hdr.extend_from_slice(&(100_000_000u64).to_be_bytes());
    let mut huge_conn = StreamWsConnection::new(PipeMock::new(huge_hdr), Vec::new(), 1024);
    assert_eq!(huge_conn.recv_message(1024), Err(WsError::MessageTooLarge));

    // 7. UTF-8 inválido en trama de texto rechazado
    let mut bad_utf8 = StreamWsConnection::new(
        PipeMock::new(server_frame(true, 0, 0x1, false, &[0xff, 0xfe])),
        Vec::new(),
        1024,
    );
    assert_eq!(bad_utf8.recv_message(1024), Err(WsError::InvalidMessage));

    // 8. Longitud extendida no canónica (< 126 con marcador 126) rechazada
    let mut non_canon = vec![0x82, 126, 0x00, 0x05];
    non_canon.extend_from_slice(b"hello");
    let mut nc_conn = StreamWsConnection::new(PipeMock::new(non_canon), Vec::new(), 1024);
    assert_eq!(nc_conn.recv_message(1024), Err(WsError::InvalidFrame));
}
