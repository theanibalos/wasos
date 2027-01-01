use super::*;

fn gpu_probe_wasm() -> Vec<u8> {
    let wgsl = "struct Vertex { @builtin(position) pos: vec4f, @location(0) uv: vec2f } @vertex fn vs_main(@location(0) p: vec3f, @location(1) uv: vec3f) -> Vertex { return Vertex(vec4f(p, 1.), uv.xy); } @group(0) @binding(0) var base: texture_2d<f32>; @group(0) @binding(3) var smp: sampler; @fragment fn fs_main(v: Vertex) -> @location(0) vec4f { return textureSample(base, smp, v.uv); }";
    let wgsl_len = wgsl.len();
    let wgsl_data = wgsl;
    wat::parse_str(format!(
            r#"(module
                (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
                (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
                (import "wasos_v1" "gpu_submit" (func $gpu_submit (param i32 i32 i32) (result i64)))
                (import "wasos_v1" "handle_close" (func $del (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "{wgsl_data}")
                ;; Clear command: op=1 (u8) + r,g,b,a (f32 LE) = 17 bytes
                (data (i32.const 2048) "\82\11\00\01\00\00\80\3f\00\00\00\00\00\00\00\00\00\00\80\3f")
                ;; RGBA 2x2 pixel data (16 bytes)
                (data (i32.const 2100) "\ff\00\00\ff\00\ff\00\ff\00\00\ff\ff\ff\ff\ff\ff")

                (global $bh (mut i64) (i64.const 0))
                (global $th (mut i64) (i64.const 0))
                (global $sh (mut i64) (i64.const 0))
                (global $ph (mut i64) (i64.const 0))

                (func $buf (param $u i32) (param $sz i32) (result i64)
                    (i32.store (i32.const 8192) (local.get $u))
                    (i32.store (i32.const 8196) (local.get $sz))
                    (call $gpu_create (i32.const 1) (i32.const 8192) (i32.const 8))
                )
                (func $wbuf (param $h i64) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
                    (call $gpu_write (local.get $h) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0))
                )
                (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i64)
                    (i32.store (i32.const 8192) (local.get $w))
                    (i32.store (i32.const 8196) (local.get $h))
                    (i32.store (i32.const 8200) (local.get $fmt))
                    (call $gpu_create (i32.const 2) (i32.const 8192) (i32.const 12))
                )
                (func $wtex (param $h i64) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
                    (i32.store (i32.const 8192) (local.get $bpr))
                    (call $gpu_write (local.get $h) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 8192) (i32.const 4))
                )
                (func $sh (param $ptr i32) (param $len i32) (result i64)
                    (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))
                )
                (func $tpipe (param $sh i64) (param $lay i32) (param $fl i32) (param $planes_ptr i32) (param $count i32) (result i64)
                    (i32.store (i32.const 8192) (i32.wrap_i64 (local.get $sh)))
                    (i32.store (i32.const 8196) (local.get $lay))
                    (i32.store (i32.const 8200) (local.get $fl))
                    (i32.store (i32.const 8204) (local.get $count))
                    (memory.copy (i32.const 8208) (local.get $planes_ptr) (i32.mul (local.get $count) (i32.const 4)))
                    (call $gpu_create (i32.const 7) (i32.const 8192) (i32.add (i32.const 16) (i32.mul (local.get $count) (i32.const 4))))
                )
                (func $sub (param $ptr i32) (param $len i32) (result i32)
                    (i32.wrap_i64 (call $gpu_submit (local.get $ptr) (local.get $len) (i32.const 0)))
                )

                (func $log_i32 (param $v i32)
                    (local $neg i32)
                    (local $n i32)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i32.lt_s (local.get $v) (i32.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i32.sub (i32.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
                    )
                    (if (i32.eqz (local.get $n))
                        (then
                            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                            (i32.store8 (local.get $pos) (i32.const 48))
                        )
                        (else
                            (block $done
                                (loop $lp
                                    (br_if $done (i32.eqz (local.get $n)))
                                    (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
                                    (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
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
                    (local $b i64)
                    (local $t i64)
                    (local $s i64)
                    (local $p i64)
                    ;; dt=1: create buffer, write, create tex, write, create shader, create tex pipeline, submit
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $b (call $buf (i32.const 1) (i32.const 64)))
                            (global.set $bh (local.get $b))
                            (call $log_i32 (call $wbuf (local.get $b) (i32.const 0) (i32.const 2100) (i32.const 16)))
                            (local.set $t (call $tex (i32.const 2) (i32.const 2) (i32.const 1)))
                            (global.set $th (local.get $t))
                            (call $log_i32 (call $wtex (local.get $t) (i32.const 8) (i32.const 2100) (i32.const 16)))
                            (local.set $s (call $sh (i32.const 1024) (i32.const {wgsl_len})))
                            (global.set $sh (local.get $s))
                            (i32.store (i32.const 2200) (i32.wrap_i64 (local.get $t)))
                            (local.set $p (call $tpipe (local.get $s) (i32.const 2) (i32.const 0) (i32.const 2200) (i32.const 1)))
                            (global.set $ph (local.get $p))
                            (call $log_i32 (i64.gt_s (local.get $p) (i64.const 0)))
                            (call $log_i32 (call $sub (i32.const 2048) (i32.const 20)))
                        )
                    )
                    ;; dt=2: destroy handles
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i32 (call $del (global.get $ph)))
                            (call $log_i32 (call $del (global.get $th)))
                            (call $log_i32 (call $del (global.get $sh)))
                            (call $log_i32 (call $del (global.get $bh)))
                        )
                    )
                    ;; dt=3: attack foreign handle (1) + invalid texture dims/stride
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i32 (call $wbuf (i64.const 1) (i32.const 0) (i32.const 2100) (i32.const 16)))
                            (call $log_i32 (call $del (i64.const 1)))
                            (call $log_i32 (i32.wrap_i64 (call $tex (i32.const 0) (i32.const 2) (i32.const 0))))
                            (call $log_i32 (call $wtex (i64.const 1) (i32.const 1) (i32.const 2100) (i32.const 16)))
                        )
                    )
                    ;; dt=4: create buffer + trap
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (drop (call $buf (i32.const 1) (i32.const 64)))
                            unreachable
                        )
                    )
                    ;; dt=5: solo crear buffer
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i32 (i64.gt_s (call $buf (i32.const 1) (i32.const 64)) (i64.const 0)))
                        )
                    )
                )
            )"#
        ))
        .unwrap()
}

