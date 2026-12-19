use wasos_protocol::AbiError;

const IMPORTS: &str = r#"
    (import "wasos_v0" "gpu_create_texture" (func $create (param i32 i32 i32) (result i32)))
    (import "wasos_v0" "gpu_write_texture" (func $write (param i32 i32 i32 i32) (result i32)))
    (import "wasos_v0" "gpu_create_texture_pipeline" (func $pipeline (param i32 i32 i32 i32 i32) (result i32)))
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
        (import "wasos_v0" "gpu_create_shader" (func $shader (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_buffer" (func $buffer (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_buffer" (func $upload (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_submit" (func $submit (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 16) "\4c\4c\4c\4c\54\ff")
        ;; SetPipeline, SetVertexBuffer, Draw. Los handles se rellenan en init.
        (data (i32.const 32) "\02\00\00\00\00\03\00\00\00\00\00\00\00\00\06\03\00\00\00\00\00\00\00")
        (data (i32.const 64) "{vertices}")
        (data (i32.const 256) "{}")
        (func $ok (param i32) (if (local.get 0) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (call $create (i32.const 2) (i32.const 2) (i32.const 2)))
            (i32.store (i32.const 4) (call $create (i32.const 1) (i32.const 1) (i32.const 2)))
            (i32.store (i32.const 8) (call $create (i32.const 1) (i32.const 1) (i32.const 2)))
            (i32.store (i32.const 33) (call $pipeline (call $shader (i32.const 256) (i32.const {}))
                (i32.const 1) (i32.const 0) (i32.const 0) (i32.const 3)))
            (i32.store (i32.const 42) (call $buffer (i32.const 1) (i32.const 72)))
            (call $ok (call $upload (i32.load (i32.const 42)) (i32.const 0) (i32.const 64) (i32.const 72))))
        (func (export "wasos_frame") (param i32)
            (call $ok (call $write (i32.load (i32.const 0)) (i32.const 2) (i32.const 16) (i32.const 4)))
            (call $ok (call $write (i32.load (i32.const 4)) (i32.const 1) (i32.const 20) (i32.const 1)))
            (call $ok (call $write (i32.load (i32.const 8)) (i32.const 1) (i32.const 21) (i32.const 1)))
            (call $ok (call $submit (i32.const 32) (i32.const 23)))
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
        (func (export "wasos_init") (param i32 i32))
        (func $expect (param i32 i32)
            (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_frame") (param i32) (local $t i32)
            (local.set $t (call $create (i32.const 1) (i32.const 1) (i32.const 1)))
            (call $expect (call $create (i32.const 4096) (i32.const 4096) (i32.const 1)) (i32.const -4))
            (call $expect (call $create (i32.const 1) (i32.const 1) (i32.const 257)) (i32.const -1))
            (call $expect (call $write (local.get $t) (i32.const 4) (i32.const 65533) (i32.const 4)) (i32.const -2))
            (call $expect (call $write (local.get $t) (i32.const 4) (i32.const -1) (i32.const 4)) (i32.const -2))
            (call $expect (call $write (local.get $t) (i32.const 4) (i32.const 0) (i32.const -1)) (i32.const -2))
            (call $expect (call $write (i32.const 0) (i32.const 4) (i32.const 0) (i32.const 4)) (i32.const -1))
            ;; El primer handle del servicio pertenece a la víctima.
            (call $expect (call $write (i32.const 1) (i32.const 2) (i32.const 0) (i32.const 4)) (i32.const -5))
            (call $expect (call $pipeline (i32.const 1) (i32.const 1) (i32.const 0) (i32.const 65525) (i32.const 3)) (i32.const -2))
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
        r#"(module (import "wasos_v0" "gpu_create_texture" (func (param i32) (result i32))))"#,
    )
    .unwrap();
    assert_eq!(
        host.spawn_abi_app(attacker.id(), &bad, 2, 2),
        Err(AbiError::ForbiddenImport)
    );
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
}
