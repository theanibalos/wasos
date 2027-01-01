use super::*;
use wasos_protocol::{
    ABI_HEAVY_GUEST_THREADS, BackgroundTabPolicy, BackgroundTabScheduler, SessionId,
};
use wasos_worker::ProcessAbiManager;

fn thread_count_from_status(status: &str) -> u32 {
    status_field(status, "Threads:")
        .and_then(|v| v.parse::<u32>().ok())
        .expect("campo Threads en /proc/<pid>/status")
}

fn parallel_barrier_wasm() -> Vec<u8> {
    // Dos hilos (principal + 1 worker) se sincronizan con una barrera real
    // en memoria compartida usando `i32.atomic.rmw.add` + `memory.atomic.wait32`
    // + `memory.atomic.notify`, y cada uno escribe una mitad del framebuffer RGBA 4x2.
    // Layout de memoria compartida (1 pagina):
    //   0..32   : framebuffer RGBA (4x2 = 32 bytes; pixels 0..3 = izq, 4..7 = der)
    //   64      : contador de barrera (i32)
    //   68      : resultado de join / diagnostico
    //   72      : acumulador de llamadas completadas (i32)
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "memory" (memory 1 2 shared))
                (import "wasos_v1" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v1" "thread_join" (func $join (param i32) (result i32)))
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_thread_entry") (param $arg i32)
                    (local $prev i32)
                    (local $color i32)
                    (local.set $color (local.get $arg))
                    ;; Escribir mitad derecha del framebuffer (bytes 16..32)
                    (i32.store (i32.const 16) (local.get $color))
                    (i32.store (i32.const 20) (local.get $color))
                    (i32.store (i32.const 24) (local.get $color))
                    (i32.store (i32.const 28) (local.get $color))
                    ;; Barrera rendezvous: incrementar y despertar al hilo principal
                    (local.set $prev (i32.atomic.rmw.add (i32.const 64) (i32.const 1)))
                    (drop (memory.atomic.notify (i32.const 64) (i32.const 1)))
                    ;; Esperar a que el hilo principal tambien llegue (contador == 2)
                    (loop $wait
                        (if (i32.lt_u (i32.atomic.load (i32.const 64)) (i32.const 2))
                            (then
                                (drop (memory.atomic.wait32 (i32.const 64) (i32.const 1) (i64.const 500000000)))
                                (br $wait)
                            )
                        )
                    )
                    (drop (i32.atomic.rmw.add (i32.const 72) (i32.const 1)))
                )

                (func (export "wasos_frame") (param $dt i32)
                    (local $tid i32)
                    (local $left i32)
                    (local $right i32)
                    (local.set $left (i32.or (i32.const 0xff000000) (i32.mul (local.get $dt) (i32.const 0x000100))))
                    (local.set $right (i32.add (i32.const 0xff000011) (i32.mul (local.get $dt) (i32.const 0x000001))))
                    ;; Resetear barrera
                    (i32.atomic.store (i32.const 64) (i32.const 0))
                    (i32.atomic.store (i32.const 72) (i32.const 0))
                    ;; Lanzar worker
                    (local.set $tid (call $spawn (local.get $right)))
                    (if (i32.lt_s (local.get $tid) (i32.const 1))
                        (then unreachable)
                    )
                    ;; Escribir mitad izquierda (bytes 0..16)
                    (i32.store (i32.const 0) (local.get $left))
                    (i32.store (i32.const 4) (local.get $left))
                    (i32.store (i32.const 8) (local.get $left))
                    (i32.store (i32.const 12) (local.get $left))
                    ;; Llegar a la barrera y esperar al worker
                    (drop (i32.atomic.rmw.add (i32.const 64) (i32.const 1)))
                    (drop (memory.atomic.notify (i32.const 64) (i32.const 1)))
                    (loop $wait
                        (if (i32.lt_u (i32.atomic.load (i32.const 64)) (i32.const 2))
                            (then
                                (drop (memory.atomic.wait32 (i32.const 64) (i32.const 1) (i64.const 500000000)))
                                (br $wait)
                            )
                        )
                    )
                    ;; Join del worker
                    (if (i32.ne (call $join (local.get $tid)) (i32.const 0))
                        (then unreachable)
                    )
                    (drop (call $present (i32.const 0) (i32.const 4) (i32.const 2)))
                )
            )"#,
        )
        .unwrap()
}

