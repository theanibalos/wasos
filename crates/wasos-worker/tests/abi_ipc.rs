use std::{
    fs,
    io::{self, ErrorKind, Read},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

static CHILD_TEST_LOCK: Mutex<()> = Mutex::new(());
use wasos_protocol::{AbiError, SessionId};
use wasos_worker::{
    ProcessAbiManager,
    abi_ipc::{
        ABI_IPC_HEADER_BYTES, ABI_IPC_VERSION, AbiBridgeOutcome, AbiIpcError, AbiRpcClass,
        AbiRpcDispatcher, AbiRpcFrame, AbiRpcHeader, AbiRpcKind, AbiRpcTurnLimits,
        BRIDGE_STATUS_OK, BRIDGE_STATUS_UNAVAILABLE, MAX_ABI_AOT_IPC_BYTES,
        MAX_ABI_CONTROL_PAYLOAD_BYTES, MAX_ABI_IPC_BYTES, OP_BRIDGE_PROBE, OP_BRIDGE_UNAVAILABLE,
        OP_DESTROY, OP_REP_PRECOMPILE_OK, OP_REP_SPAWN_OK, OP_SPAWN, OP_STEP,
    },
};

struct PartialReader<'a> {
    data: &'a [u8],
    pos: usize,
    chunk: usize,
}

impl<'a> PartialReader<'a> {
    fn new(data: &'a [u8], chunk: usize) -> Self {
        Self {
            data,
            pos: 0,
            chunk,
        }
    }
}

impl Read for PartialReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.data.len().saturating_sub(self.pos);
        if remaining == 0 {
            return Ok(0);
        }
        let take = buf.len().min(self.chunk).min(remaining);
        buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
        self.pos += take;
        Ok(take)
    }
}

struct GuardedHeaderReader {
    header: [u8; ABI_IPC_HEADER_BYTES],
    bytes_read: usize,
}

impl GuardedHeaderReader {
    fn new(header: [u8; ABI_IPC_HEADER_BYTES]) -> Self {
        Self {
            header,
            bytes_read: 0,
        }
    }
}

impl Read for GuardedHeaderReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.bytes_read >= ABI_IPC_HEADER_BYTES {
            panic!(
                "se intentó leer más allá de la cabecera de {} bytes",
                ABI_IPC_HEADER_BYTES
            );
        }
        let remaining = ABI_IPC_HEADER_BYTES - self.bytes_read;
        let take = buf.len().min(remaining);
        buf[..take].copy_from_slice(&self.header[self.bytes_read..self.bytes_read + take]);
        self.bytes_read += take;
        Ok(take)
    }
}

fn make_raw_header(
    version: u16,
    class: u8,
    kind: u8,
    op: u16,
    flags: u16,
    correlation_id: u64,
    payload_len: u32,
) -> [u8; ABI_IPC_HEADER_BYTES] {
    let mut raw = [0u8; ABI_IPC_HEADER_BYTES];
    raw[0..2].copy_from_slice(&version.to_le_bytes());
    raw[2] = class;
    raw[3] = kind;
    raw[4..6].copy_from_slice(&op.to_le_bytes());
    raw[6..8].copy_from_slice(&flags.to_le_bytes());
    raw[8..16].copy_from_slice(&correlation_id.to_le_bytes());
    raw[16..20].copy_from_slice(&payload_len.to_le_bytes());
    raw
}