fn run_gpu_present(use_process: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
    }
    let origin = VerifiedOrigin::https("gpu.example", None).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let s = host.tab_session(tab).unwrap();
    let inst = host.spawn_abi_app(s, &gpu_probe_wasm(), 4, 4).unwrap();

    let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
    assert_eq!(r1, vec!["0", "0", "1", "0"]);
    let st = host.gpu_stats().unwrap();
    assert!(st.active_buffers >= 1 && st.active_shaders >= 1 && st.active_pipelines >= 1);

    let r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
    assert_eq!(r2, vec!["0", "0", "0", "0"]);
    let st2 = host.gpu_stats().unwrap();
    assert_eq!(st2.active_buffers, 0);
    assert_eq!(st2.active_shaders, 0);
    assert_eq!(st2.active_pipelines, 0);

    assert!(host.remove_gpu());
    let r3 = host.step_abi_app(s, inst, 5, 30, vec![]).unwrap().logs;
    assert_eq!(r3, vec!["0"]);

    host.shutdown();
    assert!(live_children().is_empty());
    (r1, r2, r3)
}

#[test]
fn child_gpu_texture_present() {
    supervised("br07_gpu::child_gpu_texture_present", || {
        let local = run_gpu_present(false);
        let child = run_gpu_present(true);
        assert_eq!(child, local, "paridad local (15) vs hijo (20) en gpu");
    });
}

#[test]
fn child_gpu_foreign_handle_attack() {
    supervised("br07_gpu::child_gpu_foreign_handle_attack", || {
        let wasm = gpu_probe_wasm();
        for use_process in [false, true] {
            let host = wasos_app::boot().unwrap();
            if use_process {
                assert!(host.remove_abi());
                host.install_abi_process().unwrap();
            }
            let tab_a = host
                .open_tab(VerifiedOrigin::https("a.gpu.example", None).unwrap())
                .unwrap();
            let s_a = host.tab_session(tab_a).unwrap();
            let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();
            let tab_b = host
                .open_tab(VerifiedOrigin::https("b.gpu.example", None).unwrap())
                .unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

            assert_eq!(
                host.step_abi_app(s_a, i_a, 5, 10, vec![]).unwrap().logs,
                vec!["1"]
            );
            let atk = host.step_abi_app(s_b, i_b, 3, 20, vec![]).unwrap().logs;
            assert!(
                atk.iter().all(|c| c.starts_with('-')),
                "todos los ataques GPU deben rechazarse: {atk:?}"
            );

            // Trap cleanup
            let surf_b = host
                .create_tab_surface(tab_b, Rect::new(0, 48, 4, 4).unwrap())
                .unwrap();
            let mut slot_b = Some(i_b);
            assert_eq!(
                host.step_tab_frame_isolated(s_b, &mut slot_b, surf_b, 4, 30, &[]),
                Err(AbiError::ExecutionFailed)
            );
            assert!(slot_b.is_none());
            assert_eq!(host.gpu_stats().unwrap().active_buffers, 1);

            // SIGKILL cleanup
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
                    host.step_abi_app(s_a, i_a, 5, 40, vec![]),
                    Err(AbiError::ExecutionFailed)
                );
                wait_no_pid(pid_a);
                assert_eq!(host.gpu_stats().unwrap().active_buffers, 0);
                assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
            }

            host.shutdown();
            assert!(live_children().is_empty());
        }
    });
}