fn fork_bomb_wasm() -> Vec<u8> {
    // Intenta lanzar 64 hilos desde wasos_frame y cada worker intenta lanzar 1 hijo mas.
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "memory" (memory 1 2 shared))
                (import "wasos_v1" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v1" "thread_join" (func $join (param i32) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (data (i32.const 256) "ok")
                (data (i32.const 260) "cap")

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_thread_entry") (param $arg i32)
                    ;; Intento recursivo de fork-bomb
                    (drop (call $spawn (i32.const 999)))
                    (drop (i32.atomic.rmw.add (i32.const 64) (i32.const 1)))
                )

                (func (export "wasos_frame") (param $dt i32)
                    (local $i i32)
                    (local $tid i32)
                    (local $rejected i32)
                    (local $ok_count i32)
                    (local.set $i (i32.const 0))
                    (local.set $rejected (i32.const 0))
                    (local.set $ok_count (i32.const 0))
                    ;; Ráfaga de 16 lanzamientos sin join previo para saturar el tope (2).
                    (loop $lp
                        (if (i32.lt_u (local.get $i) (i32.const 16))
                            (then
                                (local.set $tid (call $spawn (local.get $i)))
                                (if (i32.eq (local.get $tid) (i32.const -2))
                                    (then
                                        (local.set $rejected (i32.add (local.get $rejected) (i32.const 1)))
                                    )
                                    (else
                                        (if (i32.gt_s (local.get $tid) (i32.const 0))
                                            (then
                                                (i32.store
                                                    (i32.add (i32.const 1024) (i32.mul (local.get $ok_count) (i32.const 4)))
                                                    (local.get $tid)
                                                )
                                                (local.set $ok_count (i32.add (local.get $ok_count) (i32.const 1)))
                                            )
                                        )
                                    )
                                )
                                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                (br $lp)
                            )
                        )
                    )
                    (local.set $i (i32.const 0))
                    (loop $jp
                        (if (i32.lt_u (local.get $i) (local.get $ok_count))
                            (then
                                (drop (call $join (i32.load (i32.add (i32.const 1024) (i32.mul (local.get $i) (i32.const 4))))))
                                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                (br $jp)
                            )
                        )
                    )
                    (if (i32.gt_u (local.get $rejected) (i32.const 0))
                        (then (drop (call $log (i32.const 260) (i32.const 3))))
                        (else (drop (call $log (i32.const 256) (i32.const 2))))
                    )
                )
            )"#,
        )
        .unwrap()
}

fn worker_infinite_loop_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
                (import "wasos_v1" "memory" (memory 1 2 shared))
                (import "wasos_v1" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v1" "thread_join" (func $join (param i32) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (data (i32.const 256) "wto")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_thread_entry") (param i32)
                    (loop $spin (br $spin))
                )
                (func (export "wasos_frame") (param i32)
                    (local $tid i32)
                    (local.set $tid (call $spawn (i32.const 1)))
                    (if (i32.eq (call $join (local.get $tid)) (i32.const -2))
                        (then (drop (call $log (i32.const 256) (i32.const 3))))
                    )
                )
            )"#,
    )
    .unwrap()
}

fn worker_deadlock_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
                (import "wasos_v1" "memory" (memory 1 2 shared))
                (import "wasos_v1" "thread_spawn" (func $spawn (param i32) (result i32)))
                (import "wasos_v1" "thread_join" (func $join (param i32) (result i32)))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_thread_entry") (param i32)
                    (drop (memory.atomic.wait32 (i32.const 0) (i32.const 0) (i64.const -1)))
                )
                (func (export "wasos_frame") (param i32)
                    (local $tid i32)
                    (local.set $tid (call $spawn (i32.const 1)))
                    (drop (call $join (local.get $tid)))
                )
            )"#,
    )
    .unwrap()
}

fn main_deadlock_wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
                (import "wasos_v1" "memory" (memory 1 2 shared))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_thread_entry") (param i32))
                (func (export "wasos_frame") (param i32)
                    (drop (memory.atomic.wait32 (i32.const 0) (i32.const 0) (i64.const -1)))
                )
            )"#,
    )
    .unwrap()
}

