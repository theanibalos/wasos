#[test]
fn gpu_feature() {
    #[cfg(not(feature = "gpu"))]
    {
        use wasos_protocol::GpuError;
        let host = wasos_app::boot().unwrap();
        assert!(!host.has_gpu_backend());
        assert!(!host.provider_ids().contains(&17));
        assert_eq!(host.gpu_stats(), Err(GpuError::Unavailable));
    }

    #[cfg(feature = "gpu")]
    {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--quiet",
                "--offline",
                "--locked",
                "--no-default-features",
                "--features",
                "gpu",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "WasOS: 1 providers\nprovider 17\n"
        );

        let host = wasos_app::boot().unwrap();
        assert!(host.has_gpu_backend());
        assert!(host.provider_ids().contains(&17));
        assert_eq!(
            host.gpu_stats(),
            Ok(wasos_app::GpuStats {
                active_buffers: 0,
                active_shaders: 0,
                active_pipelines: 0,
                total_vram_bytes: 0,
            })
        );
    }
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn gpu_wasm_3d_render() {
    use wasos_protocol::{Rect, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let session = host.tab_session(tab).unwrap();
    let _surface = host
        .create_tab_surface(tab, Rect::new(0, 48, 320, 240).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let bytes = include_bytes!("../../../www/scene3d.wasm");
    let inst = host.spawn_abi_app(session, bytes, 320, 240).unwrap();

    let report = host
        .step_interactive_session(session, inst, _surface, 16, 16)
        .unwrap();
    assert!(report.gpu_submitted);

    let stats = host.gpu_stats().unwrap();
    assert!(stats.active_buffers >= 2);
    assert_eq!(stats.active_shaders, 1);
    assert_eq!(stats.active_pipelines, 1);
    assert!(stats.total_vram_bytes > 0);

    let rgba = host.render_gpu_offscreen(session, 160, 120).unwrap();
    assert_eq!(rgba.len(), 160 * 120 * 4);
    let corner = &rgba[0..4];
    let has_lit_pixels = rgba.chunks_exact(4).any(|px| px != corner);
    assert!(
        has_lit_pixels,
        "la escena 3D debe dibujar geometria visible"
    );

    host.close_tab(tab).unwrap();
    assert_eq!(
        host.gpu_stats(),
        Ok(wasos_app::GpuStats {
            active_buffers: 0,
            active_shaders: 0,
            active_pipelines: 0,
            total_vram_bytes: 0,
        })
    );
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn gpu_sandbox_attack() {
    use wasos_protocol::{Rect, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();

    let t1 = host.open_tab(origin.clone()).unwrap();
    let s1 = host.tab_session(t1).unwrap();
    let surf1 = host
        .create_tab_surface(t1, Rect::new(0, 48, 320, 240).unwrap())
        .unwrap();
    let inst1 = host
        .spawn_abi_app(s1, include_bytes!("../../../www/scene3d.wasm"), 320, 240)
        .unwrap();

    let t2 = host.open_tab(origin).unwrap();
    let s2 = host.tab_session(t2).unwrap();
    let surf2 = host
        .create_tab_surface(t2, Rect::new(0, 48, 320, 240).unwrap())
        .unwrap();
    let inst2 = host
        .spawn_abi_app(s2, include_bytes!("fixtures/abi_gpu_attack.wasm"), 320, 240)
        .unwrap();

    let atk_report = host
        .step_interactive_session(s2, inst2, surf2, 16, 16)
        .unwrap();
    assert!(!atk_report.gpu_submitted);

    let ok_report = host
        .step_interactive_session(s1, inst1, surf1, 16, 32)
        .unwrap();
    assert!(ok_report.gpu_submitted);
    let rgba = host.render_gpu_offscreen(s1, 64, 64).unwrap();
    assert!(rgba.chunks_exact(4).any(|px| px != &rgba[0..4]));
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod gpu_attack_cases {
    use wasos_protocol::{Rect, VerifiedOrigin};

    fn run_single_attack(wat_src: &str) -> (i32, bool, wasos_app::GpuStats) {
        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 320, 240).unwrap())
            .unwrap();
        let wasm = wat::parse_str(wat_src).unwrap();
        let inst = host.spawn_abi_app(sid, &wasm, 320, 240).unwrap();
        let report = host
            .step_interactive_session(sid, inst, surf, 16, 16)
            .unwrap();
        let stats = host.gpu_stats().unwrap();
        let code = report.logs[0].parse::<i32>().unwrap();
        host.close_tab(tab).unwrap();
        (code, report.gpu_submitted, stats)
    }

    fn zero_stats() -> wasos_app::GpuStats {
        wasos_app::GpuStats {
            active_buffers: 0,
            active_shaders: 0,
            active_pipelines: 0,
            total_vram_bytes: 0,
        }
    }

    #[test]
    fn gpu_invalid_shader_rejected_individually() {
        let (code, submitted, stats) = run_single_attack(
            r#"(module
              (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
              (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "not valid wgsl @@@")
              (data (i32.const 64) "-0")
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param i32)
                (local $rc i32)
                (local.set $rc (i32.wrap_i64 (call $gpu_create (i32.const 5) (i32.const 0) (i32.const 18))))
                (i32.store8 (i32.const 65) (i32.add (i32.const 48) (i32.sub (i32.const 0) (local.get $rc))))
                (drop (call $log (i32.const 64) (i32.const 2)))
              )
            )"#,
        );
        assert_eq!(code, -1, "shader inválido debe devolver -1 (InvalidArg)");
        assert!(!submitted);
        assert_eq!(stats, zero_stats(), "no debe quedar reserva residual");
    }

    #[test]
    fn gpu_oversized_buffer_rejected_by_quota() {
        let (code, submitted, stats) = run_single_attack(
            r#"(module
              (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
              (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 64) "-0")
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param i32)
                (local $rc i32)
                (i32.store (i32.const 0) (i32.const 1))
                (i32.store (i32.const 4) (i32.const 536870912))
                (local.set $rc (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 0) (i32.const 8))))
                (i32.store8 (i32.const 65) (i32.add (i32.const 48) (i32.sub (i32.const 0) (local.get $rc))))
                (drop (call $log (i32.const 64) (i32.const 2)))
              )
            )"#,
        );
        assert_eq!(code, -4, "buffer excesivo debe devolver -4 (QuotaExceeded)");
        assert!(!submitted);
        assert_eq!(stats, zero_stats(), "no debe quedar reserva residual");
    }

    #[test]
    fn gpu_submit_oob_pointer_rejected_invalid_memory() {
        let (code, submitted, stats) = run_single_attack(
            r#"(module
              (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
              (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 64) "-00")
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param i32)
                (local $rc i32)
                (local $abs i32)
                (local.set $rc (i32.wrap_i64 (call $submit (i32.const 0x3ffffff0) (i32.const 64) (i32.const 0))))
                (local.set $abs (i32.sub (i32.const 0) (local.get $rc)))
                (if (i32.ge_s (local.get $abs) (i32.const 10))
                    (then
                        (i32.store8 (i32.const 65) (i32.add (i32.const 48) (i32.div_u (local.get $abs) (i32.const 10))))
                        (i32.store8 (i32.const 66) (i32.add (i32.const 48) (i32.rem_u (local.get $abs) (i32.const 10))))
                        (drop (call $log (i32.const 64) (i32.const 3))))
                    (else
                        (i32.store8 (i32.const 65) (i32.add (i32.const 48) (local.get $abs)))
                        (drop (call $log (i32.const 64) (i32.const 2)))))
              )
            )"#,
        );
        assert_eq!(code, -10, "puntero OOB debe devolver -10 (MemoryFault)");
        assert!(!submitted);
        assert_eq!(stats, zero_stats(), "no debe quedar reserva residual");
    }
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod desktop {
    use wasos_protocol::{AbiNavRequest, InputEvent, NavMode, PointerAction, Rect, VerifiedOrigin};

    #[test]
    fn desktop_scene_link() {
        let host = wasos_app::boot().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let spawn = |bytes: &[u8]| host.spawn_abi_app(sid, bytes, 800, 540).unwrap();
        let step = |inst, t| {
            host.step_interactive_session(sid, inst, surface, 16, t)
                .unwrap()
        };
        let index = spawn(include_bytes!("../../../www/index.wasm"));
        assert!(step(index, 16).presented.is_some());
        host.dispatch_input(InputEvent::pointer(100, 460, PointerAction::Down))
            .unwrap();
        assert_eq!(
            step(index, 32).nav_request,
            Some(AbiNavRequest::parse("/scene3d.wasm", NavMode::Push).unwrap())
        );
        host.destroy_abi_app(sid, index).unwrap();
        let scene = spawn(include_bytes!("../../../www/scene3d.wasm"));
        let frame = step(scene, 48);
        assert!(frame.gpu_submitted && frame.presented.is_none());
        host.destroy_abi_app(sid, scene).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }

    #[test]
    fn desktop_rejected_submission() {
        let host = wasos_app::boot().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 56, 800, 540).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        for (bytes, expected) in [
            (&include_bytes!("../../../www/scene3d.wasm")[..], true),
            (&include_bytes!("fixtures/abi_gpu_attack.wasm")[..], false),
            (&include_bytes!("../../../www/index.wasm")[..], false),
        ] {
            let inst = host.spawn_abi_app(sid, bytes, 800, 540).unwrap();
            let frame = host
                .step_interactive_session(sid, inst, surface, 16, 16)
                .unwrap();
            assert_eq!(frame.gpu_submitted, expected);
            host.destroy_abi_app(sid, inst).unwrap();
            assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
        }
    }
}