#[test]
fn abi_rpc_roundtrip() {
    // 1. HostCommand de control (OP_DESTROY, corr=7, payload vacío -> 20 bytes exactos).
    let destroy = AbiRpcFrame::new(
        AbiRpcClass::Control,
        AbiRpcKind::HostCommand,
        OP_DESTROY,
        7,
        vec![],
    )
    .unwrap();
    let destroy_bytes = destroy.encode().unwrap();
    let expected_destroy: [u8; 20] = [
        0x02, 0x00, // version = 2
        0x01, // class = Control
        0x01, // kind = HostCommand
        0x03, 0x00, // op = OP_DESTROY (3)
        0x00, 0x00, // flags = 0
        0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // correlation_id = 7
        0x00, 0x00, 0x00, 0x00, // payload_len = 0
    ];
    assert_eq!(destroy_bytes.as_slice(), &expected_destroy);
    assert_eq!(AbiRpcFrame::decode(&expected_destroy).unwrap(), destroy);

    // 2. BridgeCall de control (op=0x0101, corr=42, payload=[1, 2, 3, 4] -> 24 bytes exactos).
    let call = AbiRpcFrame::new(
        AbiRpcClass::Control,
        AbiRpcKind::BridgeCall,
        0x0101,
        42,
        vec![1, 2, 3, 4],
    )
    .unwrap();
    let call_bytes = call.encode().unwrap();
    let expected_call: [u8; 24] = [
        0x02, 0x00, // version = 2
        0x01, // class = Control
        0x03, // kind = BridgeCall
        0x01, 0x01, // op = 0x0101
        0x00, 0x00, // flags = 0
        0x2A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // correlation_id = 42
        0x04, 0x00, 0x00, 0x00, // payload_len = 4
        0x01, 0x02, 0x03, 0x04,
    ];
    assert_eq!(call_bytes.as_slice(), &expected_call);
    assert_eq!(AbiRpcFrame::decode(&expected_call).unwrap(), call);

    // 3. BridgeReply de control (op=0x0101, corr=42, payload=[0xAA, 0xBB] -> 22 bytes exactos).
    let reply = AbiRpcFrame::new(
        AbiRpcClass::Control,
        AbiRpcKind::BridgeReply,
        0x0101,
        42,
        vec![0xAA, 0xBB],
    )
    .unwrap();
    let reply_bytes = reply.encode().unwrap();
    let expected_reply: [u8; 22] = [
        0x02, 0x00, // version = 2
        0x01, // class = Control
        0x04, // kind = BridgeReply
        0x01, 0x01, // op = 0x0101
        0x00, 0x00, // flags = 0
        0x2A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // correlation_id = 42
        0x02, 0x00, 0x00, 0x00, // payload_len = 2
        0xAA, 0xBB,
    ];
    assert_eq!(reply_bytes.as_slice(), &expected_reply);
    assert_eq!(AbiRpcFrame::decode(&expected_reply).unwrap(), reply);

    // 4. HostCommand BulkData (payload > MAX_ABI_CONTROL_PAYLOAD_BYTES).
    let bulk_len = MAX_ABI_CONTROL_PAYLOAD_BYTES + 1024;
    let bulk_payload: Vec<u8> = (0..bulk_len).map(|i| (i % 251) as u8).collect();
    let bulk = AbiRpcFrame::new(
        AbiRpcClass::BulkData,
        AbiRpcKind::HostCommand,
        OP_SPAWN,
        99,
        bulk_payload,
    )
    .unwrap();
    let bulk_bytes = bulk.encode().unwrap();
    assert_eq!(bulk_bytes.len(), ABI_IPC_HEADER_BYTES + bulk_len);
    assert_eq!(AbiRpcFrame::decode(&bulk_bytes).unwrap(), bulk);

    // Secuencia de varias tramas en stream con lecturas fragmentadas seguida de EOF limpio.
    let mut stream = Vec::new();
    destroy.write_to(&mut stream).unwrap();
    call.write_to(&mut stream).unwrap();
    reply.write_to(&mut stream).unwrap();
    bulk.write_to(&mut stream).unwrap();

    let mut reader = PartialReader::new(&stream, 7);
    assert_eq!(AbiRpcFrame::read_from(&mut reader).unwrap(), Some(destroy));
    assert_eq!(AbiRpcFrame::read_from(&mut reader).unwrap(), Some(call));
    assert_eq!(AbiRpcFrame::read_from(&mut reader).unwrap(), Some(reply));
    assert_eq!(AbiRpcFrame::read_from(&mut reader).unwrap(), Some(bulk));
    assert_eq!(AbiRpcFrame::read_from(&mut reader).unwrap(), None);
}

