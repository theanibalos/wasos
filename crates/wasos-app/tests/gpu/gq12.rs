use std::path::{Path, PathBuf};
use wasos_protocol::{
    AppRoute, GPU_MAX_ASYNC_READS_PER_SESSION, GpuEffectiveCaps, GpuReadId, GpuTextureFormat, Rect,
    VerifiedOrigin,
};

fn helper_binary() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let bin = target_dir.join("wasos-media-helper");
    if !bin.is_file() {
        let st = std::process::Command::new("bash")
            .current_dir(&root)
            .arg("scripts/build-media-helper.sh")
            .status()
            .expect("ejecutar scripts/build-media-helper.sh");
        assert!(st.success(), "falló scripts/build-media-helper.sh");
    }
    bin
}

fn generate_solid_mp4(dir: &Path, name: &str, color: &str) -> PathBuf {
    let out = dir.join(name);
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:s=64x64:r=25"),
            "-t",
            "1",
            "-c:v",
            "libx264",
            "-threads:v",
            "1",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
        ])
        .arg(&out)
        .status()
        .expect("ejecutar ffmpeg para MP4 sólido");
    assert!(st.success(), "ffmpeg falló generando {name}");
    out
}

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

#[test]
fn gq12_texture_export() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq12-export").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    // Textura RGBA8 8x8 rellena con centinela (0xee, 0xdd, 0xcc, 0xaa).
    // Recorte impar 3x5 en (x=2, y=1) con RGB y alfa distintos por fila/columna.
    let mut rgba_full = vec![0u8; 8 * 8 * 4];
    let mut rgba_expected = Vec::with_capacity(3 * 5 * 4);
    for y in 0..8usize {
        for x in 0..8usize {
            let idx = (y * 8 + x) * 4;
            if (2..5).contains(&x) && (1..6).contains(&y) {
                let lx = x - 2;
                let ly = y - 1;
                let px = [
                    (10 + lx * 70 + ly * 3) as u8,
                    (20 + ly * 45 + lx * 5) as u8,
                    (30 + lx * 29 + ly * 17) as u8,
                    (0x11 + ly * 0x33 + lx * 0x0d) as u8,
                ];
                rgba_full[idx..idx + 4].copy_from_slice(&px);
                rgba_expected.extend_from_slice(&px);
            } else {
                rgba_full[idx..idx + 4].copy_from_slice(&[0xee, 0xdd, 0xcc, 0xaa]);
            }
        }
    }
    assert_eq!(rgba_expected.len(), 60);

    // Textura R8 8x8 rellena con 0x99. Recorte impar 5x3 en (x=1, y=2).
    let mut r8_full = vec![0x99u8; 8 * 8];
    let mut r8_expected = Vec::with_capacity(5 * 3);
    for y in 0..8usize {
        for x in 0..8usize {
            if (1..6).contains(&x) && (2..5).contains(&y) {
                let v = (0x20 + (y - 2) * 0x30 + (x - 1) * 0x0b) as u8;
                r8_full[y * 8 + x] = v;
                r8_expected.push(v);
            }
        }
    }
    assert_eq!(r8_expected.len(), 15);

    let wat = format!(
        r#"(module
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_caps" (func $caps (param i32 i32) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "io_cancel" (func $io_cancel (param i64) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 512) "{rgba_full_esc}")
        (data (i32.const 1024) "{r8_full_esc}")
        (data (i32.const 1536) "{rgba_exp_esc}")
        (data (i32.const 1792) "{r8_exp_esc}")
        (global $rid_rgba (mut i64) (i64.const 0))
        (global $rid_r8 (mut i64) (i64.const 0))
        (global $rid_short (mut i64) (i64.const 0))
        (global $got_r1 (mut i32) (i32.const 0))
        (global $got_r2 (mut i32) (i32.const 0))
        (global $got_short (mut i32) (i32.const 0))
        (global $done (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
        (func $expect_i32 (param i32 i32)
            (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func $expect_i64 (param i64 i64)
            (if (i64.ne (local.get 0) (local.get 1)) (then unreachable)))
        ;; 16384: SQ (64B), 16512: CQ (32B), 16640: desc/meta
        (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 16640) (local.get $w))
            (i32.store (i32.const 16644) (local.get $h))
            (i32.store (i32.const 16648) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 2) (i32.const 16640) (i32.const 12))))
        (func $rt (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 16640) (local.get $w))
            (i32.store (i32.const 16644) (local.get $h))
            (i32.store (i32.const 16648) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 3) (i32.const 16640) (i32.const 12))))
        (func $wtex (param $h i32) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
            (i32.store (i32.const 16640) (local.get $bpr))
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 16640) (i32.const 4)))
        (func $submit_rtex (param $h i32) (param $x i32) (param $y i32) (param $w i32) (param $ht i32) (param $out_ptr i32) (param $out_cap i32) (result i64)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 16384) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 16384) (local.get $req))
            (i32.store16 (i32.const 16392) (i32.const 51))
            (i64.store (i32.const 16400) (i64.extend_i32_u (local.get $h)))
            (i64.store (i32.const 16416) (i64.or (i64.extend_i32_u (local.get $x)) (i64.shl (i64.extend_i32_u (local.get $y)) (i64.const 32))))
            (i64.store (i32.const 16424) (i64.or (i64.extend_i32_u (local.get $w)) (i64.shl (i64.extend_i32_u (local.get $ht)) (i64.const 32))))
            (i32.store (i32.const 16440) (local.get $out_ptr))
            (i32.store (i32.const 16444) (local.get $out_cap))
            (local.set $rc (call $io_submit (i32.const 16384) (i32.const 1)))
            (if (i32.ne (local.get $rc) (i32.const 1)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (local.get $req))
        (func $rtex_err (param $h i32) (param $x i32) (param $y i32) (param $w i32) (param $ht i32) (result i64)
            (local $req i64)
            (local.set $req (call $submit_rtex (local.get $h) (local.get $x) (local.get $y) (local.get $w) (local.get $ht) (i32.const 2052) (i32.const 256)))
            (if (i64.le_s (local.get $req) (i64.const 0)) (then (return (local.get $req))))
            (if (i32.ne (call $io_poll (i32.const 16512) (i32.const 1)) (i32.const 1)) (then (return (i64.const -5))))
            (i64.extend_i32_s (i32.load (i32.const 16520))))
        (func $fill_sentinel (param $ptr i32) (param $words i32)
            (local $i i32)
            (loop $l
                (i32.store (i32.add (local.get $ptr) (i32.shl (local.get $i) (i32.const 2))) (i32.const 0xdeadbeef))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $l (i32.lt_u (local.get $i) (local.get $words)))))
        (func (export "wasos_init") (param i32 i32)
            (local $t_rgba i32) (local $t_r8 i32) (local $t_depth i32)
            (local $r1 i64) (local $r2 i64) (local $rs i64)
            ;; Comprobar bit OP_TEXTURE_EXPORT en gpu_caps.
            (call $expect_i32 (call $caps (i32.const 0) (i32.const {caps_bytes})) (i32.const {caps_bytes}))
            (if (i32.eqz (i32.and (i32.load (i32.const 0)) (i32.const {op_export}))) (then unreachable))

            ;; Crear texturas RGBA8, R8 y Depth32Float.
            (local.set $t_rgba (call $tex (i32.const 8) (i32.const 8) (i32.const {fmt_rgba})))
            (if (i32.le_s (local.get $t_rgba) (i32.const 0)) (then unreachable))
            (local.set $t_r8 (call $tex (i32.const 8) (i32.const 8) (i32.const {fmt_r8})))
            (if (i32.le_s (local.get $t_r8) (i32.const 0)) (then unreachable))
            (local.set $t_depth (call $rt (i32.const 8) (i32.const 8) (i32.const {fmt_depth})))
            (if (i32.le_s (local.get $t_depth) (i32.const 0)) (then unreachable))

            (call $expect_i32 (call $wtex (local.get $t_rgba) (i32.const 32) (i32.const 512) (i32.const 256)) (i32.const 0))
            (call $expect_i32 (call $wtex (local.get $t_r8) (i32.const 8) (i32.const 1024) (i32.const 64)) (i32.const 0))

            ;; Validaciones previas: Depth32Float, fuera de rango, desbordamiento, dimensiones cero o negativas.
            (call $expect_i64 (call $rtex_err (local.get $t_depth) (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 2)) (i64.const -1))
            (call $expect_i64 (call $rtex_err (local.get $t_rgba) (i32.const 6) (i32.const 0) (i32.const 3) (i32.const 1)) (i64.const -1))
            (call $expect_i64 (call $rtex_err (local.get $t_rgba) (i32.const 0) (i32.const 6) (i32.const 1) (i32.const 3)) (i64.const -1))
            (call $expect_i64 (call $rtex_err (local.get $t_rgba) (i32.const 0x7ffffff0) (i32.const 0) (i32.const 32) (i32.const 1)) (i64.const -1))
            (call $expect_i64 (call $rtex_err (local.get $t_rgba) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1)) (i64.const -1))
            (call $expect_i64 (call $rtex_err (local.get $t_rgba) (i32.const -1) (i32.const 0) (i32.const 1) (i32.const 1)) (i64.const -1))
            (call $expect_i64 (call $rtex_err (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1) (i32.const 1)) (i64.const -1))

            ;; Centinelas alrededor de los buffers destino (2048..2560 y 3072..3584).
            (call $fill_sentinel (i32.const 2048) (i32.const 128))
            (call $fill_sentinel (i32.const 3072) (i32.const 128))

            ;; Lanzar exportaciones de recorte impar (3x5 RGBA8 y 5x3 R8) + destino corto (59 < 60).
            (local.set $r1 (call $submit_rtex (local.get $t_rgba) (i32.const 2) (i32.const 1) (i32.const 3) (i32.const 5) (i32.const 2052) (i32.const 256)))
            (if (i64.le_s (local.get $r1) (i64.const 0)) (then unreachable))
            (local.set $r2 (call $submit_rtex (local.get $t_r8) (i32.const 1) (i32.const 2) (i32.const 5) (i32.const 3) (i32.const 3076) (i32.const 256)))
            (if (i64.le_s (local.get $r2) (local.get $r1)) (then unreachable))
            (local.set $rs (call $submit_rtex (local.get $t_rgba) (i32.const 2) (i32.const 1) (i32.const 3) (i32.const 5) (i32.const 2300) (i32.const 59)))
            (if (i64.le_s (local.get $rs) (local.get $r2)) (then unreachable))
            (global.set $rid_rgba (local.get $r1))
            (global.set $rid_r8 (local.get $r2))
            (global.set $rid_short (local.get $rs)))
        (func (export "wasos_frame") (param i32)
            (local $got i32) (local $cid i64) (local $st i32) (local $val i32) (local $i i32)
            (if (i32.eq (global.get $done) (i32.const 0))
                (then
                    (block $poll_done
                        (loop $poll_lp
                            (local.set $got (call $io_poll (i32.const 16512) (i32.const 1)))
                            (if (i32.lt_s (local.get $got) (i32.const 0)) (then unreachable))
                            (br_if $poll_done (i32.eq (local.get $got) (i32.const 0)))
                            (local.set $cid (i64.load (i32.const 16512)))
                            (local.set $st (i32.load (i32.const 16520)))
                            (local.set $val (i32.wrap_i64 (i64.load (i32.const 16528))))
                            (if (i64.eq (local.get $cid) (global.get $rid_short))
                                (then
                                    ;; Destino corto (59 < 60) debe rechazarse con -1 sin tocar centinelas.
                                    (call $expect_i32 (local.get $st) (i32.const -1))
                                    (call $expect_i32 (i32.load (i32.const 2300)) (i32.const 0xdeadbeef))
                                    (global.set $got_short (i32.const 1))))
                            (if (i64.eq (local.get $cid) (global.get $rid_rgba))
                                (then
                                    ;; Recoger RGBA8 3x5 compacto (exactamente 60 B, sin padding de 256 B por fila).
                                    (call $expect_i32 (local.get $st) (i32.const 0))
                                    (call $expect_i32 (local.get $val) (i32.const 60))
                                    (call $expect_i32 (i32.load (i32.const 2048)) (i32.const 0xdeadbeef))
                                    (call $expect_i32 (i32.load (i32.const 2112)) (i32.const 0xdeadbeef))
                                    (local.set $i (i32.const 0))
                                    (loop $cmp_rgba
                                        (call $expect_i32
                                            (i32.load8_u (i32.add (i32.const 2052) (local.get $i)))
                                            (i32.load8_u (i32.add (i32.const 1536) (local.get $i))))
                                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                        (br_if $cmp_rgba (i32.lt_u (local.get $i) (i32.const 60))))
                                    ;; No permitir cancelar/reutilizar tras completar.
                                    (call $expect_i32 (call $io_cancel (global.get $rid_rgba)) (i32.const -3))
                                    (global.set $got_r1 (i32.const 1))))
                            (if (i64.eq (local.get $cid) (global.get $rid_r8))
                                (then
                                    ;; Recoger R8 5x3 compacto (exactamente 15 B).
                                    (call $expect_i32 (local.get $st) (i32.const 0))
                                    (call $expect_i32 (local.get $val) (i32.const 15))
                                    (call $expect_i32 (i32.load (i32.const 3072)) (i32.const 0xdeadbeef))
                                    (call $expect_i32 (i32.load (i32.const 3092)) (i32.const 0xdeadbeef))
                                    (local.set $i (i32.const 0))
                                    (loop $cmp_r8
                                        (call $expect_i32
                                            (i32.load8_u (i32.add (i32.const 3076) (local.get $i)))
                                            (i32.load8_u (i32.add (i32.const 1792) (local.get $i))))
                                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                        (br_if $cmp_r8 (i32.lt_u (local.get $i) (i32.const 15))))
                                    (call $expect_i32 (call $io_cancel (global.get $rid_r8)) (i32.const -3))
                                    (global.set $got_r2 (i32.const 1))))
                            (br $poll_lp)))
                    (if (i32.and (i32.and (global.get $got_r1) (global.get $got_r2)) (global.get $got_short))
                        (then (global.set $done (i32.const 1))))))
            (i32.store8 (i32.const 4000) (global.get $done))
            (i32.store8 (i32.const 4001) (i32.const 255))
            (i32.store8 (i32.const 4002) (i32.const 0))
            (i32.store8 (i32.const 4003) (i32.const 255))
            (drop (call $present (i32.const 4000) (i32.const 1) (i32.const 1)))))"#,
        rgba_full_esc = esc(&rgba_full),
        r8_full_esc = esc(&r8_full),
        rgba_exp_esc = esc(&rgba_expected),
        r8_exp_esc = esc(&r8_expected),
        caps_bytes = GpuEffectiveCaps::BYTES,
        op_export = GpuEffectiveCaps::OP_TEXTURE_EXPORT,
        fmt_rgba = GpuTextureFormat::Rgba8Unorm as u32,
        fmt_r8 = GpuTextureFormat::R8Unorm as u32,
        fmt_depth = GpuTextureFormat::Depth32Float as u32,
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
            assert_eq!(px[1], 255);
            done = true;
            break;
        }
    }
    assert!(done, "gq12_texture_export no completó las exportaciones");
    host.close_gpu_session(s);
    assert_eq!(host.gpu_session_vram_bytes(s).unwrap(), 0);
    host.destroy_abi_app(s, app).unwrap();
    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gq12_revoked_export_attack() {
    let dir = std::env::temp_dir().join(format!("wasos-gq12-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_solid_mp4(&dir, "green.mp4", "green");
    let helper = helper_binary();

    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let origin_a = VerifiedOrigin::local("gq12-revoke-a").unwrap();
    let tab_a = host.open_tab(origin_a.clone()).unwrap();
    let sa = host.tab_session(tab_a).unwrap();
    let nav_gen = host
        .host_navigate(sa, origin_a, AppRoute::parse("/gq12.wasm").unwrap())
        .unwrap()
        .generation;
    let (_pb, src_handle) = host
        .media_open_mp4_fixture(sa, nav_gen, &mp4, &helper)
        .unwrap();
    let surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab_a).unwrap();

    // Sesión A:
    // 1. Prueba exportar un plano de vídeo prestado real -> debe rechazarse con -5.
    // 2. Llena los 8 slots de exportación, comprueba rechazo del 9º (-4), cancela 1 y recupera cupo.
    // 3. Presenta 2x1 RGBA: [phase, tex_id, 0, 255] + r0 (u32 LE) para que el host revoque en vuelo.
    let wat_a = format!(
        r#"(module
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v1" "media_ctrl" (func $mctrl (param i64 i32 i64 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "io_cancel" (func $rcancel (param i64) (result i32)))
        (memory (export "memory") 1)
        (global $tex_id (mut i32) (i32.const 0))
        (global $mh (mut i64) (i64.const 0))
        (global $r0 (mut i64) (i64.const 0))
        (global $r_revoked (mut i64) (i64.const 0))
        (global $phase (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
        (func $expect_i32 (param i32 i32)
            (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func $expect_i64 (param i64 i64)
            (if (i64.ne (local.get 0) (local.get 1)) (then unreachable)))
        ;; 16384: SQ (64B), 16512: CQ (32B), 16640: desc/meta
        (func $mopen (param $src i64) (result i64)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 16384) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 16384) (local.get $req))
            (i32.store16 (i32.const 16392) (i32.const 40))
            (i64.store (i32.const 16400) (local.get $src))
            (local.set $rc (call $io_submit (i32.const 16384) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (if (i32.ne (call $io_poll (i32.const 16512) (i32.const 1)) (i32.const 1)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 16520)) (i32.const 0))
                (then (return (i64.extend_i32_s (i32.load (i32.const 16520))))))
            (i64.load (i32.const 16528)))
        (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 16640) (local.get $w))
            (i32.store (i32.const 16644) (local.get $h))
            (i32.store (i32.const 16648) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 2) (i32.const 16640) (i32.const 12))))
        (func $wtex (param $h i32) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
            (i32.store (i32.const 16640) (local.get $bpr))
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 16640) (i32.const 4)))
        (func $submit_rtex (param $h i32) (param $x i32) (param $y i32) (param $w i32) (param $ht i32) (param $out_ptr i32) (param $out_cap i32) (result i64)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 16384) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 16384) (local.get $req))
            (i32.store16 (i32.const 16392) (i32.const 51))
            (i64.store (i32.const 16400) (i64.extend_i32_u (local.get $h)))
            (i64.store (i32.const 16416) (i64.or (i64.extend_i32_u (local.get $x)) (i64.shl (i64.extend_i32_u (local.get $y)) (i64.const 32))))
            (i64.store (i32.const 16424) (i64.or (i64.extend_i32_u (local.get $w)) (i64.shl (i64.extend_i32_u (local.get $ht)) (i64.const 32))))
            (i32.store (i32.const 16440) (local.get $out_ptr))
            (i32.store (i32.const 16444) (local.get $out_cap))
            (local.set $rc (call $io_submit (i32.const 16384) (i32.const 1)))
            (if (i32.ne (local.get $rc) (i32.const 1)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (local.get $req))
        (func (export "wasos_init") (param i32 i32)
            (local $t i32) (local $mh i64)
            (local.set $t (call $tex (i32.const 4) (i32.const 4) (i32.const {fmt_rgba})))
            (if (i32.le_s (local.get $t) (i32.const 0)) (then unreachable))
            (global.set $tex_id (local.get $t))
            (call $expect_i32 (call $wtex (local.get $t) (i32.const 16) (i32.const 2048) (i32.const 64)) (i32.const 0))

            ;; Abrir vídeo real; el plano prestado y los 8 slots se probarán en wasos_frame.
            (local.set $mh (call $mopen (i64.const {src_handle})))
            (if (i64.le_s (local.get $mh) (i64.const 0)) (then unreachable))
            (global.set $mh (local.get $mh))

            ;; Centinelas donde nunca debe escribirse tras revocar.
            (i32.store (i32.const 3000) (i32.const 0xdeadbeef))
            (i32.store (i32.const 3004) (i32.const 0xdeadbeef)))
        (func (export "wasos_frame") (param i32)
            (local $plane_y i32) (local $i i32) (local $id i64) (local $last i64) (local $got i32)
            (if (i32.eq (global.get $phase) (i32.const 0))
                (then
                    (if (i32.eq (call $mctrl (global.get $mh) (i32.const 4) (i64.const 0) (i32.const 1024) (i32.const 20)) (i32.const 1))
                        (then
                            (local.set $plane_y (i32.load (i32.const 1024)))
                            (if (i32.le_s (local.get $plane_y) (i32.const 0)) (then unreachable))
                            (local.set $id (call $submit_rtex (local.get $plane_y) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4) (i32.const 3000) (i32.const 64)))
                            (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
                            (call $expect_i32 (call $io_poll (i32.const 16512) (i32.const 1)) (i32.const 1))
                            (call $expect_i64 (i64.load (i32.const 16512)) (local.get $id))
                            (call $expect_i32 (i32.load (i32.const 16520)) (i32.const -2))

                            ;; Llenar los 8 slots de exportación, verificar rechazo del 9º (-4), cancelar 1 y re-reservar.
                            (local.set $i (i32.const 0))
                            (loop $fill
                                (local.set $id (call $submit_rtex (global.get $tex_id) (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 2) (i32.const 3000) (i32.const 16)))
                                (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
                                (if (i32.eq (local.get $i) (i32.const 0)) (then (global.set $r0 (local.get $id))))
                                (local.set $last (local.get $id))
                                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                                (br_if $fill (i32.lt_u (local.get $i) (i32.const {max_reads}))))
                            (local.set $id (call $submit_rtex (global.get $tex_id) (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 2) (i32.const 3000) (i32.const 16)))
                            (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
                            (call $expect_i32 (call $io_poll (i32.const 16512) (i32.const 1)) (i32.const 1))
                            (call $expect_i64 (i64.load (i32.const 16512)) (local.get $id))
                            (call $expect_i32 (i32.load (i32.const 16520)) (i32.const -4))
                            (call $expect_i32 (call $rcancel (local.get $last)) (i32.const 0))
                            (call $expect_i32 (call $io_poll (i32.const 16512) (i32.const 1)) (i32.const 1))
                            (call $expect_i64 (i64.load (i32.const 16512)) (local.get $last))
                            (call $expect_i32 (i32.load (i32.const 16520)) (i32.const -6))
                            (if (i32.ge_s (call $rcancel (local.get $last)) (i32.const 0)) (then unreachable))
                            (local.set $id (call $submit_rtex (global.get $tex_id) (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 2) (i32.const 3000) (i32.const 16)))
                            (if (i64.le_s (local.get $id) (local.get $last)) (then unreachable))
                            (global.set $r_revoked (local.get $id))
                            (global.set $phase (i32.const 1)))))
                (else
                    (if (i32.eq (global.get $phase) (i32.const 1))
                        (then
                            ;; El host canceló r0 y cerró la sesión GPU entre este frame y el anterior.
                            (block $drain_done
                                (loop $drain
                                    (local.set $got (call $io_poll (i32.const 16512) (i32.const 1)))
                                    (if (i32.lt_s (local.get $got) (i32.const 0)) (then unreachable))
                                    (br_if $drain_done (i32.eq (local.get $got) (i32.const 0)))
                                    (if (i32.ge_s (i32.load (i32.const 16520)) (i32.const 0)) (then unreachable))
                                    (br $drain)))
                            (if (i32.ge_s (call $rcancel (global.get $r0)) (i32.const 0)) (then unreachable))
                            (if (i32.ge_s (call $rcancel (global.get $r_revoked)) (i32.const 0)) (then unreachable))
                            (call $expect_i32 (i32.load (i32.const 3000)) (i32.const 0xdeadbeef))
                            (call $expect_i32 (i32.load (i32.const 3004)) (i32.const 0xdeadbeef))
                            (global.set $phase (i32.const 2))))))
            (i32.store8 (i32.const 4000) (global.get $phase))
            (i32.store8 (i32.const 4001) (global.get $tex_id))
            (i32.store8 (i32.const 4002) (i32.const 0))
            (i32.store8 (i32.const 4003) (i32.const 255))
            (i32.store (i32.const 4004) (i32.const 1))
            (drop (call $present (i32.const 4000) (i32.const 2) (i32.const 1)))))"#,
        fmt_rgba = GpuTextureFormat::Rgba8Unorm as u32,
        src_handle = src_handle,
        max_reads = GPU_MAX_ASYNC_READS_PER_SESSION,
    );
    let wasm_a = wat::parse_str(wat_a).unwrap();
    let app_a = host.spawn_abi_app(sa, &wasm_a, 32, 32).unwrap();

    // Esperar hasta que el plano prestado real sea rechazado con -5.
    let mut observed = None;
    for i in 0..200 {
        let report = host
            .step_interactive_session(sa, app_a, surf_a, 16, 16 + i * 16)
            .unwrap();
        if let Some((_, _, px)) = report.presented
            && px[0] == 1
        {
            observed = Some((
                px[1] as u32,
                u32::from_le_bytes([px[4], px[5], px[6], px[7]]),
            ));
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (foreign_tex, r0) =
        observed.expect("gq12_revoked_export_attack no probó el plano prestado real");
    assert!(foreign_tex > 0);
    assert!(r0 > 0);

    // Sesión B intenta exportar la textura propia de sesión A -> debe rechazarse (< 0).
    let tab_b = host
        .open_tab(VerifiedOrigin::local("gq12-revoke-b").unwrap())
        .unwrap();
    let sb = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_b).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    let wat_b = format!(
        r#"(module
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "wasos_init") (param i32 i32)
            (memory.fill (i32.const 512) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 512) (i64.const 1))
            (i32.store16 (i32.const 520) (i32.const 51))
            (i64.store (i32.const 528) (i64.const {foreign_tex}))
            (i64.store (i32.const 544) (i64.const 0))
            (i64.store (i32.const 552) (i64.or (i64.const 1) (i64.shl (i64.const 1) (i64.const 32))))
            (i32.store (i32.const 568) (i32.const 1024))
            (i32.store (i32.const 572) (i32.const 16))
            (if (i32.ne (call $io_submit (i32.const 512) (i32.const 1)) (i32.const 1)) (then unreachable))
            (if (i32.ne (call $io_poll (i32.const 640) (i32.const 1)) (i32.const 1)) (then unreachable))
            (if (i32.ge_s (i32.load (i32.const 648)) (i32.const 0)) (then unreachable)))
        (func (export "wasos_frame") (param i32)
            (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))))"#
    );
    let wasm_b = wat::parse_str(wat_b).unwrap();
    let app_b = host.spawn_abi_app(sb, &wasm_b, 32, 32).unwrap();
    host.step_interactive_session(sb, app_b, surf_b, 16, 16)
        .unwrap();
    host.activate_tab(tab_a).unwrap();

    // Revocar en vuelo desde el host: cancelar r0 y cerrar la sesión GPU A completa.
    host.gpu_read_buffer_cancel(sa, GpuReadId(r0 as u64))
        .unwrap();
    host.close_gpu_session(sa);
    let report = host
        .step_interactive_session(sa, app_a, surf_a, 16, 9999)
        .unwrap();
    let px = report.presented.expect("frame tras revocación").2;
    assert_eq!(
        px[0], 2,
        "el guest no verificó el rechazo y conservación de centinelas tras revocar"
    );
    assert_eq!(host.gpu_session_vram_bytes(sa).unwrap(), 0);
    host.destroy_abi_app(sa, app_a).unwrap();
    host.destroy_abi_app(sb, app_b).unwrap();
    host.close_gpu_session(sb);
    host.close_tab(tab_a).unwrap();
    host.close_tab(tab_b).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);

    // Sesión C debe poder ocupar de nuevo los 8 slots (ninguna reserva huérfana).
    let tab_c = host
        .open_tab(VerifiedOrigin::local("gq12-revoke-c").unwrap())
        .unwrap();
    let sc = host.tab_session(tab_c).unwrap();
    let wat_c = format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (global $next_req (mut i64) (i64.const 1))
        (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 512) (local.get $w))
            (i32.store (i32.const 516) (local.get $h))
            (i32.store (i32.const 520) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 2) (i32.const 512) (i32.const 12))))
        (func $submit_rtex (param $t i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 1024) (local.get $req))
            (i32.store16 (i32.const 1032) (i32.const 51))
            (i64.store (i32.const 1040) (i64.extend_i32_u (local.get $t)))
            (i64.store (i32.const 1056) (i64.const 0))
            (i64.store (i32.const 1064) (i64.or (i64.const 2) (i64.shl (i64.const 2) (i64.const 32))))
            (i32.store (i32.const 1080) (i32.const 2048))
            (i32.store (i32.const 1084) (i32.const 16))
            (if (i32.ne (call $io_submit (i32.const 1024) (i32.const 1)) (i32.const 1)) (then unreachable))
            (local.get $req))
        (func (export "wasos_init") (param i32 i32)
            (local $t i32) (local $i i32) (local $id i64)
            (local.set $t (call $tex (i32.const 4) (i32.const 4) (i32.const {fmt_rgba})))
            (if (i32.le_s (local.get $t) (i32.const 0)) (then unreachable))
            (loop $fill
                (local.set $id (call $submit_rtex (local.get $t)))
                (if (i64.le_s (local.get $id) (i64.const 0)) (then unreachable))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $fill (i32.lt_u (local.get $i) (i32.const {max_reads}))))
            (local.set $id (call $submit_rtex (local.get $t)))
            (if (i32.ne (call $io_poll (i32.const 1152) (i32.const 1)) (i32.const 1)) (then unreachable))
            (if (i64.ne (i64.load (i32.const 1152)) (local.get $id)) (then unreachable))
            (if (i32.ne (i32.load (i32.const 1160)) (i32.const -4)) (then unreachable)))
        (func (export "wasos_frame") (param i32)
            (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))))"#,
        fmt_rgba = GpuTextureFormat::Rgba8Unorm as u32,
        max_reads = GPU_MAX_ASYNC_READS_PER_SESSION,
    );
    let wasm_c = wat::parse_str(wat_c).unwrap();
    let app_c = host.spawn_abi_app(sc, &wasm_c, 32, 32).unwrap();
    host.close_gpu_session(sc);
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    host.destroy_abi_app(sc, app_c).unwrap();
    host.close_tab(tab_c).unwrap();
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
