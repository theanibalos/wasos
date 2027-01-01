use wasos_protocol::{GpuCommand, GpuHandle, GpuLimits, Rect, VerifiedOrigin, encode_gpu_commands};

fn batch(count: usize) -> Vec<u8> {
    let mut commands = vec![
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(GpuHandle(0)),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: GpuHandle(0),
        },
    ];
    commands.extend(vec![
        GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 };
        count
    ]);
    commands.push(GpuCommand::EndComputePass);
    encode_gpu_commands(&commands)
}

fn guest(limit: usize, attack: bool) -> Vec<u8> {
    let shader = "@group(0) @binding(0) var<storage, read_write> counter: u32; @compute @workgroup_size(1) fn main() { counter += 1u; }";
    let first = batch(if attack { limit } else { limit / 2 });
    let second = batch(if attack { 1 } else { limit / 2 });
    let escape = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|b| format!("\\{b:02x}"))
            .collect::<String>()
    };
    wat::parse_str(format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_submit" (func $submit (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 64) "main")
        (data (i32.const 128) "{shader}")
        (data (i32.const 4096) "{first_data}")
        (data (i32.const 8192) "{second_data}")
        (global $total (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
        ;; 16384: SQ (64B), 16512: CQ (32B), 16640: desc
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 16640) (local.get $u))
            (i32.store (i32.const 16644) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 16640) (i32.const 8))))
        (func $shader (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (func $bind (param $ptr i32) (param $cnt i32) (result i32)
            (local $i i32) (local $src i32) (local $dst i32)
            (memory.fill (i32.const 16640) (i32.const 0) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))
            (i32.store (i32.const 16640) (local.get $cnt))
            (local.set $i (i32.const 0))
            (block $done
                (loop $lp
                    (br_if $done (i32.ge_u (local.get $i) (local.get $cnt)))
                    (local.set $src (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 12))))
                    (local.set $dst (i32.add (i32.const 16644) (i32.mul (local.get $i) (i32.const 20))))
                    (i32.store (local.get $dst) (i32.load (local.get $src)))
                    (i32.store (i32.add (local.get $dst) (i32.const 4)) (i32.load (i32.add (local.get $src) (i32.const 4))))
                    (i32.store (i32.add (local.get $dst) (i32.const 8)) (i32.load (i32.add (local.get $src) (i32.const 8))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br $lp)))
            (i32.wrap_i64 (call $gpu_create (i32.const 4) (i32.const 16640) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))))
        (func $pipeline (param $sh i32) (param $ent_ptr i32) (param $ent_len i32) (param $bgs i32) (param $cnt i32) (result i32)
            (local $ent_off i32)
            (i32.store (i32.const 16640) (local.get $sh))
            (i32.store (i32.const 16644) (local.get $ent_len))
            (i32.store (i32.const 16648) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 16652) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (local.set $ent_off (i32.add (i32.const 16652) (i32.mul (local.get $cnt) (i32.const 4))))
            (memory.copy (local.get $ent_off) (local.get $ent_ptr) (local.get $ent_len))
            (i32.wrap_i64 (call $gpu_create (i32.const 9) (i32.const 16640)
                (i32.add (i32.add (i32.const 12) (i32.mul (local.get $cnt) (i32.const 4))) (local.get $ent_len)))))
        (func $read (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i32)
            (local $req i64) (local $rc i32) (local $spins i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 16384) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 16384) (local.get $req))
            (i32.store16 (i32.const 16392) (i32.const 50))
            (i64.store (i32.const 16400) (i64.extend_i32_u (local.get $h)))
            (i64.store (i32.const 16408) (i64.extend_i32_u (local.get $off)))
            (i32.store (i32.const 16440) (local.get $out_ptr))
            (i32.store (i32.const 16444) (local.get $out_cap))
            (local.set $rc (call $io_submit (i32.const 16384) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (block $got
                (loop $wait
                    (local.set $rc (call $io_poll (i32.const 16512) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
                    (br_if $got (i32.gt_s (local.get $rc) (i32.const 0)))
                    (local.set $spins (i32.add (local.get $spins) (i32.const 1)))
                    (if (i32.ge_u (local.get $spins) (i32.const 100000)) (then (return (i32.const -5))))
                    (br $wait)))
            (i32.load (i32.const 16520)))
        (func $check (param $expected i32)
            (if (call $read (i32.load (i32.const 8)) (i32.const 0) (i32.const 16) (i32.const 4))
                (then unreachable))
            (if (i32.ne (i32.load (i32.const 16)) (local.get $expected)) (then unreachable)))
        (func $patch (param $base i32) (param $pipeline i32)
            ;; 0x82: handles de SetComputePipeline y SetBindGroup.
            (i32.store offset=5 (local.get $base) (local.get $pipeline))
            (i32.store offset=14 (local.get $base) (i32.load (i32.const 12))))
        (func (export "wasos_init") (param i32 i32)
            (local $cp i32)
            ;; binding 0, StorageBufferReadWrite, handle del contador
            (i32.store (i32.const 4) (i32.const 3))
            (i32.store (i32.const 8) (call $buf (i32.const 4) (i32.const 4)))
            (i32.store (i32.const 12) (call $bind (i32.const 0) (i32.const 1)))
            (local.set $cp (call $pipeline (call $shader (i32.const 128) (i32.const {shader_len}))
                (i32.const 64) (i32.const 4) (i32.const 12) (i32.const 1)))
            (if (i32.le_s (local.get $cp) (i32.const 0)) (then unreachable))
            (call $patch (i32.const 4096) (local.get $cp))
            (call $patch (i32.const 8192) (local.get $cp))
            (call $check (i32.const 0)))
        (func (export "wasos_frame") (param i32)
            (if (i32.wrap_i64 (call $submit (i32.const 4096) (i32.const {first_len}) (i32.const 0))) (then unreachable))
            ;; En el segundo turno forzar la ejecución antes del siguiente envío.
            (if (global.get $total)
                (then (call $check (i32.add (global.get $total) (i32.const {increment})))))
            (if (i32.ne (i32.wrap_i64 (call $submit (i32.const 8192) (i32.const {second_len}) (i32.const 0))) (i32.const {status}))
                (then unreachable))
            (global.set $total (i32.add (global.get $total) (i32.const {limit})))
            (call $check (global.get $total))))"#,
        shader_len = shader.len(),
        first_data = escape(&first),
        second_data = escape(&second),
        first_len = first.len(),
        second_len = second.len(),
        increment = if attack { limit } else { limit / 2 },
        status = if attack { -4 } else { 0 },
    ))
    .unwrap()
}