#[test]
fn abi_rpc_malformed_attack() {
    // Versiones no soportadas.
    for bad_ver in [0u16, 1u16, 3u16] {
        let raw = make_raw_header(bad_ver, 1, 1, 1, 0, 1, 0);
        assert_eq!(
            AbiRpcHeader::decode(&raw),
            Err(AbiIpcError::UnsupportedVersion(bad_ver))
        );
    }

    // Clase inválida.
    for bad_class in [0u8, 3u8] {
        let raw = make_raw_header(ABI_IPC_VERSION, bad_class, 1, 1, 0, 1, 0);
        assert_eq!(
            AbiRpcHeader::decode(&raw),
            Err(AbiIpcError::InvalidClass(bad_class))
        );
    }

    // Tipo inválido.
    for bad_kind in [0u8, 5u8] {
        let raw = make_raw_header(ABI_IPC_VERSION, 1, bad_kind, 1, 0, 1, 0);
        assert_eq!(
            AbiRpcHeader::decode(&raw),
            Err(AbiIpcError::InvalidKind(bad_kind))
        );
    }

    // Flags reservados distintos de cero.
    let raw_flags = make_raw_header(ABI_IPC_VERSION, 1, 1, 1, 1, 1, 0);
    assert_eq!(
        AbiRpcHeader::decode(&raw_flags),
        Err(AbiIpcError::InvalidFlags(1))
    );

    // Correlación nula.
    let raw_corr = make_raw_header(ABI_IPC_VERSION, 1, 1, 1, 0, 0, 0);
    assert_eq!(
        AbiRpcHeader::decode(&raw_corr),
        Err(AbiIpcError::InvalidCorrelation)
    );

    // Rechazo de trama Control gigante antes de reservar ni leer payload.
    let too_big_ctrl = (MAX_ABI_CONTROL_PAYLOAD_BYTES + 1) as u32;
    let ctrl_header = make_raw_header(ABI_IPC_VERSION, 1, 1, 1, 0, 1, too_big_ctrl);
    let mut ctrl_reader = GuardedHeaderReader::new(ctrl_header);
    assert_eq!(
        AbiRpcFrame::read_from(&mut ctrl_reader),
        Err(AbiIpcError::ControlPayloadTooLarge {
            len: MAX_ABI_CONTROL_PAYLOAD_BYTES + 1,
            max: MAX_ABI_CONTROL_PAYLOAD_BYTES,
        })
    );
    assert_eq!(ctrl_reader.bytes_read, ABI_IPC_HEADER_BYTES);

    // Rechazo de BulkData gigante por opcode antes de reservar ni leer payload.
    // OP_STEP y BridgeCall conservan el tope general MAX_ABI_IPC_BYTES (66 MiB).
    for (kind, op, max_allowed) in [
        (1u8, OP_STEP, MAX_ABI_IPC_BYTES),
        (3u8, OP_BRIDGE_PROBE, MAX_ABI_IPC_BYTES),
        (1u8, OP_SPAWN, MAX_ABI_AOT_IPC_BYTES),
        (2u8, OP_REP_SPAWN_OK, MAX_ABI_AOT_IPC_BYTES),
        (2u8, OP_REP_PRECOMPILE_OK, MAX_ABI_AOT_IPC_BYTES),
    ] {
        for bad_len in [u32::MAX, max_allowed as u32] {
            let bulk_header = make_raw_header(ABI_IPC_VERSION, 2, kind, op, 0, 1, bad_len);
            let mut bulk_reader = GuardedHeaderReader::new(bulk_header);
            assert_eq!(
                AbiRpcFrame::read_from(&mut bulk_reader),
                Err(AbiIpcError::FrameTooLarge {
                    len: bad_len as usize,
                    max: max_allowed,
                })
            );
            assert_eq!(bulk_reader.bytes_read, ABI_IPC_HEADER_BYTES);
        }
    }
    // Un payload de 147 MiB es válido en cabecera de OP_SPAWN pero rechazado en BridgeCall.
    let aot_len = 147u32 * 1024 * 1024;
    assert!(
        AbiRpcHeader::decode(&make_raw_header(
            ABI_IPC_VERSION,
            2,
            1,
            OP_SPAWN,
            0,
            1,
            aot_len
        ))
        .is_ok()
    );
    assert_eq!(
        AbiRpcHeader::decode(&make_raw_header(
            ABI_IPC_VERSION,
            2,
            3,
            OP_BRIDGE_PROBE,
            0,
            1,
            aot_len
        )),
        Err(AbiIpcError::FrameTooLarge {
            len: aot_len as usize,
            max: MAX_ABI_IPC_BYTES,
        })
    );

    // Cabecera truncada (5 y 19 bytes).
    for trunc_len in [5usize, 19usize] {
        let raw = make_raw_header(ABI_IPC_VERSION, 1, 1, 1, 0, 1, 0);
        assert_eq!(
            AbiRpcFrame::decode(&raw[..trunc_len]),
            Err(AbiIpcError::Truncated)
        );
        let mut reader = PartialReader::new(&raw[..trunc_len], 3);
        assert_eq!(
            AbiRpcFrame::read_from(&mut reader),
            Err(AbiIpcError::Truncated)
        );
    }

    // Payload truncado (cabecera declara 16 bytes, solo hay 10).
    let mut short_payload = make_raw_header(ABI_IPC_VERSION, 1, 1, 1, 0, 1, 16).to_vec();
    short_payload.extend_from_slice(&[0u8; 10]);
    assert_eq!(
        AbiRpcFrame::decode(&short_payload),
        Err(AbiIpcError::Truncated)
    );
    let mut reader = PartialReader::new(&short_payload, 4);
    assert_eq!(
        AbiRpcFrame::read_from(&mut reader),
        Err(AbiIpcError::Truncated)
    );

    // Bytes sobrantes al final de una trama válida.
    let mut trailing = make_raw_header(ABI_IPC_VERSION, 1, 1, OP_DESTROY, 0, 7, 0).to_vec();
    trailing.push(0xFF);
    assert_eq!(
        AbiRpcFrame::decode(&trailing),
        Err(AbiIpcError::TrailingBytes(1))
    );
}

