use wasos_protocol::AbiError;

const IMPORTS: &str = r#"
    (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
    (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
"#;

const GPU_HELPERS: &str = r#"
    (func $create (param $w i32) (param $h i32) (param $fmt i32) (result i32)
        (i32.store (i32.const 8192) (local.get $w))
        (i32.store (i32.const 8196) (local.get $h))
        (i32.store (i32.const 8200) (local.get $fmt))
        (i32.wrap_i64 (call $gpu_create (i32.const 2) (i32.const 8192) (i32.const 12))))
    (func $write (param $h i32) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
        (i32.store (i32.const 8192) (local.get $bpr))
        (call $gpu_write (i64.extend_i32_s (local.get $h)) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 8192) (i32.const 4)))
    (func $pipeline (param $sh i32) (param $lay i32) (param $fl i32) (param $p_ptr i32) (param $cnt i32) (result i32)
        (i32.store (i32.const 8192) (local.get $sh))
        (i32.store (i32.const 8196) (local.get $lay))
        (i32.store (i32.const 8200) (local.get $fl))
        (i32.store (i32.const 8204) (local.get $cnt))
        (memory.copy (i32.const 8208) (local.get $p_ptr) (i32.mul (local.get $cnt) (i32.const 4)))
        (i32.wrap_i64 (call $gpu_create (i32.const 7) (i32.const 8192) (i32.add (i32.const 16) (i32.mul (local.get $cnt) (i32.const 4))))))
"#;

const GPU_EXTRA_HELPERS: &str = r#"
    (func $shader (param $ptr i32) (param $len i32) (result i32)
        (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
    (func $buffer (param $usage i32) (param $size i32) (result i32)
        (i32.store (i32.const 8192) (local.get $usage))
        (i32.store (i32.const 8196) (local.get $size))
        (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8192) (i32.const 8))))
    (func $upload (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
        (call $gpu_write (i64.extend_i32_s (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
    (func $submit (param $ptr i32) (param $len i32) (result i32)
        (i32.wrap_i64 (call $gpu_submit (local.get $ptr) (local.get $len) (i32.const 0))))
"#;

const WGSL: &str = r#"
@group(0) @binding(0) var y: texture_2d<f32>;
@group(0) @binding(1) var u: texture_2d<f32>;
@group(0) @binding(2) var v: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;
@vertex fn vs_main(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return vec4f(p, 1.);
}
@fragment fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let uv = p.xy / vec2f(2.);
    let l = textureSample(y,smp,uv).r;
    let cb = textureSample(u,smp,uv).r - 0.5;
    let cr = textureSample(v,smp,uv).r - 0.5;
    return vec4f(l+1.402*cr, l-0.344136*cb-0.714136*cr, l+1.772*cb, 1.);
}
"#;

fn video() -> Vec<u8> {
    let vertices: String = [[-1., -1.], [3., -1.], [-1., 3.]]
        .into_iter()
        .flat_map(|[x, y]| [x, y, 0.0_f32, 0., 0., 0.])
        .flat_map(f32::to_le_bytes)
        .map(|b| format!("\\{b:02x}"))
        .collect();
    wat::parse_str(format!(r#"(module {IMPORTS}
        (import "wasos_v1" "gpu_submit" (func $gpu_submit (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        {GPU_HELPERS}
        {GPU_EXTRA_HELPERS}
        (data (i32.const 16) "\4c\4c\4c\4c\54\ff")
        ;; SetPipeline, SetVertexBuffer, Draw. Los handles se rellenan en init.
        (data (i32.const 4096) "\82\17\00\02\00\00\00\00\03\00\00\00\00\00\00\00\00\06\03\00\00\01\00\00\00\00")
        (data (i32.const 64) "{vertices}")
        (data (i32.const 256) "{}")
        (func $ok (param i32) (if (local.get 0) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (call $create (i32.const 2) (i32.const 2) (i32.const 2)))
            (i32.store (i32.const 4) (call $create (i32.const 1) (i32.const 1) (i32.const 2)))
            (i32.store (i32.const 8) (call $create (i32.const 1) (i32.const 1) (i32.const 2)))
            (i32.store (i32.const 4100) (call $pipeline (call $shader (i32.const 256) (i32.const {}))
                (i32.const 1) (i32.const 0) (i32.const 0) (i32.const 3)))
            (i32.store (i32.const 4109) (call $buffer (i32.const 1) (i32.const 72)))
            (call $ok (call $upload (i32.load (i32.const 4109)) (i32.const 0) (i32.const 64) (i32.const 72))))
        (func (export "wasos_frame") (param i32)
            (call $ok (call $write (i32.load (i32.const 0)) (i32.const 2) (i32.const 16) (i32.const 4)))
            (call $ok (call $write (i32.load (i32.const 4)) (i32.const 1) (i32.const 20) (i32.const 1)))
            (call $ok (call $write (i32.load (i32.const 8)) (i32.const 1) (i32.const 21) (i32.const 1)))
            (call $ok (call $submit (i32.const 4096) (i32.const 26)))
            ;; Segundo fotograma verde.
            (i32.store (i32.const 16) (i32.const 0x96969696))
            (i32.store16 (i32.const 20) (i32.const 0x152c))))"#,
        WGSL.replace('\n'," "), WGSL.len())).unwrap()
}

#[test]
fn gpu_wasm_video_texture_frame() {
    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();
    let s = session.id();
    let app = host.spawn_abi_app(s, &video(), 2, 2).unwrap();
    for (time, channel) in [(16, 0), (32, 1)] {
        assert!(
            host.step_abi_app(s, app, 16, time, vec![])
                .unwrap()
                .gpu_submitted
        );
        let pixels = host.render_gpu_offscreen(s, 2, 2).unwrap();
        assert_eq!(pixels.len(), 16);
        for px in pixels.chunks_exact(4) {
            assert!(
                px[channel] >= 253 && px[1 - channel] <= 2 && px[2] <= 2 && px[3] == 255,
                "{px:?}"
            );
        }
        let stats = host.gpu_stats().unwrap();
        assert_eq!(stats.total_vram_bytes, 72 + 6);
        assert_eq!(stats.active_pipelines, 1);
    }
    host.destroy_abi_app(s, app).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.gpu_stats().unwrap().active_pipelines, 0);
}

#[test]
fn gpu_wasm_texture_oob_attack() {
    let host = wasos_app::boot().unwrap();
    let owner = host.open_session().unwrap();
    let attacker = host.open_session().unwrap();
    let victim = host.spawn_abi_app(owner.id(), &video(), 2, 2).unwrap();
    assert!(
        host.step_abi_app(owner.id(), victim, 16, 0, vec![])
            .unwrap()
            .gpu_submitted
    );
    let before = host.render_gpu_offscreen(owner.id(), 2, 2).unwrap();
    assert!(before[0] >= 253);
    let attack = wat::parse_str(format!(r#"(module {IMPORTS}
        (memory (export "memory") 1 1)
        {GPU_HELPERS}
        (func (export "wasos_init") (param i32 i32))
        (func $expect (param i32 i32)
            (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_frame") (param i32) (local $t i32)
            (local.set $t (call $create (i32.const 1) (i32.const 1) (i32.const 1)))
            (call $expect (call $create (i32.const 4096) (i32.const 4096) (i32.const 1)) (i32.const -4))
            (call $expect (call $create (i32.const 1) (i32.const 1) (i32.const 257)) (i32.const -1))
            (call $expect (call $write (local.get $t) (i32.const 4) (i32.const 65533) (i32.const 4)) (i32.const -10))
            (call $expect (call $write (local.get $t) (i32.const 4) (i32.const -1) (i32.const 4)) (i32.const -10))
            (call $expect (call $write (local.get $t) (i32.const 4) (i32.const 0) (i32.const -1)) (i32.const -1))
            (call $expect (call $write (i32.const 0) (i32.const 4) (i32.const 0) (i32.const 4)) (i32.const -1))
            ;; El primer handle del servicio pertenece a la víctima (no está en v1_handles del atacante -> InvalidArg -1).
            (call $expect (call $write (i32.const 1) (i32.const 2) (i32.const 0) (i32.const 4)) (i32.const -1))
            ;; Descriptor OOB en gpu_create(TexturePipeline) -> MemoryFault (-10).
            (call $expect (i32.wrap_i64 (call $gpu_create (i32.const 7) (i32.const 65525) (i32.const 28))) (i32.const -10))
            (call $expect (call $pipeline (i32.const 1) (i32.const 1) (i32.const 0) (i32.const 0) (i32.const 2)) (i32.const -1))
            (call $expect (call $write (local.get $t) (i32.const 4) (i32.const 65532) (i32.const 4)) (i32.const 0))))"#)).unwrap();
    let app = host.spawn_abi_app(attacker.id(), &attack, 2, 2).unwrap();
    assert!(
        !host
            .step_abi_app(attacker.id(), app, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );
    assert_eq!(host.render_gpu_offscreen(owner.id(), 2, 2).unwrap(), before);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 82);
    host.destroy_abi_app(attacker.id(), app).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 78);
    assert!(
        host.step_abi_app(owner.id(), victim, 16, 32, vec![])
            .unwrap()
            .gpu_submitted
    );
    host.destroy_abi_app(owner.id(), victim).unwrap();
    let trap = wat::parse_str(format!(
        r#"(module {IMPORTS}
        (memory (export "memory") 1)
        {GPU_HELPERS}
        (func (export "wasos_init") (param i32 i32)
            (drop (call $create (i32.const 2) (i32.const 2) (i32.const 1)))
            unreachable)
        (func (export "wasos_frame") (param i32)))"#
    ))
    .unwrap();
    assert_eq!(
        host.spawn_abi_app(attacker.id(), &trap, 2, 2),
        Err(AbiError::ExecutionFailed)
    );
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    let bad = wat::parse_str(
        r#"(module (import "wasos_v1" "gpu_create" (func (param i32) (result i32))))"#,
    )
    .unwrap();
    assert_eq!(
        host.spawn_abi_app(attacker.id(), &bad, 2, 2),
        Err(AbiError::ForbiddenImport)
    );
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn gpu_uv_transform_video() {
    const WGSL_UV: &str = r#"
struct Uniforms { mvp: mat4x4<f32> }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(3) var smp: sampler;
struct VsOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@location(0) p: vec3f, @location(1) uv: vec2f) -> VsOut {
    var out: VsOut;
    out.pos = u.mvp * vec4f(p, 1.0);
    out.uv = uv;
    return out;
}
@fragment fn fs_main(in: VsOut) -> @location(0) vec4f {
    return textureSample(tex, smp, in.uv);
}
"#;
    let quad: &[[f32; 5]] = &[
        [-1.0, 1.0, 0.0, 0.0, 0.0],
        [-1.0, -1.0, 0.0, 0.0, 1.0],
        [1.0, -1.0, 0.0, 1.0, 1.0],
        [-1.0, 1.0, 0.0, 0.0, 0.0],
        [1.0, -1.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0, 1.0, 0.0],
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
    let rot180: String = [
        -1.0_f32, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .map(|b| format!("\\{b:02x}"))
    .collect();
    let wgsl = WGSL_UV.replace('\n', " ");
    let wasm = wat::parse_str(format!(
        r#"(module {IMPORTS}
        (import "wasos_v1" "gpu_submit" (func $gpu_submit (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        {GPU_HELPERS}
        {GPU_EXTRA_HELPERS}
        ;; 2x2 RGBA cuadrantes: TL=rojo, TR=verde, BL=azul, BR=blanco
        (data (i32.const 16) "\ff\00\00\ff\00\ff\00\ff\00\00\ff\ff\ff\ff\ff\ff")
        ;; Comandos: SetPipeline(0x02), SetVertexBuffer(0x03), SetUniformBuffer(0x04), Draw(0x06)
        (data (i32.const 4096) "\82\20\00\02\00\00\00\00\03\00\00\00\00\00\00\00\00\04\00\00\00\00\00\00\00\00\06\06\00\00\01\00\00\00\00")
        (data (i32.const 64) "{verts}")
        (data (i32.const 192) "{ident}")
        (data (i32.const 256) "{rot180}")
        (data (i32.const 512) "{wgsl}")
        (func $ok (param i32) (if (local.get 0) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (call $create (i32.const 2) (i32.const 2) (i32.const 1)))
            (call $ok (call $write (i32.load (i32.const 0)) (i32.const 8) (i32.const 16) (i32.const 16)))
            ;; layout = 3 (Pos3Uv2), 1 plano RGBA
            (i32.store (i32.const 4100) (call $pipeline (call $shader (i32.const 512) (i32.const {}))
                (i32.const 3) (i32.const 0) (i32.const 0) (i32.const 1)))
            (i32.store (i32.const 4109) (call $buffer (i32.const 1) (i32.const 120)))
            (call $ok (call $upload (i32.load (i32.const 4109)) (i32.const 0) (i32.const 64) (i32.const 120)))
            (i32.store (i32.const 4118) (call $buffer (i32.const 2) (i32.const 64))))
        (func (export "wasos_frame") (param i32)
            (call $ok (call $upload (i32.load (i32.const 4118)) (i32.const 0)
                (select (i32.const 192) (i32.const 256) (i32.lt_s (local.get 0) (i32.const 20))) (i32.const 64)))
            (call $ok (call $submit (i32.const 4096) (i32.const 35)))))"#,
        wgsl.len()
    ))
    .unwrap();

    let host = wasos_app::boot().unwrap();
    let s = host.open_session().unwrap();
    let app = host.spawn_abi_app(s.id(), &wasm, 4, 4).unwrap();

    // Frame 1: identidad (dt=16 < 20)
    assert!(
        host.step_abi_app(s.id(), app, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );
    let px1 = host.render_gpu_offscreen(s.id(), 4, 4).unwrap();
    let at = |buf: &[u8], x: usize, y: usize| {
        let i = (y * 4 + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    };
    let tl1 = at(&px1, 0, 0);
    let tr1 = at(&px1, 3, 0);
    let bl1 = at(&px1, 0, 3);
    assert!(tl1[0] > 180 && tl1[1] < 80 && tl1[2] < 80, "TL1={tl1:?}");
    assert!(tr1[1] > 180 && tr1[0] < 80 && tr1[2] < 80, "TR1={tr1:?}");
    assert!(bl1[2] > 180 && bl1[0] < 80 && bl1[1] < 80, "BL1={bl1:?}");

    // Frame 2: rotación 180° (dt=32 >= 20)
    assert!(
        host.step_abi_app(s.id(), app, 32, 48, vec![])
            .unwrap()
            .gpu_submitted
    );
    let px2 = host.render_gpu_offscreen(s.id(), 4, 4).unwrap();
    let br2 = at(&px2, 3, 3);
    let bl2 = at(&px2, 0, 3);
    let tr2 = at(&px2, 3, 0);
    assert!(br2[0] > 180 && br2[1] < 80 && br2[2] < 80, "BR2={br2:?}");
    assert!(bl2[1] > 180 && bl2[0] < 80 && bl2[2] < 80, "BL2={bl2:?}");
    assert!(tr2[2] > 180 && tr2[0] < 80 && tr2[1] < 80, "TR2={tr2:?}");

    host.destroy_abi_app(s.id(), app).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}

#[test]
fn gpu_uv_binding_attack() {
    const WGSL_MIN: &str = r#"
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(3) var smp: sampler;
@vertex fn vs_main(@location(0) p: vec3f, @location(1) uv: vec2f) -> @builtin(position) vec4f {
    return vec4f(p + vec3f(uv, 0.0), 1.0);
}
@fragment fn fs_main() -> @location(0) vec4f { return vec4f(1.0); }
"#;
    let wgsl = WGSL_MIN.replace('\n', " ");
    // 1) Stride insuficiente: Pos3Uv2 requiere 20 bytes/vértice (3 vértices = 60 bytes), pero buffer solo tiene 48 bytes.
    let stride_wasm = wat::parse_str(format!(
        r#"(module {IMPORTS}
        (import "wasos_v1" "gpu_submit" (func $gpu_submit (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        {GPU_HELPERS}
        {GPU_EXTRA_HELPERS}
        (data (i32.const 4096) "\82\17\00\02\00\00\00\00\03\00\00\00\00\00\00\00\00\06\03\00\00\01\00\00\00\00")
        (data (i32.const 256) "{wgsl}")
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (call $create (i32.const 2) (i32.const 2) (i32.const 1)))
            (i32.store (i32.const 4100) (call $pipeline (call $shader (i32.const 256) (i32.const {}))
                (i32.const 3) (i32.const 0) (i32.const 0) (i32.const 1)))
            (i32.store (i32.const 4109) (call $buffer (i32.const 1) (i32.const 48))))
        (func (export "wasos_frame") (param i32)
            ;; Rechazado antes de enviar comandos (InvalidArg -> -1).
            (call $expect (call $submit (i32.const 4096) (i32.const 26)) (i32.const -1))))"#,
        wgsl.len()
    ))
    .unwrap();

    // 2) Plano ajeno: atacante en otra sesión intenta enlazar el handle 1 de la víctima.
    let cross_wasm = wat::parse_str(format!(
        r#"(module {IMPORTS}
        (memory (export "memory") 1)
        {GPU_HELPERS}
        (func $shader (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (data (i32.const 0) "\01\00\00\00")
        (data (i32.const 256) "{wgsl}")
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param i32)
            (call $expect (call $pipeline (call $shader (i32.const 256) (i32.const {}))
                (i32.const 3) (i32.const 0) (i32.const 0) (i32.const 1)) (i32.const -2))))"#,
        wgsl.len()
    ))
    .unwrap();

    let host = wasos_app::boot().unwrap();
    let owner = host.open_session().unwrap();
    let attacker = host.open_session().unwrap();

    let v_app = host.spawn_abi_app(owner.id(), &stride_wasm, 4, 4).unwrap();
    assert!(
        !host
            .step_abi_app(owner.id(), v_app, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );

    let a_app = host
        .spawn_abi_app(attacker.id(), &cross_wasm, 4, 4)
        .unwrap();
    assert!(
        !host
            .step_abi_app(attacker.id(), a_app, 16, 16, vec![])
            .unwrap()
            .gpu_submitted
    );

    host.destroy_abi_app(attacker.id(), a_app).unwrap();
    host.destroy_abi_app(owner.id(), v_app).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}
