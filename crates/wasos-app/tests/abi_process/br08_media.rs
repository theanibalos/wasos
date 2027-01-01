use super::*;
use wasos_protocol::FileRights;

fn media_probe_wasm(source_handle: u64) -> Vec<u8> {
    wat::parse_str(format!(
            r#"(module
                (import "wasos_v1" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "media_ctrl" (func $media_ctrl (param i64 i32 i64 i32 i32) (result i32)))
                (import "wasos_v1" "handle_close" (func $handle_close (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (global $mh (mut i64) (i64.const 0))
                (global $ft (mut i64) (i64.const 0))
                (global $next_req (mut i64) (i64.const 1))

                (func $fs_open (param $rights i32) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 1))
                    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -5)))
                    )
                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                        (then (return (i64.extend_i32_s (i32.load (i32.const 8328)))))
                    )
                    (i64.load (i32.const 8336))
                )
                (func $fs_close (param $h i64) (result i32)
                    (call $handle_close (local.get $h))
                )
                (func $m_open (param $src i64) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 40))
                    (i64.store (i32.const 8208) (local.get $src))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -5)))
                    )
                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                        (then (return (i64.extend_i32_s (i32.load (i32.const 8328)))))
                    )
                    (i64.load (i32.const 8336))
                )
                (func $m_info (param $h i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 1) (i64.const 0) (local.get $out_ptr) (local.get $out_cap))
                )
                (func $m_pause (param $h i64) (param $paused i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 2) (i64.extend_i32_s (local.get $paused)) (i32.const 0) (i32.const 0))
                )
                (func $m_vol (param $h i64) (param $vol i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 3) (i64.extend_i32_s (local.get $vol)) (i32.const 0) (i32.const 0))
                )
                (func $m_poll (param $h i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
                    (call $media_ctrl (local.get $h) (i32.const 5) (i64.const 0) (local.get $out_ptr) (local.get $out_cap))
                )
                (func $m_rel (param $h i64) (param $lease i64) (param $gen i64) (result i32)
                    (i64.store (i32.const 8448) (local.get $gen))
                    (call $media_ctrl (local.get $h) (i32.const 6) (local.get $lease) (i32.const 8448) (i32.const 8))
                )
                (func $m_close (param $h i64) (result i32)
                    (call $handle_close (local.get $h))
                )

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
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
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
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
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $h i64)
                    (local $mh i64)
                    (loop $drain
                        (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                            (then br $drain)
                        )
                    )
                    ;; dt=1: open granted source, info, pause(1), vol(50), poll
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $h (call $m_open (i64.const {source_handle})))
                            (global.set $mh (local.get $h))
                            (call $log_i64 (i64.extend_i32_s (i64.gt_s (local.get $h) (i64.const 0))))
                            (call $log_i64 (i64.extend_i32_s (call $m_info (local.get $h) (i32.const 1024) (i32.const 128))))
                            (call $log_i64 (i64.extend_i32_s (call $m_pause (local.get $h) (i32.const 1))))
                            (call $log_i64 (i64.extend_i32_s (call $m_vol (local.get $h) (i32.const 50))))
                            (call $log_i64 (i64.extend_i32_s (call $m_poll (local.get $h) (i32.const 1280) (i32.const 128))))
                        )
                    )
                    ;; dt=2: close
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $m_close (global.get $mh))))
                        )
                    )
                    ;; dt=3: attack invalid release + foreign handle
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $m_rel (global.get $mh) (i64.const 99) (i64.const 99))))
                            (call $log_i64 (i64.extend_i32_s (call $m_info (i64.const 1) (i32.const 1024) (i32.const 128))))
                        )
                    )
                    ;; dt=4: fs_pick_open + media_open(token)
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (local.set $h (call $fs_open (i32.const 0)))
                            (local.set $mh (call $m_open (local.get $h)))
                            (if (i64.gt_s (local.get $mh) (i64.const 0))
                                (then (global.set $ft (local.get $h)))
                            )
                            (call $log_i64 (local.get $mh))
                        )
                    )
                    ;; dt=5: fs_close(token) -> debe revocar playback asociado
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $fs_close (global.get $ft))))
                        )
                    )
                    ;; dt=6: open sin cierre (para probar SIGKILL / Unavailable)
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (call $m_open (i64.const {source_handle})))
                        )
                    )
                )
            )"#
        ))
        .unwrap()
}