const PY_RPC_HELPER: &str = r#"
import struct, sys, time

inp = sys.stdin.buffer
out = sys.stdout.buffer

def read_exact(n):
    buf = bytearray()
    while len(buf) < n:
        chunk = inp.read(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)

def read_frame():
    hdr = read_exact(20)
    if hdr is None:
        return None
    ver, cls, kind, op, flags, corr, plen = struct.unpack('<HBBHHQI', hdr)
    payload = read_exact(plen) if plen > 0 else b''
    if payload is None:
        return None
    return (cls, kind, op, corr, payload)

def write_frame(op, corr, payload=b''):
    hdr = struct.pack('<HBBHHQI', 2, 1, 2, op, 0, corr, len(payload))
    out.write(hdr)
    if payload:
        out.write(payload)
    out.flush()

mode = 0
empty_report = b'\x00' * 20
while True:
    frame = read_frame()
    if frame is None:
        break
    cls, kind, op, corr, payload = frame
    if op == 1:  # OP_SPAWN
        mode = struct.unpack('<Q', payload[:8])[0]
        write_frame(1, corr, b'\x00\x00\x00\x00\x00')  # OP_REP_SPAWN_OK
    elif op == 2:  # OP_STEP
        if mode == 2:
            # Envía solo 8 bytes de cabecera (fragmento) y se cuelga.
            out.write(b'\x02\x00\x01\x02\x02\x00\x00\x00')
            out.flush()
            time.sleep(30)
        else:
            write_frame(2, corr, empty_report)  # OP_REP_FRAME_OK
    elif op == 3:  # OP_DESTROY
        if mode == 3:
            # Ignora el cierre y se cuelga sin cerrar stdout.
            time.sleep(30)
        else:
            write_frame(3, corr)  # OP_REP_DESTROY_OK
            break
"#;

fn live_children() -> Vec<u32> {
    let mut children = Vec::new();
    for entry in fs::read_dir("/proc/self/task").unwrap() {
        let path = entry.unwrap().path().join("children");
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => panic!("{err}"),
        };
        for pid in text.split_whitespace() {
            children.push(pid.parse().unwrap());
        }
    }
    children
}