fn run_turns(attack: bool) {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let mut sessions = Vec::new();
    for (name, limits, limit) in [
        ("normal", GpuLimits::default(), 8),
        ("heavy", GpuLimits::heavy_app_profile(), 64),
        ("compute", GpuLimits::compute_profile(), 256),
    ] {
        let tab = host.open_tab(VerifiedOrigin::local(name).unwrap()).unwrap();
        let s = host.tab_session(tab).unwrap();
        assert_eq!(limits.max_compute_dispatches_per_frame, limit);
        if limits != GpuLimits::default() {
            host.grant_session_gpu_limits(s, limits).unwrap();
        }
        let surf = host
            .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
            .unwrap();
        host.activate_tab(tab).unwrap();
        let app = host
            .spawn_abi_app(s, &guest(limit, attack), 32, 32)
            .unwrap();
        sessions.push((tab, s, app, surf));
    }
    for now in [16, 32] {
        for &(tab, s, app, surf) in &sessions {
            host.activate_tab(tab).unwrap();
            let report = host
                .step_interactive_session(s, app, surf, 16, now)
                .unwrap();
            assert!(!report.gpu_submitted);
        }
    }
    for (tab, ..) in sessions {
        host.close_tab(tab).unwrap();
    }
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    host.shutdown();
}

#[test]
fn gq02_turn_budget() {
    run_turns(false);
}

#[test]
fn gq02_split_budget_attack() {
    run_turns(true);
}

#[test]
fn gq02_split_geometry_and_groups() {
    use wasos_protocol::{GpuError, GpuTurnUsage};
    for limits in [
        GpuLimits::default(),
        GpuLimits::heavy_app_profile(),
        GpuLimits::compute_profile(),
    ] {
        let half = |cmds: &[GpuCommand]| {
            let bytes = encode_gpu_commands(cmds);
            let fresh = GpuTurnUsage::default();
            let first = fresh.after_batch(&bytes, &limits).unwrap();
            let full = first.after_batch(&bytes, &limits).unwrap();
            assert_eq!(
                full.after_batch(&bytes, &limits),
                Err(GpuError::QuotaExceeded)
            );
            assert_eq!(fresh.after_batch(&bytes, &limits), Ok(first));
        };
        let x = limits.max_workgroups_per_dim;
        half(&[GpuCommand::DispatchWorkgroups {
            x,
            y: (limits.max_total_workgroups_per_frame / 2 / u64::from(x)) as u32,
            z: 1,
        }]);
        half(&[GpuCommand::DrawIndexed {
            index_count: limits.max_vertices_per_frame / 4,
            first_index: 0,
            instance_count: 2,
            first_instance: 0,
        }]);
        let draw = GpuCommand::Draw {
            vertex_count: 1,
            first_vertex: 0,
            instance_count: 1,
            first_instance: 0,
        };
        let bytes = encode_gpu_commands(&[draw]);
        let mut usage = GpuTurnUsage::default();
        for _ in 0..limits.max_draw_calls_per_frame {
            usage = usage.after_batch(&bytes, &limits).unwrap();
        }
        assert_eq!(
            usage.after_batch(&bytes, &limits),
            Err(GpuError::QuotaExceeded)
        );
    }
}
