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
        (import "wasos_v1" "input_poll" (func $ipoll (param i32) (result i32)))
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "io_cancel" (func $io_cancel (param i64) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{ent_esc}")
        (data (i32.const 640) "{cmd_esc}")
        (global $rid (mut i64) (i64.const 0))
        (global $got_input (mut i32) (i32.const 0))
        (global $done (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
        ;; 8192: SQ (64B), 8320: CQ (32B), 8448: desc
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8448) (local.get $u))
            (i32.store (i32.const 8452) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))))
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
        (func $submit_read (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i64)
            (local $req i64) (local $rc i32)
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
            (if (i32.ne (local.get $rc) (i32.const 1)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (local.get $req))
        (func $read_sync_err (param $h i32) (param $off i32) (param $len i32) (result i64)
            (local $req i64)
            (local.set $req (call $submit_read (local.get $h) (local.get $off) (i32.const 1200) (local.get $len)))
            (if (i64.le_s (local.get $req) (i64.const 0)) (then (return (local.get $req))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i64.const -5))))
            (i64.extend_i32_s (i32.load (i32.const 8328))))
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
            (if (i32.wrap_i64 (call $sub (i32.const 640) (i32.const {cmd_len}) (i32.const 0))) (then unreachable))

            ;; Validación de alineación y límites antes de reservar.
            (if (i64.ne (call $read_sync_err (local.get $b) (i32.const 2) (i32.const 4)) (i64.const -1)) (then unreachable))
            (if (i64.ne (call $read_sync_err (local.get $b) (i32.const 0) (i32.const 6)) (i64.const -1)) (then unreachable))
            (if (i64.ne (call $read_sync_err (local.get $b) (i32.const 0) (i32.const 0)) (i64.const -1)) (then unreachable))
            (if (i64.ne (call $read_sync_err (local.get $b) (i32.const 0) (i32.const {over_limit})) (i64.const -4)) (then unreachable))
            (if (i64.ne (call $read_sync_err (local.get $b) (i32.const 12) (i32.const 16)) (i64.const -1)) (then unreachable))

            ;; Solicitud válida: offset=4, len=16.
            (local.set $r (call $submit_read (local.get $b) (i32.const 4) (i32.const 1200) (i32.const 16)))
            (if (i64.le_s (local.get $r) (i64.const 0)) (then unreachable))
            (global.set $rid (local.get $r)))
        (func (export "wasos_frame") (param i32)
            (local $got i32) (local $n i32)
            ;; Procesar entrada durante la espera de la lectura GPU.
            (if (i32.gt_s (call $ipoll (i32.const 1024)) (i32.const 0))
                (then (global.set $got_input (i32.const 1))))
            (if (i32.eq (global.get $done) (i32.const 0))
                (then
                    (local.set $got (call $io_poll (i32.const 8320) (i32.const 1)))
                    (if (i32.lt_s (local.get $got) (i32.const 0)) (then unreachable))
                    (if (i32.eq (local.get $got) (i32.const 1))
                        (then
                            (if (i64.ne (i64.load (i32.const 8320)) (global.get $rid)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0)) (then unreachable))
                            (local.set $n (i32.wrap_i64 (i64.load (i32.const 8336))))
                            (if (i32.ne (local.get $n) (i32.const 16)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1200)) (i32.const 207)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1204)) (i32.const 307)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1208)) (i32.const 407)) (then unreachable))
                            (if (i32.ne (i32.load (i32.const 1212)) (i32.const 507)) (then unreachable))
                            ;; Reutilizar / cancelar el identificador tras recoger debe fallar (-3 / 0).
                            (if (i32.ne (call $io_cancel (global.get $rid)) (i32.const -3)) (then unreachable))
                            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0)) (then unreachable))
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
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "io_cancel" (func $rcancel (param i64) (result i32)))
        (memory (export "memory") 1)
        (global $r0 (mut i64) (i64.const 0))
        (global $done (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
        ;; 8192: SQ (64B), 8320: CQ (32B), 8448: desc
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8448) (local.get $u))
            (i32.store (i32.const 8452) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $submit_read (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i64)
            (local $req i64) (local $rc i32)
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
            (if (i32.ne (local.get $rc) (i32.const 1)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (local.get $req))
        (func (export "wasos_init") (param i32 i32)
            (local $b i32) (local $i i32) (local $id i64) (local $last i64) (local $spins i32) (local $got i32)
            (local.set $b (call $buf (i32.const 4) (i32.const 16)))
            (i32.store (i32.const 0) (i32.const 0x11223344))
            (i32.store (i32.const 4) (i32.const 0x55667788))
            (i32.store (i32.const 8) (i32.const 0x99aabbcc))
            (i32.store (i32.const 12) (i32.const 0xddeeff00))
            (if (call $wbuf (local.get $b) (i32.const 0) (i32.const 0) (i32.const 16)) (then unreachable))

            ;; Destino fuera de rango (65532 + 16 > 65536): rechazado con MemoryFault (-10) sin escribir.
            (local.set $id (call $submit_read (local.get $b) (i32.const 0) (i32.const 65532) (i32.const 16)))
            (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
            (block $got_oob
                (loop $wait_oob
                    (local.set $got (call $io_poll (i32.const 8320) (i32.const 1)))
                    (if (i32.lt_s (local.get $got) (i32.const 0)) (then unreachable))
                    (br_if $got_oob (i32.eq (local.get $got) (i32.const 1)))
                    (local.set $spins (i32.add (local.get $spins) (i32.const 1)))
                    (if (i32.ge_u (local.get $spins) (i32.const 100000)) (then unreachable))
                    (br $wait_oob)))
            (if (i64.ne (i64.load (i32.const 8320)) (local.get $id)) (then unreachable))
            (if (i32.ne (i32.load (i32.const 8328)) (i32.const -10)) (then unreachable))
            (if (i32.ne (i32.load (i32.const 65532)) (i32.const 0)) (then unreachable))

            ;; Llenar cupo por sesión.
            (local.set $i (i32.const 0))
            (loop $fill
                (local.set $id (call $submit_read (local.get $b) (i32.const 0) (i32.const 256) (i32.const 16)))
                (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
                (if (i32.eq (local.get $i) (i32.const 0))
                    (then (global.set $r0 (local.get $id))))
                (local.set $last (local.get $id))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $fill (i32.lt_u (local.get $i) (i32.const {max_reads}))))

            ;; El siguiente debe ser rechazado con QuotaExceeded (-4).
            (local.set $id (call $submit_read (local.get $b) (i32.const 0) (i32.const 256) (i32.const 16)))
            (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then unreachable))
            (if (i64.ne (i64.load (i32.const 8320)) (local.get $id)) (then unreachable))
            (if (i32.ne (i32.load (i32.const 8328)) (i32.const -4)) (then unreachable))

            ;; Cancelar el último recupera exactamente un slot y no permite reutilizarlo.
            (if (call $rcancel (local.get $last)) (then unreachable))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then unreachable))
            (if (i64.ne (i64.load (i32.const 8320)) (local.get $last)) (then unreachable))
            (if (i32.ne (i32.load (i32.const 8328)) (i32.const -6)) (then unreachable))
            (if (i32.ge_s (call $rcancel (local.get $last)) (i32.const 0)) (then unreachable))
            (local.set $id (call $submit_read (local.get $b) (i32.const 0) (i32.const 256) (i32.const 16)))
            (if (i64.le_s (local.get $id) (local.get $last)) (then unreachable))
            ;; Centinela en destino (offset 256..272).
            (i32.store (i32.const 256) (i32.const 0xdeadbeef))
            (i32.store (i32.const 260) (i32.const 0xdeadbeef))
            (i32.store (i32.const 264) (i32.const 0xdeadbeef))
            (i32.store (i32.const 268) (i32.const 0xdeadbeef)))
        (func (export "wasos_frame") (param i32)
            (local $got i32)
            (if (i32.eq (global.get $done) (i32.const 0))
                (then
                    (block $poll_done
                        (loop $poll_loop
                            (local.set $got (call $io_poll (i32.const 8320) (i32.const 1)))
                            (if (i32.lt_s (local.get $got) (i32.const 0)) (then unreachable))
                            (br_if $poll_done (i32.eq (local.get $got) (i32.const 0)))
                            (if (i64.eq (i64.load (i32.const 8320)) (global.get $r0))
                                (then
                                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0)) (then unreachable))
                                    (if (i32.ne (i32.load (i32.const 8336)) (i32.const 16)) (then unreachable))
                                    (if (i32.ne (i32.load (i32.const 256)) (i32.const 0x11223344)) (then unreachable))
                                    (if (i32.ne (i32.load (i32.const 268)) (i32.const 0xddeeff00)) (then unreachable))
                                    ;; Reutilizar / cancelar tras completar debe fallar.
                                    (if (i32.ge_s (call $rcancel (global.get $r0)) (i32.const 0)) (then unreachable))
                                    (global.set $done (i32.const 1))
                                    (br $poll_done)))
                            (br $poll_loop)))))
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
