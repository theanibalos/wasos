use std::time::{Duration, Instant};
use wasos_protocol::{
    GPU_MAX_ASYNC_READS_PER_SESSION, GPU_MAX_READBACK_BYTES, GpuCommand, GpuHandle, InputEvent,
    KeyAction, Rect, VerifiedOrigin, encode_gpu_commands,
};

const WGSL_FILL: &str = r#"
@group(0) @binding(0) var<storage, read_write> out_val: array<u32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    out_val[gid.x] = (gid.x + 1u) * 100u + 7u;
}"#;

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

fn compute_batch(cp: GpuHandle, bg: GpuHandle, x: u32) -> Vec<u8> {
    encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(cp),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: bg,
        },
        GpuCommand::DispatchWorkgroups { x, y: 1, z: 1 },
        GpuCommand::EndComputePass,
    ])
}

#[test]
fn gq08_async_read() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq08-async").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let shader_bytes = WGSL_FILL.as_bytes();
    let entry_bytes = b"main";
    let cmd_bytes = compute_batch(GpuHandle(4), GpuHandle(2), 6);
    // out_val = [107, 207, 307, 407, 507, 607] -> leer offset=4, len=16 -> [207, 307, 407, 507].
    let wat = format!(
        r#"(module
        (import "wasos_v0" "input_poll" (func $ipoll (param i32) (result i32)))
        (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_bind_group" (func $bg (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_shader" (func $sh (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_compute_pipeline" (func $pl_cs (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_submit" (func $sub (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_read_start" (func $rstart (param i32 i32 i32) (result i64)))
        (import "wasos_v0" "gpu_read_poll" (func $rpoll (param i64) (result i32)))
        (import "wasos_v0" "gpu_read_take" (func $rtake (param i64 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{ent_esc}")
        (data (i32.const 640) "{cmd_esc}")
        (global $rid (mut i64) (i64.const 0))
        (global $got_input (mut i32) (i32.const 0))
        (global $done (mut i32) (i32.const 0))
        (func (export "wasos_init") (param i32 i32)
            (local $b i32) (local $g i32) (local $s i32) (local $p i32) (local $r i64)
            (local.set $b (call $buf (i32.const 4) (i32.const 24)))
            (if (i32.ne (local.get $b) (i32.const 1)) (then unreachable))
            (i32.store (i32.const 800) (i32.const 0))
            (i32.store (i32.const 804) (i32.const 3))
            (i32.store (i32.const 808) (local.get $b))
            (local.set $g (call $bg (i32.const 800) (i32.const 1)))
            (local.set $s (call $sh (i32.const 0) (i32.const {sh_len})))
            (i32.store (i32.const 832) (local.get $g))
            (local.set $p (call $pl_cs (local.get $s) (i32.const 512) (i32.const {ent_len}) (i32.const 832) (i32.const 1)))
            (if (call $sub (i32.const 640) (i32.const {cmd_len})) (then unreachable))

            ;; Validación de alineación y límites antes de reservar.
            (if (i64.ne (call $rstart (local.get $b) (i32.const 2) (i32.const 4)) (i64.const -1)) (then unreachable))
            (if (i64.ne (call $rstart (local.get $b) (i32.const 0) (i32.const 6)) (i64.const -1)) (then unreachable))
            (if (i64.ne (call $rstart (local.get $b) (i32.const 0) (i32.const 0)) (i64.const -1)) (then unreachable))
            (if (i64.ne (call $rstart (local.get $b) (i32.const 0) (i32.const {over_limit})) (i64.const -4)) (then unreachable))
            (if (i64.ne (call $rstart (local.get $b) (i32.const 12) (i32.const 16)) (i64.const -1)) (then unreachable))

            ;; Solicitud válida: offset=4, len=16.
            (local.set $r (call $rstart (local.get $b) (i32.const 4) (i32.const 16)))
            (if (i64.le_s (local.get $r) (i64.const 0)) (then unreachable))
            (global.set $rid (local.get $r)))
        (func (export "wasos_frame") (param i32)
            (local $st i32) (local $n i32)
            ;; Procesar entrada durante la espera de la lectura GPU.
            (if (i32.gt_s (call $ipoll (i32.const 1024)) (i32.const 0))
                (then (global.set $got_input (i32.const 1))))
            (if (i32.eq (global.get $done) (i32.const 0))
                (then
                    (local.set $st (call $rpoll (global.get $rid)))
                    (if (i32.lt_s (local.get $st) (i32.const 0)) (then unreachable))
                    (if (i32.eq (local.get $st) (i32.const 1))
                        (then
                            (local.set $n (call $rtake (global.get $rid) (i32.const 1200) (i32.const 16)))
                            (if (i32.ne (local.get $n) (i32.const 16)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1200)) (i32.const 207)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1204)) (i32.const 307)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1208)) (i32.const 407)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1212)) (i32.const 507)) (then unreachable))
                            ;; Reutilizar el identificador tras recoger debe fallar con -1.
                            (if (i32.ge_s (call $rpoll (global.get $rid)) (i32.const 0)) (then unreachable))
                            (if (i32.ge_s (call $rtake (global.get $rid) (i32.const 1200) (i32.const 16)) (i32.const 0)) (then unreachable))
                            (global.set $done (i32.const 1))))))
            ;; Emitir estado en 1x1 RGBA: R=done, G=got_input.
            (i32.store8 (i32.const 1400) (global.get $done))
            (i32.store8 (i32.const 1401) (global.get $got_input))
            (i32.store8 (i32.const 1402) (i32.const 0))
            (i32.store8 (i32.const 1403) (i32.const 255))
            (drop (call $present (i32.const 1400) (i32.const 1) (i32.const 1))))
        (func (export "wasos_check_done") (result i32) (global.get $done)))"#,
        sh_esc = esc(shader_bytes),
        sh_len = shader_bytes.len(),
        ent_esc = esc(entry_bytes),
        ent_len = entry_bytes.len(),
        cmd_esc = esc(&cmd_bytes),
        cmd_len = cmd_bytes.len(),
        over_limit = GPU_MAX_READBACK_BYTES + 4,
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();

    // Inyectar entrada real del host mientras la lectura GPU está en curso.
    host.focus_session(s).unwrap();
    host.dispatch_input(InputEvent::Key {
        action: KeyAction::Down,
        code: 65,
        scancode: 0,
        mods: 0,
    })
    .unwrap();
    let mut max_turn = Duration::ZERO;
    let mut done_with_input = false;
    for i in 0..200 {
        let start = Instant::now();
        let report = host
            .step_interactive_session(s, app, surf, 16, 16 + i * 16)
            .unwrap();
        max_turn = max_turn.max(start.elapsed());
        if let Some((_, _, px)) = report.presented
            && px[0] == 1
            && px[1] == 1
        {
            done_with_input = true;
            break;
        }
    }
    eprintln!("GQ08 async read max_turn={max_turn:?}");
    assert!(
        done_with_input,
        "la app debe procesar entrada durante la espera y recoger los 16 bytes exactos"
    );
    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gq08_cancel_read_attack() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq08-cancel").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    // Llenar los 8 slots de lectura asíncrona, rechazar el 9º (-4), cancelar uno y recuperar la reserva.
    // Probar también destino insuficiente (-3 sin escribir fuera de rango) y reutilización (-1).
    let wat = format!(
        r#"(module
        (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_create_buffer" (func $buf (param i32 i32) (result i32)))
        (import "wasos_v0" "gpu_write_buffer" (func $wbuf (param i32 i32 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_read_start" (func $rstart (param i32 i32 i32) (result i64)))
        (import "wasos_v0" "gpu_read_poll" (func $rpoll (param i64) (result i32)))
        (import "wasos_v0" "gpu_read_take" (func $rtake (param i64 i32 i32) (result i32)))
        (import "wasos_v0" "gpu_read_cancel" (func $rcancel (param i64) (result i32)))
        (memory (export "memory") 1)
        (global $r0 (mut i64) (i64.const 0))
        (global $done (mut i32) (i32.const 0))
        (func (export "wasos_init") (param i32 i32)
            (local $b i32) (local $i i32) (local $id i64) (local $last i64)
            (local.set $b (call $buf (i32.const 4) (i32.const 16)))
            (i32.store (i32.const 0) (i32.const 0x11223344))
            (i32.store (i32.const 4) (i32.const 0x55667788))
            (i32.store (i32.const 8) (i32.const 0x99aabbcc))
            (i32.store (i32.const 12) (i32.const 0xddeeff00))
            (if (call $wbuf (local.get $b) (i32.const 0) (i32.const 0) (i32.const 16)) (then unreachable))

            ;; Llenar cupo por sesión.
            (local.set $i (i32.const 0))
            (loop $fill
                (local.set $id (call $rstart (local.get $b) (i32.const 0) (i32.const 16)))
                (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
                (if (i32.eq (local.get $i) (i32.const 0))
                    (then (global.set $r0 (local.get $id))))
                (local.set $last (local.get $id))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $fill (i32.lt_u (local.get $i) (i32.const {max_reads}))))

            ;; El siguiente debe ser rechazado con QuotaExceeded (-4).
            (if (i64.ne (call $rstart (local.get $b) (i32.const 0) (i32.const 16)) (i64.const -4))
                (then unreachable))

            ;; Cancelar el último recupera exactamente un slot y no permite reutilizarlo.
            (if (call $rcancel (local.get $last)) (then unreachable))
            (if (i32.ge_s (call $rcancel (local.get $last)) (i32.const 0)) (then unreachable))
            (if (i32.ge_s (call $rpoll (local.get $last)) (i32.const 0)) (then unreachable))
            (local.set $id (call $rstart (local.get $b) (i32.const 0) (i32.const 16)))
            (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
            ;; El nuevo ID debe ser estrictamente distinto al cancelado.
            (if (i64.le_s (local.get $id) (local.get $last)) (then unreachable))
            ;; Centinela en destino corto (offset 256..272).
            (i32.store (i32.const 256) (i32.const 0xdeadbeef))
            (i32.store (i32.const 260) (i32.const 0xdeadbeef))
            (i32.store (i32.const 264) (i32.const 0xdeadbeef))
            (i32.store (i32.const 268) (i32.const 0xdeadbeef)))
        (func (export "wasos_frame") (param i32)
            (local $st i32)
            (if (i32.eq (global.get $done) (i32.const 0))
                (then
                    (local.set $st (call $rpoll (global.get $r0)))
                    (if (i32.lt_s (local.get $st) (i32.const 0)) (then unreachable))
                    (if (i32.eq (local.get $st) (i32.const 1))
                        (then
                            ;; Destino insuficiente (8 < 16): rechazar con -3 sin tocar los centinelas.
                            (if (i32.ne (call $rtake (global.get $r0) (i32.const 256) (i32.const 8)) (i32.const -3))
                                (then unreachable))
                            (if (i32.ne (i32.load (i32.const 256)) (i32.const 0xdeadbeef)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 264)) (i32.const 0xdeadbeef)) (then unreachable))
                            ;; Recoger ahora con tamaño exacto (16) sigue funcionando porque no perdimos la reserva.
                            (if (i32.ne (call $rtake (global.get $r0) (i32.const 256) (i32.const 16)) (i32.const 16))
                                (then unreachable))
                            (if (i32.ne (i32.load (i32.const 256)) (i32.const 0x11223344)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 268)) (i32.const 0xddeeff00)) (then unreachable))
                            ;; Reutilizar tras take debe fallar.
                            (if (i32.ge_s (call $rtake (global.get $r0) (i32.const 256) (i32.const 16)) (i32.const 0))
                                (then unreachable))
                            (global.set $done (i32.const 1))))))
            (i32.store8 (i32.const 1400) (global.get $done))
            (i32.store8 (i32.const 1401) (i32.const 0))
            (i32.store8 (i32.const 1402) (i32.const 0))
            (i32.store8 (i32.const 1403) (i32.const 255))
            (drop (call $present (i32.const 1400) (i32.const 1) (i32.const 1)))))"#,
        max_reads = GPU_MAX_ASYNC_READS_PER_SESSION,
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();
    let mut done = false;
    for i in 0..200 {
        let report = host
            .step_interactive_session(s, app, surf, 16, 16 + i * 16)
            .unwrap();
        if let Some((_, _, px)) = report.presented
            && px[0] == 1
        {
            done = true;
            break;
        }
    }
    assert!(
        done,
        "el flujo de destino corto + take exacto debe ejecutarse"
    );
    // Revocación de sesión libera todas las lecturas pendientes restantes.
    host.close_gpu_session(s);
    assert_eq!(host.gpu_session_vram_bytes(s).unwrap(), 0);
    host.destroy_abi_app(s, app).unwrap();

    // Tras cerrar la sesión GPU, volver a abrir una nueva app con los 8 slots disponibles.
    let app2 = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();
    for i in 0..5 {
        host.step_interactive_session(s, app2, surf, 16, 400 + i * 16)
            .unwrap();
    }

    host.close_tab(tab).unwrap();
    host.shutdown();
}
