use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::{BlockReader, publish_bao};
use wasos_protocol::{
    AsyncBlockLimits, Blake3Hash, BlockError, BlockLimits, ByteRange, NavGeneration, NetUrl,
    Provider, RangeResponse, RangeTransport, ReadPoll, SessionId, VerifiedOrigin,
};

struct MockTransport {
    pack: Vec<u8>,
    corrupt: AtomicBool,
    calls: AtomicUsize,
}

impl MockTransport {
    fn new(pack: Vec<u8>) -> Self {
        Self {
            pack,
            corrupt: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        }
    }
}

impl RangeTransport for MockTransport {
    fn fetch_range(&self, _url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let mut body = self.pack[range.start as usize..=range.end as usize].to_vec();
        if self.corrupt.load(Ordering::Acquire) {
            if let Some(last) = body.last_mut() {
                *last ^= 1;
            }
        }
        Ok(RangeResponse {
            status: 206,
            content_range: format!("bytes {}-{}/{}", range.start, range.end, self.pack.len()),
            body,
        })
    }
}

struct GateTransport {
    pack: Vec<u8>,
    entered: Mutex<bool>,
    open: Mutex<bool>,
    cv: Condvar,
}

impl GateTransport {
    fn new(pack: Vec<u8>) -> Self {
        Self {
            pack,
            entered: Mutex::new(false),
            open: Mutex::new(false),
            cv: Condvar::new(),
        }
    }

    fn wait_entered(&self) {
        let mut g = self.entered.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !*g {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero());
            g = self.cv.wait_timeout(g, rem).unwrap().0;
        }
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

impl RangeTransport for GateTransport {
    fn fetch_range(&self, _url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        {
            *self.entered.lock().unwrap() = true;
            self.cv.notify_all();
        }
        {
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.cv.wait(open).unwrap();
            }
        }
        Ok(RangeResponse {
            status: 206,
            content_range: format!("bytes {}-{}/{}", range.start, range.end, self.pack.len()),
            body: self.pack[range.start as usize..=range.end as usize].to_vec(),
        })
    }
}

fn wait_poll(
    reader: &mut BlockReader,
    s: SessionId,
    o: &VerifiedOrigin,
    g: NavGeneration,
    req: wasos_protocol::ReadRequestId,
) -> Result<Vec<u8>, BlockError> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match reader.poll_verified_read(s, o, g, req)? {
            ReadPoll::Pending => {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(2));
            }
            ReadPoll::Ready(bytes) => return Ok(bytes),
        }
    }
}

#[test]
fn async_multiblock_and_stop() {
    let data: Vec<u8> = (0..1_048_577u32)
        .map(|i| (i.wrapping_mul(13)) as u8)
        .collect();
    let url = NetUrl::parse_https("https://cdn.example/big.bao").unwrap();
    let mut pack = Vec::new();
    let (index, root) = publish_bao(&url, &data, &mut pack).unwrap();
    let root = Blake3Hash(*root.as_bytes());
    let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
    let s1 = SessionId(1);
    let g1 = NavGeneration(1);

    let mock = Arc::new(MockTransport::new(pack));
    let mut reader = BlockReader::new();
    let res = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url,
            root,
            data.len() as u64,
            &index,
            mock.clone(),
            false,
        )
        .unwrap();

    let oversize = ByteRange::new(0, 1024 * 1024).unwrap();
    assert_eq!(
        reader.start_verified_read(s1, &origin, g1, res, oversize),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(mock.calls.load(Ordering::Acquire), 0);
    assert_eq!(reader.reserved_bytes(), 0);

    // Cruza la frontera de 64 KiB y el segundo bloque de 64 KiB (3 bloques contiguos coalescidos en 1 petición Range).
    let range = ByteRange::new(65_500, 131_100).unwrap();
    let req = reader
        .start_verified_read(s1, &origin, g1, res, range)
        .unwrap();
    let got = wait_poll(&mut reader, s1, &origin, g1, req).unwrap();
    assert_eq!(got, &data[65_500..=131_100]);
    assert_eq!(mock.calls.load(Ordering::Acquire), 1);
    assert_eq!(reader.session_bytes(s1), range.len() as usize);
    assert_eq!(reader.inflight_reads(), 0);
    assert_eq!(reader.reserved_bytes(), 0);

    let full = ByteRange::new(0, 1_048_575).unwrap();
    let large = reader
        .start_verified_read(s1, &origin, g1, res, full)
        .unwrap();
    assert_eq!(
        wait_poll(&mut reader, s1, &origin, g1, large).unwrap(),
        &data[..1_048_576]
    );
    assert_eq!(
        mock.calls.load(Ordering::Acquire),
        2,
        "una sola petición para los 16 bloques con sus pruebas"
    );
    let charged = reader.session_bytes(s1);
    mock.corrupt.store(true, Ordering::Release);
    let broken = reader
        .start_verified_read(s1, &origin, g1, res, full)
        .unwrap();
    assert!(matches!(
        wait_poll(&mut reader, s1, &origin, g1, broken),
        Err(BlockError::HashMismatch)
    ));
    assert_eq!(reader.session_bytes(s1), charged);
    assert_eq!(reader.reserved_bytes(), 0);

    // Segundo poll falla con NotFound.
    assert_eq!(
        reader.poll_verified_read(s1, &origin, g1, req),
        Err(BlockError::NotFound)
    );

    reader.stop();
    assert_eq!(reader.active_resources(), 0);
    assert_eq!(reader.total_bytes(), 0);
    assert_eq!(reader.reserved_bytes(), 0);
}

