use super::*;

fn audio_probe_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "audio_write_pcm" (func $write (param i64 i32 i32) (result i32)))
                (import "wasos_v1" "audio_clock_ms" (func $clock (param i64) (result i64)))
                (import "wasos_v1" "handle_close" (func $close (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (global $sid (mut i64) (i64.const 0))
                (global $next_req (mut i64) (i64.const 1))

                (func $open (param $rate i32) (param $ch i32) (param $fmt i32) (param $ring i32) (result i64)
                    (local $req i64)
                    (i32.store (i32.const 8448) (local.get $rate))
                    (i32.store (i32.const 8452) (local.get $ch))
                    (i32.store (i32.const 8456) (local.get $fmt))
                    (i32.store (i32.const 8460) (local.get $ring))
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 30))
                    (i32.store (i32.const 8240) (i32.const 8448))
                    (i32.store (i32.const 8244) (i32.const 16))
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
                    (local $s i64)
                    ;; dt=1: open 48000 Hz, 1 ch, PcmI16 (1), ring 1920 B (960 frames = 20 ms)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $s (call $open (i32.const 48000) (i32.const 1) (i32.const 1) (i32.const 1920)))
                            (global.set $sid (local.get $s))
                            (call $log_i64 (local.get $s))
                        )
                    )
                    ;; dt=2: write 960 bytes (480 frames = 10 ms)
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 960))))
                        )
                    )
                    ;; dt=3: clock_ms
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (call $clock (global.get $sid)))
                        )
                    )
                    ;; dt=4: close
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $close (global.get $sid))))
                        )
                    )
                    ;; dt=5: write 1920 bytes (full ring) + misaligned 3 bytes
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 1920))))
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 2))))
                            (call $log_i64 (i64.extend_i32_s (call $write (global.get $sid) (i32.const 0) (i32.const 3))))
                        )
                    )
                    ;; dt=6: write to foreign stream id 1
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $write (i64.const 1) (i32.const 0) (i32.const 4))))
                            (call $log_i64 (call $clock (i64.const 1)))
                            (call $log_i64 (i64.extend_i32_s (call $close (i64.const 1))))
                        )
                    )
                    ;; dt=7: open + write + trap
                    (if (i32.eq (local.get $dt) (i32.const 7))
                        (then
                            (local.set $s (call $open (i32.const 48000) (i32.const 1) (i32.const 1) (i32.const 1920)))
                            (drop (call $write (local.get $s) (i32.const 0) (i32.const 960)))
                            unreachable
                        )
                    )
                )
            )"#,
        )
        .unwrap()
}

fn run_clock_mute(
    use_process: bool,
) -> (
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
) {
    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
    }
    let tab = host
        .open_tab(VerifiedOrigin::https("audio.example", None).unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let wasm = audio_probe_wasm();
    let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();
    if use_process {
        assert_ne!(
            host.abi_child_pid(s, inst).unwrap().unwrap(),
            std::process::id()
        );
    }
    let r_open = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
    assert!(r_open[0].parse::<i64>().unwrap() > 0);
    let r_write = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
    assert_eq!(r_write, vec!["480"]);
    host.set_audio_session_muted(s, true);
    assert!(host.is_audio_session_muted(s));
    assert_eq!(host.audio_drain_all(480), Ok(480));
    let r_clock = host.step_abi_app(s, inst, 3, 30, vec![]).unwrap().logs;
    assert_eq!(r_clock, vec!["10"]);
    let r_close = host.step_abi_app(s, inst, 4, 40, vec![]).unwrap().logs;
    assert_eq!(r_close, vec!["0"]);
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);

    // Sin proveedor audio -> Unavailable (-8)
    assert!(host.remove_audio());
    let r_unavail = host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs;
    assert_eq!(r_unavail, vec!["-8"]);

    host.shutdown();
    assert!(live_children().is_empty());
    (r_open, r_write, r_clock, r_close, r_unavail)
}

#[test]
fn child_pcm_clock_mute() {
    supervised("br02_audio::child_pcm_clock_mute", || {
        let local = run_clock_mute(false);
        let child = run_clock_mute(true);
        assert_eq!(child, local, "paridad local (15) vs hijo (20) en audio");
    });
}

#[test]
fn child_pcm_overflow_attack() {
    supervised("br02_audio::child_pcm_overflow_attack", || {
        let wasm = audio_probe_wasm();
        for use_process in [false, true] {
            let host = wasos_app::boot().unwrap();
            if use_process {
                assert!(host.remove_abi());
                host.install_abi_process().unwrap();
            }
            let tab_a = host
                .open_tab(VerifiedOrigin::https("a.audio.example", None).unwrap())
                .unwrap();
            let s_a = host.tab_session(tab_a).unwrap();
            let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();
            let tab_b = host
                .open_tab(VerifiedOrigin::https("b.audio.example", None).unwrap())
                .unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

            assert_eq!(
                host.step_abi_app(s_a, i_a, 1, 10, vec![]).unwrap().logs,
                vec!["4294967296"]
            );
            let ov = host.step_abi_app(s_a, i_a, 5, 20, vec![]).unwrap().logs;
            assert_eq!(ov, vec!["960", "-5", "-1"]);
            let foreign = host.step_abi_app(s_b, i_b, 6, 30, vec![]).unwrap().logs;
            assert_eq!(foreign, vec!["-1", "-1", "-3"]);

            // Trap cleanup
            let surf_b = host
                .create_tab_surface(tab_b, Rect::new(0, 48, 4, 4).unwrap())
                .unwrap();
            let mut slot_b = Some(i_b);
            assert_eq!(
                host.step_tab_frame_isolated(s_b, &mut slot_b, surf_b, 7, 40, &[]),
                Err(AbiError::ExecutionFailed)
            );
            assert!(slot_b.is_none());
            assert_eq!(host.audio_stats().unwrap().active_streams, 1);

            // Crash (SIGKILL) con datos pendientes en proceso hijo
            if use_process {
                let pid_a = host.abi_child_pid(s_a, i_a).unwrap().unwrap();
                assert!(
                    Command::new("kill")
                        .args(["-KILL", &pid_a.to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
                assert_eq!(
                    host.step_abi_app(s_a, i_a, 3, 50, vec![]),
                    Err(AbiError::ExecutionFailed)
                );
                wait_no_pid(pid_a);
                assert_eq!(host.audio_stats().unwrap().active_streams, 0);
                assert_eq!(host.audio_stats().unwrap().buffered_bytes, 0);
            }

            host.shutdown();
            assert!(live_children().is_empty());
        }
    });
}
