#[test]
fn video_material_on_moving_mesh() {
    const WGSL_MESH: &str = r#"
struct Uniforms { mvp: mat4x4<f32> }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(3) var smp: sampler;
struct VsOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) n: vec3f, @location(2) uv: vec2f) -> VsOut {
    var out: VsOut;
    out.pos = u.mvp * vec4f(p + n * 0.0, 1.0);
    out.uv = uv;
    return out;
}
@fragment fn fs_main(in: VsOut) -> @location(0) vec4f {
    return textureSample(tex, smp, in.uv);
}
"#;
    // Dos triángulos frontales CCW (normal +Z) con layout Pos3Normal3Uv2 (8 floats = 32 bytes/vértice).
    let quad: &[[f32; 8]] = &[
        [-0.8, 0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [-0.8, -0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0],
        [0.8, -0.8, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        [-0.8, 0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [0.8, -0.8, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        [0.8, 0.8, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0],
    ];
    let verts: String = quad
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .map(|b| format!("\\{b:02x}"))
        .collect();
    let ident: String = [
        1.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .map(|b| format!("\\{b:02x}"))
    .collect();
    // Rotación 180° en eje Y: voltea la cara trasera hacia la cámara -> debe quedar oculta por cull_back=1.
    let rot_y_180: String = [
        -1.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .map(|b| format!("\\{b:02x}"))
    .collect();
    let wgsl = WGSL_MESH.replace('\n', " ");
    let wasm = wat::parse_str(format!(
        r#"(module
        (import "wasos_v0" "gpu_create_texture" (func $create (param i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_texture" (func $write (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_texture_pipeline" (func $pipeline (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_buffer" (func $buffer (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_buffer" (func $upload (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        ;; 2x2 RGBA: rojo brillante en los 4 píxeles
        (data (i32.const 16) "\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff")
        ;; SetPipeline(2: 5B) + SetVertexBuffer(3: 9B) + SetUniformBuffer(4: 9B) + Draw(6: 9B) = 32B
        (data (i32.const 4096) "\82\20\00\02\00\00\00\00\03\00\00\00\00\00\00\00\00\04\00\00\00\00\00\00\00\00\06\06\00\00\01\00\00\00\00")
        (data (i32.const 96) "{verts}")
        (data (i32.const 320) "{ident}")
        (data (i32.const 384) "{rot_y_180}")
        (data (i32.const 512) "{wgsl}")
        (func $ok (param i32) (if (local.get 0) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (call $create (i32.const 2) (i32.const 2) (i32.const 1)))
            (call $ok (call $write (i32.load (i32.const 0)) (i32.const 8) (i32.const 16) (i32.const 16)))
            ;; layout = 4 (Pos3Normal3Uv2), flags = 3 (depth_test | cull_back), planes_ptr = 0, planes_len = 1
            (i32.store (i32.const 4100) (call $pipeline (call $shader (i32.const 512) (i32.const {}))
                (i32.const 4) (i32.const 3) (i32.const 0) (i32.const 1)))
            (i32.store (i32.const 4109) (call $buffer (i32.const 1) (i32.const 192)))
            (call $ok (call $upload (i32.load (i32.const 4109)) (i32.const 0) (i32.const 96) (i32.const 192)))
            (i32.store (i32.const 4118) (call $buffer (i32.const 2) (i32.const 64))))
        (func (export "wasos_frame") (param i32)
            (call $ok (call $upload (i32.load (i32.const 4118)) (i32.const 0)
                (select (i32.const 320) (i32.const 384) (i32.lt_s (local.get 0) (i32.const 20))) (i32.const 64)))
            (call $ok (call $submit (i32.const 4096) (i32.const 35)))))"#,
        wgsl.len()
    ))
    .unwrap();

    let host = wasos_app::boot().unwrap();
    let s = host.open_session().unwrap();
    let app = host.spawn_abi_app(s.id(), &wasm, 8, 8).unwrap();

    // Frente visible: el centro muestra el color de la textura de vídeo.
    assert!(
        host.step_abi_app(s.id(), app, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );
    let front = host.render_gpu_offscreen(s.id(), 8, 8).unwrap();
    let center = (4 * 8 + 4) * 4;
    assert!(
        front[center] > 200 && front[center + 1] < 40,
        "{:?}",
        &front[center..center + 4]
    );

    // Tras girar 180° en Y, la cara con el material queda oculta por cull_back / oclusión.
    assert!(
        host.step_abi_app(s.id(), app, 32, 48, vec![])
            .unwrap()
            .gpu_submitted
    );
    let back = host.render_gpu_offscreen(s.id(), 8, 8).unwrap();
    assert!(
        back[center] < 40 && back[center + 1] < 40 && back[center + 2] < 40,
        "{:?}",
        &back[center..center + 4]
    );

    // No se duplica ningún flujo de audio.
    assert!(host.audio_stats().unwrap().active_streams <= 1);
    host.destroy_abi_app(s.id(), app).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn video_material_stale_frame() {
    let host = wasos_app::boot().unwrap();
    let s_a = host.open_session().unwrap();
    let s_b = host.open_session().unwrap();

    let app_a_wasm = wat::parse_str(
        r#"(module
        (import "wasos_v0" "gpu_create_texture" (func $create (param i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_texture" (func $write (param i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 16) "\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff\ff\00\00\ff")
        (func (export "wasos_init") (param i32 i32)
            (drop (call $create (i32.const 2) (i32.const 2) (i32.const 1))))
        (func (export "wasos_frame") (param i32)
            (drop (call $write (i32.const 1) (i32.const 8) (i32.const 16) (i32.const 16)))))"#,
    )
    .unwrap();
    let app_b_wasm = wat::parse_str(
        r#"(module
        (import "wasos_v0" "gpu_write_texture" (func $write (param i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param i32)
            ;; El handle 1 de A ya no existe tras cerrar A -> InvalidHandle (-1).
            (call $expect (call $write (i32.const 1) (i32.const 8) (i32.const 0) (i32.const 16)) (i32.const -1))))"#,
    )
    .unwrap();

    let a = host.spawn_abi_app(s_a.id(), &app_a_wasm, 4, 4).unwrap();
    assert!(host.gpu_stats().unwrap().total_vram_bytes > 0);
    // Cerrar A invalida inmediatamente su material y libera VRAM.
    host.destroy_abi_app(s_a.id(), a).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

    // B no puede reutilizar el frame/handle anterior de A.
    let b = host.spawn_abi_app(s_b.id(), &app_b_wasm, 4, 4).unwrap();
    assert!(
        !host
            .step_abi_app(s_b.id(), b, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );
    host.destroy_abi_app(s_b.id(), b).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}
