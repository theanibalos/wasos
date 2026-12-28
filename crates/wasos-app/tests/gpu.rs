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
              (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
              (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "not valid wgsl @@@")
              (data (i32.const 64) "-0")
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param i32)
                (local $rc i32)
                (local.set $rc (call $shader (i32.const 0) (i32.const 18)))
                (i32.store8 (i32.const 65) (i32.add (i32.const 48) (i32.sub (i32.const 0) (local.get $rc))))
                (drop (call $log (i32.const 64) (i32.const 2)))
              )
            )"#,
        );
        assert_eq!(code, -3, "shader inválido debe devolver -3 (ShaderInvalid)");
        assert!(!submitted);
        assert_eq!(stats, zero_stats(), "no debe quedar reserva residual");
    }

    #[test]
    fn gpu_oversized_buffer_rejected_by_quota() {
        let (code, submitted, stats) = run_single_attack(
            r#"(module
              (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
              (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 64) "-0")
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param i32)
                (local $rc i32)
                (local.set $rc (call $buf (i32.const 1) (i32.const 536870912)))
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
              (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
              (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 64) "-0")
              (func (export "wasos_init") (param i32 i32))
              (func (export "wasos_frame") (param i32)
                (local $rc i32)
                (local.set $rc (call $submit (i32.const 0x3ffffff0) (i32.const 64)))
                (i32.store8 (i32.const 65) (i32.add (i32.const 48) (i32.sub (i32.const 0) (local.get $rc))))
                (drop (call $log (i32.const 64) (i32.const 2)))
              )
            )"#,
        );
        assert_eq!(code, -2, "puntero OOB debe devolver -2 (memoria inválida)");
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
            (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_pipeline" (func $pipe (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            ;; 0..144 red_quad, 144..288 blue_quad, 288..336 green_line, 336..352 white_u
            ;; 512.. wgsl_op, 1024.. wgsl_ha, 2048.. cmd buf (129B)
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
                (i32.store8 (i32.const 2048) (i32.const 1))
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
                (i32.store (i32.const 2089) (i32.const 6))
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
                (i32.store (i32.const 2129) (i32.const 6))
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
                (i32.store (i32.const 2169) (i32.const 2))
                (i32.store (i32.const 2173) (i32.const 0)))
            (func (export "wasos_frame") (param i32)
                (call $ok (call $submit (i32.const 2048) (i32.const 129)))))"#,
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
            (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_pipeline" (func $pipe (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{tri_data}")
            (data (i32.const 256) "{zero_w}")
            (data (i32.const 320) "{overflow}")
            (data (i32.const 384) "{too_wide}")
            (data (i32.const 448) "{off_target}")
            (data (i32.const 1024) "{wgsl}")
            (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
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
                (call $expect (call $submit (i32.const 256) (i32.const {zw_len})) (i32.const -3))
                (call $expect (call $submit (i32.const 320) (i32.const {ov_len})) (i32.const -3))
                (call $expect (call $submit (i32.const 384) (i32.const {tw_len})) (i32.const -3))
                ;; Patch handles in off_target command stream (SetPipeline at +35, SetVertexBuffer at +44).
                (i32.store (i32.const 483) (local.get $pl))
                (i32.store (i32.const 492) (local.get $vb)))
            (func (export "wasos_frame") (param i32)
                (call $expect (call $submit (i32.const 448) (i32.const {ot_len})) (i32.const 0))))"#,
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
                vertex_count: 6,
                first_vertex: 0,
            },
        ]);
        let white_u: Vec<u8> = [1.0_f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect();
        let ok_wasm = wat::parse_str(format!(
            r#"(module
            (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_pipeline" (func $pipe (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{grn_data}")
            (data (i32.const 160) "{u_data}")
            (data (i32.const 256) "{ok_cmds}")
            (data (i32.const 512) "{wgsl}")
            (func $ok (param i32) (if (local.get 0) (then unreachable)))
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
                ;; SetUniformBuffer(0, ub) at 256+5, SetPipeline(pl) at 256+10, SetVertexBuffer(0, vb) at 256+19
                (i32.store (i32.const 261) (local.get $ub))
                (i32.store (i32.const 266) (local.get $pl))
                (i32.store (i32.const 275) (local.get $vb)))
            (func (export "wasos_frame") (param i32)
                (call $ok (call $submit (i32.const 256) (i32.const {ok_len})))))"#,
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
        assert!(!imports.is_empty(), "egui_demo.wasm debe importar wasos_v0");
        assert!(
            imports.iter().all(|(m, _)| m == "wasos_v0"),
            "imports fuera de wasos_v0 detectados: {imports:?}"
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

        // Un guest que llama fs_pick_open(0) sin gesto del usuario recibe -9 (denegado).
        let ungestured_fs = wat::parse_str(
            r#"(module
            (import "wasos_v0" "fs_pick_open" (func $pick (param i32) (result i64)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (if (i64.ne (call $pick (i32.const 0)) (i64.const -9))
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
mod m33_gp01 {
    use wasos_display::{
        ViewportRect, compose_cpu_frame, render_chrome_rgba, validate_content_rect,
        validate_content_scissor,
    };
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayError, Rect, VerifiedOrigin};

    #[test]
    fn desktop_cpu_composition() {
        let host = wasos_app::boot().unwrap();
        #[cfg(feature = "gpu")]
        {
            assert!(host.remove_gpu());
        }
        assert!(!host.has_gpu_backend());

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let session = host.tab_session(tab).unwrap();
        let win_w = 320u32;
        let win_h = 296u32;
        let chrome_h = 56u32;
        let content_w = 320u32;
        let content_h = 240u32;
        let surface = host
            .create_tab_surface(tab, Rect::new(0, chrome_h, content_w, content_h).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();

        // App Wasm mínima que pinta un cuadro RGBA sólido (0x11, 0xAA, 0xEE, 0xFF) vía surface_present.
        let solid_wasm = wat::parse_str(
            r#"(module
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 8)
                (global $w (mut i32) (i32.const 0))
                (global $h (mut i32) (i32.const 0))
                (func (export "wasos_init") (param $pw i32) (param $ph i32)
                    (global.set $w (local.get $pw))
                    (global.set $h (local.get $ph)))
                (func (export "wasos_frame") (param i32)
                    (local $i i32)
                    (local $end i32)
                    (local.set $end (i32.mul (i32.mul (global.get $w) (global.get $h)) (i32.const 4)))
                    (block $done
                        (loop $lp
                            (br_if $done (i32.ge_u (local.get $i) (local.get $end)))
                            (i32.store (local.get $i) (i32.const 0xFFEEAA11))
                            (local.set $i (i32.add (local.get $i) (i32.const 4)))
                            (br $lp)))
                    (drop (call $present (i32.const 0) (global.get $w) (global.get $h)))))"#,
        )
        .unwrap();
        let inst = host
            .spawn_abi_app(session, &solid_wasm, content_w, content_h)
            .unwrap();
        let report = host
            .step_interactive_session(session, inst, surface, 16, 16)
            .unwrap();
        assert!(report.presented.is_some());

        let fb = host
            .surface_framebuffer(session, surface)
            .unwrap()
            .expect("framebuffer RGBA");
        let chrome_tabs = [ChromeTabBarItem {
            label: "Inicio".to_owned(),
            active: true,
        }];
        let bar = ChromeBarState {
            address_text: "http://localhost:8080/".to_owned(),
            address_editing: false,
            address_cursor: 0,
            host_dialog: true,
            egress_mode: wasos_protocol::EgressMode::Standard,
            background_pinned: false,
            badge: "HTTP·LOOP".to_owned(),
            alert: None,
            confirm_prompt: Some("Confirmar navegacion?".to_owned()),
        };
        let chrome = render_chrome_rgba(win_w, chrome_h, &chrome_tabs, &bar);
        let dst = ViewportRect {
            x: 0,
            y: chrome_h,
            w: content_w,
            h: content_h,
        };
        let frame = compose_cpu_frame(
            win_w, win_h, chrome_h, &chrome, content_w, content_h, &fb, dst,
        )
        .unwrap();

        assert_eq!(frame.len(), (win_w * win_h * 4) as usize);
        let chrome_bytes = (win_w * chrome_h * 4) as usize;
        assert_eq!(
            &frame[..chrome_bytes],
            chrome.as_slice(),
            "la barra confiable y confirmaciones deben conservarse intactas sin Vulkan"
        );
        let first_content = &frame[chrome_bytes..chrome_bytes + 4];
        assert_eq!(first_content, &[0x11, 0xAA, 0xEE, 0xFF]);

        host.close_tab(tab).unwrap();
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_content_bounds_attack() {
        use wasos_protocol::{
            GPU_MAX_TEXTURE_DIMENSION, GpuCommand, GpuError, GpuLimits, decode_gpu_commands,
            encode_gpu_commands,
        };

        let win_w = 320u32;
        let win_h = 296u32;
        let chrome_h = 56u32;
        let content_w = 320u32;
        let content_h = 240u32;

        // Rectángulos de contenido que invaden la barra o exceden la ventana.
        for bad in [
            ViewportRect {
                x: 0,
                y: 0,
                w: 320,
                h: 240,
            },
            ViewportRect {
                x: 0,
                y: chrome_h - 1,
                w: 320,
                h: 240,
            },
            ViewportRect {
                x: 0,
                y: chrome_h,
                w: 0,
                h: 240,
            },
            ViewportRect {
                x: 0,
                y: chrome_h,
                w: 320,
                h: 0,
            },
            ViewportRect {
                x: 1,
                y: chrome_h,
                w: 320,
                h: 240,
            },
            ViewportRect {
                x: 0,
                y: chrome_h + 1,
                w: 320,
                h: 240,
            },
            ViewportRect {
                x: u32::MAX,
                y: chrome_h,
                w: 16,
                h: 16,
            },
            ViewportRect {
                x: 0,
                y: u32::MAX,
                w: 16,
                h: 16,
            },
        ] {
            assert_eq!(
                validate_content_rect(win_w, win_h, chrome_h, bad),
                Err(DisplayError::RenderFailed),
                "debe rechazar rectángulo inválido: {bad:?}"
            );
        }

        // compose_cpu_frame rechaza invasión de barra antes de escribir píxeles.
        let chrome = vec![0xCCu8; (win_w * chrome_h * 4) as usize];
        let fb = vec![0x11u8; (content_w * content_h * 4) as usize];
        assert_eq!(
            compose_cpu_frame(
                win_w,
                win_h,
                chrome_h,
                &chrome,
                content_w,
                content_h,
                &fb,
                ViewportRect {
                    x: 0,
                    y: chrome_h - 4,
                    w: content_w,
                    h: content_h,
                }
            ),
            Err(DisplayError::RenderFailed)
        );

        // validate_content_scissor rechaza cero, exceso y overflow.
        for (x, y, w, h) in [
            (0, 0, 0, 10),
            (0, 0, 10, 0),
            (content_w, 0, 1, 10),
            (0, content_h, 10, 1),
            (u32::MAX - 2, 0, 8, 8),
            (0, u32::MAX - 2, 8, 8),
        ] {
            assert_eq!(
                validate_content_scissor(content_w, content_h, x, y, w, h),
                Err(DisplayError::RenderFailed)
            );
        }

        // Host::present_gpu_2d y Host::present_gpu_3d rechazan rects que invaden la barra.
        let host = wasos_app::boot().unwrap();
        let s = host.open_session().unwrap();
        for bad_rect in [
            (0, 0, 320, 240),
            (0, chrome_h - 1, 320, 240),
            (0, chrome_h, 0, 240),
            (10, chrome_h, 320, 240),
            (0, chrome_h + 10, 320, 240),
            (u32::MAX, chrome_h, 16, 16),
        ] {
            assert_eq!(
                host.present_gpu_2d(
                    win_w, win_h, chrome_h, &chrome, content_w, content_h, &fb, bad_rect
                ),
                Err(GpuError::InvalidArgument)
            );
            assert_eq!(
                host.present_gpu_3d(
                    s.id(),
                    win_w,
                    win_h,
                    chrome_h,
                    &chrome,
                    Some(bad_rect),
                    None
                ),
                Err(GpuError::InvalidArgument)
            );
            assert_eq!(
                host.present_gpu_3d(
                    s.id(),
                    win_w,
                    win_h,
                    chrome_h,
                    &chrome,
                    None,
                    Some((content_w, content_h, &fb, bad_rect))
                ),
                Err(GpuError::InvalidArgument)
            );
        }

        // decode_gpu_commands rechaza SetScissorRect cero, overflow o > GPU_MAX_TEXTURE_DIMENSION.
        let limits = GpuLimits::default();
        for (x, y, width, height) in [
            (0, 0, 0, 16),
            (u32::MAX - 4, 0, 16, 16),
            (GPU_MAX_TEXTURE_DIMENSION, 0, 1, 16),
        ] {
            let bytes = encode_gpu_commands(&[GpuCommand::SetScissorRect {
                x,
                y,
                width,
                height,
            }]);
            assert_eq!(
                decode_gpu_commands(&bytes, &limits),
                Err(GpuError::MalformedCommandStream)
            );
        }
    }
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
mod m33_gp02 {
    use wasos_display::{ViewportRect, compose_cpu_frame, render_chrome_rgba};
    use wasos_protocol::{ChromeBarState, ChromeTabBarItem, GpuError, Rect, VerifiedOrigin};

    #[test]
    fn gpu_process_render() {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_gpu());
        host.install_gpu_process().unwrap();
        assert!(host.provider_ids().contains(&22));
        assert!(!host.provider_ids().contains(&17));

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let session = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();

        let bytes = include_bytes!("../../../www/scene3d.wasm");
        let inst = host.spawn_abi_app(session, bytes, 320, 240).unwrap();
        let report = host
            .step_interactive_session(session, inst, surf, 16, 16)
            .unwrap();
        assert!(report.gpu_submitted);

        let budget = host.gpu_budget_stats().unwrap();
        assert!(
            !budget.host_vulkan_initialized,
            "el host no debe inicializar Vulkan cuando usa el proceso auxiliar GPU"
        );
        let pid = host.gpu_child_pid().expect("PID del auxiliar GPU");
        assert_ne!(pid, std::process::id());

        let rgba = host.render_gpu_offscreen(session, 128, 96).unwrap();
        assert_eq!(rgba.len(), 128 * 96 * 4);
        let corner = &rgba[0..4];
        assert!(
            rgba.chunks_exact(4).any(|px| px != corner),
            "el auxiliar GPU debe devolver una escena 3D visible"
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
        let after = host.gpu_budget_stats().unwrap();
        assert_eq!(after.shader_compiles, 0);
        assert_eq!(after.command_submissions, 0);
        assert_eq!(after.inflight_work, 0);
        assert_eq!(after.total_vram_bytes, 0);
        assert!(!after.host_vulkan_initialized);
    }

    #[test]
    fn gpu_process_on_demand_lifecycle() {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_gpu());
        host.install_gpu_process().unwrap();
        assert_eq!(
            host.gpu_child_pid(),
            None,
            "no debe lanzar --gpu-child al arrancar sin pestañas GPU"
        );

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let bytes = include_bytes!("../../../www/scene3d.wasm");

        let tab1 = host.open_tab(origin.clone()).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let surf1 = host
            .create_tab_surface(tab1, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(tab1).unwrap();
        let inst1 = host.spawn_abi_app(s1, bytes, 320, 240).unwrap();
        let rep1 = host
            .step_interactive_session(s1, inst1, surf1, 16, 16)
            .unwrap();
        assert!(rep1.gpu_submitted);
        let pid1 = host.gpu_child_pid().expect("debe arrancar --gpu-child");
        host.close_tab(tab1).unwrap();
        assert_eq!(
            host.gpu_child_pid(),
            None,
            "al cerrar la última pestaña GPU debe apagarse --gpu-child"
        );

        let tab2 = host.open_tab(origin).unwrap();
        let s2 = host.tab_session(tab2).unwrap();
        let surf2 = host
            .create_tab_surface(tab2, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(tab2).unwrap();
        let inst2 = host.spawn_abi_app(s2, bytes, 320, 240).unwrap();
        let rep2 = host
            .step_interactive_session(s2, inst2, surf2, 16, 32)
            .unwrap();
        assert!(rep2.gpu_submitted);
        let pid2 = host.gpu_child_pid().expect("debe relanzar --gpu-child");
        assert_ne!(pid2, pid1);
        let rgba = host.render_gpu_offscreen(s2, 128, 96).unwrap();
        let corner = &rgba[0..4];
        assert!(rgba.chunks_exact(4).any(|px| px != corner));
        host.close_tab(tab2).unwrap();
        assert_eq!(host.gpu_child_pid(), None);
        assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
    }

    #[test]
    fn gpu_process_shutdown_on_app_destroy_same_tab() {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_gpu());
        host.install_gpu_process().unwrap();
        assert_eq!(host.gpu_child_pid(), None);

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let bytes = include_bytes!("../../../www/scene3d.wasm");

        let tab1 = host.open_tab(origin).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let surf1 = host
            .create_tab_surface(tab1, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(tab1).unwrap();

        let inst1 = host.spawn_abi_app(s1, bytes, 320, 240).unwrap();
        let rep1 = host
            .step_interactive_session(s1, inst1, surf1, 16, 16)
            .unwrap();
        assert!(rep1.gpu_submitted);
        let pid1 = host.gpu_child_pid().expect("debe arrancar --gpu-child");

        // Navegar a una app 2D en la misma pestaña destruye la instancia anterior sin cerrar la pestaña.
        host.destroy_abi_app(s1, inst1).unwrap();
        assert_eq!(
            host.gpu_child_pid(),
            None,
            "al destruir la última app GPU de la sesión debe apagarse --gpu-child"
        );

        let inst2 = host.spawn_abi_app(s1, bytes, 320, 240).unwrap();
        let rep2 = host
            .step_interactive_session(s1, inst2, surf1, 16, 32)
            .unwrap();
        assert!(rep2.gpu_submitted);
        let pid2 = host.gpu_child_pid().expect("debe relanzar --gpu-child");
        assert_ne!(pid2, pid1);
        let rgba = host.render_gpu_offscreen(s1, 128, 96).unwrap();
        let corner = &rgba[0..4];
        assert!(rgba.chunks_exact(4).any(|px| px != corner));

        host.destroy_abi_app(s1, inst2).unwrap();
        assert_eq!(host.gpu_child_pid(), None);
        assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);
    }

    #[test]
    fn gpu_process_crash_attack() {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_gpu());
        host.install_gpu_process().unwrap();

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let t_3d = host.open_tab(origin.clone()).unwrap();
        let s_3d = host.tab_session(t_3d).unwrap();
        let surf_3d = host
            .create_tab_surface(t_3d, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        let inst_3d = host
            .spawn_abi_app(s_3d, include_bytes!("../../../www/scene3d.wasm"), 320, 240)
            .unwrap();

        let t_2d = host.open_tab(origin).unwrap();
        let s_2d = host.tab_session(t_2d).unwrap();
        let surf_2d = host
            .create_tab_surface(t_2d, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        let inst_2d = host
            .spawn_abi_app(s_2d, include_bytes!("../../../www/index.wasm"), 320, 240)
            .unwrap();

        host.activate_tab(t_3d).unwrap();
        assert!(
            host.step_interactive_session(s_3d, inst_3d, surf_3d, 16, 16)
                .unwrap()
                .gpu_submitted
        );
        let pid = host.gpu_child_pid().expect("PID auxiliar GPU");
        assert_ne!(pid, std::process::id());

        host.activate_tab(t_2d).unwrap();
        assert!(
            host.step_interactive_session(s_2d, inst_2d, surf_2d, 16, 16)
                .unwrap()
                .presented
                .is_some()
        );

        // Simular caída abrupta del proceso auxiliar GPU.
        assert!(host.kill_gpu_child());
        assert_eq!(host.gpu_child_pid(), None);
        assert_eq!(
            host.render_gpu_offscreen(s_3d, 64, 64),
            Err(GpuError::DeviceUnavailable)
        );
        assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

        // La pestaña 2D, las sesiones y la barra confiable siguen operativas en CPU.
        assert_eq!(host.tab_session(t_3d), Ok(s_3d));
        assert_eq!(host.tab_session(t_2d), Ok(s_2d));
        assert!(
            host.step_interactive_session(s_2d, inst_2d, surf_2d, 16, 32)
                .is_ok(),
            "la pestaña 2D debe seguir ejecutando frames tras caída del auxiliar GPU"
        );
        let fb = host
            .surface_framebuffer(s_2d, surf_2d)
            .unwrap()
            .expect("fb 2D");
        let chrome = render_chrome_rgba(
            320,
            56,
            &[ChromeTabBarItem {
                label: "Inicio".to_owned(),
                active: true,
            }],
            &ChromeBarState {
                address_text: "http://localhost:8080/".to_owned(),
                address_editing: false,
                address_cursor: 0,
                host_dialog: false,
                egress_mode: wasos_protocol::EgressMode::Standard,
                background_pinned: false,
                badge: "GPU·ERR".to_owned(),
                alert: Some("Auxiliar GPU caido".to_owned()),
                confirm_prompt: None,
            },
        );
        let composed = compose_cpu_frame(
            320,
            296,
            56,
            &chrome,
            320,
            240,
            &fb,
            ViewportRect {
                x: 0,
                y: 56,
                w: 320,
                h: 240,
            },
        )
        .unwrap();
        assert_eq!(&composed[..320 * 56 * 4], chrome.as_slice());

        host.close_tab(t_3d).unwrap();
        host.close_tab(t_2d).unwrap();
    }

    #[test]
    fn gpu_process_circuit_breaker_attack() {
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_gpu());
        host.install_gpu_process().unwrap();

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let scene = include_bytes!("../../../www/scene3d.wasm");
        let t_bad = host.open_tab(origin.clone()).unwrap();
        let s_bad = host.tab_session(t_bad).unwrap();
        let surf_bad = host
            .create_tab_surface(t_bad, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        let inst_bad = host.spawn_abi_app(s_bad, scene, 320, 240).unwrap();

        let t_good = host.open_tab(origin).unwrap();
        let s_good = host.tab_session(t_good).unwrap();
        let surf_good = host
            .create_tab_surface(t_good, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();

        // Provocar 2 fallos seguidos del auxiliar GPU atribuidos a `s_bad`.
        host.activate_tab(t_bad).unwrap();
        assert!(
            host.step_interactive_session(s_bad, inst_bad, surf_bad, 16, 16)
                .unwrap()
                .gpu_submitted
        );
        assert!(host.gpu_child_pid().is_some());
        assert!(host.kill_gpu_child());
        assert_eq!(
            host.render_gpu_offscreen(s_bad, 32, 32),
            Err(GpuError::DeviceUnavailable)
        );
        assert_eq!(
            host.render_gpu_offscreen(s_bad, 32, 32),
            Err(GpuError::DeviceUnavailable)
        );

        // Habilitar recuperación para sesiones sanas: `s_bad` debe seguir bloqueada
        // sin relanzar `--gpu-child`.
        host.recover_gpu_child();
        assert_eq!(
            host.render_gpu_offscreen(s_bad, 32, 32),
            Err(GpuError::DeviceUnavailable)
        );
        assert_eq!(
            host.gpu_child_pid(),
            None,
            "una sesión con circuit breaker abierto no debe relanzar --gpu-child"
        );

        // Una sesión sana sí puede relanzar `--gpu-child` y renderizar.
        host.activate_tab(t_good).unwrap();
        let inst_good = host.spawn_abi_app(s_good, scene, 320, 240).unwrap();
        assert!(
            host.step_interactive_session(s_good, inst_good, surf_good, 16, 16)
                .unwrap()
                .gpu_submitted
        );
        let good_rgba = host.render_gpu_offscreen(s_good, 32, 32).unwrap();
        assert_eq!(good_rgba.len(), 32 * 32 * 4);
        assert!(host.gpu_child_pid().is_some());

        // Cerrar/recargar la sesión culpable limpia el breaker y permite reintentar.
        host.close_gpu_session(s_bad);
        host.activate_tab(t_bad).unwrap();
        let inst_bad_reloaded = host.spawn_abi_app(s_bad, scene, 320, 240).unwrap();
        assert!(
            host.step_interactive_session(s_bad, inst_bad_reloaded, surf_bad, 16, 32)
                .unwrap()
                .gpu_submitted
        );
        let recovered = host.render_gpu_offscreen(s_bad, 32, 32).unwrap();
        assert_eq!(recovered.len(), 32 * 32 * 4);

        host.close_tab(t_bad).unwrap();
        host.close_tab(t_good).unwrap();
    }
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "display"
))]
mod m33_gp03 {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    use wasos_display::{ViewportRect, compose_cpu_frame, render_chrome_rgba};
    use wasos_protocol::{
        ChromeBarState, ChromeTabBarItem, GpuError, GpuExecutionBudget, GpuLimits, Rect,
        VerifiedOrigin,
    };

    #[test]
    fn gpu_budget_recovery() {
        let limits = GpuLimits::default();
        let budget = GpuExecutionBudget::new(1, 2, 2, 2, 3, 5_000).unwrap();

        let host = wasos_app::boot().unwrap();
        assert!(host.remove_gpu());
        host.install_gpu_process_with_budget(limits, budget)
            .unwrap();

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let t1 = host.open_tab(origin.clone()).unwrap();
        let s1 = host.tab_session(t1).unwrap();
        let surf1 = host
            .create_tab_surface(t1, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(t1).unwrap();

        let scene_bytes = include_bytes!("../../../www/scene3d.wasm");
        let i1 = host.spawn_abi_app(s1, scene_bytes, 320, 240).unwrap();
        assert!(
            host.step_interactive_session(s1, i1, surf1, 16, 16)
                .unwrap()
                .gpu_submitted
        );
        assert!(
            host.step_interactive_session(s1, i1, surf1, 16, 32)
                .unwrap()
                .gpu_submitted
        );
        // 3.er envío excede `max_command_submissions_per_session = 2` y `max_inflight_per_session = 2`.
        let third = host
            .step_interactive_session(s1, i1, surf1, 16, 48)
            .unwrap();
        assert!(!third.gpu_submitted);

        let before_close = host.gpu_budget_stats().unwrap();
        assert_eq!(before_close.shader_compiles, 1);
        assert_eq!(before_close.command_submissions, 2);
        assert_eq!(before_close.inflight_work, 2);
        assert!(before_close.total_vram_bytes > 0);

        // Cerrar sesión 1 reclama el 100 % de compilaciones, envíos, trabajo en vuelo y VRAM.
        host.close_tab(t1).unwrap();
        let after_close = host.gpu_budget_stats().unwrap();
        assert_eq!(after_close.shader_compiles, 0);
        assert_eq!(after_close.command_submissions, 0);
        assert_eq!(after_close.inflight_work, 0);
        assert_eq!(after_close.total_vram_bytes, 0);

        // Sesión 2 puede volver a compilar, enviar y renderizar sin residuo de sesión 1.
        let t2 = host.open_tab(origin).unwrap();
        let s2 = host.tab_session(t2).unwrap();
        let surf2 = host
            .create_tab_surface(t2, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        host.activate_tab(t2).unwrap();
        let i2 = host.spawn_abi_app(s2, scene_bytes, 320, 240).unwrap();
        assert!(
            host.step_interactive_session(s2, i2, surf2, 16, 64)
                .unwrap()
                .gpu_submitted
        );
        let rgba = host.render_gpu_offscreen(s2, 64, 64).unwrap();
        assert_eq!(rgba.len(), 64 * 64 * 4);
        assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);

        host.close_tab(t2).unwrap();
        assert_eq!(host.gpu_budget_stats().unwrap().total_vram_bytes, 0);
    }

    #[test]
    fn gpu_watchdog_timeout_attack() {
        // Parte A: exceso global entre dos sesiones acotado sin tirar el auxiliar.
        let limits = GpuLimits::default();
        let tight_global = GpuExecutionBudget::new(2, 2, 4, 2, 2, 5_000).unwrap();
        let host = wasos_app::boot().unwrap();
        assert!(host.remove_gpu());
        host.install_gpu_process_with_budget(limits, tight_global)
            .unwrap();

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let scene = include_bytes!("../../../www/scene3d.wasm");
        let t1 = host.open_tab(origin.clone()).unwrap();
        let s1 = host.tab_session(t1).unwrap();
        let surf1 = host
            .create_tab_surface(t1, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        let i1 = host.spawn_abi_app(s1, scene, 320, 240).unwrap();
        assert!(
            host.step_interactive_session(s1, i1, surf1, 16, 16)
                .unwrap()
                .gpu_submitted
        );
        assert!(
            host.step_interactive_session(s1, i1, surf1, 16, 32)
                .unwrap()
                .gpu_submitted
        );

        let t2 = host.open_tab(origin.clone()).unwrap();
        let s2 = host.tab_session(t2).unwrap();
        let surf2 = host
            .create_tab_surface(t2, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        let i2 = host.spawn_abi_app(s2, scene, 320, 240).unwrap();
        assert!(
            !host
                .step_interactive_session(s2, i2, surf2, 16, 48)
                .unwrap()
                .gpu_submitted,
            "sesión 2 debe ser rechazada al agotarse el tope global de trabajo en vuelo"
        );
        assert!(host.gpu_child_pid().is_some());
        host.close_tab(t1).unwrap();
        host.close_tab(t2).unwrap();

        // Parte B: proveedor controlado colgado; watchdog vence en ~200 ms, mata y recoge el hijo.
        assert!(host.remove_gpu());
        let watchdog_budget = GpuExecutionBudget::new(4, 8, 8, 4, 8, 200).unwrap();
        host.install_gpu_process_with_command(
            PathBuf::from("/bin/sh"),
            vec!["-c".to_owned(), "exec sleep 30".to_owned()],
            limits,
            watchdog_budget,
        )
        .unwrap();

        let t_hang = host.open_tab(origin.clone()).unwrap();
        let s_hang = host.tab_session(t_hang).unwrap();
        let t_2d = host.open_tab(origin).unwrap();
        let s_2d = host.tab_session(t_2d).unwrap();
        let surf_2d = host
            .create_tab_surface(t_2d, Rect::new(0, 56, 320, 240).unwrap())
            .unwrap();
        let i_2d = host
            .spawn_abi_app(s_2d, include_bytes!("../../../www/index.wasm"), 320, 240)
            .unwrap();

        let start = Instant::now();
        let res = host.render_gpu_offscreen(s_hang, 64, 64);
        let elapsed = start.elapsed();
        assert_eq!(res, Err(GpuError::TimedOut));
        assert!(
            elapsed < Duration::from_secs(2),
            "watchdog demasiado lento: {elapsed:?}"
        );
        assert_eq!(host.gpu_child_pid(), None);

        // La presentación 2D en CPU y la barra confiable siguen operativas.
        assert!(
            host.step_interactive_session(s_2d, i_2d, surf_2d, 16, 16)
                .unwrap()
                .presented
                .is_some()
        );
        let fb = host
            .surface_framebuffer(s_2d, surf_2d)
            .unwrap()
            .expect("fb 2D");
        let chrome = render_chrome_rgba(
            320,
            56,
            &[ChromeTabBarItem {
                label: "Inicio".to_owned(),
                active: true,
            }],
            &ChromeBarState {
                address_text: "http://localhost:8080/".to_owned(),
                address_editing: false,
                address_cursor: 0,
                host_dialog: false,
                egress_mode: wasos_protocol::EgressMode::Standard,
                background_pinned: false,
                badge: "CPU·OK".to_owned(),
                alert: None,
                confirm_prompt: None,
            },
        );
        let frame = compose_cpu_frame(
            320,
            296,
            56,
            &chrome,
            320,
            240,
            &fb,
            ViewportRect {
                x: 0,
                y: 56,
                w: 320,
                h: 240,
            },
        )
        .unwrap();
        assert_eq!(&frame[..320 * 56 * 4], chrome.as_slice());

        host.close_tab(t_hang).unwrap();
        host.close_tab(t_2d).unwrap();
    }

    #[cfg(all(
        feature = "gpu",
        feature = "abi",
        feature = "surface",
        feature = "shell"
    ))]
    #[test]
    fn background_gpu_inflight_retire_and_resume() {
        use wasos_protocol::{GpuExecutionBudget, GpuLimits, Rect, VerifiedOrigin};

        let host = wasos_app::Host::default();
        host.install_abi().unwrap();
        host.install_surface().unwrap();
        host.install_shell().unwrap();
        host.install_gpu_process_with_budget(
            GpuLimits::default(),
            GpuExecutionBudget {
                max_inflight_per_session: 4,
                max_inflight_global: 8,
                ..GpuExecutionBudget::default()
            },
        )
        .unwrap();

        // App mínima que llama gpu_submit con Clear verde en cada frame.
        let wasm = wat::parse_str(
            r#"(module
                (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (global $last_rc (mut i32) (i32.const 0))
                ;; GpuCommand::Clear(r=0.1, g=0.8, b=0.2, a=1.0): op=1u8 + 4x f32 (17 bytes)
                (data (i32.const 0)
                    "\01"
                    "\cd\cc\cc\3d"
                    "\cd\cc\4c\3f"
                    "\cd\cc\4c\3e"
                    "\00\00\80\3f"
                )
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (local $rc i32)
                    (local.set $rc (call $submit (i32.const 0) (i32.const 17)))
                    (global.set $last_rc (local.get $rc))
                    (if (i32.ne (local.get $rc) (i32.const 0))
                        (then unreachable)
                    )
                )
            )"#,
        )
        .unwrap();

        let tab = host
            .open_tab(VerifiedOrigin::local("bg_video.wasm").unwrap())
            .unwrap();
        let sid = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 64, 64).unwrap())
            .unwrap();
        let inst = host.spawn_abi_app(sid, &wasm, 64, 64).unwrap();

        // Simular > max_inflight_per_session frames en segundo plano retirando inflight.
        for i in 0..8u64 {
            let report = host
                .step_interactive_session(sid, inst, surf, 16, i * 16)
                .expect("gpu_submit en segundo plano no debe agotar inflight");
            assert!(report.gpu_submitted);
            host.complete_gpu_session_inflight(sid);
            assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);
        }

        // Al volver a la pestaña, la última escena GPU pendiente sigue intacta y renderiza.
        let rgba = host
            .render_gpu_offscreen(sid, 16, 16)
            .expect("la última escena GPU debe seguir disponible tras retirar inflight");
        assert_eq!(rgba.len(), 16 * 16 * 4);
        assert!(rgba[1] > rgba[0] && rgba[1] > rgba[2]);

        // Sin retirar inflight (spam en el mismo frame), el límite sigue bloqueando.
        let mut hit_quota = false;
        for i in 8..16u64 {
            match host.step_interactive_session(sid, inst, surf, 16, i * 16) {
                Ok(_) => {}
                Err(_) => {
                    hit_quota = true;
                    break;
                }
            }
        }
        assert!(
            hit_quota,
            "sin retirar inflight, max_inflight_per_session debe bloquear"
        );

        host.close_tab(tab).unwrap();
        host.shutdown();
    }
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod gp06_tests {
    use wasos_protocol::{
        GPU_PIPELINE_FLAG_DEPTH_TEST, GPU_PIPELINE_FLAG_LINE_LIST, GpuCommand, GpuExecutionBudget,
        GpuHandle, GpuLimits, Rect, SessionId, VerifiedOrigin, encode_gpu_commands,
    };

    const WGSL_SOLID: &str = r#"@group(0) @binding(0) var<uniform> _u: vec4f;
struct VOut { @builtin(position) pos: vec4f, @location(0) col: vec3f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) c: vec3f) -> VOut {
    return VOut(vec4f(p, 1.0), c);
}
@fragment fn fs_main(i: VOut) -> @location(0) vec4f {
    return vec4f(i.col * _u.rgb, 1.0);
}"#;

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

    fn build_depth_wireframe_wasm() -> Vec<u8> {
        // Quad cercano rojo (z=0.2) cubriendo el centro [-0.5, 0.5] x [-0.5, 0.5].
        let near_red = enc_verts(&[
            [-0.5, -0.5, 0.2, 1.0, 0.0, 0.0],
            [0.5, -0.5, 0.2, 1.0, 0.0, 0.0],
            [-0.5, 0.5, 0.2, 1.0, 0.0, 0.0],
            [0.5, -0.5, 0.2, 1.0, 0.0, 0.0],
            [0.5, 0.5, 0.2, 1.0, 0.0, 0.0],
            [-0.5, 0.5, 0.2, 1.0, 0.0, 0.0],
        ]);
        // Quad lejano azul (z=0.8) cubriendo toda la pantalla, dibujado DESPUÉS del rojo.
        let far_blue = enc_verts(&[
            [-1.0, -1.0, 0.8, 0.0, 0.0, 1.0],
            [1.0, -1.0, 0.8, 0.0, 0.0, 1.0],
            [-1.0, 1.0, 0.8, 0.0, 0.0, 1.0],
            [1.0, -1.0, 0.8, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.8, 0.0, 0.0, 1.0],
            [-1.0, 1.0, 0.8, 0.0, 0.0, 1.0],
        ]);
        // Arista wireframe verde coplanar (z=0.2) a través del quad rojo (LessEqual debe dibujarla).
        let front_edge = enc_verts(&[
            [-0.5, 0.0, 0.2, 0.0, 1.0, 0.0],
            [0.5, 0.0, 0.2, 0.0, 1.0, 0.0],
        ]);
        // Arista wireframe amarilla trasera (z=0.9) detrás de ambos quads (debe quedar ocluida).
        let back_edge = enc_verts(&[
            [-1.0, -0.5, 0.9, 1.0, 1.0, 0.0],
            [1.0, -0.5, 0.9, 1.0, 1.0, 0.0],
        ]);

        let white_u: Vec<u8> = [1.0_f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect();
        let wgsl = WGSL_SOLID.replace('\n', " ");
        let flags_tri = GPU_PIPELINE_FLAG_DEPTH_TEST;
        let flags_line = GPU_PIPELINE_FLAG_DEPTH_TEST | GPU_PIPELINE_FLAG_LINE_LIST;

        let cmds = encode_gpu_commands(&[
            GpuCommand::Clear {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            GpuCommand::SetUniformBuffer {
                binding: 0,
                buffer: GpuHandle(9), // handle @ 22
            },
            GpuCommand::SetPipeline(GpuHandle(10)), // handle @ 27
            GpuCommand::SetVertexBuffer {
                slot: 0,
                buffer: GpuHandle(20), // handle @ 36
            },
            GpuCommand::Draw {
                vertex_count: 6,
                first_vertex: 0,
            },
            GpuCommand::SetVertexBuffer {
                slot: 0,
                buffer: GpuHandle(21), // handle @ 54
            },
            GpuCommand::Draw {
                vertex_count: 6,
                first_vertex: 0,
            },
            GpuCommand::SetPipeline(GpuHandle(11)), // handle @ 68
            GpuCommand::SetVertexBuffer {
                slot: 0,
                buffer: GpuHandle(22), // handle @ 77
            },
            GpuCommand::Draw {
                vertex_count: 2,
                first_vertex: 0,
            },
            GpuCommand::SetVertexBuffer {
                slot: 0,
                buffer: GpuHandle(23), // handle @ 95
            },
            GpuCommand::Draw {
                vertex_count: 2,
                first_vertex: 0,
            },
        ]);
        // Clear(17) + SetUniformBuffer(9) = 26 -> ub @ 1024+22=1046, etc.
        assert_eq!(cmds.len(), 108);

        wat::parse_str(format!(
            r#"(module
            (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_pipeline" (func $pipe (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{near_red}")
            (data (i32.const 144) "{far_blue}")
            (data (i32.const 288) "{front_edge}")
            (data (i32.const 336) "{back_edge}")
            (data (i32.const 384) "{white_u}")
            (data (i32.const 512) "{wgsl}")
            (data (i32.const 1024) "{cmds}")
            (func $ok (param i32) (if (local.get 0) (then unreachable)))
            (func (export "wasos_init") (param i32 i32)
                (local $sh i32)
                (local $p_tri i32)
                (local $p_ln i32)
                (local $v_red i32)
                (local $v_blu i32)
                (local $v_grn i32)
                (local $v_yel i32)
                (local $ub i32)
                (local.set $sh (call $shader (i32.const 512) (i32.const {wgsl_len})))
                (local.set $p_tri (call $pipe (local.get $sh) (i32.const 1) (i32.const {flags_tri})))
                (local.set $p_ln (call $pipe (local.get $sh) (i32.const 1) (i32.const {flags_line})))
                (local.set $v_red (call $buf (i32.const 1) (i32.const 144)))
                (local.set $v_blu (call $buf (i32.const 1) (i32.const 144)))
                (local.set $v_grn (call $buf (i32.const 1) (i32.const 48)))
                (local.set $v_yel (call $buf (i32.const 1) (i32.const 48)))
                (local.set $ub (call $buf (i32.const 2) (i32.const 16)))
                (call $ok (call $wbuf (local.get $v_red) (i32.const 0) (i32.const 0) (i32.const 144)))
                (call $ok (call $wbuf (local.get $v_blu) (i32.const 0) (i32.const 144) (i32.const 144)))
                (call $ok (call $wbuf (local.get $v_grn) (i32.const 0) (i32.const 288) (i32.const 48)))
                (call $ok (call $wbuf (local.get $v_yel) (i32.const 0) (i32.const 336) (i32.const 48)))
                (call $ok (call $wbuf (local.get $ub) (i32.const 0) (i32.const 384) (i32.const 16)))
                (i32.store (i32.const 1046) (local.get $ub))
                (i32.store (i32.const 1051) (local.get $p_tri))
                (i32.store (i32.const 1060) (local.get $v_red))
                (i32.store (i32.const 1078) (local.get $v_blu))
                (i32.store (i32.const 1092) (local.get $p_ln))
                (i32.store (i32.const 1101) (local.get $v_grn))
                (i32.store (i32.const 1119) (local.get $v_yel)))
            (func (export "wasos_frame") (param i32)
                (call $ok (call $submit (i32.const 1024) (i32.const 108)))))"#,
            near_red = esc(&near_red),
            far_blue = esc(&far_blue),
            front_edge = esc(&front_edge),
            back_edge = esc(&back_edge),
            white_u = esc(&white_u),
            wgsl_len = wgsl.len(),
            cmds = esc(&cmds),
        ))
        .unwrap()
    }

    fn build_alloc_buf_wasm(bytes: i32, expect_code: i32, trap_on_frame: bool) -> Vec<u8> {
        let frame_body = if trap_on_frame {
            "(unreachable)"
        } else {
            "(nop)"
        };
        let init_check = if expect_code >= 0 {
            format!("(if (i32.le_s (local.get $h) (i32.const 0)) (then unreachable))")
        } else {
            format!("(if (i32.ne (local.get $h) (i32.const {expect_code})) (then unreachable))")
        };
        wat::parse_str(format!(
            r#"(module
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32)
                (local $h i32)
                (local.set $h (call $buf (i32.const 1) (i32.const {bytes})))
                {init_check})
            (func (export "wasos_frame") (param i32)
                {frame_body}))"#
        ))
        .unwrap()
    }

    #[test]
    fn gpu_3d_depth_buffer_and_wireframe_render() {
        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let session = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 64, 64).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();

        let wasm = build_depth_wireframe_wasm();
        let inst = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
        let rep = host
            .step_interactive_session(session, inst, surf, 16, 16)
            .unwrap();
        assert!(rep.gpu_submitted);

        let img = host.render_gpu_offscreen(session, 64, 64).unwrap();
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 64 + x) * 4;
            [img[i], img[i + 1], img[i + 2], img[i + 3]]
        };

        // Esquina (4,4): solo el quad lejano azul.
        let corner = px(4, 4);
        assert!(
            corner[2] > 220 && corner[0] < 30 && corner[1] < 30,
            "esquina debe ser azul: {corner:?}"
        );
        // Centro desplazado (32, 24): quad cercano rojo debe ocluir al quad azul dibujado después.
        let center_top = px(32, 24);
        assert!(
            center_top[0] > 220 && center_top[1] < 30 && center_top[2] < 30,
            "centro superior debe seguir rojo por Z-buffer: {center_top:?}"
        );
        // Arista wireframe verde coplanar (z=0.2) en y=31..=33: visible por CompareFunction::LessEqual.
        let saw_green_edge = (31..=33).any(|y| {
            let p = px(32, y);
            p[1] > 200 && p[0] < 40
        });
        assert!(
            saw_green_edge,
            "arista wireframe coplanar (z=0.2) debe ser visible sobre el quad rojo"
        );
        // Arista wireframe amarilla trasera (z=0.9) en x=8 (sobre quad azul z=0.8): debe quedar ocluida.
        let saw_yellow_back = img
            .chunks_exact(4)
            .any(|p| p[0] > 200 && p[1] > 200 && p[2] < 50);
        assert!(
            !saw_yellow_back,
            "arista wireframe trasera (z=0.9) debe quedar ocluida por el Z-buffer"
        );

        host.destroy_abi_app(session, inst).unwrap();
        assert_eq!(host.gpu_session_vram_bytes(session).unwrap(), 0);

        // Escalado de cuota VRAM por perfil pesado consentido (buffer > 16 MiB default).
        assert_eq!(
            host.gpu_session_limits(session).unwrap(),
            GpuLimits::default()
        );
        let _ = host.grant_session_heavy_profile(session, None).unwrap();
        assert_eq!(
            host.gpu_session_limits(session).unwrap(),
            GpuLimits::heavy_app_profile()
        );
        let big_bytes = 20 * 1024 * 1024;
        let big_wasm = build_alloc_buf_wasm(big_bytes, 1, false);
        let big_inst = host.spawn_abi_app(session, &big_wasm, 64, 64).unwrap();
        let _ = big_inst;
        assert!(host.gpu_session_vram_bytes(session).unwrap() >= big_bytes as usize);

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
        host.shutdown();
    }

    #[test]
    fn gpu_multi_tab_vram_quota_and_cleanup_attack() {
        let small_limits = GpuLimits::new(
            256 * 1024,
            512 * 1024,
            1024 * 1024,
            16,
            8,
            8,
            64 * 1024,
            64 * 1024,
            128,
            10_000,
        )
        .unwrap();

        let host = wasos_app::Host::default();
        host.install_shell().unwrap();
        host.install_surface().unwrap();
        host.install_input().unwrap();
        host.install_abi().unwrap();
        host.install_gpu_with_limits(small_limits).unwrap();

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let t_a = host.open_tab(origin.clone()).unwrap();
        let s_a = host.tab_session(t_a).unwrap();
        let surf_a = host
            .create_tab_surface(t_a, Rect::new(0, 48, 64, 64).unwrap())
            .unwrap();

        let t_b = host.open_tab(origin.clone()).unwrap();
        let s_b = host.tab_session(t_b).unwrap();

        let t_c = host.open_tab(origin).unwrap();
        let s_c = host.tab_session(t_c).unwrap();

        // No se puede conceder cuota GPU ampliada a una sesión inexistente.
        assert_eq!(
            host.grant_session_gpu_limits(SessionId(999_999), GpuLimits::heavy_app_profile()),
            Err(wasos_protocol::GpuError::PermissionDenied)
        );

        // Pestaña A reserva 2x 256 KiB (llena su cuota de 512 KiB) e intenta 64 KiB extra -> QuotaExceeded (-4).
        let wasm_a_ok_then_fail = wat::parse_str(
            r#"(module
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32)
                (if (i32.le_s (call $buf (i32.const 1) (i32.const 262144)) (i32.const 0)) (then unreachable))
                (if (i32.le_s (call $buf (i32.const 1) (i32.const 262144)) (i32.const 0)) (then unreachable))
                (if (i32.ne (call $buf (i32.const 1) (i32.const 65536)) (i32.const -4)) (then unreachable)))
            (func (export "wasos_frame") (param i32)
                (unreachable)))"#,
        )
        .unwrap();
        let mut inst_a = Some(
            host.spawn_abi_app(s_a, &wasm_a_ok_then_fail, 64, 64)
                .unwrap(),
        );
        assert_eq!(host.gpu_session_vram_bytes(s_a).unwrap(), 512 * 1024);

        // Pestaña B reserva otros 512 KiB (alcanza techo global de 1 MiB).
        let wasm_b = wat::parse_str(
            r#"(module
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32)
                (if (i32.le_s (call $buf (i32.const 1) (i32.const 262144)) (i32.const 0)) (then unreachable))
                (if (i32.le_s (call $buf (i32.const 1) (i32.const 262144)) (i32.const 0)) (then unreachable)))
            (func (export "wasos_frame") (param i32)))"#,
        )
        .unwrap();
        let inst_b = host.spawn_abi_app(s_b, &wasm_b, 64, 64).unwrap();
        assert_eq!(host.gpu_session_vram_bytes(s_b).unwrap(), 512 * 1024);
        assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 1024 * 1024);

        // Pestaña C intenta reservar 64 KiB con el techo global agotado -> QuotaExceeded (-4).
        let wasm_c_fail = build_alloc_buf_wasm(64 * 1024, -4, false);
        let inst_c_fail = host.spawn_abi_app(s_c, &wasm_c_fail, 64, 64).unwrap();
        host.destroy_abi_app(s_c, inst_c_fail).unwrap();
        assert_eq!(host.gpu_session_vram_bytes(s_c).unwrap(), 0);

        // Crash de A (unreachable) libera su VRAM sin afectar a B.
        host.activate_tab(t_a).unwrap();
        let crash = host.step_tab_frame_isolated(s_a, &mut inst_a, surf_a, 16, 16, &[]);
        assert!(crash.is_err());
        assert!(inst_a.is_none());
        assert_eq!(host.gpu_session_vram_bytes(s_a).unwrap(), 0);
        assert_eq!(host.gpu_session_vram_bytes(s_b).unwrap(), 512 * 1024);

        // Ahora C sí puede reservar.
        let wasm_c_ok = build_alloc_buf_wasm(64 * 1024, 1, false);
        let _inst_c_ok = host.spawn_abi_app(s_c, &wasm_c_ok, 64, 64).unwrap();
        assert_eq!(host.gpu_session_vram_bytes(s_c).unwrap(), 64 * 1024);

        // Suspensión de B (destroy_abi_app + close_gpu_session) libera su VRAM.
        host.destroy_abi_app(s_b, inst_b).unwrap();
        host.close_gpu_session(s_b);
        assert_eq!(host.gpu_session_vram_bytes(s_b).unwrap(), 0);

        // Cierre de pestañas libera el 100 % de VRAM y recursos.
        host.close_tab(t_a).unwrap();
        host.close_tab(t_b).unwrap();
        host.close_tab(t_c).unwrap();
        assert_eq!(
            host.gpu_stats(),
            Ok(wasos_app::GpuStats {
                active_buffers: 0,
                active_shaders: 0,
                active_pipelines: 0,
                total_vram_bytes: 0,
            })
        );
        host.shutdown();

        // Verificación fuera de proceso (--gpu-child, proveedor 22): propagación IPC y kill/recover.
        let proc_host = wasos_app::Host::default();
        proc_host.install_shell().unwrap();
        proc_host.install_surface().unwrap();
        proc_host.install_input().unwrap();
        proc_host.install_abi().unwrap();
        proc_host
            .install_gpu_process_with_budget(small_limits, GpuExecutionBudget::default())
            .unwrap();
        assert!(proc_host.is_gpu_process());

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let t1 = proc_host.open_tab(origin.clone()).unwrap();
        let s1 = proc_host.tab_session(t1).unwrap();
        let t2 = proc_host.open_tab(origin).unwrap();
        let s2 = proc_host.tab_session(t2).unwrap();

        // Sin perfil ampliado, un buffer > 256 KiB se rechaza con QuotaExceeded (-4).
        let over_wasm = build_alloc_buf_wasm(512 * 1024, -4, false);
        let i_over = proc_host.spawn_abi_app(s1, &over_wasm, 64, 64).unwrap();
        proc_host.destroy_abi_app(s1, i_over).unwrap();

        // Con perfil ampliado concedido por el host, s1 sí puede reservar 512 KiB dentro de --gpu-child.
        let heavy = GpuLimits::heavy_app_profile();
        let _ = proc_host.grant_session_gpu_limits(s1, heavy).unwrap();
        let ok_wasm = build_alloc_buf_wasm(512 * 1024, 1, false);
        let _i_ok = proc_host.spawn_abi_app(s1, &ok_wasm, 64, 64).unwrap();
        assert_eq!(proc_host.gpu_session_vram_bytes(s1).unwrap(), 512 * 1024);
        assert!(proc_host.gpu_child_pid().is_some());

        // s2 sigue acotada a small_limits.
        let i_s2_over = proc_host.spawn_abi_app(s2, &over_wasm, 64, 64).unwrap();
        proc_host.destroy_abi_app(s2, i_s2_over).unwrap();

        // Kill del hijo GPU libera seguimiento de VRAM y permite recuperar.
        assert!(proc_host.kill_gpu_child());
        assert_eq!(proc_host.gpu_stats().unwrap().total_vram_bytes, 0);
        proc_host.recover_gpu_child();
        let _i_recover = proc_host.spawn_abi_app(s1, &ok_wasm, 64, 64).unwrap();
        assert_eq!(proc_host.gpu_session_vram_bytes(s1).unwrap(), 512 * 1024);

        proc_host.close_tab(t1).unwrap();
        proc_host.close_tab(t2).unwrap();
        assert_eq!(proc_host.gpu_stats().unwrap().total_vram_bytes, 0);
        proc_host.shutdown();
    }
}