#[cfg(all(feature = "abi", feature = "gpu"))]
#[path = "fixtures/video_texture.rs"]
mod video_texture;

#[cfg(all(feature = "abi", feature = "gpu"))]
mod gpu04_tests {
    use wasos_protocol::{GpuCommand, GpuHandle, encode_gpu_commands};

    const WGSL_OPAQUE: &str = r#"@group(0) @binding(0) var<uniform> _u: vec4f;
struct VOut { @builtin(position) pos: vec4f, @location(0) col: vec3f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) c: vec3f) -> VOut { return VOut(vec4f(p, 1.0), c); }
@fragment fn fs_main(i: VOut) -> @location(0) vec4f { return vec4f(i.col * _u.rgb, 1.0); }"#;

    const WGSL_HALF_ALPHA: &str = r#"@group(0) @binding(0) var<uniform> _u: vec4f;
struct VOut { @builtin(position) pos: vec4f, @location(0) col: vec3f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) c: vec3f) -> VOut { return VOut(vec4f(p, 1.0), c); }
@fragment fn fs_main(i: VOut) -> @location(0) vec4f { return vec4f(i.col * _u.rgb, 0.5); }"#;

    fn esc(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("\\{b:02x}")).collect()
    }

    fn enc_verts(verts: &[[f32; 6]]) -> Vec<u8> {
        verts
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    #[test]
    fn gpu_blend_scissor_lines() {
        let host = wasos_app::boot().unwrap();
        let s = host.open_session().unwrap();

        let red_quad = enc_verts(&[
            [-1.0, -1.0, 0.0, 1.0, 0.0, 0.0],
            [1.0, -1.0, 0.0, 1.0, 0.0, 0.0],
            [-1.0, 1.0, 0.0, 1.0, 0.0, 0.0],
            [1.0, -1.0, 0.0, 1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0, 1.0, 0.0, 0.0],
            [-1.0, 1.0, 0.0, 1.0, 0.0, 0.0],
        ]);
        let blue_quad = enc_verts(&[
            [-1.0, -1.0, 0.0, 0.0, 0.0, 1.0],
            [1.0, -1.0, 0.0, 0.0, 0.0, 1.0],
            [-1.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            [1.0, -1.0, 0.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            [-1.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        ]);
        let green_line = enc_verts(&[
            [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        ]);

        let wgsl_op = WGSL_OPAQUE.replace('\n', " ");
        let wgsl_ha = WGSL_HALF_ALPHA.replace('\n', " ");
        let white_u: Vec<u8> = [1.0_f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect();
        let wasm = wat::parse_str(format!(
            r#"(module
            (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
            (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
            (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
            (memory (export "memory") 1)
            ;; 0..144 red_quad, 144..288 blue_quad, 288..336 green_line, 336..352 white_u
            ;; 512.. wgsl_op, 1024.. wgsl_ha, 2048.. cmd buf (129B), 4096.. scratch
            (global $p_op (mut i32) (i32.const 0))
            (global $p_bl (mut i32) (i32.const 0))
            (global $p_ln (mut i32) (i32.const 0))
            (global $v_red (mut i32) (i32.const 0))
            (global $v_blu (mut i32) (i32.const 0))
            (global $v_grn (mut i32) (i32.const 0))
            (global $ub (mut i32) (i32.const 0))
            (data (i32.const 0) "{red_data}")
            (data (i32.const 144) "{blu_data}")
            (data (i32.const 288) "{grn_data}")
            (data (i32.const 336) "{u_data}")
            (data (i32.const 512) "{wgsl_op}")
            (data (i32.const 1024) "{wgsl_ha}")
            (func $ok (param i32) (if (local.get 0) (then unreachable)))
            (func $shader (param $ptr i32) (param $len i32) (result i32)
                (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
            (func $pipe (param $sh i32) (param $lay i32) (param $fl i32) (result i32)
                (i32.store (i32.const 4096) (local.get $sh))
                (i32.store (i32.const 4100) (local.get $lay))
                (i32.store (i32.const 4104) (local.get $fl))
                (i32.wrap_i64 (call $gpu_create (i32.const 6) (i32.const 4096) (i32.const 12))))
            (func $buf (param $u i32) (param $sz i32) (result i32)
                (i32.store (i32.const 4096) (local.get $u))
                (i32.store (i32.const 4100) (local.get $sz))
                (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 4096) (i32.const 8))))
            (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
                (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
            (func (export "wasos_init") (param i32 i32)
                (local $s_op i32)
                (local $s_ha i32)
                (local.set $s_op (call $shader (i32.const 512) (i32.const {op_len})))
                (local.set $s_ha (call $shader (i32.const 1024) (i32.const {ha_len})))
                (global.set $p_op (call $pipe (local.get $s_op) (i32.const 1) (i32.const 0)))
                ;; flag 4 = alpha_blend
                (global.set $p_bl (call $pipe (local.get $s_ha) (i32.const 1) (i32.const 4)))
                ;; flag 8 = line_list
                (global.set $p_ln (call $pipe (local.get $s_op) (i32.const 1) (i32.const 8)))
                (global.set $v_red (call $buf (i32.const 1) (i32.const 144)))
                (global.set $v_blu (call $buf (i32.const 1) (i32.const 144)))
                (global.set $v_grn (call $buf (i32.const 1) (i32.const 48)))
                (global.set $ub (call $buf (i32.const 2) (i32.const 16)))
                (call $ok (call $wbuf (global.get $v_red) (i32.const 0) (i32.const 0) (i32.const 144)))
                (call $ok (call $wbuf (global.get $v_blu) (i32.const 0) (i32.const 144) (i32.const 144)))
                (call $ok (call $wbuf (global.get $v_grn) (i32.const 0) (i32.const 288) (i32.const 48)))
                (call $ok (call $wbuf (global.get $ub) (i32.const 0) (i32.const 336) (i32.const 16)))
                ;; Build command buffer at 2048:
                ;; 0..17 Clear(0,0,0,1)
                (i32.store (i32.const 2045) (i32.const 0x01008182))
                (f32.store (i32.const 2061) (f32.const 1.0))
                ;; 17..26 SetUniformBuffer(0, ub)
                (i32.store8 (i32.const 2065) (i32.const 4))
                (i32.store (i32.const 2066) (i32.const 0))
                (i32.store (i32.const 2070) (global.get $ub))
                ;; 26..49 Opaque red quad
                (i32.store8 (i32.const 2074) (i32.const 2))
                (i32.store (i32.const 2075) (global.get $p_op))
                (i32.store8 (i32.const 2079) (i32.const 3))
                (i32.store (i32.const 2080) (i32.const 0))
                (i32.store (i32.const 2084) (global.get $v_red))
                (i32.store8 (i32.const 2088) (i32.const 6))
                (i32.store (i32.const 2089) (i32.const 0x01000006))
                (i32.store (i32.const 2093) (i32.const 0))
                ;; 49..66 SetScissorRect(0, 0, 32, 64)
                (i32.store8 (i32.const 2097) (i32.const 8))
                (i32.store (i32.const 2098) (i32.const 0))
                (i32.store (i32.const 2102) (i32.const 0))
                (i32.store (i32.const 2106) (i32.const 32))
                (i32.store (i32.const 2110) (i32.const 64))
                ;; 66..89 Blended blue quad
                (i32.store8 (i32.const 2114) (i32.const 2))
                (i32.store (i32.const 2115) (global.get $p_bl))
                (i32.store8 (i32.const 2119) (i32.const 3))
                (i32.store (i32.const 2120) (i32.const 0))
                (i32.store (i32.const 2124) (global.get $v_blu))
                (i32.store8 (i32.const 2128) (i32.const 6))
                (i32.store (i32.const 2129) (i32.const 0x01000006))
                (i32.store (i32.const 2133) (i32.const 0))
                ;; 89..106 SetScissorRect(0, 0, 64, 64)
                (i32.store8 (i32.const 2137) (i32.const 8))
                (i32.store (i32.const 2138) (i32.const 0))
                (i32.store (i32.const 2142) (i32.const 0))
                (i32.store (i32.const 2146) (i32.const 64))
                (i32.store (i32.const 2150) (i32.const 64))
                ;; 106..129 Green LineList
                (i32.store8 (i32.const 2154) (i32.const 2))
                (i32.store (i32.const 2155) (global.get $p_ln))
                (i32.store8 (i32.const 2159) (i32.const 3))
                (i32.store (i32.const 2160) (i32.const 0))
                (i32.store (i32.const 2164) (global.get $v_grn))
                (i32.store8 (i32.const 2168) (i32.const 6))
                (i32.store (i32.const 2169) (i32.const 0x01000002))
                (i32.store (i32.const 2173) (i32.const 0)))
            (func (export "wasos_frame") (param i32)
                (call $ok (i32.wrap_i64 (call $submit (i32.const 2045) (i32.const 132) (i32.const 0))))))"#,
            red_data = esc(&red_quad),
            blu_data = esc(&blue_quad),
            grn_data = esc(&green_line),
            u_data = esc(&white_u),
            op_len = wgsl_op.len(),
            ha_len = wgsl_ha.len(),
        ))
        .unwrap();

        let app = host.spawn_abi_app(s.id(), &wasm, 64, 64).unwrap();
        let rep = host.step_abi_app(s.id(), app, 16, 16, Vec::new()).unwrap();
        assert!(rep.gpu_submitted);

        let img = host.render_gpu_offscreen(s.id(), 64, 64).unwrap();
        let left = (16 * 64 + 16) * 4;
        let right = (16 * 64 + 48) * 4;
        assert!(
            (90..=165).contains(&img[left])
                && img[left + 1] < 30
                && (90..=165).contains(&img[left + 2]),
            "izquierda debe tener mezcla alfa rojo+azul: {:?}",
            &img[left..left + 4]
        );
        assert!(
            img[right] > 220 && img[right + 1] < 30 && img[right + 2] < 30,
            "derecha debe seguir roja (recortada por scissor): {:?}",
            &img[right..right + 4]
        );
        let saw_green_line = (31..=33).any(|y| {
            let idx = (y * 64 + 48) * 4;
            img[idx + 1] > 200
        });
        assert!(
            saw_green_line,
            "no se encontró la línea horizontal verde en x=48, y=31..=33"
        );

        host.destroy_abi_app(s.id(), app).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }

    #[test]
    fn gpu_scissor_bounds_attack() {
        let host = wasos_app::boot().unwrap();
        let s_atk = host.open_session().unwrap();
        let s_ok = host.open_session().unwrap();

        let zero_w = encode_gpu_commands(&[GpuCommand::SetScissorRect {
            x: 0,
            y: 0,
            width: 0,
            height: 10,
        }]);
        let overflow = encode_gpu_commands(&[GpuCommand::SetScissorRect {
            x: 0xFFFF_FFF0,
            y: 0,
            width: 32,
            height: 32,
        }]);
        let too_wide = encode_gpu_commands(&[GpuCommand::SetScissorRect {
            x: 4090,
            y: 0,
            width: 32,
            height: 32,
        }]);
        let off_target = encode_gpu_commands(&[
            GpuCommand::Clear {
                r: 0.0,
                g: 0.0,
                b: 1.0,
                a: 1.0,
            },
            GpuCommand::SetScissorRect {
                x: 100,
                y: 100,
                width: 32,
                height: 32,
            },
            GpuCommand::SetPipeline(GpuHandle(1)),
            GpuCommand::SetVertexBuffer {
                slot: 0,
                buffer: GpuHandle(1),
            },
            GpuCommand::Draw {
                first_instance: 0,
                instance_count: 1,
                vertex_count: 3,
                first_vertex: 0,
            },
        ]);
        let tri = enc_verts(&[
            [-1.0, -1.0, 0.0, 1.0, 0.0, 0.0],
            [1.0, -1.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 1.0, 0.0, 0.0],
        ]);
        let wgsl = WGSL_OPAQUE.replace('\n', " ");

        let atk_wasm = wat::parse_str(format!(
            r#"(module
            (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
            (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
            (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{tri_data}")
            (data (i32.const 256) "{zero_w}")
            (data (i32.const 320) "{overflow}")
            (data (i32.const 384) "{too_wide}")
            (data (i32.const 448) "{off_target}")
            (data (i32.const 1024) "{wgsl}")
            (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
            (func $shader (param $ptr i32) (param $len i32) (result i32)
                (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
            (func $pipe (param $sh i32) (param $lay i32) (param $fl i32) (result i32)
                (i32.store (i32.const 4096) (local.get $sh))
                (i32.store (i32.const 4100) (local.get $lay))
                (i32.store (i32.const 4104) (local.get $fl))
                (i32.wrap_i64 (call $gpu_create (i32.const 6) (i32.const 4096) (i32.const 12))))
            (func $buf (param $u i32) (param $sz i32) (result i32)
                (i32.store (i32.const 4096) (local.get $u))
                (i32.store (i32.const 4100) (local.get $sz))
                (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 4096) (i32.const 8))))
            (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
                (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
            (func (export "wasos_init") (param i32 i32)
                (local $sh i32)
                (local $pl i32)
                (local $vb i32)
                (local.set $sh (call $shader (i32.const 1024) (i32.const {wgsl_len})))
                (call $expect (call $pipe (local.get $sh) (i32.const 1) (i32.const 16)) (i32.const -1))
                (call $expect (call $pipe (local.get $sh) (i32.const 1) (i32.const -1)) (i32.const -1))
                (local.set $pl (call $pipe (local.get $sh) (i32.const 1) (i32.const 0)))
                (local.set $vb (call $buf (i32.const 1) (i32.const 72)))
                (call $expect (call $wbuf (local.get $vb) (i32.const 0) (i32.const 0) (i32.const 72)) (i32.const 0))
                (call $expect (i32.wrap_i64 (call $submit (i32.const 256) (i32.const {zw_len}) (i32.const 0))) (i32.const -1))
                (call $expect (i32.wrap_i64 (call $submit (i32.const 320) (i32.const {ov_len}) (i32.const 0))) (i32.const -1))
                (call $expect (i32.wrap_i64 (call $submit (i32.const 384) (i32.const {tw_len}) (i32.const 0))) (i32.const -1))
                ;; Patch handles in off_target command stream (SetPipeline at +38, SetVertexBuffer at +47).
                (i32.store (i32.const 486) (local.get $pl))
                (i32.store (i32.const 495) (local.get $vb)))
            (func (export "wasos_frame") (param i32)
                (call $expect (i32.wrap_i64 (call $submit (i32.const 448) (i32.const {ot_len}) (i32.const 0))) (i32.const 0))))"#,
            tri_data = esc(&tri),
            zero_w = esc(&zero_w),
            overflow = esc(&overflow),
            too_wide = esc(&too_wide),
            off_target = esc(&off_target),
            wgsl_len = wgsl.len(),
            zw_len = zero_w.len(),
            ov_len = overflow.len(),
            tw_len = too_wide.len(),
            ot_len = off_target.len(),
        ))
        .unwrap();

        let green_quad = enc_verts(&[
            [-1.0, -1.0, 0.0, 0.0, 1.0, 0.0],
            [1.0, -1.0, 0.0, 0.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            [1.0, -1.0, 0.0, 0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0, 0.0, 1.0, 0.0],
        ]);
        let ok_cmds = encode_gpu_commands(&[
            GpuCommand::SetUniformBuffer {
                binding: 0,
                buffer: GpuHandle(1),
            },
            GpuCommand::SetPipeline(GpuHandle(1)),
            GpuCommand::SetVertexBuffer {
                slot: 0,
                buffer: GpuHandle(1),
            },
            GpuCommand::Draw {
                first_instance: 0,
                instance_count: 1,
                vertex_count: 6,
                first_vertex: 0,
            },
        ]);
        let white_u: Vec<u8> = [1.0_f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect();
        let ok_wasm = wat::parse_str(format!(
            r#"(module
            (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
            (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
            (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{grn_data}")
            (data (i32.const 160) "{u_data}")
            (data (i32.const 256) "{ok_cmds}")
            (data (i32.const 512) "{wgsl}")
            (func $ok (param i32) (if (local.get 0) (then unreachable)))
            (func $shader (param $ptr i32) (param $len i32) (result i32)
                (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
            (func $pipe (param $sh i32) (param $lay i32) (param $fl i32) (result i32)
                (i32.store (i32.const 4096) (local.get $sh))
                (i32.store (i32.const 4100) (local.get $lay))
                (i32.store (i32.const 4104) (local.get $fl))
                (i32.wrap_i64 (call $gpu_create (i32.const 6) (i32.const 4096) (i32.const 12))))
            (func $buf (param $u i32) (param $sz i32) (result i32)
                (i32.store (i32.const 4096) (local.get $u))
                (i32.store (i32.const 4100) (local.get $sz))
                (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 4096) (i32.const 8))))
            (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
                (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
            (func (export "wasos_init") (param i32 i32)
                (local $sh i32)
                (local $pl i32)
                (local $vb i32)
                (local $ub i32)
                (local.set $sh (call $shader (i32.const 512) (i32.const {wgsl_len})))
                (local.set $pl (call $pipe (local.get $sh) (i32.const 1) (i32.const 0)))
                (local.set $vb (call $buf (i32.const 1) (i32.const 144)))
                (local.set $ub (call $buf (i32.const 2) (i32.const 16)))
                (call $ok (call $wbuf (local.get $vb) (i32.const 0) (i32.const 0) (i32.const 144)))
                (call $ok (call $wbuf (local.get $ub) (i32.const 0) (i32.const 160) (i32.const 16)))
                ;; SetUniformBuffer(0, ub) at 259+5, SetPipeline(pl) at 259+10, SetVertexBuffer(0, vb) at 259+19
                (i32.store (i32.const 264) (local.get $ub))
                (i32.store (i32.const 269) (local.get $pl))
                (i32.store (i32.const 278) (local.get $vb)))
            (func (export "wasos_frame") (param i32)
                (call $ok (i32.wrap_i64 (call $submit (i32.const 256) (i32.const {ok_len}) (i32.const 0))))))"#,
            grn_data = esc(&green_quad),
            u_data = esc(&white_u),
            ok_cmds = esc(&ok_cmds),
            wgsl_len = wgsl.len(),
            ok_len = ok_cmds.len(),
        ))
        .unwrap();

        let atk_app = host.spawn_abi_app(s_atk.id(), &atk_wasm, 32, 32).unwrap();
        let ok_app = host.spawn_abi_app(s_ok.id(), &ok_wasm, 32, 32).unwrap();

        assert!(
            host.step_abi_app(s_atk.id(), atk_app, 16, 16, Vec::new())
                .unwrap()
                .gpu_submitted
        );
        let atk_img = host.render_gpu_offscreen(s_atk.id(), 32, 32).unwrap();
        let c = (16 * 32 + 16) * 4;
        assert!(
            atk_img[c + 2] > 220 && atk_img[c] < 20,
            "scissor fuera de target debe omitir el draw y dejar el clear azul: {:?}",
            &atk_img[c..c + 4]
        );

        assert!(
            host.step_abi_app(s_ok.id(), ok_app, 16, 16, Vec::new())
                .unwrap()
                .gpu_submitted
        );
        let ok_img = host.render_gpu_offscreen(s_ok.id(), 32, 32).unwrap();
        assert!(
            ok_img[c + 1] > 220 && ok_img[c] < 20,
            "otra sesión debe seguir renderizando en verde sin verse afectada: {:?}",
            &ok_img[c..c + 4]
        );

        host.destroy_abi_app(s_atk.id(), atk_app).unwrap();
        host.destroy_abi_app(s_ok.id(), ok_app).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }
}

#[cfg(all(
    feature = "abi",
    feature = "gpu",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod sdk01_tests {
    use wasos_protocol::{AbiError, InputEvent, PointerAction, Rect, VerifiedOrigin};

    fn read_leb_u32(bytes: &[u8], pos: &mut usize) -> Option<u32> {
        let mut result = 0u32;
        let mut shift = 0u32;
        loop {
            let b = *bytes.get(*pos)?;
            *pos += 1;
            result |= ((b & 0x7f) as u32) << shift;
            if (b & 0x80) == 0 {
                return Some(result);
            }
            shift += 7;
            if shift >= 35 {
                return None;
            }
        }
    }

    fn wasm_imports(wasm: &[u8]) -> Vec<(String, String)> {
        assert!(wasm.len() >= 8 && &wasm[0..4] == b"\0asm");
        let mut pos = 8usize;
        let mut out = Vec::new();
        while pos < wasm.len() {
            let sec_id = wasm[pos];
            pos += 1;
            let sec_len = read_leb_u32(wasm, &mut pos).unwrap() as usize;
            let sec_end = pos + sec_len;
            if sec_id == 2 {
                let count = read_leb_u32(wasm, &mut pos).unwrap();
                for _ in 0..count {
                    let mod_len = read_leb_u32(wasm, &mut pos).unwrap() as usize;
                    let module = std::str::from_utf8(&wasm[pos..pos + mod_len])
                        .unwrap()
                        .to_owned();
                    pos += mod_len;
                    let name_len = read_leb_u32(wasm, &mut pos).unwrap() as usize;
                    let name = std::str::from_utf8(&wasm[pos..pos + name_len])
                        .unwrap()
                        .to_owned();
                    pos += name_len;
                    let desc = wasm[pos];
                    pos += 1;
                    match desc {
                        0 => {
                            let _type_idx = read_leb_u32(wasm, &mut pos).unwrap();
                        }
                        1 => {
                            pos += 1; // elem type
                            let flags = read_leb_u32(wasm, &mut pos).unwrap();
                            let _min = read_leb_u32(wasm, &mut pos).unwrap();
                            if flags & 1 != 0 {
                                let _max = read_leb_u32(wasm, &mut pos).unwrap();
                            }
                        }
                        2 | 3 => {
                            let flags = read_leb_u32(wasm, &mut pos).unwrap();
                            let _min = read_leb_u32(wasm, &mut pos).unwrap();
                            if flags & 1 != 0 {
                                let _max = read_leb_u32(wasm, &mut pos).unwrap();
                            }
                        }
                        _ => panic!("descriptor de import no soportado: {desc}"),
                    }
                    out.push((module, name));
                }
                break;
            }
            pos = sec_end;
        }
        out
    }

    #[test]
    fn egui_wasos_panel_and_3d_viewport() {
        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let session = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 48, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();

        let bytes = include_bytes!("../../../www/egui_demo.wasm");
        let inst = host.spawn_abi_app(session, bytes, 320, 240).unwrap();

        let rep1 = host
            .step_interactive_session(session, inst, surface, 16, 16)
            .unwrap();
        assert!(rep1.gpu_submitted);
        let img1 = host.render_gpu_offscreen(session, 320, 240).unwrap();
        assert_eq!(img1.len(), 320 * 240 * 4);

        let bg = [img1[0], img1[1], img1[2], img1[3]];
        let has_3d_viewport = (40..200).any(|y| {
            (140..310).any(|x| {
                let i = (y * 320 + x) * 4;
                [img1[i], img1[i + 1], img1[i + 2], img1[i + 3]] != bg
            })
        });
        assert!(has_3d_viewport, "el viewport 3D debe dibujar geometría");

        let has_green_wireframe = (30..210).any(|y| {
            (140..310).any(|x| {
                let i = (y * 320 + x) * 4;
                img1[i + 1] > 180 && img1[i] < 100
            })
        });
        assert!(
            has_green_wireframe,
            "las aristas wireframe (LineList) verdes deben ser visibles en el viewport 3D"
        );

        let panel_px = {
            let i = (36 * 320 + 64) * 4;
            [img1[i], img1[i + 1], img1[i + 2], img1[i + 3]]
        };
        assert_ne!(
            panel_px, bg,
            "el panel UI translúcido debe dibujarse en la región izquierda"
        );

        // Clic en el botón 1 (toggle wireframe: x=16..120, y=20..52).
        host.dispatch_input(InputEvent::pointer(64, 36, PointerAction::Down))
            .unwrap();
        let rep2 = host
            .step_interactive_session(session, inst, surface, 16, 32)
            .unwrap();
        assert!(rep2.gpu_submitted);
        host.dispatch_input(InputEvent::pointer(64, 36, PointerAction::Up))
            .unwrap();
        let rep3 = host
            .step_interactive_session(session, inst, surface, 16, 48)
            .unwrap();
        assert!(rep3.gpu_submitted);

        let img2 = host.render_gpu_offscreen(session, 320, 240).unwrap();
        assert_ne!(
            img1, img2,
            "interactuar con el panel debe actualizar el renderizado"
        );
        let green_after = (30..210).any(|y| {
            (140..310).any(|x| {
                let i = (y * 320 + x) * 4;
                img2[i + 1] > 180 && img2[i] < 100
            })
        });
        assert!(
            !green_after,
            "pulsar el botón de wireframe debe ocultar las aristas verdes"
        );

        host.close_tab(tab).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }

    #[test]
    fn egui_wasos_isolation_attack() {
        let bytes = include_bytes!("../../../www/egui_demo.wasm");
        let imports = wasm_imports(bytes);
        assert!(!imports.is_empty(), "egui_demo.wasm debe importar wasos_v1");
        assert!(
            imports.iter().all(|(m, _)| m == "wasos_v1"),
            "imports fuera de wasos_v1 detectados: {imports:?}"
        );
        assert!(imports.iter().any(|(_, n)| n == "input_poll"));
        assert!(imports.iter().any(|(_, n)| n == "gpu_submit"));
        assert!(imports.iter().any(|(_, n)| n == "time_now_ms"));

        let host = wasos_app::boot().unwrap();
        let s_atk = host.open_session().unwrap();

        // Rechazo estricto de WASI / wasm-bindgen / env antes de wasos_init.
        for bad_import in [
            r#"(import "wasi_snapshot_preview1" "fd_read" (func (param i32 i32 i32 i32) (result i32)))"#,
            r#"(import "wbg" "__wbindgen_throw" (func (param i32 i32)))"#,
            r#"(import "env" "abort" (func))"#,
        ] {
            let bad = wat::parse_str(format!(
                r#"(module
                {bad_import}
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#
            ))
            .unwrap();
            assert_eq!(
                host.spawn_abi_app(s_atk.id(), &bad, 64, 64),
                Err(AbiError::ForbiddenImport)
            );
        }

        // Un guest que solicita IoOp::FsPickFile sin gesto del usuario recibe -2 (PermissionDenied).
        let ungestured_fs = wat::parse_str(
            r#"(module
            (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (memory.fill (i32.const 512) (i32.const 0) (i32.const 96))
                (i64.store (i32.const 512) (i64.const 1))
                (i32.store16 (i32.const 520) (i32.const 1))
                (i64.store (i32.const 544) (i64.const 0))
                (if (i32.ne (call $io_submit (i32.const 512) (i32.const 1)) (i32.const 1))
                    (then unreachable))
                (if (i32.ne (call $io_poll (i32.const 576) (i32.const 1)) (i32.const 1))
                    (then unreachable))
                (if (i32.ne (i32.load (i32.const 584)) (i32.const -2))
                    (then unreachable))))"#,
        )
        .unwrap();
        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let tab_ok = host.open_tab(origin).unwrap();
        let s_ok = host.tab_session(tab_ok).unwrap();
        let surf_ok = host
            .create_tab_surface(tab_ok, Rect::new(0, 48, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(tab_ok).unwrap();

        let app_atk = host
            .spawn_abi_app(s_atk.id(), &ungestured_fs, 64, 64)
            .unwrap();
        let app_ok = host.spawn_abi_app(s_ok, bytes, 320, 240).unwrap();

        // Debe completar sin unreachable (confirma retorno -9).
        host.step_abi_app(s_atk.id(), app_atk, 16, 16, Vec::new())
            .unwrap();
        assert!(
            host.step_interactive_session(s_ok, app_ok, surf_ok, 16, 16)
                .unwrap()
                .gpu_submitted
        );

        host.destroy_abi_app(s_atk.id(), app_atk).unwrap();
        host.close_tab(tab_ok).unwrap();
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    }
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[path = "gpu/m33_gp01.rs"]
mod m33_gp01;

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/m33_gp02.rs"]
mod m33_gp02;

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/m33_gp03.rs"]
mod m33_gp03;

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[path = "gpu/gp06_tests.rs"]
mod gp06_tests;

#[cfg(all(
    feature = "abi",
    feature = "gpu",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[path = "gpu/gp07_tests.rs"]
mod gp07_tests;

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[path = "gpu/sdk_glass.rs"]
mod sdk_glass;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gw01.rs"]
mod gw01;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gateway.rs"]
mod gateway;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/cmp01_tests.rs"]
mod cmp01_tests;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq02.rs"]
mod gq02;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display",
    feature = "fs"
))]
#[path = "gpu/cmp02_tests.rs"]
mod cmp02_tests;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display",
    feature = "fs",
    feature = "net"
))]
#[path = "gpu/cmp03_tests.rs"]
mod cmp03_tests;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq03.rs"]
mod gq03;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "nav",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq05.rs"]
mod gq05;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq06.rs"]
mod gq06;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq07.rs"]
mod gq07;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq08.rs"]
mod gq08;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "nav",
    feature = "media",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq09.rs"]
mod gq09;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq10.rs"]
mod gq10;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "nav",
    feature = "media",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq11.rs"]
mod gq11;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "nav",
    feature = "media",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq12.rs"]
mod gq12;

#[cfg(all(
    target_os = "linux",
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
#[path = "gpu/gq13.rs"]
mod gq13;
