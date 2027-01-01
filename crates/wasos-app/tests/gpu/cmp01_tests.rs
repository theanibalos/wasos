use wasos_gpu::ProcessGpuService;
use wasos_protocol::{
    GPU_COMPUTE_MAX_DISPATCHES_PER_FRAME, GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM,
    GPU_MAX_READBACK_BYTES, GpuBindEntryKind, GpuBindGroupEntry, GpuBridge, GpuBufferUsage,
    GpuCommand, GpuError, GpuExecutionBudget, GpuLimits, Rect, SessionId, VerifiedOrigin,
    encode_gpu_commands,
};

const WGSL_COMPUTE_MUL_ADD: &str = r#"
@group(0) @binding(0) var<storage, read> in_vals: array<u32>;
@group(0) @binding(1) var<storage, read_write> out_vals: array<u32>;
@compute @workgroup_size(1)
fn cs_main(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    out_vals[i] = in_vals[i] * 3u + 7u;
}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

fn enc_u32s(vals: &[u32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[test]
fn cmp01_wgsl_compute_pipeline_and_readback() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("cmp01-ok").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let applied = host.enable_session_compute_gpu_profile(s).unwrap();
    assert_eq!(applied, GpuLimits::compute_profile());
    assert_eq!(
        applied.max_compute_dispatches_per_frame,
        GPU_COMPUTE_MAX_DISPATCHES_PER_FRAME
    );

    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let input_bytes = enc_u32s(&[1, 2, 3, 4]);
    let entry_bytes = b"cs_main";
    let shader_bytes = WGSL_COMPUTE_MUL_ADD.as_bytes();
    let mut off = 0usize;
    let mut alloc = |bytes: &[u8]| -> (usize, usize) {
        let start = off;
        off += bytes.len();
        (start, bytes.len())
    };
    let (in_p, in_l) = alloc(&input_bytes);
    let (ent_p, ent_l) = alloc(entry_bytes);
    let (sh_p, sh_l) = alloc(shader_bytes);

    // Scratch area for bind group entries, command buffer, and readback output.
    let bg_entries_p = 4096usize;
    let bg_arr_p = 4160usize;
    let cmd_p = 4224usize;
    let out_p = 4480usize;

    let wat = format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const {in_p}) "{in_esc}")
        (data (i32.const {ent_p}) "{ent_esc}")
        (data (i32.const {sh_p}) "{sh_esc}")
        (global $next_req (mut i64) (i64.const 1))
        ;; 8192: SQ (64B), 8320: CQ (32B), 8448: desc
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8448) (local.get $u))
            (i32.store (i32.const 8452) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $rbuf (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i32)
            (local $req i64) (local $rc i32) (local $spins i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 50))
            (i64.store (i32.const 8208) (i64.extend_i32_u (local.get $h)))
            (i64.store (i32.const 8216) (i64.extend_i32_u (local.get $off)))
            (i32.store (i32.const 8248) (local.get $out_ptr))
            (i32.store (i32.const 8252) (local.get $out_cap))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (block $got
                (loop $wait
                    (local.set $rc (call $io_poll (i32.const 8320) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
                    (br_if $got (i32.gt_s (local.get $rc) (i32.const 0)))
                    (local.set $spins (i32.add (local.get $spins) (i32.const 1)))
                    (if (i32.ge_u (local.get $spins) (i32.const 100000)) (then (return (i32.const -5))))
                    (br $wait)))
            (i32.load (i32.const 8328)))
        (func $bg (param $ptr i32) (param $cnt i32) (result i32)
            (local $i i32) (local $src i32) (local $dst i32)
            (memory.fill (i32.const 8448) (i32.const 0) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))
            (i32.store (i32.const 8448) (local.get $cnt))
            (local.set $i (i32.const 0))
            (block $done
                (loop $lp
                    (br_if $done (i32.ge_u (local.get $i) (local.get $cnt)))
                    (local.set $src (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 12))))
                    (local.set $dst (i32.add (i32.const 8452) (i32.mul (local.get $i) (i32.const 20))))
                    (i32.store (local.get $dst) (i32.load (local.get $src)))
                    (i32.store (i32.add (local.get $dst) (i32.const 4)) (i32.load (i32.add (local.get $src) (i32.const 4))))
                    (i32.store (i32.add (local.get $dst) (i32.const 8)) (i32.load (i32.add (local.get $src) (i32.const 8))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br $lp)))
            (i32.wrap_i64 (call $gpu_create (i32.const 4) (i32.const 8448) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))))
        (func $sh (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (func $pl_cs (param $sh i32) (param $ent_ptr i32) (param $ent_len i32) (param $bgs i32) (param $cnt i32) (result i32)
            (local $ent_off i32)
            (i32.store (i32.const 8448) (local.get $sh))
            (i32.store (i32.const 8452) (local.get $ent_len))
            (i32.store (i32.const 8456) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 8460) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (local.set $ent_off (i32.add (i32.const 8460) (i32.mul (local.get $cnt) (i32.const 4))))
            (memory.copy (local.get $ent_off) (local.get $ent_ptr) (local.get $ent_len))
            (i32.wrap_i64 (call $gpu_create (i32.const 9) (i32.const 8448)
                (i32.add (i32.add (i32.const 12) (i32.mul (local.get $cnt) (i32.const 4))) (local.get $ent_len)))))
        (func (export "wasos_init") (param i32 i32)
            (local $in_b i32) (local $out_b i32) (local $sh_h i32) (local $bg_h i32) (local $cp i32)
            ;; Storage = 4, 16 bytes each
            (local.set $in_b (call $buf (i32.const 4) (i32.const 16)))
            (if (i32.le_s (local.get $in_b) (i32.const 0)) (then unreachable))
            (local.set $out_b (call $buf (i32.const 4) (i32.const 16)))
            (if (i32.le_s (local.get $out_b) (i32.const 0)) (then unreachable))
            (if (call $wbuf (local.get $in_b) (i32.const 0) (i32.const {in_p}) (i32.const {in_l})) (then unreachable))

            ;; GpuBindGroupEntry: binding(u32), kind(u32), handle(u32)
            ;; entry 0: binding=0, StorageBufferReadOnly=2, handle=in_b
            (i32.store (i32.const {bg_entries_p}) (i32.const 0))
            (i32.store (i32.const {bg_e0_k}) (i32.const 2))
            (i32.store (i32.const {bg_e0_h}) (local.get $in_b))
            ;; entry 1: binding=1, StorageBufferReadWrite=3, handle=out_b
            (i32.store (i32.const {bg_e1_b}) (i32.const 1))
            (i32.store (i32.const {bg_e1_k}) (i32.const 3))
            (i32.store (i32.const {bg_e1_h}) (local.get $out_b))

            (local.set $bg_h (call $bg (i32.const {bg_entries_p}) (i32.const 2)))
            (if (i32.le_s (local.get $bg_h) (i32.const 0)) (then unreachable))

            (local.set $sh_h (call $sh (i32.const {sh_p}) (i32.const {sh_l})))
            (if (i32.le_s (local.get $sh_h) (i32.const 0)) (then unreachable))

            (i32.store (i32.const {bg_arr_p}) (local.get $bg_h))
            (local.set $cp (call $pl_cs (local.get $sh_h) (i32.const {ent_p}) (i32.const {ent_l}) (i32.const {bg_arr_p}) (i32.const 1)))
            (if (i32.le_s (local.get $cp) (i32.const 0)) (then unreachable))

            ;; Command stream 0x82: body length = 29 bytes
            ;; [0]=0x82, [1..3]=29 (le16)
            ;; BeginComputePass (13) = 1B
            ;; SetComputePipeline (14, cp) = 5B
            ;; SetBindGroup (12, 0, bg_h) = 9B
            ;; DispatchWorkgroups (15, 4, 1, 1) = 13B
            ;; EndComputePass (16) = 1B
            ;; Total body = 1 + 5 + 9 + 13 + 1 = 29
            (i32.store8 (i32.const {cmd_p}) (i32.const 0x82))
            (i32.store16 (i32.const {c_len}) (i32.const 29))
            (i32.store8 (i32.const {c_b0}) (i32.const 13))
            (i32.store8 (i32.const {c_b1}) (i32.const 14))
            (i32.store (i32.const {c_cp}) (local.get $cp))
            (i32.store8 (i32.const {c_b6}) (i32.const 12))
            (i32.store (i32.const {c_g}) (i32.const 0))
            (i32.store (i32.const {c_bg}) (local.get $bg_h))
            (i32.store8 (i32.const {c_b15}) (i32.const 15))
            (i32.store (i32.const {c_x}) (i32.const 4))
            (i32.store (i32.const {c_y}) (i32.const 1))
            (i32.store (i32.const {c_z}) (i32.const 1))
            (i32.store8 (i32.const {c_b28}) (i32.const 16))

            (if (i32.wrap_i64 (call $sub (i32.const {cmd_p}) (i32.const 32) (i32.const 0))) (then unreachable))
            (if (call $rbuf (local.get $out_b) (i32.const 0) (i32.const {out_p}) (i32.const 16)) (then unreachable))

            ;; Verify [1,2,3,4] * 3 + 7 == [10,13,16,19]
            (if (i32.ne (i32.load (i32.const {out_0})) (i32.const 10)) (then unreachable))
            (if (i32.ne (i32.load (i32.const {out_1})) (i32.const 13)) (then unreachable))
            (if (i32.ne (i32.load (i32.const {out_2})) (i32.const 16)) (then unreachable))
            (if (i32.ne (i32.load (i32.const {out_3})) (i32.const 19)) (then unreachable))
        )
        (func (export "wasos_frame") (param i32)))"#,
        in_esc = esc(&input_bytes),
        ent_esc = esc(entry_bytes),
        sh_esc = esc(shader_bytes),
        bg_e0_k = bg_entries_p + 4,
        bg_e0_h = bg_entries_p + 8,
        bg_e1_b = bg_entries_p + 12,
        bg_e1_k = bg_entries_p + 16,
        bg_e1_h = bg_entries_p + 20,
        c_len = cmd_p + 1,
        c_b0 = cmd_p + 3,
        c_b1 = cmd_p + 4,
        c_cp = cmd_p + 5,
        c_b6 = cmd_p + 9,
        c_g = cmd_p + 10,
        c_bg = cmd_p + 14,
        c_b15 = cmd_p + 18,
        c_x = cmd_p + 19,
        c_y = cmd_p + 23,
        c_z = cmd_p + 27,
        c_b28 = cmd_p + 31,
        out_0 = out_p,
        out_1 = out_p + 4,
        out_2 = out_p + 8,
        out_3 = out_p + 12,
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();
    let report = host.step_interactive_session(s, app, surf, 16, 16).unwrap();
    assert!(
        !report.gpu_submitted,
        "compute-only batch must not mark gpu_submitted"
    );

    // Close tab and confirm full VRAM release.
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

#[test]
fn cmp01_compute_oob_workgroup_timeout_and_crash_attack() {
    let mut svc = ProcessGpuService::new(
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
        GpuLimits::default(),
        GpuExecutionBudget::default(),
    )
    .unwrap();
    let s1 = SessionId(101);
    let s2 = SessionId(102);

    let ssbo1 = svc.create_buffer(s1, GpuBufferUsage::Storage, 16).unwrap();
    let vbuf1 = svc.create_buffer(s1, GpuBufferUsage::Vertex, 16).unwrap();
    let ssbo2 = svc.create_buffer(s2, GpuBufferUsage::Storage, 16).unwrap();

    // Invalid alignment, OOB, quota exceeded, non-storage, cross-session readback.
    assert_eq!(
        svc.read_buffer(s1, ssbo1, 2, 4),
        Err(GpuError::InvalidArgument)
    );
    assert_eq!(
        svc.read_buffer(s1, ssbo1, 0, 2),
        Err(GpuError::InvalidArgument)
    );
    assert_eq!(
        svc.read_buffer(s1, ssbo1, 12, 8),
        Err(GpuError::InvalidArgument)
    );
    assert_eq!(
        svc.read_buffer(s1, ssbo1, 0, GPU_MAX_READBACK_BYTES + 4),
        Err(GpuError::QuotaExceeded)
    );
    assert_eq!(
        svc.read_buffer(s1, vbuf1, 0, 16),
        Err(GpuError::InvalidArgument)
    );
    assert_eq!(
        svc.read_buffer(s2, ssbo1, 0, 16),
        Err(GpuError::PermissionDenied)
    );

    // Workgroup overflow rejected by default limits.
    let sh = svc.create_shader(s1, WGSL_COMPUTE_MUL_ADD).unwrap();
    let bg = svc
        .create_bind_group(
            s1,
            &[
                GpuBindGroupEntry {
                    binding: 0,
                    kind: GpuBindEntryKind::StorageBufferReadOnly,
                    handle: ssbo1,
                },
                GpuBindGroupEntry {
                    binding: 1,
                    kind: GpuBindEntryKind::StorageBufferReadWrite,
                    handle: ssbo1,
                },
            ],
        )
        .unwrap();
    let cp = svc
        .create_compute_pipeline(s1, sh, "cs_main", &[bg])
        .unwrap();
    let over_wg = encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(cp),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: bg,
        },
        GpuCommand::DispatchWorkgroups {
            x: GPU_DEFAULT_MAX_WORKGROUPS_PER_DIM + 1,
            y: 1,
            z: 1,
        },
        GpuCommand::EndComputePass,
    ]);
    assert_eq!(
        svc.submit_commands(s1, &over_wg),
        Err(GpuError::QuotaExceeded)
    );

    // Crash child: affected session fails cleanly with DeviceUnavailable, then recovery works.
    assert!(svc.kill_child());
    assert_eq!(
        svc.read_buffer(s1, ssbo1, 0, 16),
        Err(GpuError::DeviceUnavailable)
    );
    let _ = ssbo2;
    svc.recover_from_failure();
    svc.close_session(s1);
    svc.close_session(s2);

    let s3 = SessionId(103);
    let in3 = svc.create_buffer(s3, GpuBufferUsage::Storage, 16).unwrap();
    let out3 = svc.create_buffer(s3, GpuBufferUsage::Storage, 16).unwrap();
    svc.write_buffer(s3, in3, 0, &enc_u32s(&[5, 6, 7, 8]))
        .unwrap();
    let sh3 = svc.create_shader(s3, WGSL_COMPUTE_MUL_ADD).unwrap();
    let bg3 = svc
        .create_bind_group(
            s3,
            &[
                GpuBindGroupEntry {
                    binding: 0,
                    kind: GpuBindEntryKind::StorageBufferReadOnly,
                    handle: in3,
                },
                GpuBindGroupEntry {
                    binding: 1,
                    kind: GpuBindEntryKind::StorageBufferReadWrite,
                    handle: out3,
                },
            ],
        )
        .unwrap();
    let cp3 = svc
        .create_compute_pipeline(s3, sh3, "cs_main", &[bg3])
        .unwrap();
    let cmd3 = encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(cp3),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: bg3,
        },
        GpuCommand::DispatchWorkgroups { x: 4, y: 1, z: 1 },
        GpuCommand::EndComputePass,
    ]);
    svc.submit_commands(s3, &cmd3).unwrap();
    let got = svc.read_buffer(s3, out3, 0, 16).unwrap();
    assert_eq!(got, enc_u32s(&[22, 25, 28, 31]));
    svc.close_session(s3);
    assert_eq!(svc.total_vram_bytes(), 0);

    // Zero-init / no cross-session VRAM leakage after close_session.
    let s4 = SessionId(104);
    let secret = svc.create_buffer(s4, GpuBufferUsage::Storage, 16).unwrap();
    svc.write_buffer(s4, secret, 0, &enc_u32s(&[0xDEAD_BEEF; 4]))
        .unwrap();
    svc.close_session(s4);
    let s5 = SessionId(105);
    let fresh = svc.create_buffer(s5, GpuBufferUsage::Storage, 16).unwrap();
    let fresh_bytes = svc.read_buffer(s5, fresh, 0, 16).unwrap();
    assert_eq!(fresh_bytes, vec![0u8; 16]);
    svc.close_session(s5);
    assert_eq!(svc.total_vram_bytes(), 0);

    // Hostile WASM boundary attacks on wasos_v1::io_submit (GpuReadBuffer).
    let host = wasos_app::boot_desktop().unwrap();
    let tab = host
        .open_tab(VerifiedOrigin::local("cmp01-atk").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let hostile_wasm = wat::parse_str(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "handle_close" (func $del (param i64) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (global $next_req (mut i64) (i64.const 1))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8448) (local.get $u))
            (i32.store (i32.const 8452) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))))
        (func $rbuf (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i32)
            (local $req i64) (local $rc i32) (local $spins i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 50))
            (i64.store (i32.const 8208) (i64.extend_i32_u (local.get $h)))
            (i64.store (i32.const 8216) (i64.extend_i32_u (local.get $off)))
            (i32.store (i32.const 8248) (local.get $out_ptr))
            (i32.store (i32.const 8252) (local.get $out_cap))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (block $got
                (loop $wait
                    (local.set $rc (call $io_poll (i32.const 8320) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
                    (br_if $got (i32.gt_s (local.get $rc) (i32.const 0)))
                    (local.set $spins (i32.add (local.get $spins) (i32.const 1)))
                    (if (i32.ge_u (local.get $spins) (i32.const 100000)) (then (return (i32.const -5))))
                    (br $wait)))
            (i32.load (i32.const 8328)))
        (func (export "wasos_init") (param i32 i32)
            (local $h i32)
            (local.set $h (call $buf (i32.const 4) (i32.const 16)))
            (if (i32.le_s (local.get $h) (i32.const 0)) (then unreachable))
            ;; Negative dst_ptr -> -10 (MemoryFault)
            (if (i32.ne (call $rbuf (local.get $h) (i32.const 0) (i32.const -1) (i32.const 4)) (i32.const -10)) (then unreachable))
            ;; OOB over 64 KiB page -> -10 (MemoryFault)
            (if (i32.ne (call $rbuf (local.get $h) (i32.const 0) (i32.const 65532) (i32.const 8)) (i32.const -10)) (then unreachable))
            ;; start + len overflow -> -10 (MemoryFault)
            (if (i32.ne (call $rbuf (local.get $h) (i32.const 0) (i32.const 2147483647) (i32.const 4)) (i32.const -10)) (then unreachable))
            ;; > GPU_MAX_READBACK_BYTES -> -4 (QuotaExceeded)
            (if (i32.ne (call $rbuf (local.get $h) (i32.const 0) (i32.const 0) (i32.const 4194308)) (i32.const -4)) (then unreachable))
            ;; Destroyed handle -> -1 (InvalidArg, handle removed from session table)
            (if (call $del (i64.extend_i32_u (local.get $h))) (then unreachable))
            (if (i32.ne (call $rbuf (local.get $h) (i32.const 0) (i32.const 0) (i32.const 4)) (i32.const -1)) (then unreachable))
        )
        (func (export "wasos_frame") (param i32)))"#,
    )
    .unwrap();
    let app = host.spawn_abi_app(s, &hostile_wasm, 32, 32).unwrap();
    host.step_interactive_session(s, app, surf, 16, 16).unwrap();
    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

