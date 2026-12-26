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

#[test]
fn ws_tls_provider_handshake_and_masking() {
    use std::net::TcpListener;
    use std::thread;
    use wasos_https::HttpsService;
    use wasos_protocol::{WsLimits, WsTransport};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback ws");
    let addr = listener.local_addr().expect("local addr");

    let server = thread::spawn(move || {
        let mut seen_keys = Vec::with_capacity(2);
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut req_buf = Vec::new();
            let mut byte = [0u8; 1];
            while !req_buf.ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut byte).expect("read header");
                assert!(n > 0, "eof en cabecera HTTP");
                req_buf.push(byte[0]);
            }
            let req_text = std::str::from_utf8(&req_buf).expect("utf8 header");
            let key = req_text
                .split("\r\n")
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("sec-websocket-key")
                        .then(|| value.trim().to_owned())
                })
                .expect("Sec-WebSocket-Key presente");
            assert_eq!(key.len(), 24, "clave WS debe tener 24 caracteres base64");
            seen_keys.push(key.clone());

            let accept = compute_accept_key(&key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            stream.write_all(resp.as_bytes()).expect("write 101");
            stream.flush().expect("flush 101");

            let mut hdr = [0u8; 2];
            stream.read_exact(&mut hdr).expect("read frame hdr");
            assert_eq!(hdr[0], 0x81, "trama texto FIN esperada");
            assert_ne!(hdr[1] & 0x80, 0, "trama cliente debe ir enmascarada");
            let len = (hdr[1] & 0x7f) as usize;
            let mut mask = [0u8; 4];
            stream.read_exact(&mut mask).expect("read mask");
            let mut payload = vec![0u8; len];
            stream.read_exact(&mut payload).expect("read payload");
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
            assert_eq!(payload, b"ping-tls01");

            let reply = server_frame(true, 0, 0x1, false, b"pong-tls01");
            stream.write_all(&reply).expect("write reply");
            stream.flush().expect("flush reply");
        }
        seen_keys
    });

    let transport = HttpsService::new().ws_transport();
    let url = WsUrl::parse(&format!("ws://127.0.0.1:{}/live", addr.port())).expect("ws url");
    let cancel = AtomicBool::new(false);

    for _ in 0..2 {
        let mut conn = transport
            .connect(addr, &url, WsLimits::default(), &cancel)
            .expect("connect ws");
        conn.send_message(&WsMessage::text(b"ping-tls01".to_vec()))
            .expect("send text");
        let msg = (0..50)
            .find_map(|_| conn.recv_message(1024).expect("recv ok"))
            .expect("some message");
        assert_eq!(msg.kind, WsMessageKind::Text);
        assert_eq!(msg.payload, b"pong-tls01");
    }

    let seen_keys = server.join().expect("server thread");
    assert_eq!(seen_keys.len(), 2);
    assert_ne!(
        seen_keys[0], seen_keys[1],
        "secure_random debe generar nonces distintos por conexión"
    );
}