fn wait_pid_reaped(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(1);
    while live_children().contains(&pid) {
        assert!(
            Instant::now() < deadline,
            "el proceso hijo {pid} siguió vivo"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn process_thread_count() -> usize {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn minimal_valid_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32))
        )"#,
    )
    .unwrap()
}

fn padded_valid_wasm(pad_bytes: usize) -> Vec<u8> {
    let pad = "a".repeat(pad_bytes);
    let src = format!(
        r#"(module
            (memory (export "memory") 5)
            (data (i32.const 0) "{pad}")
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32))
        )"#
    );
    wat::parse_str(&src).unwrap()
}

#[test]
fn abi_rpc_deadline_progress() {
    let _guard = CHILD_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_RPC_HELPER])
        .with_timeouts(Duration::from_millis(1000), Duration::from_millis(150));
    let wasm = minimal_valid_wasm();

    let ok_id = mgr.spawn(SessionId(1), &wasm, 4, 4).unwrap();
    let stall_id = mgr.spawn(SessionId(2), &wasm, 4, 4).unwrap();
    let stall_pid = mgr.child_pid(SessionId(2), stall_id).unwrap();
    let threads_before = process_thread_count();

    assert!(mgr.step_frame(SessionId(1), ok_id, 16, 1, vec![]).is_ok());

    let start = Instant::now();
    let err = mgr
        .step_frame(SessionId(2), stall_id, 16, 2, vec![])
        .unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(err, AbiError::ExecutionFailed);
    assert!(
        elapsed < Duration::from_secs(1),
        "step_frame colgado tardó {elapsed:?}"
    );
    assert_eq!(mgr.active_instances(), 1);
    wait_pid_reaped(stall_pid);
    assert!(process_thread_count() <= threads_before);

    // La instancia sana sigue operativa tras la caída por plazo de su vecina.
    assert!(mgr.step_frame(SessionId(1), ok_id, 16, 3, vec![]).is_ok());
    let ok_pid = mgr.child_pid(SessionId(1), ok_id).unwrap();
    mgr.destroy(SessionId(1), ok_id).unwrap();
    assert_eq!(mgr.active_instances(), 0);
    wait_pid_reaped(ok_pid);
}

#[test]
fn abi_rpc_stalled_pipe_attack() {
    let _guard = CHILD_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let threads_before = process_thread_count();

    // 1. Hijo que nunca lee stdin: payload > búfer de pipe Linux (64 KiB) en OP_SPAWN.
    let children_before = live_children();
    let mut stalled_writer = ProcessAbiManager::new("/bin/sh", ["-c", "exec sleep 30"])
        .with_timeouts(Duration::from_millis(150), Duration::from_millis(150));
    let big_wasm = padded_valid_wasm(256 * 1024);
    assert!(big_wasm.len() > 256 * 1024);
    let start = Instant::now();
    assert_eq!(
        stalled_writer.spawn(SessionId(10), &big_wasm, 4, 4),
        Err(AbiError::ExecutionFailed)
    );
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "escritura en pipe lleno excedió plazo: {:?}",
        start.elapsed()
    );
    assert_eq!(stalled_writer.active_instances(), 0);
    assert!(
        live_children()
            .into_iter()
            .all(|pid| children_before.contains(&pid)),
        "quedó hijo vivo tras timeout de escritura"
    );

    // 2. Hijo que envía un fragmento parcial de cabecera (8 bytes) y se cuelga.
    let children_before = live_children();
    let mut partial_reader = ProcessAbiManager::new(
        "/bin/sh",
        [
            "-c",
            "printf '\\001\\000\\001\\002\\001\\000\\000\\000'; exec sleep 30",
        ],
    )
    .with_timeouts(Duration::from_millis(150), Duration::from_millis(150));
    let small_wasm = minimal_valid_wasm();
    let start = Instant::now();
    assert_eq!(
        partial_reader.spawn(SessionId(11), &small_wasm, 4, 4),
        Err(AbiError::ExecutionFailed)
    );
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "lectura parcial colgada excedió plazo: {:?}",
        start.elapsed()
    );
    assert_eq!(partial_reader.active_instances(), 0);
    assert!(
        live_children()
            .into_iter()
            .all(|pid| children_before.contains(&pid)),
        "quedó hijo vivo tras fragmento parcial"
    );

    // 3. Hijo que ignora OP_DESTROY sin cerrar stdout.
    let mut hung_close = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_RPC_HELPER])
        .with_timeouts(Duration::from_millis(1000), Duration::from_millis(150));
    let hung_id = hung_close.spawn(SessionId(3), &small_wasm, 4, 4).unwrap();
    let hung_pid = hung_close.child_pid(SessionId(3), hung_id).unwrap();
    let start = Instant::now();
    hung_close.destroy(SessionId(3), hung_id).unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "destroy colgado excedió plazo: {:?}",
        start.elapsed()
    );
    assert_eq!(hung_close.active_instances(), 0);
    wait_pid_reaped(hung_pid);

    assert!(
        process_thread_count() <= threads_before,
        "fuga de hilos: antes={threads_before} después={}",
        process_thread_count()
    );
}

