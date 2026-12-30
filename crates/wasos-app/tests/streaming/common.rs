use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::BLOCK_FRAME_HEADER_LEN;
use wasos_protocol::{
    BlockError, ByteRange, NetUrl, RangeResponse, RangeTransport, ReadPoll, ReadRequestId,
    SessionId,
};

pub(crate) fn sample_payload(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            let x = i as u32;
            ((x.wrapping_mul(37) ^ (x >> 5) ^ (x >> 11)) & 0xFF) as u8
        })
        .collect()
}

pub(crate) fn wait_ready(
    host: &wasos_app::Host,
    session: SessionId,
    req: ReadRequestId,
) -> Result<Vec<u8>, BlockError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match host.poll_verified_read(session, req)? {
            ReadPoll::Pending => {
                assert!(Instant::now() < deadline, "lectura asíncrona excedió plazo");
                thread::sleep(Duration::from_millis(2));
            }
            ReadPoll::Ready(bytes) => return Ok(bytes),
        }
    }
}

pub(crate) struct BarrierTransport {
    pack: Vec<u8>,
    entered: Mutex<usize>,
    released: Mutex<bool>,
    cv: Condvar,
    pub(crate) requests: AtomicUsize,
    pub(crate) corrupt_first_byte: AtomicBool,
    pub(crate) status_override: AtomicUsize,
}

impl BarrierTransport {
    pub(crate) fn new(pack: Vec<u8>) -> Self {
        Self {
            pack,
            entered: Mutex::new(0),
            released: Mutex::new(false),
            cv: Condvar::new(),
            requests: AtomicUsize::new(0),
            corrupt_first_byte: AtomicBool::new(false),
            status_override: AtomicUsize::new(206),
        }
    }

    pub(crate) fn wait_entered(&self, target: usize) {
        let mut guard = self.entered.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while *guard < target {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "transporte no entró a la barrera a tiempo");
            let (g, _) = self.cv.wait_timeout(guard, rem).unwrap();
            guard = g;
        }
    }

    pub(crate) fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

impl RangeTransport for BarrierTransport {
    fn fetch_range(&self, _url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        self.requests.fetch_add(1, Ordering::AcqRel);
        {
            let mut e = self.entered.lock().unwrap();
            *e += 1;
            self.cv.notify_all();
        }
        {
            let mut rel = self.released.lock().unwrap();
            while !*rel {
                rel = self.cv.wait(rel).unwrap();
            }
        }
        let total = self.pack.len() as u64;
        let mut body = self.pack[range.start as usize..=range.end as usize].to_vec();
        if self.corrupt_first_byte.load(Ordering::Acquire)
            && let Some(last) = body.last_mut()
        {
            *last ^= 0xFF;
        }
        Ok(RangeResponse {
            status: self.status_override.load(Ordering::Acquire) as u16,
            content_range: format!("bytes {}-{}/{total}", range.start, range.end),
            body,
        })
    }
}

pub(crate) struct TempCacheDir(std::path::PathBuf);

impl TempCacheDir {
    pub(crate) fn new(label: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-t06-app-{label}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempCacheDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn structured_block(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| b"wasos-progressive-compressed-block-0123456789\n"[i % 46])
        .collect()
}

pub(crate) fn make_lz4_rle_bomb_frame(expected_raw_len: usize) -> Vec<u8> {
    let mut match_extra = (expected_raw_len - 1) - 4;
    let mut payload = vec![0x1F, 0x00, 0x01, 0x00];
    while match_extra >= 255 {
        payload.push(255);
        match_extra -= 255;
    }
    payload.push(match_extra as u8);
    let mut frame = Vec::with_capacity(BLOCK_FRAME_HEADER_LEN + payload.len());
    frame.push(1); // Lz4
    frame.extend_from_slice(&(expected_raw_len as u32).to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    frame
}

pub(crate) struct PerBlockRangeTransport {
    pub(crate) pack_size: u64,
    pub(crate) blocks: Vec<(ByteRange, Vec<u8>)>,
}

impl RangeTransport for PerBlockRangeTransport {
    fn fetch_range(&self, _url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        for (r, body) in &self.blocks {
            if *r == range {
                return Ok(RangeResponse {
                    status: 206,
                    content_range: format!("bytes {}-{}/{}", r.start, r.end, self.pack_size),
                    body: body.clone(),
                });
            }
        }
        Err(BlockError::InvalidRange)
    }
}

pub(crate) fn wait_prefetch_idle(host: &wasos_app::Host) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while host.blocks_prefetch_stats().unwrap().inflight_jobs > 0 {
        assert!(Instant::now() < deadline, "precarga del host agotó plazo");
        thread::sleep(Duration::from_millis(2));
    }
}