#[test]
fn async_cancel_generation_corrupt_and_quotas() {
    let data: Vec<u8> = (0..132_000u32)
        .map(|i| (i.wrapping_mul(29)) as u8)
        .collect();
    let url = NetUrl::parse_https("https://cdn.example/c.bao").unwrap();
    let mut pack = Vec::new();
    let (index, root) = publish_bao(&url, &data, &mut pack).unwrap();
    let root = Blake3Hash(*root.as_bytes());
    let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let g1 = NavGeneration(1);
    let g2 = NavGeneration(2);

    let mut reader = BlockReader::with_limits(BlockLimits::new(64, 64, 128).unwrap()).unwrap();
    reader
        .set_async_limits(AsyncBlockLimits::new(2, 1, 2).unwrap())
        .unwrap();

    // Cancelación con barrera.
    let gate = Arc::new(GateTransport::new(pack.clone()));
    let r1 = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url.clone(),
            root,
            data.len() as u64,
            &index,
            gate.clone(),
            false,
        )
        .unwrap();
    let req1 = reader
        .start_verified_read(s1, &origin, g1, r1, ByteRange::new(0, 31).unwrap())
        .unwrap();
    gate.wait_entered();
    assert_eq!(
        reader.poll_verified_read(s1, &origin, g1, req1),
        Ok(ReadPoll::Pending)
    );
    assert_eq!(reader.session_inflight(s1), 1);
    assert_eq!(reader.session_reserved_bytes(s1), 32);
    assert_eq!(
        reader.start_verified_read(s1, &origin, g1, r1, ByteRange::new(0, 0).unwrap()),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(reader.cancel_verified_read(s1, req1), Ok(true));
    assert_eq!(reader.session_inflight(s1), 0);
    assert_eq!(reader.session_reserved_bytes(s1), 0);
    gate.open();
    thread::sleep(Duration::from_millis(15));
    assert_eq!(
        reader.poll_verified_read(s1, &origin, g1, req1),
        Err(BlockError::NotFound)
    );
    assert_eq!(reader.session_bytes(s1), 0);

    // Invalidación de generación en s1 no afecta a s2.
    let mock = Arc::new(MockTransport::new(pack.clone()));
    let r2 = reader
        .register_verified_resource(
            s2,
            origin.clone(),
            g1,
            url.clone(),
            root,
            data.len() as u64,
            &index,
            mock.clone(),
            false,
        )
        .unwrap();
    let q_bad_gate = Arc::new(GateTransport::new(pack));
    let r1b = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url.clone(),
            root,
            data.len() as u64,
            &index,
            q_bad_gate.clone(),
            false,
        )
        .unwrap();
    let req1b = reader
        .start_verified_read(s1, &origin, g1, r1b, ByteRange::new(0, 15).unwrap())
        .unwrap();
    q_bad_gate.wait_entered();
    reader.invalidate_generation(s1, g2);
    q_bad_gate.open();
    assert_eq!(reader.session_inflight(s1), 0);
    assert_eq!(reader.session_reserved_bytes(s1), 0);
    assert_eq!(
        reader.poll_verified_read(s1, &origin, g2, req1b),
        Err(BlockError::NotFound)
    );

    // Prueba corrupta sin prefijo en s2.
    mock.corrupt.store(true, Ordering::Release);
    let q_bad = reader
        .start_verified_read(s2, &origin, g1, r2, ByteRange::new(0, 63).unwrap())
        .unwrap();
    assert_eq!(
        wait_poll(&mut reader, s2, &origin, g1, q_bad),
        Err(BlockError::HashMismatch)
    );
    assert_eq!(reader.session_bytes(s2), 0);
    assert_eq!(reader.reserved_bytes(), 0);
    assert_eq!(reader.inflight_reads(), 0);
}