#[cfg(all(
    feature = "abi",
    feature = "gpu",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod gp07_tests {
    use wasos_protocol::{
        GPU_DEFAULT_MAX_COMPUTE_DISPATCHES_PER_FRAME, GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM,
        GPU_MAX_BIND_GROUP_ENTRIES, GpuBindEntryKind, GpuBindGroupEntry, GpuBufferUsage,
        GpuCommand, GpuError, GpuExecutionBudget, GpuHandle, GpuLimits, GpuPipelineDesc,
        GpuTextureDesc, GpuTextureFormat, GpuVertexLayout, Rect, SessionId, VerifiedOrigin,
        encode_gpu_commands,
    };

    const WGSL_COMPUTE_GREEN: &str = r#"
@group(0) @binding(0) var<storage, read_write> out_col: array<vec4f>;
@compute @workgroup_size(1)
fn cs_main(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x == 0u) {
        out_col[0] = vec4f(0.0, 1.0, 0.25, 1.0);
    }
}"#;

    const WGSL_OFFSCREEN_STORAGE: &str = r#"
@group(0) @binding(0) var<storage, read> in_col: array<vec4f>;
struct VOut { @builtin(position) pos: vec4f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) _c: vec3f) -> VOut {
    return VOut(vec4f(p, 1.0));
}
@fragment fn fs_main(_i: VOut) -> @location(0) vec4f {
    return in_col[0];
}"#;

    const WGSL_SAMPLE_RT: &str = r#"