fn compute_service(budget: GpuExecutionBudget) -> ProcessGpuService {
    ProcessGpuService::new(
        env!("CARGO_BIN_EXE_wasos-app").into(),
        vec!["--gpu-child".to_owned()],
        GpuLimits::default(),
        budget,
    )
    .unwrap()
}

fn storage_counter(
    svc: &mut ProcessGpuService,
    session: SessionId,
    shader: &str,
) -> (
    wasos_protocol::GpuHandle,
    impl Fn(u32, usize) -> Vec<u8> + use<>,
) {
    let buffer = svc
        .create_buffer(session, GpuBufferUsage::Storage, 4)
        .unwrap();
    svc.write_buffer(session, buffer, 0, &0u32.to_le_bytes())
        .unwrap();
    let group = svc
        .create_bind_group(
            session,
            &[GpuBindGroupEntry {
                binding: 0,
                kind: GpuBindEntryKind::StorageBufferReadWrite,
                handle: buffer,
            }],
        )
        .unwrap();
    let shader = svc.create_shader(session, shader).unwrap();
    let pipeline = svc
        .create_compute_pipeline(session, shader, "cs_main", &[group])
        .unwrap();
    let commands = move |x, dispatches| {
        let mut batch = vec![
            GpuCommand::BeginComputePass,
            GpuCommand::SetComputePipeline(pipeline),
            GpuCommand::SetBindGroup {
                group: 0,
                bind_group: group,
            },
        ];
        for _ in 0..dispatches {
            batch.push(GpuCommand::DispatchWorkgroups { x, y: 1, z: 1 });
        }
        batch.push(GpuCommand::EndComputePass);
        encode_gpu_commands(&batch)
    };
    (buffer, commands)
}

