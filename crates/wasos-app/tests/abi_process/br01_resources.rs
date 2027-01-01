use super::*;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use wasos_blocks::publish_bao;
use wasos_protocol::{
    AsyncBlockLimits, Blake3Hash, ByteRange, NetUrl, RangeResponse, RangeTransport,
};

struct BarrierResourceTransport {
    pack: Vec<u8>,
    released: Mutex<bool>,
    cv: Condvar,
    corrupt_last_byte: AtomicBool,
}

impl BarrierResourceTransport {
    fn new(pack: Vec<u8>, start_released: bool, corrupt_last_byte: bool) -> Self {
        Self {
            pack,
            released: Mutex::new(start_released),
            cv: Condvar::new(),
            corrupt_last_byte: AtomicBool::new(corrupt_last_byte),
        }
    }

    fn release(&self) {
        let mut rel = self.released.lock().unwrap();
        *rel = true;
        self.cv.notify_all();
    }
}

impl RangeTransport for BarrierResourceTransport {
    fn fetch_range(
        &self,
        _url: &NetUrl,
        range: ByteRange,
    ) -> Result<RangeResponse, wasos_protocol::BlockError> {
        {
            let mut rel = self.released.lock().unwrap();
            while !*rel {
                rel = self.cv.wait(rel).unwrap();
            }
        }
        let total = self.pack.len() as u64;
        let mut body = self.pack[range.start as usize..=range.end as usize].to_vec();
        if self.corrupt_last_byte.load(Ordering::Acquire)
            && let Some(last) = body.last_mut()
        {
            *last ^= 0xFF;
        }
        Ok(RangeResponse {
            status: 206,
            content_range: format!("bytes {}-{}/{total}", range.start, range.end),
            body,
        })
    }
}

fn sample_resource_payload(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i.wrapping_mul(37)) ^ (i >> 5) ^ 0x5A) as u8)
        .collect()
}

