use wasos_protocol::{GpuCommand, GpuHandle, Rect, VerifiedOrigin, encode_gpu_commands};

const WGSL_FILL: &str = r#"
@group(0) @binding(0) var<storage, read_write> data: array<u32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    data[gid.x] = 0x1000u + gid.x * 17u;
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
fn gq10_buffer_copy() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq10-copy").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let sh = WGSL_FILL.as_bytes();
    let entry = b"main";
    let cmd = compute_batch(GpuHandle(5), GpuHandle(3), 16);
    // Origen: 64 KiB Storage (rellenados los primeros 16 u32 por cómputo).
    // Destino: 64 KiB Storage con centinelas antes y después del rango [16..32].
    let wat = format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_copy" (func $gpu_copy (param i64 i64 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{ent_esc}")
        (data (i32.const 640) "{cmd_esc}")
        (global $src (mut i32) (i32.const 0))
        (global $dst (mut i32) (i32.const 0))
        (global $step (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        ;; 16384: SQ (64B), 16512: CQ (32B), 16640: desc
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 16640) (local.get $u))
            (i32.store (i32.const 16644) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 16640) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $cbuf (param $s i32) (param $so i32) (param $d i32) (param $do i32) (param $len i32) (result i32)
            (i32.store (i32.const 16640) (local.get $so))
            (i32.store (i32.const 16644) (local.get $do))
            (i32.store (i32.const 16648) (local.get $len))
            (call $gpu_copy (i64.extend_i32_u (local.get $s)) (i64.extend_i32_u (local.get $d)) (i32.const 16640) (i32.const 12)))
        (func $rbuf (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i32)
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
        (func $bg (param $ptr i32) (param $cnt i32) (result i32)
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
        (func $sh (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (func $pl_cs (param $sh i32) (param $ent_ptr i32) (param $ent_len i32) (param $bgs i32) (param $cnt i32) (result i32)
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
        (func (export "wasos_init") (param i32 i32)
            (local $src i32) (local $dst i32) (local $g i32) (local $s i32) (local $p i32)
            (local.set $src (call $buf (i32.const 4) (i32.const 65536)))
            (local.set $dst (call $buf (i32.const 4) (i32.const 65536)))
            (call $expect (local.get $src) (i32.const 1))
            (call $expect (local.get $dst) (i32.const 2))
            (global.set $src (local.get $src))
            (global.set $dst (local.get $dst))

            ;; Bind group y cómputo sobre src.
            (i32.store (i32.const 800) (i32.const 0))
            (i32.store (i32.const 804) (i32.const 3))
            (i32.store (i32.const 808) (local.get $src))
            (local.set $g (call $bg (i32.const 800) (i32.const 1)))
            (local.set $s (call $sh (i32.const 0) (i32.const {sh_len})))
            (i32.store (i32.const 832) (local.get $g))
            (local.set $p (call $pl_cs (local.get $s) (i32.const 512) (i32.const {ent_len}) (i32.const 832) (i32.const 1)))
            (call $expect (local.get $p) (i32.const 5))
            (call $expect (i32.wrap_i64 (call $sub (i32.const 640) (i32.const {cmd_len}) (i32.const 0))) (i32.const 0))

            ;; Escribir centinelas en destino [0..64].
            (i32.store (i32.const 900) (i32.const 0xaaaa1111))
            (i32.store (i32.const 904) (i32.const 0xbbbb2222))
            (i32.store (i32.const 908) (i32.const 0xcccc3333))
            (i32.store (i32.const 912) (i32.const 0xdddd4444))
            (i32.store (i32.const 916) (i32.const 0x01010101))
            (i32.store (i32.const 920) (i32.const 0x02020202))
            (i32.store (i32.const 924) (i32.const 0x03030303))
            (i32.store (i32.const 928) (i32.const 0x04040404))
            (i32.store (i32.const 932) (i32.const 0xeeee5555))
            (i32.store (i32.const 936) (i32.const 0xffff6666))
            (call $expect (call $wbuf (local.get $dst) (i32.const 0) (i32.const 900) (i32.const 40)) (i32.const 0)))
        (func (export "wasos_frame") (param i32)
            (local $k i32)
            (local.set $k (global.get $step))
            (global.set $step (i32.add (local.get $k) (i32.const 1)))
            ;; step 0: copia pequeña (16 B) de src[8..24] -> dst[16..32].
            (if (i32.eq (local.get $k) (i32.const 0)) (then
                (call $expect (call $cbuf (global.get $src) (i32.const 8) (global.get $dst) (i32.const 16) (i32.const 16)) (i32.const 0))))
            ;; step 1: copia grande (65536 B) de src[0..65536] -> dst[0..65536] tras verificar step 0.
            (if (i32.eq (local.get $k) (i32.const 1)) (then
                ;; Verificar destino con centinelas intactos alrededor de [16..32].
                (call $expect (call $rbuf (global.get $dst) (i32.const 0) (i32.const 1024) (i32.const 40)) (i32.const 0))
                (call $expect (i32.load (i32.const 1024)) (i32.const 0xaaaa1111))
                (call $expect (i32.load (i32.const 1036)) (i32.const 0xdddd4444))
                ;; src[2] = 0x1000 + 2*17 = 0x1022, src[3] = 0x1033, src[4] = 0x1044, src[5] = 0x1055.
                (call $expect (i32.load (i32.const 1040)) (i32.const 0x1022))
                (call $expect (i32.load (i32.const 1044)) (i32.const 0x1033))
                (call $expect (i32.load (i32.const 1048)) (i32.const 0x1044))
                (call $expect (i32.load (i32.const 1052)) (i32.const 0x1055))
                (call $expect (i32.load (i32.const 1056)) (i32.const 0xeeee5555))
                (call $expect (i32.load (i32.const 1060)) (i32.const 0xffff6666))
                ;; Verificar que el origen sigue intacto.
                (call $expect (call $rbuf (global.get $src) (i32.const 8) (i32.const 1100) (i32.const 16)) (i32.const 0))
                (call $expect (i32.load (i32.const 1100)) (i32.const 0x1022))
                (call $expect (i32.load (i32.const 1112)) (i32.const 0x1055))))
            ;; step 2: solo una copia de 64 KiB para medir que el tráfico de control no crece.
            (if (i32.eq (local.get $k) (i32.const 2)) (then
                (call $expect (call $cbuf (global.get $src) (i32.const 0) (global.get $dst) (i32.const 0) (i32.const 65536)) (i32.const 0))))))"#,
        sh_esc = esc(sh),
        sh_len = sh.len(),
        ent_esc = esc(entry),
        ent_len = entry.len(),
        cmd_esc = esc(&cmd),
        cmd_len = cmd.len(),
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();

    // Medir step 0 (copia de 16 B).
    #[cfg(debug_assertions)]
    {
        wasos_app::Host::sample_gpu_bridge(true);
        wasos_gpu::ProcessGpuService::sample_ipc(true);
    }
    host.step_interactive_session(s, app, surf, 16, 16).unwrap();
    #[cfg(debug_assertions)]
    let (bridge_small, ipc_small) = (
        wasos_app::Host::sample_gpu_bridge(false).unwrap(),
        wasos_gpu::ProcessGpuService::sample_ipc(false).unwrap(),
    );

    // step 1: validación de origen, destino y centinelas.
    host.step_interactive_session(s, app, surf, 16, 32).unwrap();

    // Medir step 2 (copia de 64 KiB = 4096x más grande).
    #[cfg(debug_assertions)]
    {
        wasos_app::Host::sample_gpu_bridge(true);
        wasos_gpu::ProcessGpuService::sample_ipc(true);
    }
    host.step_interactive_session(s, app, surf, 16, 48).unwrap();
    #[cfg(debug_assertions)]
    {
        let (bridge_big, ipc_big) = (
            wasos_app::Host::sample_gpu_bridge(false).unwrap(),
            wasos_gpu::ProcessGpuService::sample_ipc(false).unwrap(),
        );
        eprintln!(
            "GQ10 copy_buffer: 16B bridge={bridge_small:?} ipc=({}, {}), 64KiB bridge={bridge_big:?} ipc=({}, {})",
            ipc_small.0, ipc_small.1, ipc_big.0, ipc_big.1
        );
        assert_eq!(bridge_small, (1, 20));
        assert_eq!(bridge_big, bridge_small);
        assert_eq!(ipc_small.0, 1);
        assert_eq!(ipc_small.1, 40);
        assert_eq!(ipc_big.0, ipc_small.0);
        assert_eq!(ipc_big.1, ipc_small.1);
    }

    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gq10_buffer_alias_attack() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab_a = host
        .open_tab(VerifiedOrigin::local("gq10-owner-a").unwrap())
        .unwrap();
    let sa = host.tab_session(tab_a).unwrap();
    let surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab_a).unwrap();

    let tab_b = host
        .open_tab(VerifiedOrigin::local("gq10-owner-b").unwrap())
        .unwrap();
    let sb = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_b).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab_a).unwrap();

    let wat_a = r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_copy" (func $gpu_copy (param i64 i64 i32 i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (global $next_req (mut i64) (i64.const 1))
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 16640) (local.get $u))
            (i32.store (i32.const 16644) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 16640) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $cbuf (param $s i32) (param $so i32) (param $d i32) (param $do i32) (param $len i32) (result i32)
            (i32.store (i32.const 16640) (local.get $so))
            (i32.store (i32.const 16644) (local.get $do))
            (i32.store (i32.const 16648) (local.get $len))
            (call $gpu_copy (i64.extend_i32_u (local.get $s)) (i64.extend_i32_u (local.get $d)) (i32.const 16640) (i32.const 12)))
        (func $rbuf (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i32)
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
        (func (export "wasos_init") (param i32 i32)
            (local $src i32) (local $dst i32) (local $vbuf i32)
            (local.set $src (call $buf (i32.const 4) (i32.const 32)))
            (local.set $dst (call $buf (i32.const 4) (i32.const 32)))
            (local.set $vbuf (call $buf (i32.const 1) (i32.const 32)))
            (call $expect (local.get $src) (i32.const 1))
            (call $expect (local.get $dst) (i32.const 2))
            (i32.store (i32.const 0) (i32.const 0x11111111))
            (i32.store (i32.const 4) (i32.const 0x22222222))
            (call $expect (call $wbuf (local.get $src) (i32.const 0) (i32.const 0) (i32.const 8)) (i32.const 0))
            (i32.store (i32.const 16) (i32.const 0xdeadbeef))
            (i32.store (i32.const 20) (i32.const 0xcafebabe))
            (call $expect (call $wbuf (local.get $dst) (i32.const 0) (i32.const 16) (i32.const 8)) (i32.const 0))

            ;; Solapamiento prohibido (mismo handle).
            (call $expect (call $cbuf (local.get $dst) (i32.const 0) (local.get $dst) (i32.const 4) (i32.const 8)) (i32.const -1))
            (call $expect (call $cbuf (local.get $dst) (i32.const 0) (local.get $dst) (i32.const 16) (i32.const 8)) (i32.const -1))
            ;; Rango desbordado y fuera de tamaño.
            (call $expect (call $cbuf (local.get $src) (i32.const 0x7ffffffc) (local.get $dst) (i32.const 0) (i32.const 8)) (i32.const -1))
            (call $expect (call $cbuf (local.get $src) (i32.const 0) (local.get $dst) (i32.const 28) (i32.const 8)) (i32.const -1))
            (call $expect (call $cbuf (local.get $src) (i32.const 28) (local.get $dst) (i32.const 0) (i32.const 8)) (i32.const -1))
            ;; Alineación inválida y tamaño cero.
            (call $expect (call $cbuf (local.get $src) (i32.const 2) (local.get $dst) (i32.const 0) (i32.const 4)) (i32.const -1))
            (call $expect (call $cbuf (local.get $src) (i32.const 0) (local.get $dst) (i32.const 2) (i32.const 4)) (i32.const -1))
            (call $expect (call $cbuf (local.get $src) (i32.const 0) (local.get $dst) (i32.const 0) (i32.const 6)) (i32.const -1))
            (call $expect (call $cbuf (local.get $src) (i32.const 0) (local.get $dst) (i32.const 0) (i32.const 0)) (i32.const -1))
            ;; Uso de origen sin COPY_SRC (Vertex buffer).
            (call $expect (call $cbuf (local.get $vbuf) (i32.const 0) (local.get $dst) (i32.const 0) (i32.const 8)) (i32.const -1))

            ;; Destino intacto.
            (call $expect (call $rbuf (local.get $dst) (i32.const 0) (i32.const 64) (i32.const 8)) (i32.const 0))
            (call $expect (i32.load (i32.const 64)) (i32.const 0xdeadbeef))
            (call $expect (i32.load (i32.const 68)) (i32.const 0xcafebabe)))
        (func (export "wasos_frame") (param i32)
            (call $expect (call $rbuf (i32.const 2) (i32.const 0) (i32.const 64) (i32.const 8)) (i32.const 0))
            (call $expect (i32.load (i32.const 64)) (i32.const 0xdeadbeef))
            (call $expect (i32.load (i32.const 68)) (i32.const 0xcafebabe))))"#;
    let wasm_a = wat::parse_str(wat_a).unwrap();
    let app_a = host.spawn_abi_app(sa, &wasm_a, 32, 32).unwrap();
    host.step_interactive_session(sa, app_a, surf_a, 16, 16)
        .unwrap();

    // Sesión B intenta copiar desde/hacia recursos de sesión A -> -1 (InvalidArg, handle ausente en tabla de sesión B).
    let wat_b = r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_copy" (func $gpu_copy (param i64 i64 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 512) (local.get $u))
            (i32.store (i32.const 516) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 512) (i32.const 8))))
        (func $cbuf (param $s i32) (param $so i32) (param $d i32) (param $do i32) (param $len i32) (result i32)
            (i32.store (i32.const 512) (local.get $so))
            (i32.store (i32.const 516) (local.get $do))
            (i32.store (i32.const 520) (local.get $len))
            (call $gpu_copy (i64.extend_i32_u (local.get $s)) (i64.extend_i32_u (local.get $d)) (i32.const 512) (i32.const 12)))
        (func (export "wasos_init") (param i32 i32)
            (local $own i32)
            (local.set $own (call $buf (i32.const 4) (i32.const 32)))
            (if (i32.ne (call $cbuf (i32.const 1) (i32.const 0) (local.get $own) (i32.const 0) (i32.const 8)) (i32.const -1))
                (then unreachable))
            (if (i32.ne (call $cbuf (local.get $own) (i32.const 0) (i32.const 2) (i32.const 0) (i32.const 8)) (i32.const -1))
                (then unreachable)))
        (func (export "wasos_frame") (param i32)))"#;
    let wasm_b = wat::parse_str(wat_b).unwrap();
    host.activate_tab(tab_b).unwrap();
    let app_b = host.spawn_abi_app(sb, &wasm_b, 32, 32).unwrap();
    host.step_interactive_session(sb, app_b, surf_b, 16, 16)
        .unwrap();

    // Volver a leer dst de A y confirmar que el ataque de B no lo alteró.
    host.activate_tab(tab_a).unwrap();
    host.step_interactive_session(sa, app_a, surf_a, 16, 32)
        .unwrap();

    host.close_tab(tab_b).unwrap();
    host.close_tab(tab_a).unwrap();
    host.shutdown();
}