@group(0) @binding(0) var rt_tex: texture_2d<f32>;
@group(0) @binding(1) var rt_smp: sampler;
struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) uv: vec2f) -> VOut {
    return VOut(vec4f(p, 1.0), uv);
}
@fragment fn fs_main(i: VOut) -> @location(0) vec4f {
    return textureSample(rt_tex, rt_smp, i.uv);
}"#;

    fn esc(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("\\{b:02x}")).collect()
    }

    fn enc_f32s(vals: &[f32]) -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn enc_u32s(vals: &[u32]) -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn build_webgpu_subset_wasm() -> Vec<u8> {
        // Quad Pos3Color3 (4 vértices) + índices (6 u32)
        let verts_col = enc_f32s(&[
            -1.0, -1.0, 0.5, 0.0, 0.0, 0.0, 1.0, -1.0, 0.5, 0.0, 0.0, 0.0, 1.0, 1.0, 0.5, 0.0, 0.0,
            0.0, -1.0, 1.0, 0.5, 0.0, 0.0, 0.0,
        ]);
        let indices = enc_u32s(&[0, 1, 2, 0, 2, 3]);
        // Quad Pos3Uv2 (4 vértices)
        let verts_uv = enc_f32s(&[
            -1.0, -1.0, 0.0, 0.0, 1.0, 1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, -1.0,
            1.0, 0.0, 0.0, 0.0,
        ]);
        let zero_col = enc_f32s(&[0.0, 0.0, 0.0, 0.0]);
        let entry_cs = b"cs_main";

        let mut off = 0usize;
        let mut alloc = |bytes: &[u8]| -> (usize, usize) {
            let start = off;
            off += bytes.len();
            (start, bytes.len())
        };
        let (vcol_p, vcol_l) = alloc(&verts_col);
        let (idx_p, idx_l) = alloc(&indices);
        let (vuv_p, vuv_l) = alloc(&verts_uv);
        let (z_p, z_l) = alloc(&zero_col);
        let (wcs_p, wcs_l) = alloc(WGSL_COMPUTE_GREEN.as_bytes());
        let (wof_p, wof_l) = alloc(WGSL_OFFSCREEN_STORAGE.as_bytes());
        let (wrt_p, wrt_l) = alloc(WGSL_SAMPLE_RT.as_bytes());
        let (ent_p, ent_l) = alloc(entry_cs);

        // Scratch region starts at offset 4096 for bind group descriptors and command stream.
        let bg_rw_p = 4096;
        let bg_ro_p = 4128;
        let bg_rt_p = 4160;
        let bg_arr_p = 4224;
        let cmd_p = 4352;

        // Build command stream template with sentinel handle IDs replaced dynamically at init?
        // Easier: write command bytes directly in wasos_frame using i32.store / i32.store8 helpers!
        let _ = (bg_rw_p, bg_ro_p, bg_rt_p, bg_arr_p, cmd_p);

        let wat_src = format!(
            r#"(module
            (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_render_target" (func $rt (param i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_bind_group" (func $bg (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_shader" (func $sh (param i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_bind_group_pipeline" (func $pl_bg (param i32 i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_create_compute_pipeline" (func $pl_cs (param i32 i32 i32 i32 i32) (result i32)))
            (import "wasos_v0" "gpu_submit" (func $sub (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const {vcol_p}) "{vcol_esc}")
            (data (i32.const {idx_p}) "{idx_esc}")
            (data (i32.const {vuv_p}) "{vuv_esc}")
            (data (i32.const {z_p}) "{z_esc}")
            (data (i32.const {wcs_p}) "{wcs_esc}")
            (data (i32.const {wof_p}) "{wof_esc}")
            (data (i32.const {wrt_p}) "{wrt_esc}")
            (data (i32.const {ent_p}) "{ent_esc}")

            (global $ssbo (mut i32) (i32.const 0))
            (global $vb_col (mut i32) (i32.const 0))
            (global $ib (mut i32) (i32.const 0))
            (global $vb_uv (mut i32) (i32.const 0))
            (global $rt_col (mut i32) (i32.const 0))
            (global $rt_dep (mut i32) (i32.const 0))
            (global $bg_rw (mut i32) (i32.const 0))
            (global $bg_ro (mut i32) (i32.const 0))
            (global $bg_rt (mut i32) (i32.const 0))
            (global $pl_cs (mut i32) (i32.const 0))
            (global $pl_off (mut i32) (i32.const 0))
            (global $pl_scr (mut i32) (i32.const 0))
            (global $cp (mut i32) (i32.const 4352))

            (func $emit_u8 (param $v i32)
                (i32.store8 (global.get $cp) (local.get $v))
                (global.set $cp (i32.add (global.get $cp) (i32.const 1))))
            (func $emit_u32 (param $v i32)
                (i32.store (global.get $cp) (local.get $v))
                (global.set $cp (i32.add (global.get $cp) (i32.const 4))))
            (func $emit_f32 (param $v f32)
                (f32.store (global.get $cp) (local.get $v))
                (global.set $cp (i32.add (global.get $cp) (i32.const 4))))

            (func $store_entry (param $base i32) (param $binding i32) (param $kind i32) (param $h i32)
                (i32.store (local.get $base) (local.get $binding))
                (i32.store (i32.add (local.get $base) (i32.const 4)) (local.get $kind))
                (i32.store (i32.add (local.get $base) (i32.const 8)) (local.get $h)))

            (func (export "wasos_init") (param i32 i32)
                (local $s_cs i32) (local $s_off i32) (local $s_scr i32)
                (global.set $ssbo (call $buf (i32.const 4) (i32.const {z_l})))
                (if (i32.le_s (global.get $ssbo) (i32.const 0)) (then unreachable))
                (if (call $wbuf (global.get $ssbo) (i32.const 0) (i32.const {z_p}) (i32.const {z_l})) (then unreachable))

                (global.set $vb_col (call $buf (i32.const 1) (i32.const {vcol_l})))
                (if (call $wbuf (global.get $vb_col) (i32.const 0) (i32.const {vcol_p}) (i32.const {vcol_l})) (then unreachable))

                (global.set $ib (call $buf (i32.const 3) (i32.const {idx_l})))
                (if (call $wbuf (global.get $ib) (i32.const 0) (i32.const {idx_p}) (i32.const {idx_l})) (then unreachable))

                (global.set $vb_uv (call $buf (i32.const 1) (i32.const {vuv_l})))
                (if (call $wbuf (global.get $vb_uv) (i32.const 0) (i32.const {vuv_p}) (i32.const {vuv_l})) (then unreachable))

                (global.set $rt_col (call $rt (i32.const 32) (i32.const 32) (i32.const 1)))
                (global.set $rt_dep (call $rt (i32.const 32) (i32.const 32) (i32.const 3)))
                (if (i32.le_s (global.get $rt_col) (i32.const 0)) (then unreachable))
                (if (i32.le_s (global.get $rt_dep) (i32.const 0)) (then unreachable))

                ;; BindGroup RW (storage read_write @binding(0))
                (call $store_entry (i32.const 4096) (i32.const 0) (i32.const 3) (global.get $ssbo))
                (global.set $bg_rw (call $bg (i32.const 4096) (i32.const 1)))
                (if (i32.le_s (global.get $bg_rw) (i32.const 0)) (then unreachable))

                ;; BindGroup RO (storage read @binding(0))
                (call $store_entry (i32.const 4128) (i32.const 0) (i32.const 2) (global.get $ssbo))
                (global.set $bg_ro (call $bg (i32.const 4128) (i32.const 1)))
                (if (i32.le_s (global.get $bg_ro) (i32.const 0)) (then unreachable))

                ;; BindGroup RT (texture_2d @binding(0) + sampler @binding(1))
                (call $store_entry (i32.const 4160) (i32.const 0) (i32.const 4) (global.get $rt_col))
                (call $store_entry (i32.const 4172) (i32.const 1) (i32.const 5) (i32.const 0))
                (global.set $bg_rt (call $bg (i32.const 4160) (i32.const 2)))
                (if (i32.le_s (global.get $bg_rt) (i32.const 0)) (then unreachable))

                (local.set $s_cs (call $sh (i32.const {wcs_p}) (i32.const {wcs_l})))
                (local.set $s_off (call $sh (i32.const {wof_p}) (i32.const {wof_l})))
                (local.set $s_scr (call $sh (i32.const {wrt_p}) (i32.const {wrt_l})))
                (if (i32.le_s (local.get $s_cs) (i32.const 0)) (then unreachable))
                (if (i32.le_s (local.get $s_off) (i32.const 0)) (then unreachable))
                (if (i32.le_s (local.get $s_scr) (i32.const 0)) (then unreachable))

                (i32.store (i32.const 4224) (global.get $bg_rw))
                (global.set $pl_cs (call $pl_cs (local.get $s_cs) (i32.const {ent_p}) (i32.const {ent_l}) (i32.const 4224) (i32.const 1)))
                (if (i32.le_s (global.get $pl_cs) (i32.const 0)) (then unreachable))

                (i32.store (i32.const 4224) (global.get $bg_ro))
                (global.set $pl_off (call $pl_bg (local.get $s_off) (i32.const 1) (i32.const 1) (i32.const 4224) (i32.const 1)))
                (if (i32.le_s (global.get $pl_off) (i32.const 0)) (then unreachable))

                (i32.store (i32.const 4224) (global.get $bg_rt))
                (global.set $pl_scr (call $pl_bg (local.get $s_scr) (i32.const 3) (i32.const 0) (i32.const 4224) (i32.const 1)))
                (if (i32.le_s (global.get $pl_scr) (i32.const 0)) (then unreachable)))

            (func (export "wasos_frame") (param i32)
                (global.set $cp (i32.const 4352))
                ;; 1) Compute pass: escribe (0.0, 1.0, 0.25, 1.0) en el SSBO
                (call $emit_u8 (i32.const 13))
                (call $emit_u8 (i32.const 14)) (call $emit_u32 (global.get $pl_cs))
                (call $emit_u8 (i32.const 12)) (call $emit_u32 (i32.const 0)) (call $emit_u32 (global.get $bg_rw))
                (call $emit_u8 (i32.const 15)) (call $emit_u32 (i32.const 1)) (call $emit_u32 (i32.const 1)) (call $emit_u32 (i32.const 1))
                (call $emit_u8 (i32.const 16))
                ;; 2) Offscreen pass: dibuja quad indexado leyendo SSBO hacia rt_col + rt_dep
                (call $emit_u8 (i32.const 9)) (call $emit_u32 (global.get $rt_col)) (call $emit_u32 (global.get $rt_dep))
                  (call $emit_f32 (f32.const 1.0)) (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 1.0))
                (call $emit_u8 (i32.const 11))
                  (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 0.0))
                  (call $emit_f32 (f32.const 32.0)) (call $emit_f32 (f32.const 32.0))
                  (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 1.0))
                (call $emit_u8 (i32.const 2)) (call $emit_u32 (global.get $pl_off))
                (call $emit_u8 (i32.const 12)) (call $emit_u32 (i32.const 0)) (call $emit_u32 (global.get $bg_ro))
                (call $emit_u8 (i32.const 3)) (call $emit_u32 (i32.const 0)) (call $emit_u32 (global.get $vb_col))
                (call $emit_u8 (i32.const 5)) (call $emit_u32 (global.get $ib))
                (call $emit_u8 (i32.const 7)) (call $emit_u32 (i32.const 6)) (call $emit_u32 (i32.const 0))
                (call $emit_u8 (i32.const 10))
                ;; 3) Main pass: muestrea rt_col en pantalla
                (call $emit_u8 (i32.const 1))
                  (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 1.0))
                (call $emit_u8 (i32.const 2)) (call $emit_u32 (global.get $pl_scr))
                (call $emit_u8 (i32.const 12)) (call $emit_u32 (i32.const 0)) (call $emit_u32 (global.get $bg_rt))
                (call $emit_u8 (i32.const 3)) (call $emit_u32 (i32.const 0)) (call $emit_u32 (global.get $vb_uv))
                (call $emit_u8 (i32.const 5)) (call $emit_u32 (global.get $ib))
                (call $emit_u8 (i32.const 7)) (call $emit_u32 (i32.const 6)) (call $emit_u32 (i32.const 0))
                (if (call $sub (i32.const 4352) (i32.sub (global.get $cp) (i32.const 4352))) (then unreachable))))"#,
            vcol_esc = esc(&verts_col),
            idx_esc = esc(&indices),
            vuv_esc = esc(&verts_uv),
            z_esc = esc(&zero_col),
            wcs_esc = esc(WGSL_COMPUTE_GREEN.as_bytes()),
            wof_esc = esc(WGSL_OFFSCREEN_STORAGE.as_bytes()),
            wrt_esc = esc(WGSL_SAMPLE_RT.as_bytes()),
            ent_esc = esc(entry_cs),
        );
        wat::parse_str(&wat_src).unwrap()
    }

    #[test]
    fn gpu_webgpu_subset_offscreen_and_compute() {
        let host = wasos_app::Host::default();
        host.install_shell().unwrap();
        host.install_surface().unwrap();
        host.install_input().unwrap();
        host.install_abi().unwrap();
        host.install_gpu_process().unwrap();
        assert!(host.is_gpu_process());
        assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

        let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let session = host.tab_session(tab).unwrap();
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 48, 64, 64).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();

        let wasm = build_webgpu_subset_wasm();
        let inst = host.spawn_abi_app(session, &wasm, 64, 64).unwrap();
        let rep = host
            .step_interactive_session(session, inst, surf, 16, 16)
            .unwrap();
        assert!(rep.gpu_submitted);

        let img = host.render_gpu_offscreen(session, 64, 64).unwrap();
        assert_eq!(img.len(), 64 * 64 * 4);
        let center = (32 * 64 + 32) * 4;
        let px = [
            img[center],
            img[center + 1],
            img[center + 2],
            img[center + 3],
        ];
        assert!(
            px[0] < 15 && px[1] > 235 && (50..=80).contains(&px[2]) && px[3] > 240,
            "el pixel central debe venir del compute shader (0,255,64,255) vía offscreen RT: {px:?}"
        );
        assert!(!host.gpu_budget_stats().unwrap().host_vulkan_initialized);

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
        host.shutdown();
    }

    #[test]
    fn gpu_webgpu_subset_quota_and_oom_attack() {
        let tight = GpuLimits::new(
            64 * 1024,
            128 * 1024,
            256 * 1024,
            8,
            8,
            8,
            64 * 1024,
            64 * 1024,
            64,
            10_000,
        )
        .unwrap();

        // 1) Ataques de protocolo en decode_gpu_commands (sin necesidad de GPU).
        let default_limits = GpuLimits::default();
        let heavy_limits = GpuLimits::heavy_app_profile();
        let over_default_dim = encode_gpu_commands(&[GpuCommand::DispatchWorkgroups {
            x: GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM + 1,
            y: 1,
            z: 1,
        }]);
        assert_eq!(
            wasos_protocol::decode_gpu_commands(&over_default_dim, &default_limits),
            Err(GpuError::QuotaExceeded)
        );
        // El perfil pesado consentido sí admite dimensiones/dispatches mayores, pero acotados.
        assert!(wasos_protocol::decode_gpu_commands(&over_default_dim, &heavy_limits).is_ok());
        let over_heavy_dim = encode_gpu_commands(&[GpuCommand::DispatchWorkgroups {
            x: wasos_protocol::GPU_HEAVY_MAX_WORKGROUPS_PER_DIM + 1,
            y: 1,
            z: 1,
        }]);
        assert_eq!(
            wasos_protocol::decode_gpu_commands(&over_heavy_dim, &heavy_limits),
            Err(GpuError::QuotaExceeded)
        );
        let over_dim = encode_gpu_commands(&[GpuCommand::DispatchWorkgroups {
            x: GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM + 1,
            y: 1,
            z: 1,
        }]);
        assert_eq!(
            wasos_protocol::decode_gpu_commands(&over_dim, &tight),
            Err(GpuError::QuotaExceeded)
        );
        let mut many_dispatches = Vec::new();
        for _ in 0..=GPU_DEFAULT_MAX_COMPUTE_DISPATCHES_PER_FRAME {
            many_dispatches.push(GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 });
        }
        assert_eq!(
            wasos_protocol::decode_gpu_commands(&encode_gpu_commands(&many_dispatches), &tight),
            Err(GpuError::QuotaExceeded)
        );
        assert!(
            wasos_protocol::decode_gpu_commands(
                &encode_gpu_commands(&many_dispatches),
                &heavy_limits
            )
            .is_ok()
        );
        let bad_vp = encode_gpu_commands(&[GpuCommand::SetViewport {
            x: 0.0,
            y: 0.0,
            width: f32::NAN,
            height: 10.0,
            min_depth: 0.0,
            max_depth: 1.0,
        }]);
        assert_eq!(
            wasos_protocol::decode_gpu_commands(&bad_vp, &tight),
            Err(GpuError::MalformedCommandStream)
        );
        let bad_group = encode_gpu_commands(&[GpuCommand::SetBindGroup {
            group: 2,
            bind_group: GpuHandle(1),
        }]);
        assert_eq!(
            wasos_protocol::decode_gpu_commands(&bad_group, &tight),
            Err(GpuError::MalformedCommandStream)
        );

        // 2) Validación de cuotas, permisos cruzados y estado en --gpu-child.
        let mut svc = wasos_gpu::ProcessGpuService::new(
            std::env::current_exe()
                .ok()
                .and_then(|exe| {
                    exe.parent()
                        .and_then(|d| d.parent())
                        .map(|p| p.join("wasos-app"))
                })
                .filter(|p| p.is_file())
                .unwrap_or_else(|| std::env::current_exe().unwrap()),
            vec!["--gpu-child".to_owned()],
            tight,
            GpuExecutionBudget::default(),
        )
        .unwrap();

        use wasos_protocol::GpuBridge;
        let s1 = SessionId(1);
        let s2 = SessionId(2);

        // Depth32Float no se puede crear como textura muestrable normal.
        assert_eq!(
            svc.create_texture(
                s1,
                GpuTextureDesc {
                    width: 8,
                    height: 8,
                    format: GpuTextureFormat::Depth32Float,
                }
            ),
            Err(GpuError::InvalidArgument)
        );

        // Storage buffer OOM sobre cuota por sesión (128 KiB).
        let ssbo1 = svc
            .create_buffer(s1, GpuBufferUsage::Storage, 64 * 1024)
            .unwrap();
        let ssbo2 = svc
            .create_buffer(s1, GpuBufferUsage::Storage, 64 * 1024)
            .unwrap();
        assert_eq!(
            svc.create_buffer(s1, GpuBufferUsage::Storage, 16),
            Err(GpuError::QuotaExceeded)
        );

        // Render target Depth32Float no acepta write_texture.
        svc.destroy_handle(s1, ssbo2).unwrap();
        let rt_dep = svc
            .create_render_target(
                s1,
                GpuTextureDesc {
                    width: 16,
                    height: 16,
                    format: GpuTextureFormat::Depth32Float,
                },
            )
            .unwrap();
        assert_eq!(
            svc.write_texture(s1, rt_dep, 64, &vec![0u8; 16 * 16 * 4]),
            Err(GpuError::InvalidArgument)
        );

        // Bind group: > 8 entradas, duplicados, handle != 0 para sampler y permiso cruzado.
        let too_many: Vec<GpuBindGroupEntry> = (0..=GPU_MAX_BIND_GROUP_ENTRIES)
            .map(|i| GpuBindGroupEntry {
                binding: i as u32,
                kind: GpuBindEntryKind::SamplerLinear,
                handle: GpuHandle(0),
            })
            .collect();
        assert_eq!(
            svc.create_bind_group(s1, &too_many),
            Err(GpuError::InvalidArgument)
        );
        assert_eq!(
            svc.create_bind_group(
                s1,
                &[GpuBindGroupEntry {
                    binding: 0,
                    kind: GpuBindEntryKind::SamplerLinear,
                    handle: GpuHandle(7),
                }]
            ),
            Err(GpuError::InvalidArgument)
        );
        assert_eq!(
            svc.create_bind_group(
                s2,
                &[GpuBindGroupEntry {
                    binding: 0,
                    kind: GpuBindEntryKind::StorageBufferReadWrite,
                    handle: ssbo1,
                }]
            ),
            Err(GpuError::PermissionDenied)
        );

        // Compute pipeline con entry point inexistente y stream sin cerrar.
        let sh = svc.create_shader(s1, WGSL_COMPUTE_GREEN).unwrap();
        let bg = svc
            .create_bind_group(
                s1,
                &[GpuBindGroupEntry {
                    binding: 0,
                    kind: GpuBindEntryKind::StorageBufferReadWrite,
                    handle: ssbo1,
                }],
            )
            .unwrap();
        assert_eq!(
            svc.create_compute_pipeline(s1, sh, "missing_entry", &[bg]),
            Err(GpuError::ShaderInvalid)
        );
        let cp = svc
            .create_compute_pipeline(s1, sh, "cs_main", &[bg])
            .unwrap();
        let unclosed = encode_gpu_commands(&[
            GpuCommand::BeginComputePass,
            GpuCommand::SetComputePipeline(cp),
            GpuCommand::SetBindGroup {
                group: 0,
                bind_group: bg,
            },
            GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 },
        ]);
        assert_eq!(
            svc.submit_commands(s1, &unclosed),
            Err(GpuError::MalformedCommandStream)
        );
        let outside_pass =
            encode_gpu_commands(&[GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 }]);
        assert_eq!(
            svc.submit_commands(s1, &outside_pass),
            Err(GpuError::MalformedCommandStream)
        );
        let draw_in_compute = encode_gpu_commands(&[
            GpuCommand::BeginComputePass,
            GpuCommand::Draw {
                vertex_count: 3,
                first_vertex: 0,
            },
            GpuCommand::EndComputePass,
        ]);
        assert_eq!(
            svc.submit_commands(s1, &draw_in_compute),
            Err(GpuError::MalformedCommandStream)
        );

        // Limpieza total.
        svc.close_session(s1);
        svc.close_session(s2);
        assert_eq!(svc.total_vram_bytes(), 0);
        assert_eq!(svc.active_buffers(), 0);
        assert_eq!(svc.active_pipelines(), 0);
        assert_eq!(svc.active_shaders(), 0);
        let _ = GpuPipelineDesc {
            shader: sh,
            vertex_layout: GpuVertexLayout::Pos3Color3,
            depth_test: false,
            cull_back: false,
            alpha_blend: false,
            line_list: false,
        };
    }
}