const PY_BRIDGE_HELPER: &str = r#"
import struct, sys, time

inp = sys.stdin.buffer
out = sys.stdout.buffer

def read_exact(n):
    buf = bytearray()
    while len(buf) < n:
        chunk = inp.read(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)

def read_frame():
    hdr = read_exact(20)
    if hdr is None:
        return None
    ver, cls, kind, op, flags, corr, plen = struct.unpack('<HBBHHQI', hdr)
    payload = read_exact(plen) if plen > 0 else b''
    if payload is None:
        return None
    return (cls, kind, op, corr, payload)

def write_frame(kind, op, corr, payload=b''):
    hdr = struct.pack('<HBBHHQI', 2, 1, kind, op, 0, corr, len(payload))
    out.write(hdr)
    if payload:
        out.write(payload)
    out.flush()

def bridge_call(op, corr, payload=b''):
    write_frame(3, op, corr, payload)  # BridgeCall
    rep = read_frame()
    if rep is None:
        sys.exit(0)
    return rep

mode = 0
empty_report = b'\x00' * 20
while True:
    frame = read_frame()
    if frame is None:
        break
    cls, kind, op, corr, payload = frame
    if op == 1:  # OP_SPAWN
        mode = struct.unpack('<Q', payload[:8])[0]
        if mode == 1:
            _, rk, rop, rcorr, rpl = bridge_call(0x0100, 100, b'init')
            assert rk == 4 and rop == 0x0100 and rcorr == 100 and rpl == bytes([0]) + b'echo:init'
            _, rk, rop, rcorr, rpl = bridge_call(0x0101, 101, b'')
            assert rk == 4 and rop == 0x0101 and rcorr == 101 and rpl == bytes([1])
        elif mode == 2:
            bridge_call(0x0100, 100, b'first')
        write_frame(2, 1, corr, b'\x00\x00\x00\x00\x00')  # OP_REP_SPAWN_OK
    elif op == 2:  # OP_STEP
        if mode == 1:
            _, rk, rop, rcorr, rpl = bridge_call(0x0100, 102, b'frame')
            assert rk == 4 and rop == 0x0100 and rcorr == 102 and rpl == bytes([0]) + b'echo:frame'
            write_frame(2, 2, corr, empty_report)
        elif mode == 2:
            # Replay de correlación usada en OP_SPAWN.
            bridge_call(0x0100, 100, b'replay')
            write_frame(2, 2, corr, empty_report)
        elif mode == 3:
            # HostReply con correlación ajena.
            write_frame(2, 2, 9999, empty_report)
        elif mode == 4:
            # Exceso de llamadas en un solo turno.
            for i in range(5):
                bridge_call(0x0100, 200 + i, b'x')
            write_frame(2, 2, corr, empty_report)
        elif mode == 5:
            # Exceso de bytes acumulados en un solo turno.
            bridge_call(0x0100, 300, b'a' * 40)
            bridge_call(0x0100, 301, b'b' * 40)
            write_frame(2, 2, corr, empty_report)
        elif mode == 6:
            # Goteo lento intentando reiniciar el plazo absoluto.
            for i in range(6):
                time.sleep(0.05)
                bridge_call(0x0100, 400 + i, b'd')
            write_frame(2, 2, corr, empty_report)
        else:
            write_frame(2, 2, corr, empty_report)
    elif op == 3:  # OP_DESTROY
        write_frame(2, 3, corr)  # OP_REP_DESTROY_OK
        break