fn run_media_playback(use_process: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
    }
    let origin = VerifiedOrigin::https("media.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let s = host.tab_session(tab).unwrap();
    let e = host
        .host_navigate(s, origin, AppRoute::parse("/").unwrap())
        .unwrap();
    let pb = host
        .media_playback_open(s, e.generation, 4, 4, None)
        .unwrap();
    let src = host.media_grant_source(s, e.generation, pb).unwrap();
    let inst = host.spawn_abi_app(s, &media_probe_wasm(src), 4, 4).unwrap();

    let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
    assert_eq!(r1[0..4], ["1", "48", "0", "0"]);
    let r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
    assert_eq!(r2, vec!["0"]);

    assert!(host.remove_media());
    let r3 = host.step_abi_app(s, inst, 6, 30, vec![]).unwrap().logs;
    assert!(r3[0].parse::<i64>().unwrap() < 0);

    host.shutdown();
    assert!(live_children().is_empty());
    (r1, r2, r3)
}

#[test]
fn child_media_playback() {
    supervised("br08_media::child_media_playback", || {
        let local = run_media_playback(false);
        let child = run_media_playback(true);
        assert_eq!(child, local, "paridad local (15) vs hijo (20) en media");
    });
}

#[test]
fn child_media_stale_lease_attack() {
    supervised("br08_media::child_media_stale_lease_attack", || {
        let dir = std::env::temp_dir().join(format!("wasos-br08-atk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("clip.mp4"), b"dummy").unwrap();
        let click = vec![AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 1,
            b: 1,
            c: 0,
        }];

        for use_process in [false, true] {
            let host = wasos_app::boot().unwrap();
            if use_process {
                assert!(host.remove_abi());
                host.install_abi_process().unwrap();
            }
            let origin = VerifiedOrigin::https("media.example", None).unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            let s = host.tab_session(tab).unwrap();
            let _surf = host
                .create_tab_surface(tab, Rect::new(0, 48, 4, 4).unwrap())
                .unwrap();
            host.activate_tab(tab).unwrap();
            let e = host
                .host_navigate(s, origin, AppRoute::parse("/").unwrap())
                .unwrap();
            let pb = host
                .media_playback_open(s, e.generation, 4, 4, None)
                .unwrap();
            let src = host.media_grant_source(s, e.generation, pb).unwrap();
            let wasm = media_probe_wasm(src);
            let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();

            // Lease inválido y handle ajeno rechazados
            let r_atk = host.step_abi_app(s, inst, 3, 10, vec![]).unwrap().logs;
            assert!(r_atk.iter().all(|c| c.starts_with('-')), "atk={r_atk:?}");

            // Cuota open_file (máx 4 slots por sesión) + revocación vía fs_close
            let tab_q = host
                .open_tab(VerifiedOrigin::https("q.media.example", None).unwrap())
                .unwrap();
            let s_q = host.tab_session(tab_q).unwrap();
            let surf_q = host
                .create_tab_surface(tab_q, Rect::new(0, 48, 4, 4).unwrap())
                .unwrap();
            host.activate_tab(tab_q).unwrap();
            host.host_navigate(
                s_q,
                VerifiedOrigin::https("q.media.example", None).unwrap(),
                AppRoute::parse("/").unwrap(),
            )
            .unwrap();
            let inst_q = host.spawn_abi_app(s_q, &wasm, 4, 4).unwrap();
            let mut open_rcs = Vec::new();
            for i in 0..5 {
                host.queue_picked_file(s_q, &dir, "clip.mp4", FileRights::Read)
                    .unwrap();
                let log = host
                    .step_interactive_session_with_events(
                        s_q,
                        inst_q,
                        surf_q,
                        4,
                        20 + i * 10,
                        &click,
                    )
                    .unwrap()
                    .logs;
                open_rcs.push(log[0].parse::<i64>().unwrap());
            }
            assert!(open_rcs[0..4].iter().all(|&v| v > 0), "opens={open_rcs:?}");
            assert!(
                open_rcs[4] < 0,
                "5.ª apertura debe fallar por cuota: {open_rcs:?}"
            );

            // fs_close revoca el último FileHandle y su slot de media
            let before_slots = host.media_playback_stats().active_playbacks;
            let _ = host
                .step_interactive_session_with_events(s_q, inst_q, surf_q, 5, 100, &[])
                .unwrap();
            let after_slots = host.media_playback_stats().active_playbacks;
            assert!(
                after_slots < before_slots,
                "fs_close debe revocar playback: before={before_slots} after={after_slots}"
            );

            // SIGKILL en hijo con media_open activo cierra el handle sin panic
            if use_process {
                let _ = host.step_abi_app(s, inst, 6, 110, vec![]).unwrap();
                let pid = host.abi_child_pid(s, inst).unwrap().unwrap();
                assert!(
                    Command::new("kill")
                        .args(["-KILL", &pid.to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
                assert_eq!(
                    host.step_abi_app(s, inst, 3, 120, vec![]),
                    Err(AbiError::ExecutionFailed)
                );
                wait_no_pid(pid);
            }

            host.shutdown();
            assert!(live_children().is_empty());
        }
        let _ = fs::remove_dir_all(&dir);
    });
}
