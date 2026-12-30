use std::time::{Duration, Instant};
use wasos_protocol::{
    GpuBindEntryKind, GpuBindGroupEntry, GpuCommand, GpuCompletionStatus, GpuError, GpuHandle,
    GpuTicket, Rect, VerifiedOrigin, encode_gpu_commands,
};

const WGSL_SET_42: &str = r#"
@group(0) @binding(0) var<storage, read_write> out_val: array<u32>;
@compute @workgroup_size(1)
fn main() {
    out_val[0] = 42u;
}"#;

const WGSL_ADD_ONE: &str = r#"
@group(0) @binding(0) var<storage, read_write> out_val: array<u32>;
@compute @workgroup_size(1)
fn main() {
    out_val[0] = out_val[0] + 1u;
}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

fn compute_batch(cp: GpuHandle, bg: GpuHandle) -> Vec<u8> {
    encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(cp),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: bg,
        },
        GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 },
        GpuCommand::EndComputePass,
    ])
}

#[test]
fn gq07_headless_completion() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq07-headless").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let shader_bytes = WGSL_SET_42.as_bytes();
    let entry_bytes = b"main";
    let cmd_bytes = compute_batch(GpuHandle(4), GpuHandle(2));
    // Verify handle ordering inside WAT: buf=1, bg=2, sh=3, cp=4.
    let wat = format!(
        r#"(module
        (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_read_buffer" (func $rbuf (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_bind_group" (func $bg (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_shader" (func $sh (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_compute_pipeline" (func $pl_cs (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_submit_tracked" (func $sub (param i32 i32) (result i64)))
        (import "wasos_v0" "gpu_poll_ticket" (func $poll (param i64) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{ent_esc}")
        (data (i32.const 640) "{cmd_esc}")
        (global $buf_h (mut i32) (i32.const 0))
        (global $ticket (mut i64) (i64.const 0))
        (global $done (mut i32) (i32.const 0))
        (func (export "wasos_init") (param i32 i32)
            (local $b i32) (local $g i32) (local $s i32) (local $p i32) (local $t i64)
            (local.set $b (call $buf (i32.const 4) (i32.const 4)))
            (if (i32.ne (local.get $b) (i32.const 1)) (then unreachable))
            (global.set $buf_h (local.get $b))
            (i32.store (i32.const 768) (i32.const 0))
            (if (call $wbuf (local.get $b) (i32.const 0) (i32.const 768) (i32.const 4)) (then unreachable))

            ;; bind group entry: binding=0, kind=StorageBufferReadWrite(3), handle=b
            (i32.store (i32.const 800) (i32.const 0))
            (i32.store (i32.const 804) (i32.const 3))
            (i32.store (i32.const 808) (local.get $b))
            (local.set $g (call $bg (i32.const 800) (i32.const 1)))
            (if (i32.ne (local.get $g) (i32.const 2)) (then unreachable))

            (local.set $s (call $sh (i32.const 0) (i32.const {sh_len})))
            (if (i32.ne (local.get $s) (i32.const 3)) (then unreachable))
            (i32.store (i32.const 832) (local.get $g))
            (local.set $p (call $pl_cs (local.get $s) (i32.const 512) (i32.const {ent_len}) (i32.const 832) (i32.const 1)))
            (if (i32.ne (local.get $p) (i32.const 4)) (then unreachable))

            (local.set $t (call $sub (i32.const 640) (i32.const {cmd_len})))
            (if (i64.le_s (local.get $t) (i64.const 0)) (then unreachable))
            (global.set $ticket (local.get $t)))
        (func (export "wasos_frame") (param i32)
            (local $st i32)
            (if (i32.eq (global.get $done) (i32.const 0))
                (then
                    (local.set $st (call $poll (global.get $ticket)))
                    (if (i32.lt_s (local.get $st) (i32.const 0)) (then unreachable))
                    (if (i32.eq (local.get $st) (i32.const 1))
                        (then
                            (global.set $done (i32.const 1))
                            ;; Segundo poll sobre el mismo ticket debe devolver error (-1): resultado terminal único.
                            (if (i32.ge_s (call $poll (global.get $ticket)) (i32.const 0)) (then unreachable))
                            ;; Leer recién después de observar finalización.
                            (if (call $rbuf (global.get $buf_h) (i32.const 0) (i32.const 900) (i32.const 4)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 900)) (i32.const 42)) (then unreachable))
                            ;; Marcar éxito con 0xCAFEBABE en offset 904.
                            (i32.store (i32.const 904) (i32.const 0xcafebabe))))))))"#,
        sh_esc = esc(shader_bytes),
        sh_len = shader_bytes.len(),
        ent_esc = esc(entry_bytes),
        ent_len = entry_bytes.len(),
        cmd_esc = esc(&cmd_bytes),
        cmd_len = cmd_bytes.len(),
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();

    // Ningún dibujo presentado durante toda la espera; solo cómputo headless y poll no bloqueante.
    let mut completed = false;
    let mut max_turn = Duration::ZERO;
    for i in 0..200 {
        let start = Instant::now();
        let report = host
            .step_interactive_session(s, app, surf, 16, 16 + i * 16)
            .unwrap();
        max_turn = max_turn.max(start.elapsed());
        assert!(!report.gpu_submitted, "cómputo puro no debe marcar dibujo");
        assert!(report.presented.is_none());
        if host.gpu_budget_stats().unwrap().inflight_work == 0 {
            completed = true;
            break;
        }
    }
    eprintln!("GQ07 headless completion max_turn={max_turn:?}");
    assert!(completed, "el ticket de cómputo headless debe completarse");
    assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 0);

    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gq07_foreign_ticket_attack() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab_a = host
        .open_tab(VerifiedOrigin::local("gq07-a").unwrap())
        .unwrap();
    let tab_b = host
        .open_tab(VerifiedOrigin::local("gq07-b").unwrap())
        .unwrap();
    let sa = host.tab_session(tab_a).unwrap();
    let sb = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_a).unwrap();
    let surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();

    let shader_bytes = WGSL_ADD_ONE.as_bytes();
    let entry_bytes = b"main";
    let cmd_bytes = compute_batch(GpuHandle(4), GpuHandle(2));
    let wat = format!(
        r#"(module
        (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_bind_group" (func $bg (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_shader" (func $sh (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_compute_pipeline" (func $pl_cs (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_submit_tracked" (func $sub (param i32 i32) (result i64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{ent_esc}")
        (data (i32.const 640) "{cmd_esc}")
        (func (export "wasos_init") (param i32 i32)
            (local $b i32) (local $g i32) (local $s i32) (local $p i32)
            (local.set $b (call $buf (i32.const 4) (i32.const 4)))
            (if (i32.ne (local.get $b) (i32.const 1)) (then unreachable))
            (i32.store (i32.const 800) (i32.const 0))
            (i32.store (i32.const 804) (i32.const 3))
            (i32.store (i32.const 808) (local.get $b))
            (local.set $g (call $bg (i32.const 800) (i32.const 1)))
            (local.set $s (call $sh (i32.const 0) (i32.const {sh_len})))
            (i32.store (i32.const 832) (local.get $g))
            (local.set $p (call $pl_cs (local.get $s) (i32.const 512) (i32.const {ent_len}) (i32.const 832) (i32.const 1)))
            (if (i64.le_s (call $sub (i32.const 640) (i32.const {cmd_len})) (i64.const 0)) (then unreachable)))
        (func (export "wasos_frame") (param i32)))"#,
        sh_esc = esc(shader_bytes),
        sh_len = shader_bytes.len(),
        ent_esc = esc(entry_bytes),
        ent_len = entry_bytes.len(),
        cmd_esc = esc(&cmd_bytes),
        cmd_len = cmd_bytes.len(),
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app_a = host.spawn_abi_app(sa, &wasm, 32, 32).unwrap();
    let ticket_a = GpuTicket(host.gpu_submission_id(sa).unwrap());

    // 1. Sesión ajena no puede consultar ni consumir el ticket de A.
    assert_eq!(
        host.gpu_poll_ticket(sb, ticket_a),
        Err(GpuError::PermissionDenied)
    );
    assert_eq!(
        host.gpu_poll_ticket(sa, GpuTicket(0)),
        Err(GpuError::InvalidHandle)
    );

    // 2. La sesión A sí puede completarlo exactamente una vez.
    let mut done = false;
    for _ in 0..200 {
        match host.gpu_poll_ticket(sa, ticket_a).unwrap() {
            GpuCompletionStatus::Pending => std::thread::sleep(Duration::from_millis(2)),
            GpuCompletionStatus::Completed => {
                done = true;
                break;
            }
            other => panic!("estado inesperado: {other:?}"),
        }
    }
    assert!(done);
    // Segundo poll sobre el mismo ticket caducado -> InvalidHandle.
    assert_eq!(
        host.gpu_poll_ticket(sa, ticket_a),
        Err(GpuError::InvalidHandle)
    );

    // 3. Caída del hijo GPU + recuperación: el ticket viejo no contamina la nueva generación.
    host.destroy_abi_app(sa, app_a).unwrap();
    let app_a2 = host.spawn_abi_app(sa, &wasm, 32, 32).unwrap();
    let stale_ticket = GpuTicket(host.gpu_submission_id(sa).unwrap());
    assert!(stale_ticket.0 > ticket_a.0);
    assert!(host.kill_gpu_child());
    host.recover_gpu_child();
    assert_eq!(
        host.gpu_poll_ticket(sa, stale_ticket),
        Err(GpuError::InvalidHandle)
    );
    host.destroy_abi_app(sa, app_a2).unwrap();

    let app_a3 = host.spawn_abi_app(sa, &wasm, 32, 32).unwrap();
    let fresh_ticket = GpuTicket(host.gpu_submission_id(sa).unwrap());
    assert!(fresh_ticket.0 > stale_ticket.0);
    assert_eq!(
        host.gpu_poll_ticket(sa, stale_ticket),
        Err(GpuError::InvalidHandle)
    );
    assert_eq!(host.gpu_budget_stats().unwrap().inflight_work, 1);
    let _ = surf_a;
    host.destroy_abi_app(sa, app_a3).unwrap();

    let _ = (
        GpuBindEntryKind::StorageBufferReadWrite,
        GpuBindGroupEntry {
            binding: 0,
            kind: GpuBindEntryKind::StorageBufferReadWrite,
            handle: GpuHandle(0),
        },
    );

    host.close_tab(tab_a).unwrap();
    host.close_tab(tab_b).unwrap();
    host.shutdown();
}