"#;

#[derive(Default)]
struct TestBridgeDispatcher {
    calls: Vec<(SessionId, u16, Vec<u8>)>,
}

impl AbiRpcDispatcher for TestBridgeDispatcher {
    fn dispatch(&mut self, owner: SessionId, op: u16, payload: &[u8]) -> AbiBridgeOutcome {
        self.calls.push((owner, op, payload.to_vec()));
        match op {
            OP_BRIDGE_PROBE => {
                let mut out = Vec::with_capacity(5 + payload.len());
                out.extend_from_slice(b"echo:");
                out.extend_from_slice(payload);
                AbiBridgeOutcome::Ok(out)
            }
            OP_BRIDGE_UNAVAILABLE => AbiBridgeOutcome::Unavailable,
            _ => AbiBridgeOutcome::InvalidInput,
        }
    }
}

#[test]
fn abi_rpc_init_frame_destroy() {
    let _guard = CHILD_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(BRIDGE_STATUS_OK, 0);
    assert_eq!(BRIDGE_STATUS_UNAVAILABLE, 1);

    let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_BRIDGE_HELPER])
        .with_timeouts(Duration::from_millis(1000), Duration::from_millis(1000));
    let mut dispatcher = TestBridgeDispatcher::default();
    let wasm = minimal_valid_wasm();

    let id = mgr
        .spawn_with_dispatcher(SessionId(1), &wasm, 4, 4, Some(&mut dispatcher))
        .unwrap();
    let pid = mgr.child_pid(SessionId(1), id).unwrap();
    assert_eq!(
        dispatcher.calls,
        vec![
            (SessionId(1), OP_BRIDGE_PROBE, b"init".to_vec()),
            (SessionId(1), OP_BRIDGE_UNAVAILABLE, vec![]),
        ]
    );

    let report = mgr
        .step_frame_with_dispatcher(SessionId(1), id, 16, 100, vec![], Some(&mut dispatcher))
        .unwrap();
    assert_eq!(report.events_consumed, 0);
    assert_eq!(
        dispatcher.calls,
        vec![
            (SessionId(1), OP_BRIDGE_PROBE, b"init".to_vec()),
            (SessionId(1), OP_BRIDGE_UNAVAILABLE, vec![]),
            (SessionId(1), OP_BRIDGE_PROBE, b"frame".to_vec()),
        ]
    );

    mgr.destroy(SessionId(1), id).unwrap();
    assert_eq!(mgr.active_instances(), 0);
    wait_pid_reaped(pid);
}