#[cfg(all(
    feature = "gpu",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
mod sdk_glass {
    use wasos_protocol::{AbiEvent, AbiEventKind, GpuLimits, Rect, VerifiedOrigin};

    fn run(restrict: bool) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let target = root.join("target/sdk-test");
        assert!(
            std::process::Command::new(env!("CARGO"))
                .current_dir(&root)
                .args([
                    "build",
                    "--manifest-path",
                    "sdk/Cargo.toml",
                    "-p",
                    "wasos-template-gpu",
                    "--target",
                    "wasm32-unknown-unknown",
                    "--release",
                    "--locked",
                    "--offline",
                    "--target-dir"
                ])
                .arg(&target)
                .status()
                .unwrap()
                .success()
        );
        let wasm =
            std::fs::read(target.join("wasm32-unknown-unknown/release/wasos_template_gpu.wasm"))
                .unwrap();
        println!("Aurora: {} bytes", wasm.len());
        let host = wasos_app::boot().unwrap();
        let tab = host
            .open_tab(VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap())
            .unwrap();
        let session = host.tab_session(tab).unwrap();
        let surface = host
            .create_tab_surface(tab, Rect::new(0, 48, 320, 180).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let baseline = host.gpu_stats().unwrap();
        if restrict {
            host.grant_session_gpu_limits(
                session,
                GpuLimits {
                    max_pipelines_per_session: 1,
                    ..GpuLimits::default()
                },
            )
            .unwrap();
        }
        let app = host.spawn_abi_app(session, &wasm, 320, 180).unwrap();
        let mut last: Option<Vec<u8>> = None;
        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 80,
            b: 90,
            c: 0,
        };
        let moved = AbiEvent {
            kind: AbiEventKind::MouseMove,
            ..click
        };
        let frames: &[&[AbiEvent]] = &[&[], &[], &[click], &[moved]];
        for (i, events) in frames.iter().enumerate() {
            let frame = host
                .step_interactive_session_with_events(
                    session,
                    app,
                    surface,
                    80,
                    (i as u64 + 1) * 80,
                    events,
                )
                .unwrap();
            let image = if restrict {
                assert!(!frame.gpu_submitted && frame.presented.is_some());
                assert_eq!(host.gpu_stats().unwrap(), baseline);
                host.surface_framebuffer(session, surface).unwrap().unwrap()
            } else {
                assert!(frame.gpu_submitted && frame.presented.is_none());
                assert_eq!(host.gpu_stats().unwrap().active_pipelines, 2);
                host.render_gpu_offscreen(session, 320, 180).unwrap()
            };
            assert!(image.chunks_exact(4).any(|p| p[1] > 100));
            if let Some(prev) = last {
                assert_eq!(
                    image == prev,
                    i == 2,
                    "avance, pausa y movimiento de lente (frame {i})"
                );
            }
            last = Some(image);
        }
        host.close_tab(tab).unwrap();
        assert_eq!(host.gpu_stats().unwrap(), baseline);
    }

    #[test]
    fn sdk_glass_two_pass_render() {
        run(false);
    }
    #[test]
    fn sdk_glass_pipeline_quota_attack() {
        run(true);
    }
}
