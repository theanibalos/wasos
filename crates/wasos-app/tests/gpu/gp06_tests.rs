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
            first_instance: 0,
            instance_count: 1,
            vertex_count: 6,
            first_vertex: 0,
        },
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: GpuHandle(21), // handle @ 54
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 6,
            first_vertex: 0,
        },
        GpuCommand::SetPipeline(GpuHandle(11)), // handle @ 68
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: GpuHandle(22), // handle @ 77
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 2,
            first_vertex: 0,
        },
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: GpuHandle(23), // handle @ 95
        },
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
            vertex_count: 2,
            first_vertex: 0,
        },
    ]);
    // Clear(17) + SetUniformBuffer(9) = 26 -> ub @ 1024+22=1046, etc.
    assert_eq!(cmds.len(), 111);

    wat::parse_str(format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{near_red}")
        (data (i32.const 144) "{far_blue}")
        (data (i32.const 288) "{front_edge}")
        (data (i32.const 336) "{back_edge}")
        (data (i32.const 384) "{white_u}")
        (data (i32.const 512) "{wgsl}")
        (data (i32.const 1021) "{cmds}")
        (func $ok (param i32) (if (local.get 0) (then unreachable)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 2048) (local.get $u))
            (i32.store (i32.const 2052) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 2048) (i32.const 8))))
        (func $pipe (param $sh i32) (param $lay i32) (param $fl i32) (result i32)
            (i32.store (i32.const 2048) (local.get $sh))
            (i32.store (i32.const 2052) (local.get $lay))
            (i32.store (i32.const 2056) (local.get $fl))
            (i32.wrap_i64 (call $gpu_create (i32.const 6) (i32.const 2048) (i32.const 12))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func (export "wasos_init") (param i32 i32)
            (local $sh i32)
            (local $p_tri i32)
            (local $p_ln i32)
            (local $v_red i32)
            (local $v_blu i32)
            (local $v_grn i32)
            (local $v_yel i32)
            (local $ub i32)
            (local.set $sh (i32.wrap_i64 (call $gpu_create (i32.const 5) (i32.const 512) (i32.const {wgsl_len}))))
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
            (call $ok (i32.wrap_i64 (call $submit (i32.const 1021) (i32.const 111) (i32.const 0))))))"#,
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
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (func (export "wasos_init") (param i32 i32)
            (local $h i32)
            (i32.store (i32.const 512) (i32.const 1))
            (i32.store (i32.const 516) (i32.const {bytes}))
            (local.set $h (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 512) (i32.const 8))))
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
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 512) (local.get $u))
            (i32.store (i32.const 516) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 512) (i32.const 8))))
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
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 512) (local.get $u))
            (i32.store (i32.const 516) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 512) (i32.const 8))))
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