#[test]
fn abi_rpc_replay_flood_attack() {
    let _guard = CHILD_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let wasm = minimal_valid_wasm();

    // 1. Replay de correlation_id entre spawn y step.
    {
        let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_BRIDGE_HELPER])
            .with_timeouts(Duration::from_millis(1000), Duration::from_millis(500));
        let mut dispatcher = TestBridgeDispatcher::default();
        let id = mgr
            .spawn_with_dispatcher(SessionId(2), &wasm, 4, 4, Some(&mut dispatcher))
            .unwrap();
        let pid = mgr.child_pid(SessionId(2), id).unwrap();
        assert_eq!(dispatcher.calls.len(), 1);
        assert_eq!(
            mgr.step_frame_with_dispatcher(SessionId(2), id, 16, 1, vec![], Some(&mut dispatcher)),
            Err(AbiError::ExecutionFailed)
        );
        // El replay no se despachó al puente.
        assert_eq!(dispatcher.calls.len(), 1);
        assert_eq!(mgr.active_instances(), 0);
        wait_pid_reaped(pid);
    }

    // 2. HostReply con correlación ajena (simula respuesta de otra instancia).
    {
        let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_BRIDGE_HELPER])
            .with_timeouts(Duration::from_millis(1000), Duration::from_millis(500));
        let mut dispatcher = TestBridgeDispatcher::default();
        let id = mgr
            .spawn_with_dispatcher(SessionId(3), &wasm, 4, 4, Some(&mut dispatcher))
            .unwrap();
        let pid = mgr.child_pid(SessionId(3), id).unwrap();
        assert_eq!(
            mgr.step_frame_with_dispatcher(SessionId(3), id, 16, 1, vec![], Some(&mut dispatcher)),
            Err(AbiError::ExecutionFailed)
        );
        assert_eq!(mgr.active_instances(), 0);
        wait_pid_reaped(pid);
    }

    // 3a. Exceso de llamadas acumuladas por turno.
    {
        let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_BRIDGE_HELPER])
            .with_timeouts(Duration::from_millis(1000), Duration::from_millis(500))
            .with_rpc_limits(AbiRpcTurnLimits {
                max_calls_per_turn: 3,
                max_bytes_per_turn: 64,
            });
        let mut dispatcher = TestBridgeDispatcher::default();
        let id = mgr
            .spawn_with_dispatcher(SessionId(4), &wasm, 4, 4, Some(&mut dispatcher))
            .unwrap();
        let pid = mgr.child_pid(SessionId(4), id).unwrap();
        assert_eq!(
            mgr.step_frame_with_dispatcher(SessionId(4), id, 16, 1, vec![], Some(&mut dispatcher)),
            Err(AbiError::ExecutionFailed)
        );
        assert_eq!(dispatcher.calls.len(), 3);
        assert_eq!(mgr.active_instances(), 0);
        wait_pid_reaped(pid);
    }

    // 3b. Exceso de bytes acumulados por turno.
    {
        let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_BRIDGE_HELPER])
            .with_timeouts(Duration::from_millis(1000), Duration::from_millis(500))
            .with_rpc_limits(AbiRpcTurnLimits {
                max_calls_per_turn: 10,
                max_bytes_per_turn: 64,
            });
        let mut dispatcher = TestBridgeDispatcher::default();
        let id = mgr
            .spawn_with_dispatcher(SessionId(5), &wasm, 4, 4, Some(&mut dispatcher))
            .unwrap();
        let pid = mgr.child_pid(SessionId(5), id).unwrap();
        assert_eq!(
            mgr.step_frame_with_dispatcher(SessionId(5), id, 16, 1, vec![], Some(&mut dispatcher)),
            Err(AbiError::ExecutionFailed)
        );
        assert_eq!(mgr.active_instances(), 0);
        wait_pid_reaped(pid);
    }

    // 4. Goteo lento de llamadas intentando reiniciar el plazo absoluto.
    {
        let mut mgr = ProcessAbiManager::new("/usr/bin/python3", ["-u", "-c", PY_BRIDGE_HELPER])
            .with_timeouts(Duration::from_millis(1000), Duration::from_millis(180))
            .with_rpc_limits(AbiRpcTurnLimits {
                max_calls_per_turn: 100,
                max_bytes_per_turn: 4096,
            });
        let mut dispatcher = TestBridgeDispatcher::default();
        let id = mgr
            .spawn_with_dispatcher(SessionId(6), &wasm, 4, 4, Some(&mut dispatcher))
            .unwrap();
        let pid = mgr.child_pid(SessionId(6), id).unwrap();
        let start = Instant::now();
        assert_eq!(
            mgr.step_frame_with_dispatcher(SessionId(6), id, 16, 1, vec![], Some(&mut dispatcher)),
            Err(AbiError::ExecutionFailed)
        );
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(600),
            "el goteo extendió el plazo absoluto: {elapsed:?}"
        );
        assert_eq!(mgr.active_instances(), 0);
        wait_pid_reaped(pid);
    }
}
