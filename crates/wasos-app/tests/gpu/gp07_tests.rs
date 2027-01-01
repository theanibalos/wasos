use wasos_protocol::{
    GPU_DEFAULT_MAX_COMPUTE_DISPATCHES_PER_FRAME, GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM,
    GPU_MAX_BIND_GROUP_ENTRIES, GpuBindEntryKind, GpuBindGroupEntry, GpuBufferUsage, GpuCommand,
    GpuError, GpuExecutionBudget, GpuHandle, GpuLimits, GpuPipelineDesc, GpuTextureDesc,
    GpuTextureFormat, GpuVertexLayout, Rect, SessionId, VerifiedOrigin, encode_gpu_commands,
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
        -1.0, -1.0, 0.0, 0.0, 1.0, 1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, -1.0, 1.0,
        0.0, 0.0, 0.0,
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
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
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

        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8192) (local.get $u))
            (i32.store (i32.const 8196) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8192) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $rt (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 8192) (local.get $w))
            (i32.store (i32.const 8196) (local.get $h))
            (i32.store (i32.const 8200) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 3) (i32.const 8192) (i32.const 12))))
        (func $bg (param $ptr i32) (param $cnt i32) (result i32)
            (local $i i32) (local $src i32) (local $dst i32)
            (memory.fill (i32.const 8192) (i32.const 0) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))
            (i32.store (i32.const 8192) (local.get $cnt))
            (local.set $i (i32.const 0))
            (block $done
                (loop $lp
                    (br_if $done (i32.ge_u (local.get $i) (local.get $cnt)))
                    (local.set $src (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 12))))
                    (local.set $dst (i32.add (i32.const 8196) (i32.mul (local.get $i) (i32.const 20))))
                    (i32.store (local.get $dst) (i32.load (local.get $src)))
                    (i32.store (i32.add (local.get $dst) (i32.const 4)) (i32.load (i32.add (local.get $src) (i32.const 4))))
                    (i32.store (i32.add (local.get $dst) (i32.const 8)) (i32.load (i32.add (local.get $src) (i32.const 8))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br $lp)))
            (i32.wrap_i64 (call $gpu_create (i32.const 4) (i32.const 8192) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))))
        (func $sh (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (func $pl_bg (param $sh i32) (param $lay i32) (param $fl i32) (param $bgs i32) (param $cnt i32) (result i32)
            (i32.store (i32.const 8192) (local.get $sh))
            (i32.store (i32.const 8196) (local.get $lay))
            (i32.store (i32.const 8200) (local.get $fl))
            (i32.store (i32.const 8204) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 8208) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (i32.wrap_i64 (call $gpu_create (i32.const 8) (i32.const 8192) (i32.add (i32.const 16) (i32.mul (local.get $cnt) (i32.const 4))))))
        (func $pl_cs (param $sh i32) (param $ent_ptr i32) (param $ent_len i32) (param $bgs i32) (param $cnt i32) (result i32)
            (local $ent_off i32)
            (i32.store (i32.const 8192) (local.get $sh))
            (i32.store (i32.const 8196) (local.get $ent_len))
            (i32.store (i32.const 8200) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 8204) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (local.set $ent_off (i32.add (i32.const 8204) (i32.mul (local.get $cnt) (i32.const 4))))
            (memory.copy (local.get $ent_off) (local.get $ent_ptr) (local.get $ent_len))
            (i32.wrap_i64 (call $gpu_create (i32.const 9) (i32.const 8192)
                (i32.add (i32.add (i32.const 12) (i32.mul (local.get $cnt) (i32.const 4))) (local.get $ent_len)))))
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
            (call $emit_u8 (i32.const 7)) (call $emit_u32 (i32.const 0x01000006)) (call $emit_u32 (i32.const 0))
            (call $emit_u8 (i32.const 10))
            ;; 3) Main pass: muestrea rt_col en pantalla
            (call $emit_u8 (i32.const 1))
              (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 0.0)) (call $emit_f32 (f32.const 1.0))
            (call $emit_u8 (i32.const 2)) (call $emit_u32 (global.get $pl_scr))
            (call $emit_u8 (i32.const 12)) (call $emit_u32 (i32.const 0)) (call $emit_u32 (global.get $bg_rt))
            (call $emit_u8 (i32.const 3)) (call $emit_u32 (i32.const 0)) (call $emit_u32 (global.get $vb_uv))
            (call $emit_u8 (i32.const 5)) (call $emit_u32 (global.get $ib))
            (call $emit_u8 (i32.const 7)) (call $emit_u32 (i32.const 0x01000006)) (call $emit_u32 (i32.const 0))
            (i32.store8 (i32.const 4349) (i32.const 0x82))
            (i32.store16 (i32.const 4350) (i32.sub (global.get $cp) (i32.const 4352)))
            (if (i32.wrap_i64 (call $sub (i32.const 4349) (i32.sub (global.get $cp) (i32.const 4349)) (i32.const 0))) (then unreachable))))"#,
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
        wasos_protocol::decode_gpu_commands(&encode_gpu_commands(&many_dispatches), &heavy_limits)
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
    let outside_pass = encode_gpu_commands(&[GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 }]);
    assert_eq!(
        svc.submit_commands(s1, &outside_pass),
        Err(GpuError::MalformedCommandStream)
    );
    let draw_in_compute = encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::Draw {
            first_instance: 0,
            instance_count: 1,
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