fn resource_probe_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "io_cancel" (func $cancel (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (global $res_id (mut i64) (i64.const 0))
                (global $req_id (mut i64) (i64.const 0))
                (global $next_req (mut i64) (i64.const 1))

                (func $info (param $idx i32) (param $out i32) (result i32)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 10))
                    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $idx)))
                    (i32.store (i32.const 8248) (local.get $out))
                    (i32.store (i32.const 8252) (i32.const 16))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -5)))
                    )
                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                        (then (return (i32.load (i32.const 8328))))
                    )
                    (i32.wrap_i64 (i64.load (i32.const 8336)))
                )

                (func $start (param $res i64) (param $off i64) (param $len i32) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 11))
                    (i64.store (i32.const 8208) (local.get $res))
                    (i64.store (i32.const 8216) (local.get $off))
                    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $len)))
                    (i32.store (i32.const 8248) (i32.const 256))
                    (i32.store (i32.const 8252) (local.get $len))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -1)))
                    )
                    (if (i32.gt_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then
                            (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                                (then (return (i64.extend_i32_s (i32.load (i32.const 8328)))))
                            )
                        )
                    )
                    (local.get $req)
                )

                (func $poll (param $req i64) (param $out i32) (param $cap i32) (result i32)
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const 0)))
                    )
                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                        (then (return (i32.load (i32.const 8328))))
                    )
                    (i32.wrap_i64 (i64.load (i32.const 8336)))
                )

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 2080))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else
                            (local.set $n (local.get $v))
                        )
                    )
                    (if (i64.eqz (local.get $n))
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 48))
                        )
                        (else
                            (block $done
                                (loop $lp
                                    (br_if $done (i64.eqz (local.get $n)))
                                    (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                                    (i32.store8
                                        (local.get $pos)
                                        (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10))))
                                    )
                                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
                                    (br $lp)
                                )
                            )
                        )
                    )
                    (if (local.get $neg)
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 45))
                        )
                    )
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 2080) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $rc i32)
                    (local $rid i64)
                    (local $req i64)

                    ;; dt=1: resource_info(0) + resource_read_start(res_id, 0, 16)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $rc (call $info (i32.const 0) (i32.const 0)))
                            (call $log_i64 (i64.extend_i32_s (local.get $rc)))
                            (if (i32.eq (local.get $rc) (i32.const 1))
                                (then
                                    (local.set $rid (i64.load (i32.const 0)))
                                    (global.set $res_id (local.get $rid))
                                    (call $log_i64 (local.get $rid))
                                    (call $log_i64 (i64.load (i32.const 8)))
                                    (local.set $req (call $start (local.get $rid) (i64.const 0) (i32.const 16)))
                                    (global.set $req_id (local.get $req))
                                    (call $log_i64 (local.get $req))
                                )
                            )
                        )
                    )
                    ;; dt=2: resource_read_poll(req_id, 256, 16)
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $poll (global.get $req_id) (i32.const 256) (i32.const 16))))
                        )
                    )
                    ;; dt=3: resource_read_cancel(req_id)
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $cancel (global.get $req_id))))
                        )
                    )
                    ;; dt=4: 3 lecturas concurrentes para probar cuota
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (drop (call $info (i32.const 0) (i32.const 0)))
                            (local.set $rid (i64.load (i32.const 0)))
                            (call $log_i64 (call $start (local.get $rid) (i64.const 0) (i32.const 16)))
                            (call $log_i64 (call $start (local.get $rid) (i64.const 16) (i32.const 16)))
                            (call $log_i64 (call $start (local.get $rid) (i64.const 32) (i32.const 16)))
                        )
                    )
                    ;; dt=5: iniciar lectura y disparar trap (unreachable)
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (drop (call $info (i32.const 0) (i32.const 0)))
                            (local.set $rid (i64.load (i32.const 0)))
                            (drop (call $start (local.get $rid) (i64.const 0) (i32.const 16)))
                            unreachable
                        )
                    )
                    ;; dt=6: intentar leer ResourceId(1) de generación previa
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (call $start (i64.const 1) (i64.const 0) (i32.const 16)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
}

