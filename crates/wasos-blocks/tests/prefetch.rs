use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wasos_blocks::{
    BLOCK_FRAME_HEADER_LEN, BlockReader, StaticIndex, encode_block_frame, publish_bao,
    publish_bao_compressed,
};
use wasos_protocol::{
    Blake3Hash, BlockCompressionLimits, BlockError, BlockLimits, BlockPrefetchLimits, ByteRange,
    NavGeneration, NetUrl, RangeResponse, RangeTransport, ReadPoll, ReadRequestId, SessionId,
    VerifiedOrigin,
};

fn url(path: &str) -> NetUrl {
    NetUrl::parse_https(path).unwrap()
}

fn structured_payload(len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        out.push(b"wasos-prefetch-verified-block-01234567\n"[i % 39]);
    }
    out
}

fn wait_read_ready(
    reader: &mut BlockReader,
    session: SessionId,
    origin: &VerifiedOrigin,
    generation: NavGeneration,
    request: ReadRequestId,
) -> Result<Vec<u8>, BlockError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match reader.poll_verified_read(session, origin, generation, request)? {
            ReadPoll::Pending => {
                assert!(Instant::now() < deadline, "lectura verificada agotó plazo");
                thread::sleep(Duration::from_millis(2));
            }
            ReadPoll::Ready(bytes) => return Ok(bytes),
        }
    }
}

fn wait_prefetch_idle(reader: &BlockReader) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while reader.prefetch_stats().inflight_jobs > 0 {
        assert!(Instant::now() < deadline, "precarga en vuelo agotó plazo");
        thread::sleep(Duration::from_millis(2));
    }
}

struct ObservableTransport {
    pack: Vec<u8>,
    requests: Mutex<Vec<ByteRange>>,
}