#[test]
fn gq01_ordered_submissions() {
    const INCREMENT: &str = r#"
        @group(0) @binding(0) var<storage, read_write> counter: array<u32>;
        @compute @workgroup_size(1)
        fn cs_main() { counter[0] += 1u; }
    "#;
    let mut svc = compute_service(GpuExecutionBudget::default());
    for (s, limits) in [
        (SessionId(1), GpuLimits::default()),
        (SessionId(2), GpuLimits::compute_profile()),
    ] {
        svc.set_session_limits(s, limits).unwrap();
        let (buffer, batch) = storage_counter(&mut svc, s, INCREMENT);
        svc.submit_commands(s, &batch(1, 2)).unwrap();
        assert_eq!(svc.read_buffer(s, buffer, 0, 4).unwrap(), enc_u32s(&[2]));

        svc.write_buffer(s, buffer, 0, &0u32.to_le_bytes()).unwrap();
        let increment = batch(1, 1);
        svc.submit_commands(s, &increment).unwrap();
        svc.submit_commands(s, &increment).unwrap();
        assert_eq!(svc.read_buffer(s, buffer, 0, 4).unwrap(), enc_u32s(&[2]));

        svc.submit_commands(s, &increment).unwrap();
        svc.write_buffer(s, buffer, 0, &10u32.to_le_bytes())
            .unwrap();
        assert_eq!(svc.read_buffer(s, buffer, 0, 4).unwrap(), enc_u32s(&[10]));
        svc.close_session(s);
        assert_eq!(svc.total_vram_bytes(), 0);
    }
}