fn run_progressive_case(use_process: bool) -> (ColorRgba, ColorRgba, Vec<String>, ColorRgba) {
    let original = sample_resource_payload(200_123);
    let wasm = include_bytes!("../fixtures/progressive_v0.wasm");
    let url = NetUrl::parse_https("https://assets.example/data.bao").unwrap();
    let mut pack = Vec::new();
    let (index, root) = publish_bao(&url, &original, &mut pack).unwrap();
    let root = Blake3Hash(*root.as_bytes());

    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
        assert!(host.provider_ids().contains(&20));
    } else {
        assert!(host.provider_ids().contains(&15));
    }

    let origin = VerifiedOrigin::https("assets.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let session = host.tab_session(tab).unwrap();
    let entry = host
        .host_navigate(session, origin.clone(), AppRoute::parse("/").unwrap())
        .unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
        .unwrap();
    let barrier = Arc::new(BarrierResourceTransport::new(pack, false, false));
    let _res = host
        .register_verified_resource_with_transport(
            session,
            &origin,
            entry.generation,
            url,
            root,
            original.len() as u64,
            &index,
            barrier.clone(),
        )
        .unwrap();

    let inst = host.spawn_abi_app(session, wasm, 4, 4).unwrap();
    if use_process {
        let pid = host.abi_child_pid(session, inst).unwrap().unwrap();
        assert_ne!(pid, std::process::id());
    } else {
        assert_eq!(host.abi_child_pid(session, inst), Ok(None));
    }

    // Mientras la barrera retiene la respuesta, el frame no se bloquea y mantiene lectura en vuelo.
    let r0 = host
        .step_interactive_session(session, inst, surf, 16, 16)
        .unwrap();
    assert!(host.blocks_session_inflight(session).unwrap() > 0);
    let pending_px = host.surface_pixel(session, surf, 0, 0).unwrap().unwrap();
    assert_ne!(
        pending_px,
        ColorRgba::new(80, 80, 80, 255),
        "con proveedor blocks activo no debe devolver Unavailable (-6)"
    );

    // Liberar la barrera y avanzar hasta completar la lectura verificada.
    barrier.release();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut last_logs = r0.logs;
    let mut final_px0 = pending_px;
    while Instant::now() < deadline {
        let rep = host
            .step_interactive_session(session, inst, surf, 16, 32)
            .unwrap();
        last_logs = rep.logs;
        final_px0 = host.surface_pixel(session, surf, 0, 0).unwrap().unwrap();
        if host.blocks_session_inflight(session).unwrap() == 0 && final_px0 != pending_px {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let final_px1 = host.surface_pixel(session, surf, 1, 0).unwrap().unwrap();
    assert_eq!(host.blocks_session_inflight(session), Ok(0));
    assert_eq!(host.blocks_session_reserved_bytes(session), Ok(0));

    assert_eq!(host.close_tab(tab), Ok(true));
    assert_eq!(host.blocks_session_inflight(session), Ok(0));
    assert_eq!(host.blocks_session_reserved_bytes(session), Ok(0));

    // Sin proveedor `blocks`, ambos proveedores devuelven fallback gris por Unavailable (-6).
    assert!(host.remove_blocks());
    let tab_no_blk = host.open_tab(origin.clone()).unwrap();
    let s_no_blk = host.tab_session(tab_no_blk).unwrap();
    host.host_navigate(s_no_blk, origin, AppRoute::parse("/").unwrap())
        .unwrap();
    let surf_no_blk = host
        .create_tab_surface(tab_no_blk, Rect::new(0, 48, 4, 4).unwrap())
        .unwrap();
    let inst_no_blk = host.spawn_abi_app(s_no_blk, wasm, 4, 4).unwrap();
    host.step_interactive_session(s_no_blk, inst_no_blk, surf_no_blk, 16, 48)
        .unwrap();
    let fallback_px = host
        .surface_pixel(s_no_blk, surf_no_blk, 0, 0)
        .unwrap()
        .unwrap();
    assert_eq!(fallback_px, ColorRgba::new(80, 80, 80, 255));

    host.shutdown();
    assert!(live_children().is_empty());
    (final_px0, final_px1, last_logs, fallback_px)
}

#[test]
fn child_verified_resource_read() {
    supervised("br01_resources::child_verified_resource_read", || {
        let local = run_progressive_case(false);
        let child = run_progressive_case(true);
        assert_eq!(child, local, "paridad local (15) vs hijo (20) en resources");
    });
}

fn run_stale_and_quota_matrix(use_process: bool) {
    let original = sample_resource_payload(128 * 1024);
    let url = NetUrl::parse_https("https://assets.example/probe.bao").unwrap();
    let mut pack = Vec::new();
    let (index, root) = publish_bao(&url, &original, &mut pack).unwrap();
    let root = Blake3Hash(*root.as_bytes());
    let wasm = resource_probe_wasm();

    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
    }
    host.set_blocks_async_limits(AsyncBlockLimits::new(4, 2, 4).unwrap())
        .unwrap();

    let origin = VerifiedOrigin::https("assets.example", None).unwrap();

    // 1. Cancelación explícita sobre lectura pendiente.
    let tab1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let e1 = host
        .host_navigate(s1, origin.clone(), AppRoute::parse("/cancel").unwrap())
        .unwrap();
    let t1 = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
    host.register_verified_resource_with_transport(
        s1,
        &origin,
        e1.generation,
        url.clone(),
        root,
        original.len() as u64,
        &index,
        t1.clone(),
    )
    .unwrap();
    let i1 = host.spawn_abi_app(s1, &wasm, 4, 4).unwrap();
    let r_start = host.step_abi_app(s1, i1, 1, 10, vec![]).unwrap();
    assert_eq!(r_start.logs[0], "1");
    assert_eq!(host.blocks_session_inflight(s1), Ok(1));
    let r_cancel = host.step_abi_app(s1, i1, 3, 20, vec![]).unwrap();
    assert_eq!(r_cancel.logs, vec!["0"]);
    assert_eq!(host.blocks_session_inflight(s1), Ok(0));
    let r_poll_after = host.step_abi_app(s1, i1, 2, 30, vec![]).unwrap();
    assert_eq!(r_poll_after.logs, vec!["-6"]);
    t1.release();
    host.close_tab(tab1).unwrap();

    // 2. Bloque / raíz alterada -> InvalidArg (-1) y liberación de lectura en vuelo.
    let tab2 = host.open_tab(origin.clone()).unwrap();
    let s2 = host.tab_session(tab2).unwrap();
    let e2 = host
        .host_navigate(s2, origin.clone(), AppRoute::parse("/corrupt").unwrap())
        .unwrap();
    let t2 = Arc::new(BarrierResourceTransport::new(pack.clone(), true, true));
    host.register_verified_resource_with_transport(
        s2,
        &origin,
        e2.generation,
        url.clone(),
        root,
        original.len() as u64,
        &index,
        t2,
    )
    .unwrap();
    let i2 = host.spawn_abi_app(s2, &wasm, 4, 4).unwrap();
    let r2_start = host.step_abi_app(s2, i2, 1, 10, vec![]).unwrap();
    assert_eq!(r2_start.logs[0], "1");
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut corrupt_rc = "0".to_owned();
    while Instant::now() < deadline {
        let rep = host.step_abi_app(s2, i2, 2, 20, vec![]).unwrap();
        corrupt_rc = rep.logs[0].clone();
        if corrupt_rc != "0" {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(corrupt_rc, "-1", "bloque alterado debe devolver -1");
    assert_eq!(host.blocks_session_inflight(s2), Ok(0));
    host.close_tab(tab2).unwrap();

    // 3. Petición antigua tras navegación (nueva generación).
    let tab3 = host.open_tab(origin.clone()).unwrap();
    let s3 = host.tab_session(tab3).unwrap();
    let e3 = host
        .host_navigate(s3, origin.clone(), AppRoute::parse("/gen1").unwrap())
        .unwrap();
    let t3 = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
    host.register_verified_resource_with_transport(
        s3,
        &origin,
        e3.generation,
        url.clone(),
        root,
        original.len() as u64,
        &index,
        t3.clone(),
    )
    .unwrap();
    let i3_old = host.spawn_abi_app(s3, &wasm, 4, 4).unwrap();
    let _ = host.step_abi_app(s3, i3_old, 1, 10, vec![]).unwrap();
    assert_eq!(host.blocks_session_inflight(s3), Ok(1));
    host.host_navigate(s3, origin.clone(), AppRoute::parse("/gen2").unwrap())
        .unwrap();
    assert_eq!(host.blocks_session_inflight(s3), Ok(0));
    let old_poll_res = host.step_abi_app(s3, i3_old, 2, 20, vec![]);
    match old_poll_res {
        Err(AbiError::WrongOwner) => {}
        Ok(rep) => assert!(
            rep.logs[0] == "-3" || rep.logs[0] == "-13",
            "petición antigua en instancia previa debe fallar: {:?}",
            rep.logs
        ),
        Err(other) => panic!("error inesperado tras navegación: {other:?}"),
    }
    let i3_new = host.spawn_abi_app(s3, &wasm, 4, 4).unwrap();
    let r_stale = host.step_abi_app(s3, i3_new, 6, 30, vec![]).unwrap();
    assert!(
        r_stale.logs[0] == "-3" || r_stale.logs[0] == "-13",
        "petición antigua debe fallar con NotFound/StaleGeneration: {:?}",
        r_stale.logs
    );
    t3.release();
    host.close_tab(tab3).unwrap();

    // 4. Cuota de lecturas concurrentes por sesión (máx 2 -> 3.ª devuelve -4).
    let tab4 = host.open_tab(origin.clone()).unwrap();
    let s4 = host.tab_session(tab4).unwrap();
    let e4 = host
        .host_navigate(s4, origin.clone(), AppRoute::parse("/quota").unwrap())
        .unwrap();
    let t4 = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
    host.register_verified_resource_with_transport(
        s4,
        &origin,
        e4.generation,
        url.clone(),
        root,
        original.len() as u64,
        &index,
        t4.clone(),
    )
    .unwrap();
    let i4 = host.spawn_abi_app(s4, &wasm, 4, 4).unwrap();
    let r_quota = host.step_abi_app(s4, i4, 4, 10, vec![]).unwrap();
    assert_eq!(r_quota.logs.len(), 3);
    assert!(r_quota.logs[0].parse::<i64>().unwrap() > 0);
    assert!(r_quota.logs[1].parse::<i64>().unwrap() > 0);
    assert_eq!(r_quota.logs[2], "-4");
    assert_eq!(host.blocks_session_inflight(s4), Ok(2));
    t4.release();
    host.close_tab(tab4).unwrap();
    assert_eq!(host.blocks_session_inflight(s4), Ok(0));

    // 5. Limpieza tras trap Wasm (`unreachable`).
    let tab5 = host.open_tab(origin.clone()).unwrap();
    let s5 = host.tab_session(tab5).unwrap();
    let surf5 = host
        .create_tab_surface(tab5, Rect::new(0, 48, 4, 4).unwrap())
        .unwrap();
    let e5 = host
        .host_navigate(s5, origin.clone(), AppRoute::parse("/trap").unwrap())
        .unwrap();
    let t5 = Arc::new(BarrierResourceTransport::new(pack, false, false));
    host.register_verified_resource_with_transport(
        s5,
        &origin,
        e5.generation,
        url,
        root,
        original.len() as u64,
        &index,
        t5.clone(),
    )
    .unwrap();
    let mut slot5 = Some(host.spawn_abi_app(s5, &wasm, 4, 4).unwrap());
    assert_eq!(
        host.step_tab_frame_isolated(s5, &mut slot5, surf5, 5, 10, &[]),
        Err(AbiError::ExecutionFailed)
    );
    assert!(slot5.is_none());
    assert_eq!(host.blocks_session_inflight(s5), Ok(0));
    assert_eq!(host.blocks_session_reserved_bytes(s5), Ok(0));
    t5.release();
    host.close_tab(tab5).unwrap();

    host.shutdown();
    assert!(live_children().is_empty());
}

#[test]
fn child_resource_stale_attack() {
    supervised("br01_resources::child_resource_stale_attack", || {
        run_stale_and_quota_matrix(false);
        run_stale_and_quota_matrix(true);

        // 6. Caída abrupta (SIGKILL) del hijo con lectura en vuelo: libera cuota y no afecta al vecino.
        let original = sample_resource_payload(128 * 1024);
        let url = NetUrl::parse_https("https://assets.example/crash.bao").unwrap();
        let mut pack = Vec::new();
        let (index, root) = publish_bao(&url, &original, &mut pack).unwrap();
        let root = Blake3Hash(*root.as_bytes());
        let wasm = resource_probe_wasm();

        let host = wasos_app::boot().unwrap();
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();

        let origin = VerifiedOrigin::https("assets.example", None).unwrap();
        let tab_victim = host.open_tab(origin.clone()).unwrap();
        let s_victim = host.tab_session(tab_victim).unwrap();
        let e_victim = host
            .host_navigate(
                s_victim,
                origin.clone(),
                AppRoute::parse("/victim").unwrap(),
            )
            .unwrap();
        let t_victim = Arc::new(BarrierResourceTransport::new(pack.clone(), false, false));
        host.register_verified_resource_with_transport(
            s_victim,
            &origin,
            e_victim.generation,
            url.clone(),
            root,
            original.len() as u64,
            &index,
            t_victim.clone(),
        )
        .unwrap();
        let i_victim = host.spawn_abi_app(s_victim, &wasm, 4, 4).unwrap();
        let pid_victim = host.abi_child_pid(s_victim, i_victim).unwrap().unwrap();
        let rv = host
            .step_abi_app(s_victim, i_victim, 1, 10, vec![])
            .unwrap();
        assert_eq!(rv.logs[0], "1");
        assert_eq!(host.blocks_session_inflight(s_victim), Ok(1));

        let tab_healthy = host.open_tab(origin.clone()).unwrap();
        let s_healthy = host.tab_session(tab_healthy).unwrap();
        let e_healthy = host
            .host_navigate(
                s_healthy,
                origin.clone(),
                AppRoute::parse("/healthy").unwrap(),
            )
            .unwrap();
        let t_healthy = Arc::new(BarrierResourceTransport::new(pack, true, false));
        host.register_verified_resource_with_transport(
            s_healthy,
            &origin,
            e_healthy.generation,
            url,
            root,
            original.len() as u64,
            &index,
            t_healthy,
        )
        .unwrap();
        let i_healthy = host.spawn_abi_app(s_healthy, &wasm, 4, 4).unwrap();

        let kill_status = Command::new("kill")
            .args(["-KILL", &pid_victim.to_string()])
            .status()
            .unwrap();
        assert!(kill_status.success());

        assert_eq!(
            host.step_abi_app(s_victim, i_victim, 2, 20, vec![]),
            Err(AbiError::ExecutionFailed)
        );
        wait_no_pid(pid_victim);
        assert_eq!(host.blocks_session_inflight(s_victim), Ok(0));
        assert_eq!(host.blocks_session_reserved_bytes(s_victim), Ok(0));
        t_victim.release();

        // La pestaña sana completa su lectura verificada normalmente.
        let rh = host
            .step_abi_app(s_healthy, i_healthy, 1, 10, vec![])
            .unwrap();
        assert_eq!(rh.logs[0], "1");
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut healthy_rc = "0".to_owned();
        while Instant::now() < deadline {
            let rep = host
                .step_abi_app(s_healthy, i_healthy, 2, 20, vec![])
                .unwrap();
            healthy_rc = rep.logs[0].clone();
            if healthy_rc != "0" {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(healthy_rc, "16");

        host.shutdown();
        assert!(live_children().is_empty());
    });
}

#[test]
fn child_verified_resource_four_mib_pipeline() {
    supervised(
        "br01_resources::child_verified_resource_four_mib_pipeline",
        || {
            let host = wasos_app::boot().unwrap();
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();
            let origin = VerifiedOrigin::https("assets.example", None).unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            let session = host.tab_session(tab).unwrap();
            let entry = host
                .host_navigate(session, origin.clone(), AppRoute::parse("/").unwrap())
                .unwrap();
            let surf = host
                .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
                .unwrap();
            let url = NetUrl::parse_https("https://assets.example/game.bao").unwrap();
            let mut pack = Vec::new();
            const MIB: usize = 1 << 20;
            let mut data = sample_resource_payload(4 * MIB);
            for i in 0..4 {
                data[(i + 1) * MIB - 1] = (i + 1) as u8;
            }
            let (index, root) = publish_bao(&url, &data, &mut pack).unwrap();
            let barrier = Arc::new(BarrierResourceTransport::new(pack, false, false));
            host.register_verified_resource_with_transport(
                session,
                &origin,
                entry.generation,
                url,
                Blake3Hash(*root.as_bytes()),
                data.len() as u64,
                &index,
                barrier.clone(),
            )
            .unwrap();
            let module=wat::parse_str(r#"(module
            (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (memory (export "memory") 65)
            (global $started (mut i32) (i32.const 0))
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (local $i i32) (local $got i32) (local $cq i32) (local $rid i32) (local $buf i32)
                (if (i32.eqz (global.get $started))
                    (then
                        (memory.fill (i32.const 512) (i32.const 0) (i32.const 64))
                        (i64.store (i32.const 512) (i64.const 10))
                        (i32.store16 (i32.const 520) (i32.const 10))
                        (i32.store (i32.const 568) (i32.const 0))
                        (i32.store (i32.const 572) (i32.const 16))
                        (if (i32.ne (call $io_submit (i32.const 512) (i32.const 1)) (i32.const 1)) (then unreachable))
                        (if (i32.ne (call $io_poll (i32.const 256) (i32.const 1)) (i32.const 1)) (then unreachable))
                        (if (i32.ne (i32.load (i32.const 264)) (i32.const 0)) (then unreachable))
                        (if (i64.ne (i64.load (i32.const 272)) (i64.const 1)) (then unreachable))
                        (loop $start_all
                            (local.set $buf (i32.add (i32.const 65536) (i32.shl (local.get $i) (i32.const 20))))
                            (memory.fill (i32.const 512) (i32.const 0) (i32.const 64))
                            (i64.store (i32.const 512) (i64.extend_i32_u (i32.add (local.get $i) (i32.const 1))))
                            (i32.store16 (i32.const 520) (i32.const 11))
                            (i64.store (i32.const 528) (i64.load (i32.const 0)))
                            (i64.store (i32.const 536) (i64.extend_i32_u (i32.shl (local.get $i) (i32.const 20))))
                            (i64.store (i32.const 544) (i64.const 1048576))
                            (i32.store (i32.const 568) (local.get $buf))
                            (i32.store (i32.const 572) (i32.const 1048576))
                            (if (i32.ne (call $io_submit (i32.const 512) (i32.const 1)) (i32.const 1)) (then unreachable))
                            (local.set $i (i32.add (local.get $i) (i32.const 1)))
                            (br_if $start_all (i32.lt_u (local.get $i) (i32.const 4))))
                        (global.set $started (i32.const 1)) return))
                (local.set $got (call $io_poll (i32.const 256) (i32.const 4)))
                (if (i32.lt_s (local.get $got) (i32.const 0)) (then unreachable))
                (loop $poll_all
                    (if (i32.lt_s (local.get $i) (local.get $got)) (then
                        (local.set $cq (i32.add (i32.const 256) (i32.mul (local.get $i) (i32.const 32))))
                        (if (i32.ne (i32.load (i32.add (local.get $cq) (i32.const 8))) (i32.const 0)) (then unreachable))
                        (if (i64.ne (i64.load (i32.add (local.get $cq) (i32.const 16))) (i64.const 1048576)) (then unreachable))
                        (local.set $rid (i32.wrap_i64 (i64.load (local.get $cq))))
                        (local.set $buf (i32.add (i32.const 65536) (i32.shl (i32.sub (local.get $rid) (i32.const 1)) (i32.const 20))))
                        (if (i32.ne (i32.load8_u (i32.add (local.get $buf) (i32.const 1048575))) (local.get $rid)) (then unreachable))
                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                        (br $poll_all))))))"#).unwrap();
            let inst = host.spawn_abi_app(session, &module, 4, 4).unwrap();
            let first = host.step_interactive_session(session, inst, surf, 16, 16);
            let reserved = host.blocks_session_reserved_bytes(session);
            barrier.release();
            first.unwrap();
            assert_eq!(reserved, Ok(4 * MIB));
            let start = Instant::now();
            while host.blocks_session_inflight(session).unwrap() != 0 {
                assert!(start.elapsed() < Duration::from_secs(3));
                host.step_interactive_session(session, inst, surf, 16, 32)
                    .unwrap();
                thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(host.blocks_session_bytes(session), Ok(4 * MIB));
            assert_eq!(host.blocks_session_reserved_bytes(session), Ok(0));
            assert_eq!(host.close_tab(tab), Ok(true));
            host.shutdown();
        },
    );
}