#[test]
fn abi_wasm_threads_parallel_work_and_shutdown() {
    supervised(
        "thr01_tests::abi_wasm_threads_parallel_work_and_shutdown",
        || {
            assert!(live_children().is_empty());
            let host = wasos_app::boot().unwrap();
            assert!(host.remove_abi());
            host.install_abi_process().unwrap();

            let origin = VerifiedOrigin::https("thr.wasos.example", None).unwrap();
            let tab = host.open_tab(origin).unwrap();
            let session = host.tab_session(tab).unwrap();
            let surf = host
                .create_tab_surface(tab, Rect::new(0, 48, 4, 2).unwrap())
                .unwrap();

            let wasm = parallel_barrier_wasm();

            // Bajo el perfil por defecto (max_guest_threads == 0), el módulo shared debe rechazarse.
            let default_err = host.spawn_abi_app(session, &wasm, 4, 2).unwrap_err();
            assert!(
                matches!(
                    default_err,
                    AbiError::InvalidModule | AbiError::ForbiddenImport
                ),
                "esperaba rechazo sin perfil pesado, obtuvo {default_err:?}"
            );

            // Conceder perfil pesado consentido habilita wasm-threads acotado.
            let heavy = host.grant_session_heavy_profile(session, None).unwrap();
            assert_eq!(heavy.max_guest_threads, ABI_HEAVY_GUEST_THREADS);

            let inst = host.spawn_abi_app(session, &wasm, 4, 2).unwrap();
            let pid = host.abi_child_pid(session, inst).unwrap().unwrap();

            let parent_status = fs::read_to_string("/proc/self/status").unwrap();
            let parent_filters = seccomp_filter_count(&parent_status).unwrap();
            let status_text = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            verify_seccomp_inheritance(parent_filters, &status_text).unwrap();
            assert_eq!(
                status_field(&status_text, "CapEff:"),
                Some("0000000000000000")
            );
            let threads = thread_count_from_status(&status_text);
            assert!(
                threads <= 2 + ABI_HEAVY_GUEST_THREADS,
                "hilos excesivos: {threads}"
            );
            let limits_text = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
            assert_eq!(parse_limit(&limits_text, "Max processes"), Some((0, 0)));

            // Frame paralelo 1: dt = 16 -> left=0xff001000, right=0xff000021.
            host.activate_tab(tab).unwrap();
            let rep = host
                .step_interactive_session(session, inst, surf, 16, 100)
                .unwrap();
            assert!(rep.presented.is_some());
            assert_eq!(
                host.surface_pixel(session, surf, 0, 0),
                Ok(Some(ColorRgba::new(0x00, 0x10, 0x00, 0xff)))
            );
            assert_eq!(
                host.surface_pixel(session, surf, 0, 1),
                Ok(Some(ColorRgba::new(0x21, 0x00, 0x00, 0xff)))
            );

            // Pausa automática en segundo plano salvo [FONDO].
            let mut sched = BackgroundTabScheduler::new(BackgroundTabPolicy::Pause).unwrap();
            let now_ms = 132u64;
            assert!(!sched.should_step(tab, false, now_ms));
            assert!(sched.toggle_pinned(tab));
            assert!(sched.should_step(tab, false, now_ms));
            let rep2 = host
                .step_interactive_session(session, inst, surf, 32, now_ms)
                .unwrap();
            assert!(rep2.presented.is_some());
            assert_eq!(
                host.surface_pixel(session, surf, 0, 0),
                Ok(Some(ColorRgba::new(0x00, 0x20, 0x00, 0xff)))
            );
            assert_eq!(
                host.surface_pixel(session, surf, 0, 1),
                Ok(Some(ColorRgba::new(0x31, 0x00, 0x00, 0xff)))
            );
            assert!(!sched.toggle_pinned(tab));
            assert!(!sched.should_step(tab, false, now_ms + 16));

            // Cierre limpio sin hilos ni procesos huérfanos.
            assert_eq!(host.close_tab(tab), Ok(true));
            wait_no_pid(pid);
            host.shutdown();
            assert!(live_children().is_empty());
        },
    );
}