#[test]
fn gq01_queue_full_attack() {
    // Solo la primera invocación añade el dígito que identifica al envío.
    const APPEND_DIGIT: &str = r#"
        @group(0) @binding(0) var<storage, read_write> counter: array<u32>;
        @compute @workgroup_size(1)
        fn cs_main(@builtin(global_invocation_id) id: vec3u, @builtin(num_workgroups) n: vec3u) {
            if (id.x == 0u) { counter[0] = counter[0] * 10u + n.x; }
        }
    "#;
    let mut svc = compute_service(GpuExecutionBudget {
        max_inflight_per_session: 2,
        max_inflight_global: 3,
        ..GpuExecutionBudget::default()
    });
    let (a, b) = (SessionId(1), SessionId(2));
    let (first, batch) = storage_counter(&mut svc, a, APPEND_DIGIT);
    let (second, other) = storage_counter(&mut svc, b, APPEND_DIGIT);
    svc.submit_commands(a, &batch(1, 1)).unwrap();
    svc.submit_commands(a, &batch(2, 1)).unwrap();
    assert_eq!(
        svc.submit_commands(a, &batch(3, 1)),
        Err(GpuError::QuotaExceeded)
    );
    assert_eq!(svc.budget_stats().inflight_work, 2);

    svc.submit_commands(b, &other(7, 1)).unwrap();
    assert_eq!(svc.read_buffer(b, second, 0, 4).unwrap(), enc_u32s(&[7]));
    assert_eq!(svc.read_buffer(a, first, 0, 4).unwrap(), enc_u32s(&[12]));
    assert_eq!(svc.budget_stats().inflight_work, 0);

    svc.submit_commands(a, &batch(4, 1)).unwrap();
    assert_eq!(svc.read_buffer(a, first, 0, 4).unwrap(), enc_u32s(&[124]));
    svc.close_session(a);
    svc.close_session(b);
    assert_eq!(svc.total_vram_bytes(), 0);
}