impl ObservableTransport {
    fn new(pack: Vec<u8>) -> Self {
        Self {
            pack,
            requests: Mutex::new(Vec::new()),
        }
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

impl RangeTransport for ObservableTransport {
    fn fetch_range(&self, _url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        self.requests.lock().unwrap().push(range);
        let total = self.pack.len() as u64;
        if range.start > range.end || range.end >= total {
            return Err(BlockError::InvalidContentRange);
        }
        Ok(RangeResponse {
            status: 206,
            content_range: format!("bytes {}-{}/{total}", range.start, range.end),
            body: self.pack[range.start as usize..=range.end as usize].to_vec(),
        })
    }
}

struct BarrierTransport {
    pack: Vec<u8>,
    requests: Mutex<Vec<ByteRange>>,
    entered: Mutex<usize>,
    released: Mutex<bool>,
    cv: Condvar,
    block_first_only: bool,
    released_count: AtomicUsize,
}

impl BarrierTransport {
    fn new(pack: Vec<u8>, block_first_only: bool) -> Self {
        Self {
            pack,
            requests: Mutex::new(Vec::new()),
            entered: Mutex::new(0),
            released: Mutex::new(false),
            cv: Condvar::new(),
            block_first_only,
            released_count: AtomicUsize::new(0),
        }
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn wait_entered(&self, target: usize) {
        let mut g = self.entered.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while *g < target {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "transporte no entró a la barrera");
            let (next, _) = self.cv.wait_timeout(g, rem).unwrap();
            g = next;
        }
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

impl RangeTransport for BarrierTransport {
    fn fetch_range(&self, url: &NetUrl, range: ByteRange) -> Result<RangeResponse, BlockError> {
        self.fetch_range_cancellable(url, range, &AtomicBool::new(false))
    }

    fn fetch_range_cancellable(
        &self,
        _url: &NetUrl,
        range: ByteRange,
        cancel: &AtomicBool,
    ) -> Result<RangeResponse, BlockError> {
        self.requests.lock().unwrap().push(range);
        let should_block =
            !self.block_first_only || self.released_count.load(Ordering::Acquire) == 0;
        if should_block {
            {
                let mut g = self.entered.lock().unwrap();
                *g += 1;
                self.cv.notify_all();
            }
            let mut rel = self.released.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !*rel {
                let rem = deadline.saturating_duration_since(Instant::now());
                assert!(!rem.is_zero(), "barrera no liberada a tiempo");
                let (next, _) = self.cv.wait_timeout(rel, rem).unwrap();
                rel = next;
            }
            self.released_count.fetch_add(1, Ordering::AcqRel);
        }
        if cancel.load(Ordering::Acquire) {
            return Err(BlockError::Cancelled);
        }
        let total = self.pack.len() as u64;
        if range.start > range.end || range.end >= total {
            return Err(BlockError::InvalidContentRange);
        }
        Ok(RangeResponse {
            status: 206,
            content_range: format!("bytes {}-{}/{total}", range.start, range.end),
            body: self.pack[range.start as usize..=range.end as usize].to_vec(),
        })
    }
}

struct PerBlockRangeTransport {
    pack_size: u64,
    blocks: Vec<(ByteRange, Vec<u8>)>,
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

fn make_lz4_rle_bomb_frame(expected_raw_len: usize) -> Vec<u8> {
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

#[test]
fn prefetch_contiguous_verified_reuse() {
    let payload = structured_payload(65536 * 4);
    let origin = VerifiedOrigin::https("cdn.test", None).unwrap();
    let s1 = SessionId(1);
    let g1 = NavGeneration(1);

    let url_v1 = url("https://cdn.test/v1.bao");
    let mut raw_pack = Vec::new();
    let (raw_idx_bytes, root) = publish_bao(&url_v1, &payload, &mut raw_pack).unwrap();
    let tr_v1 = Arc::new(ObservableTransport::new(raw_pack));

    let url_v2 = url("https://cdn.test/v2.bao");
    let mut comp_pack = Vec::new();
    let (comp_idx_bytes, comp_root) =
        publish_bao_compressed(&url_v2, &payload, &mut comp_pack).unwrap();
    assert_eq!(root, comp_root);
    let tr_v2 = Arc::new(ObservableTransport::new(comp_pack));

    let mut reader = BlockReader::new();
    assert!(reader.prefetch_stats().enabled);

    let res_v1 = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_v1,
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&tr_v1) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();
    let res_v2 = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_v2,
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &comp_idx_bytes,
            Arc::clone(&tr_v2) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();

    // Precarga contigua de bloques 1..=2 en WASBAO01.
    let pf_range = ByteRange::new(65536, 65536 * 3 - 1).unwrap();
    let job_v1 = reader
        .start_verified_prefetch(s1, &origin, g1, res_v1, pf_range)
        .unwrap()
        .expect("debe iniciar precarga");
    assert!(job_v1.0 > 0);
    wait_prefetch_idle(&reader);
    let st = reader.prefetch_stats();
    assert_eq!(st.cached_blocks, 2);
    assert_eq!(st.cached_bytes, 65536 * 2);
    assert_eq!(st.completed_blocks, 2);
    assert_eq!(st.reserved_bytes, 0);
    assert_eq!(tr_v1.request_count(), 2);

    // Precarga repetida del mismo rango no hace peticiones de red.
    assert_eq!(
        reader
            .start_verified_prefetch(s1, &origin, g1, res_v1, pf_range)
            .unwrap(),
        None
    );
    assert_eq!(tr_v1.request_count(), 2);

    // Lectura explícita reutiliza ambos bloques sin peticiones extra y cobra BlockLimits.
    let read_req = reader
        .start_verified_read(s1, &origin, g1, res_v1, pf_range)
        .unwrap();
    let got = wait_read_ready(&mut reader, s1, &origin, g1, read_req).unwrap();
    assert_eq!(got, payload[65536..65536 * 3]);
    assert_eq!(tr_v1.request_count(), 2);
    assert!(reader.prefetch_stats().cache_hits >= 2);
    assert_eq!(reader.session_bytes(s1), 65536 * 2);

    // Precarga contigua de bloques 1..=2 en WASBAO02.
    let job_v2 = reader
        .start_verified_prefetch(s1, &origin, g1, res_v2, pf_range)
        .unwrap()
        .expect("debe iniciar precarga WASBAO02");
    assert!(job_v2.0 > 0);
    wait_prefetch_idle(&reader);
    assert_eq!(tr_v2.request_count(), 2);
    let req_v2 = reader
        .start_verified_read(s1, &origin, g1, res_v2, pf_range)
        .unwrap();
    assert_eq!(
        wait_read_ready(&mut reader, s1, &origin, g1, req_v2).unwrap(),
        payload[65536..65536 * 3]
    );
    assert_eq!(tr_v2.request_count(), 2);

    // Diferimiento por prioridad de demanda: la precarga no toca el transporte mientras hay demanda activa.
    let s2 = SessionId(2);
    let url_d = url("https://cdn.test/demand.bao");
    let mut d_pack = Vec::new();
    let (d_idx, _) = publish_bao(&url_d, &payload, &mut d_pack).unwrap();
    let demand_gate = Arc::new(BarrierTransport::new(d_pack.clone(), false));
    let res_d = reader
        .register_verified_resource(
            s2,
            origin.clone(),
            g1,
            url_d,
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &d_idx,
            Arc::clone(&demand_gate) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();
    let url_p = url("https://cdn.test/deferred.bao");
    let mut p_pack = Vec::new();
    let (p_idx, _) = publish_bao(&url_p, &payload, &mut p_pack).unwrap();
    let tr_p = Arc::new(ObservableTransport::new(p_pack));
    let res_p = reader
        .register_verified_resource(
            s2,
            origin.clone(),
            g1,
            url_p,
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &p_idx,
            Arc::clone(&tr_p) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();

    let demand_req = reader
        .start_verified_read(s2, &origin, g1, res_d, ByteRange::new(0, 1023).unwrap())
        .unwrap();
    demand_gate.wait_entered(1);

    let _deferred = reader
        .start_verified_prefetch(
            s2,
            &origin,
            g1,
            res_p,
            ByteRange::new(65536, 65536 * 2 - 1).unwrap(),
        )
        .unwrap()
        .expect("precarga admitida pero diferida");
    assert_eq!(reader.prefetch_stats().inflight_jobs, 1);
    thread::sleep(Duration::from_millis(60));
    assert_eq!(
        tr_p.request_count(),
        0,
        "la precarga no debe competir con demanda activa"
    );

    demand_gate.release();
    assert_eq!(
        wait_read_ready(&mut reader, s2, &origin, g1, demand_req).unwrap(),
        payload[..1024]
    );
    wait_prefetch_idle(&reader);
    assert_eq!(tr_p.request_count(), 1);

    // Ajuste de presupuesto más pequeño desaloja entradas antiguas y actualiza contadores.
    let before_bytes = reader.prefetch_stats().cached_bytes;
    assert!(before_bytes >= 65536 * 5);
    reader
        .set_prefetch_limits(BlockPrefetchLimits::new(2, 65536, 65536 * 2, 1, 2).unwrap())
        .unwrap();
    let shrunk = reader.prefetch_stats();
    assert!(shrunk.cached_bytes <= 65536 * 2);
    assert!(shrunk.evictions >= 3);
}

#[test]
fn prefetch_budget_revoke_and_demand_priority() {
    let payload = structured_payload(65536 * 4);
    let origin = VerifiedOrigin::https("guard.test", None).unwrap();
    let s1 = SessionId(10);
    let s2 = SessionId(20);
    let g1 = NavGeneration(1);

    // Límites inválidos rechazados.
    let mut reader =
        BlockReader::with_limits(BlockLimits::new(256 * 1024, 256 * 1024, 1024 * 1024).unwrap())
            .unwrap();
    assert_eq!(
        reader.set_prefetch_limits(BlockPrefetchLimits {
            max_blocks_per_request: 0,
            max_bytes_per_session: 65536,
            max_total_bytes: 131072,
            max_inflight_per_session: 1,
            max_inflight_total: 2,
        }),
        Err(BlockError::InvalidLimits)
    );

    let url_a = url("https://guard.test/a.bao");
    let mut raw_pack = Vec::new();
    let (raw_idx_bytes, root) = publish_bao(&url_a, &payload, &mut raw_pack).unwrap();
    let raw_idx = StaticIndex::open(&raw_idx_bytes, &url_a, root, payload.len() as u64).unwrap();

    // 1. Preempción inmediata por demanda explícita en la misma sesión.
    let gate_preempt = Arc::new(BarrierTransport::new(raw_pack.clone(), true));
    let res_preempt = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_a.clone(),
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate_preempt) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();
    let _job_p = reader
        .start_verified_prefetch(
            s1,
            &origin,
            g1,
            res_preempt,
            ByteRange::new(65536, 65536 * 4 - 1).unwrap(),
        )
        .unwrap()
        .expect("precarga iniciada");
    gate_preempt.wait_entered(1);

    let demand_req = reader
        .start_verified_read(
            s1,
            &origin,
            g1,
            res_preempt,
            ByteRange::new(0, 255).unwrap(),
        )
        .unwrap();
    let st_after_preempt = reader.prefetch_stats();
    assert!(st_after_preempt.preempted_jobs >= 1);
    assert_eq!(st_after_preempt.inflight_jobs, 0);
    assert_eq!(st_after_preempt.reserved_bytes, 0);
    gate_preempt.release();
    assert_eq!(
        wait_read_ready(&mut reader, s1, &origin, g1, demand_req).unwrap(),
        payload[..256]
    );
    thread::sleep(Duration::from_millis(50));
    assert_eq!(
        gate_preempt.request_count(),
        2,
        "bloques 2 y 3 no debieron pedirse tras preempción"
    );

    // 2. Revocación global cancela en vuelo, limpia caché y descarta respuesta tardía.
    let gate_revoke = Arc::new(BarrierTransport::new(raw_pack.clone(), false));
    let res_revoke = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_a.clone(),
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate_revoke) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();
    let _job_r = reader
        .start_verified_prefetch(
            s1,
            &origin,
            g1,
            res_revoke,
            ByteRange::new(65536, 65536 * 2 - 1).unwrap(),
        )
        .unwrap()
        .expect("precarga en vuelo");
    gate_revoke.wait_entered(1);
    reader.revoke_prefetch_budget();
    let st_revoked = reader.prefetch_stats();
    assert!(!st_revoked.enabled);
    assert_eq!(st_revoked.inflight_jobs, 0);
    assert_eq!(st_revoked.cached_blocks, 0);
    assert_eq!(st_revoked.reserved_bytes, 0);
    assert_eq!(
        reader.start_verified_prefetch(
            s1,
            &origin,
            g1,
            res_revoke,
            ByteRange::new(0, 1023).unwrap(),
        ),
        Err(BlockError::Unavailable)
    );
    gate_revoke.release();
    thread::sleep(Duration::from_millis(50));
    assert_eq!(reader.prefetch_stats().cached_blocks, 0);
    assert_eq!(reader.prefetch_stats().cached_bytes, 0);

    // Re-habilitar con presupuesto estricto.
    reader
        .set_prefetch_limits(BlockPrefetchLimits::new(2, 65536, 131072, 1, 2).unwrap())
        .unwrap();

    // 3. Aislamiento entre sesiones y WrongOwner en cancelación.
    let tr_obs = Arc::new(ObservableTransport::new(raw_pack.clone()));
    let res_s1 = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_a.clone(),
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&tr_obs) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();
    let res_s2 = reader
        .register_verified_resource(
            s2,
            origin.clone(),
            g1,
            url_a.clone(),
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&tr_obs) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();

    let gate_s1 = Arc::new(BarrierTransport::new(raw_pack.clone(), false));
    let res_s1_block = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_a.clone(),
            Blake3Hash(*root.as_bytes()),
            payload.len() as u64,
            &raw_idx_bytes,
            Arc::clone(&gate_s1) as Arc<dyn RangeTransport + Send + Sync>,
            false,
        )
        .unwrap();
    let j_s1 = reader
        .start_verified_prefetch(
            s1,
            &origin,
            g1,
            res_s1_block,
            ByteRange::new(0, 65535).unwrap(),
        )
        .unwrap()
        .unwrap();
    gate_s1.wait_entered(1);
    assert_eq!(
        reader.cancel_verified_prefetch(s2, j_s1),
        Err(BlockError::WrongOwner)
    );
    // Exceso de slots en vuelo para s1 -> QuotaExceeded, pero demanda explícita funciona.
    assert_eq!(
        reader.start_verified_prefetch(s1, &origin, g1, res_s1, ByteRange::new(0, 65535).unwrap()),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(reader.cancel_verified_prefetch(s1, j_s1), Ok(true));
    gate_s1.release();

    // Llenar cuota de s1 y s2; verificar que s2 no desaloja ni reutiliza caché de s1.
    reader
        .start_verified_prefetch(s1, &origin, g1, res_s1, ByteRange::new(0, 65535).unwrap())
        .unwrap();
    wait_prefetch_idle(&reader);
    let hits_before = reader.prefetch_stats().cache_hits;
    reader
        .start_verified_prefetch(s2, &origin, g1, res_s2, ByteRange::new(0, 65535).unwrap())
        .unwrap();
    wait_prefetch_idle(&reader);
    assert_eq!(reader.prefetch_stats().cached_blocks, 2);
    assert_eq!(reader.prefetch_stats().cache_hits, hits_before);
    let req_s2 = reader
        .start_verified_read(s2, &origin, g1, res_s2, ByteRange::new(0, 1023).unwrap())
        .unwrap();
    assert_eq!(
        wait_read_ready(&mut reader, s2, &origin, g1, req_s2).unwrap(),
        payload[..1024]
    );

    // 4. Exceso de bloques por solicitud -> QuotaExceeded.
    assert_eq!(
        reader.start_verified_prefetch(
            s1,
            &origin,
            g1,
            res_s1,
            ByteRange::new(0, 65536 * 3 - 1).unwrap(),
        ),
        Err(BlockError::QuotaExceeded)
    );

    // 5. No-bypass de BlockLimits: aunque bloque 0 de s1 esté en caché de precarga,
    // exceder BlockLimits por sesión debe devolver QuotaExceeded.
    let fill_req = reader
        .start_verified_read(
            s1,
            &origin,
            g1,
            res_s1,
            ByteRange::new(0, 256 * 1024 - 257).unwrap(),
        )
        .unwrap();
    let _ = wait_read_ready(&mut reader, s1, &origin, g1, fill_req).unwrap();
    assert_eq!(
        reader.start_verified_read(s1, &origin, g1, res_s1, ByteRange::new(0, 511).unwrap()),
        Err(BlockError::QuotaExceeded)
    );

    // 6. Prueba Bao alterada y bomba de compresión en precarga se rechazan.
    let url_evil = url("https://guard.test/evil.bao");
    let mut comp_pack = Vec::new();
    let (comp_idx_bytes, comp_root) =
        publish_bao_compressed(&url_evil, &payload[..131072], &mut comp_pack).unwrap();
    let comp_idx = StaticIndex::open(&comp_idx_bytes, &url_evil, comp_root, 131072).unwrap();
    let raw_p0_len = comp_idx.raw_proof_len(0).unwrap();
    let bomb0 = make_lz4_rle_bomb_frame(raw_p0_len);
    let c1 = comp_idx.proof_range(65536).unwrap();
    let valid_b1 = comp_pack[c1.start as usize..=c1.end as usize].to_vec();
    let mut evil_idx = comp_idx_bytes.clone();
    evil_idx[88..92].copy_from_slice(&(bomb0.len() as u32).to_le_bytes());
    evil_idx[92..96].copy_from_slice(&(valid_b1.len() as u32).to_le_bytes());
    let r0 = ByteRange::new(0, bomb0.len() as u64 - 1).unwrap();
    let r1 = ByteRange::new(
        bomb0.len() as u64,
        bomb0.len() as u64 + valid_b1.len() as u64 - 1,
    )
    .unwrap();
    let tr_bomb = Arc::new(PerBlockRangeTransport {
        pack_size: r1.end + 1,
        blocks: vec![(r0, bomb0), (r1, valid_b1)],
    });
    let res_bomb = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_evil.clone(),
            Blake3Hash(*comp_root.as_bytes()),
            131072,
            &evil_idx,
            tr_bomb,
            false,
        )
        .unwrap();
    let rejected_before = reader.prefetch_stats().rejected_blocks;
    reader.revoke_session_prefetch(s1);
    reader
        .start_verified_prefetch(s1, &origin, g1, res_bomb, ByteRange::new(0, 65535).unwrap())
        .unwrap();
    wait_prefetch_idle(&reader);
    assert!(reader.prefetch_stats().rejected_blocks > rejected_before);

    // 7. Tampered Bao válidamente comprimido también es rechazado.
    let mut single_comp = Vec::new();
    let (single_idx_bytes, single_root) =
        publish_bao_compressed(&url_evil, &payload[..65536], &mut single_comp).unwrap();
    let single_raw_len = StaticIndex::open(&single_idx_bytes, &url_evil, single_root, 65536)
        .unwrap()
        .raw_proof_len(0)
        .unwrap();
    let mut single_raw_pack = Vec::new();
    let _ = publish_bao(&url_evil, &payload[..65536], &mut single_raw_pack).unwrap();
    single_raw_pack[single_raw_len - 1] ^= 0x01;
    let (tampered_wire, _) =
        encode_block_frame(&single_raw_pack, BlockCompressionLimits::default()).unwrap();
    let mut tampered_idx = single_idx_bytes;
    tampered_idx[88..92].copy_from_slice(&(tampered_wire.len() as u32).to_le_bytes());
    let tr_tampered = Arc::new(PerBlockRangeTransport {
        pack_size: tampered_wire.len() as u64,
        blocks: vec![(
            ByteRange::new(0, tampered_wire.len() as u64 - 1).unwrap(),
            tampered_wire,
        )],
    });
    let res_tampered = reader
        .register_verified_resource(
            s1,
            origin.clone(),
            g1,
            url_evil,
            Blake3Hash(*single_root.as_bytes()),
            65536,
            &tampered_idx,
            tr_tampered,
            false,
        )
        .unwrap();
    let rej2 = reader.prefetch_stats().rejected_blocks;
    reader
        .start_verified_prefetch(
            s1,
            &origin,
            g1,
            res_tampered,
            ByteRange::new(0, 65535).unwrap(),
        )
        .unwrap();
    wait_prefetch_idle(&reader);
    assert!(reader.prefetch_stats().rejected_blocks > rej2);

    // 8. invalidate_generation y revoke_verified_resource purgan entradas de precarga.
    reader
        .start_verified_prefetch(s1, &origin, g1, res_s1, ByteRange::new(0, 65535).unwrap())
        .unwrap();
    wait_prefetch_idle(&reader);
    assert!(reader.prefetch_stats().cached_blocks >= 1);
    reader.invalidate_generation(s1, NavGeneration(2));
    assert_eq!(reader.prefetch_stats().cached_blocks, 1); // solo s2 permanece

    assert_eq!(reader.revoke_verified_resource(s2, res_s2), Ok(true));
    assert_eq!(reader.prefetch_stats().cached_blocks, 0);
    assert_eq!(reader.prefetch_stats().cached_bytes, 0);
    assert_eq!(reader.prefetch_stats().reserved_bytes, 0);
    let _ = raw_idx;
}