#[test]
fn abi_wasm_threads_fork_bomb_and_deadlock_attack() {
    supervised(
        "thr01_tests::abi_wasm_threads_fork_bomb_and_deadlock_attack",
        || {
            assert!(live_children().is_empty());

            // 1) Flags CLI hostiles deben rechazarse antes de iniciar el runtime.
            for bad_args in [
                vec!["--abi-child", "--threads=0"],
                vec!["--abi-child", "--threads=9"],
                vec!["--abi-child", "--threads=abc"],
                vec!["--abi-child", "--threads=2", "--threads=2"],
            ] {
                let out = Command::new(env!("CARGO_BIN_EXE_wasos-app"))
                    .args(&bad_args)
                    .output()
                    .unwrap();
                assert!(!out.status.success(), "flag hostil aceptado: {bad_args:?}");
            }

            // 2) Fork-bomb (principal + recursivo en workers) contenido con tope estricto.
            let limits = AbiLimits::heavy_app_profile()
                .with_max_guest_threads(2)
                .unwrap()
                .with_timeouts(300, 150)
                .unwrap();
            let mut mgr = ProcessAbiManager::with_limits(
                env!("CARGO_BIN_EXE_wasos-app"),
                ["--abi-child"],
                limits,
            )
            .unwrap()
            .with_timeouts(Duration::from_secs(5), Duration::from_millis(600));

            let safe_s = SessionId(701);
            let safe_id = mgr.spawn(safe_s, &interactive_wasm(), 4, 4).unwrap();

            let parent_threads_before =
                thread_count_from_status(&fs::read_to_string("/proc/self/status").unwrap());

            let bomb_s = SessionId(702);
            let bomb_id = mgr.spawn(bomb_s, &fork_bomb_wasm(), 4, 4).unwrap();
            let bomb_pid = mgr.child_pid(bomb_s, bomb_id).unwrap();
            let bomb_status = fs::read_to_string(format!("/proc/{bomb_pid}/status")).unwrap();
            assert!(thread_count_from_status(&bomb_status) <= 2 + 2);
            let bomb_limits = fs::read_to_string(format!("/proc/{bomb_pid}/limits")).unwrap();
            assert_eq!(parse_limit(&bomb_limits, "Max processes"), Some((0, 0)));

            // Muestrear pico observado de hilos y RSS durante todo el step_frame de la fork-bomb,
            // sincronizando el arranque para exigir al menos una muestra válida (no aprobar con ceros).
            let stop_sampler = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stop_flag = std::sync::Arc::clone(&stop_sampler);
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let sampler = thread::spawn(move || {
                let mut peak_threads = 0u32;
                let mut peak_rss_kb = 0u64;
                let mut samples = 0usize;
                let mut sent_ready = false;
                loop {
                    if let Ok(st) = fs::read_to_string(format!("/proc/{bomb_pid}/status")) {
                        let threads =
                            status_field(&st, "Threads:").and_then(|v| v.parse::<u32>().ok());
                        let rss = ["VmRSS:", "VmHWM:"]
                            .into_iter()
                            .filter_map(|key| {
                                status_field(&st, key)
                                    .and_then(|v| v.split_whitespace().next())
                                    .and_then(|v| v.parse::<u64>().ok())
                            })
                            .max();
                        if let (Some(t), Some(kb)) = (threads, rss) {
                            peak_threads = peak_threads.max(t);
                            peak_rss_kb = peak_rss_kb.max(kb);
                            samples += 1;
                            if !sent_ready {
                                let _ = ready_tx.send(());
                                sent_ready = true;
                            }
                        }
                    }
                    if sent_ready && stop_flag.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                (samples, peak_threads, peak_rss_kb)
            });
            ready_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("el muestreador no tomó la lectura base a tiempo");

            // Medir también la latencia de otra pestaña sana *durante* la fork-bomb concurrente.
            let (conc_tx, conc_rx) = std::sync::mpsc::channel();
            let conc_handle = thread::spawn(move || {
                let mut conc_mgr = ProcessAbiManager::with_limits(
                    env!("CARGO_BIN_EXE_wasos-app"),
                    ["--abi-child"],
                    AbiLimits::default(),
                )
                .unwrap()
                .with_timeouts(Duration::from_secs(5), Duration::from_millis(600));
                let cs = SessionId(799);
                let cid = conc_mgr.spawn(cs, &interactive_wasm(), 4, 4).unwrap();
                let _ = conc_tx.send(());
                let t0 = Instant::now();
                let res = conc_mgr.step_frame(cs, cid, 16, 15, vec![]);
                let elapsed = t0.elapsed();
                conc_mgr.clear_all();
                (res.is_ok(), elapsed)
            });
            conc_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("la pestaña concurrente no arrancó a tiempo");

            let rep = mgr.step_frame(bomb_s, bomb_id, 16, 10, vec![]).unwrap();
            stop_sampler.store(true, std::sync::atomic::Ordering::Release);
            let (samples, peak_threads, peak_rss_kb) = sampler.join().unwrap();
            let (conc_ok, conc_latency) = conc_handle.join().unwrap();
            assert!(
                conc_ok,
                "la pestaña sana concurrente falló durante fork-bomb"
            );
            assert!(
                conc_latency < Duration::from_millis(500),
                "latencia concurrente excesiva durante fork-bomb: {conc_latency:?}"
            );
            assert_eq!(rep.logs, vec!["cap"]);
            assert!(
                samples >= 1,
                "el muestreador no registró ninguna muestra válida"
            );
            assert!(
                peak_threads >= 1 && peak_threads <= 2 + 2,
                "pico observado de hilos inválido/excedido ({samples} muestras): {peak_threads}"
            );
            assert!(
                peak_rss_kb > 0 && peak_rss_kb <= 512 * 1024,
                "pico observado de RSS inválido/excedido ({samples} muestras): {peak_rss_kb} KiB"
            );
            // VmHWM del kernel es el máximo absoluto de RSS del proceso (no solo muestreado).
            let bomb_status_after = fs::read_to_string(format!("/proc/{bomb_pid}/status")).unwrap();
            let kernel_hwm_kb = status_field(&bomb_status_after, "VmHWM:")
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| v.parse::<u64>().ok())
                .expect("campo VmHWM en /proc/<pid>/status");
            assert!(
                kernel_hwm_kb > 0 && kernel_hwm_kb <= 512 * 1024,
                "VmHWM absoluto del kernel inválido/excedido: {kernel_hwm_kb} KiB"
            );
            assert!(thread_count_from_status(&bomb_status_after) <= 2 + 2);
            mgr.destroy(bomb_s, bomb_id).unwrap();
            wait_no_pid(bomb_pid);

            // Pestaña sana vecina sigue intacta y con latencia acotada.
            let t0 = Instant::now();
            assert!(mgr.step_frame(safe_s, safe_id, 16, 20, vec![]).is_ok());
            let safe_latency = t0.elapsed();
            assert!(
                safe_latency < Duration::from_millis(500),
                "latencia excesiva en pestaña vecina tras fork-bomb: {safe_latency:?}"
            );

            // 3) Bucle infinito en worker cortado por epoch_interruption (join devuelve -2).
            let spin_s = SessionId(703);
            let spin_id = mgr
                .spawn(spin_s, &worker_infinite_loop_wasm(), 4, 4)
                .unwrap();
            let spin_pid = mgr.child_pid(spin_s, spin_id).unwrap();
            let spin_rep = mgr.step_frame(spin_s, spin_id, 16, 30, vec![]).unwrap();
            assert_eq!(spin_rep.logs, vec!["wto"]);
            mgr.destroy(spin_s, spin_id).unwrap();
            wait_no_pid(spin_pid);
            assert!(mgr.step_frame(safe_s, safe_id, 16, 40, vec![]).is_ok());

            // 4) Deadlock en worker (memory.atomic.wait32 infinito): hijo termina limpio sin fugas.
            let dl_s = SessionId(704);
            let dl_id = mgr.spawn(dl_s, &worker_deadlock_wasm(), 4, 4).unwrap();
            let dl_pid = mgr.child_pid(dl_s, dl_id).unwrap();
            let dl_err = mgr.step_frame(dl_s, dl_id, 16, 50, vec![]).unwrap_err();
            assert!(
                matches!(dl_err, AbiError::Timeout | AbiError::ExecutionFailed),
                "esperaba Timeout/ExecutionFailed en deadlock worker, obtuvo {dl_err:?}"
            );
            let _ = mgr.destroy(dl_s, dl_id);
            wait_no_pid(dl_pid);
            assert!(mgr.step_frame(safe_s, safe_id, 16, 60, vec![]).is_ok());

            // 5) Deadlock en hilo principal: watchdog del padre mata el hijo y recupera cuota.
            let mdl_s = SessionId(705);
            let mdl_id = mgr.spawn(mdl_s, &main_deadlock_wasm(), 4, 4).unwrap();
            let mdl_pid = mgr.child_pid(mdl_s, mdl_id).unwrap();
            assert_eq!(
                mgr.step_frame(mdl_s, mdl_id, 16, 70, vec![]),
                Err(AbiError::ExecutionFailed)
            );
            wait_no_pid(mdl_pid);
            assert!(mgr.step_frame(safe_s, safe_id, 16, 80, vec![]).is_ok());

            // 6) SIGKILL en caliente sobre hijo multihilo.
            let kill_s = SessionId(706);
            let kill_id = mgr.spawn(kill_s, &fork_bomb_wasm(), 4, 4).unwrap();
            let kill_pid = mgr.child_pid(kill_s, kill_id).unwrap();
            assert!(
                Command::new("kill")
                    .args(["-KILL", &kill_pid.to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(
                mgr.step_frame(kill_s, kill_id, 16, 90, vec![]),
                Err(AbiError::ExecutionFailed)
            );
            wait_no_pid(kill_pid);
            assert!(mgr.step_frame(safe_s, safe_id, 16, 100, vec![]).is_ok());

            // 7) Recuperación de cuotas: una nueva sesión multihilo vuelve a ejecutarse bien
            //    y no quedan hilos ni procesos residuales en el padre ni hijos.
            let rec_s = SessionId(707);
            let rec_id = mgr.spawn(rec_s, &parallel_barrier_wasm(), 4, 2).unwrap();
            let rec_pid = mgr.child_pid(rec_s, rec_id).unwrap();
            let rec_rep = mgr.step_frame(rec_s, rec_id, 16, 110, vec![]).unwrap();
            assert!(rec_rep.presented.is_some());
            mgr.destroy(rec_s, rec_id).unwrap();
            wait_no_pid(rec_pid);

            mgr.clear_all();
            assert!(live_children().is_empty());
            let parent_threads_after =
                thread_count_from_status(&fs::read_to_string("/proc/self/status").unwrap());
            assert!(
                parent_threads_after <= parent_threads_before + 1,
                "hilos residuales en padre: before={parent_threads_before}, after={parent_threads_after}"
            );
        },
    );
}

const SDK_THREADS: &[u8] = include_bytes!("../../../../fixtures/thr02.wasm");

#[test]
fn sdk_threads_denied() {
    supervised("thr01_tests::sdk_threads_denied", || {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("threads.example", None).unwrap())
            .unwrap();
        let session = host.tab_session(tab).unwrap();
        assert!(matches!(
            host.spawn_abi_app(session, SDK_THREADS, 2, 1),
            Err(AbiError::InvalidModule | AbiError::ForbiddenImport)
        ));
        assert_eq!(host.close_tab(tab), Ok(true));
        host.shutdown();
        assert!(live_children().is_empty());
    });
}

#[test]
fn sdk_threads_parallel() {
    supervised("thr01_tests::sdk_threads_parallel", || {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::https("threads.example", None).unwrap())
            .unwrap();
        let session = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 48, 2, 1).unwrap())
            .unwrap();
        host.grant_session_heavy_profile(session, None).unwrap();
        let inst = host.spawn_abi_app(session, SDK_THREADS, 2, 1).unwrap();
        let pid = host.abi_child_pid(session, inst).unwrap().unwrap();
        host.activate_tab(tab).unwrap();
        // La plantilla comprueba además que el auxiliar no pueda lanzar otra tarea.
        for dt in 1..=32u32 {
            let frame = host
                .step_interactive_session(session, inst, surface, dt, 100 + u64::from(dt) * 32)
                .unwrap();
            assert!(frame.presented.is_some());
            for x in 0..2 {
                assert_eq!(
                    host.surface_pixel(session, surface, x, 0),
                    Ok(Some(ColorRgba::new(0, ((dt + x) * 4) as u8, 0, 255)))
                );
            }
        }
        // El auxiliar provoca un trap. Reintentar en la misma instancia debe fallar.
        let frame = host
            .step_interactive_session(session, inst, surface, 33, 1200)
            .unwrap();
        assert!(frame.presented.is_some());
        assert_eq!(
            host.surface_pixel(session, surface, 0, 0),
            Ok(Some(ColorRgba::new(0, 255, 0, 255)))
        );
        assert_eq!(host.close_tab(tab), Ok(true));
        wait_no_pid(pid);
        host.shutdown();
        assert!(live_children().is_empty());
    });
}
