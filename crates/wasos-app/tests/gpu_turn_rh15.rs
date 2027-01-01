#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod rh15 {
    use wasos_protocol::{
        GpuCommand, GpuLimits, GpuTurnUsage, Rect, VerifiedOrigin, encode_gpu_commands,
    };

    const MAX_TRANSFERS: usize = 512;
    const QUOTA_EXCEEDED: i32 = -4;

    /// Guest WAT que crea un buffer en `wasos_init` y en cada `wasos_frame`
    /// ejecuta `reads` llamadas a `gpu_read_buffer` en el mismo turno.
    /// Si `require_all_within_cap` es true, exige que las primeras `MAX_TRANSFERS`
    /// tengan éxito; en el backend en proceso, el límite de tiempo de transferencia
    /// (`TRANSFER_TIME`) puede activar `QuotaExceeded` (-4) antes de la llamada 512.
    fn transfer_budget_guest(reads: usize, require_all_within_cap: bool) -> Vec<u8> {
        let expect_last_status = if reads > MAX_TRANSFERS {
            QUOTA_EXCEEDED
        } else {
            0
        };
        let early_check = if require_all_within_cap {
            format!(
                "(if (i32.lt_u (local.get $i) (i32.const {MAX_TRANSFERS}))
                    (then
                        (if (i32.ne (local.get $status) (i32.const 0))
                            (then unreachable))))"
            )
        } else {
            "(if (i32.and (i32.ne (local.get $status) (i32.const 0))
                          (i32.ne (local.get $status) (i32.const -4)))
                (then unreachable))
             (if (i32.and (i32.eq (local.get $i) (i32.const 0))
                          (i32.ne (local.get $status) (i32.const 0)))
                (then unreachable))"
                .to_owned()
        };
        wat::parse_str(format!(
            r#"(module
                (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (global $handle (mut i64) (i64.const 0))
                (global $req_id (mut i64) (i64.const 1))
                (func $read_buf (param $h i64) (param $off i64) (param $dst i32) (param $len i32) (result i32)
                    (local $id i64) (local $rc i32) (local $got i32)
                    (local.set $id (global.get $req_id))
                    (global.set $req_id (i64.add (local.get $id) (i64.const 1)))
                    ;; SqEntry at 1024 (64 bytes): op=50 (GpuReadBuffer)
                    (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 1024) (local.get $id))
                    (i32.store16 (i32.const 1032) (i32.const 50))
                    (i64.store (i32.const 1040) (local.get $h))
                    (i64.store (i32.const 1048) (local.get $off))
                    (i32.store (i32.const 1080) (local.get $dst))
                    (i32.store (i32.const 1084) (local.get $len))
                    (local.set $rc (call $io_submit (i32.const 1024) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
                    (loop $wait
                        (local.set $got (call $io_poll (i32.const 1152) (i32.const 1)))
                        (if (i32.lt_s (local.get $got) (i32.const 0)) (then (return (local.get $got))))
                        (br_if $wait (i32.eqz (local.get $got))))
                    (i32.load (i32.const 1160)))
                (func (export "wasos_init") (param i32 i32)
                    (local $h i64)
                    (i32.store (i32.const 512) (i32.const 4))
                    (i32.store (i32.const 516) (i32.const 16))
                    (local.set $h (call $gpu_create (i32.const 1) (i32.const 512) (i32.const 8)))
                    (if (i64.le_s (local.get $h) (i64.const 0)) (then unreachable))
                    (global.set $handle (local.get $h)))
                (func (export "wasos_frame") (param i32)
                    (local $i i32)
                    (local $status i32)
                    (local.set $i (i32.const 0))
                    (block $done
                        (loop $next
                            (br_if $done (i32.ge_u (local.get $i) (i32.const {reads})))
                            (local.set $status
                                (call $read_buf (global.get $handle) (i64.const 0) (i32.const 0) (i32.const 4)))
                            {early_check}
                            (local.set $i (i32.add (local.get $i) (i32.const 1)))
                            (br $next)))
                    (if (i32.ne (local.get $status) (i32.const {expect_last_status}))
                        (then unreachable))))"#,
        ))
        .unwrap()
    }

    fn run_transfer_turn_on_host(
        host: &wasos_app::Host,
        name: &str,
        reads: usize,
        require_all_within_cap: bool,
    ) {
        let tab = host.open_tab(VerifiedOrigin::local(name).unwrap()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let inst = host
            .spawn_abi_app(
                session,
                &transfer_budget_guest(reads, require_all_within_cap),
                32,
                32,
            )
            .unwrap();
        for now in [16, 32] {
            let report = host
                .step_interactive_session(session, inst, surface, 16, now)
                .unwrap();
            assert!(!report.gpu_submitted);
        }
        host.close_tab(tab).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }

    #[test]
    fn gpu_turn_backend_parity() {
        let local_host = wasos_app::boot().unwrap();
        assert!(!local_host.is_gpu_process());
        run_transfer_turn_on_host(&local_host, "rh15-local-ok", MAX_TRANSFERS, true);
        run_transfer_turn_on_host(&local_host, "rh15-local-over", MAX_TRANSFERS + 1, true);
        local_host.shutdown();

        let proc_host = wasos_app::boot().unwrap();
        assert!(proc_host.remove_gpu());
        proc_host.install_gpu_process().unwrap();
        assert!(proc_host.is_gpu_process());
        run_transfer_turn_on_host(&proc_host, "rh15-proc-small", 4, true);
        run_transfer_turn_on_host(&proc_host, "rh15-proc-over", MAX_TRANSFERS + 1, false);
        proc_host.shutdown();
    }

    #[test]
    fn gpu_turn_split_no_reset() {
        let host = wasos_app::boot().unwrap();
        assert!(!host.is_gpu_process());
        // 512 transferencias pasan en un turno; dividirlas con una 513ª llamada
        // dentro del mismo turno debe ser rechazado con QuotaExceeded (-4).
        run_transfer_turn_on_host(&host, "rh15-split-transfers", MAX_TRANSFERS + 1, true);
        host.shutdown();

        // Comprobar también que dividir lotes de comandos dentro del mismo turno
        // acumula el presupuesto y no lo reinicia.
        let limits = GpuLimits::default();
        let one_draw = encode_gpu_commands(&[GpuCommand::Draw {
            vertex_count: 3,
            first_vertex: 0,
            instance_count: 1,
            first_instance: 0,
        }]);
        let mut usage = GpuTurnUsage::default();
        for _ in 0..limits.max_draw_calls_per_frame {
            usage = usage.after_batch(&one_draw, &limits).unwrap();
        }
        assert_eq!(
            usage.after_batch(&one_draw, &limits),
            Err(wasos_protocol::GpuError::QuotaExceeded)
        );
    }
}
