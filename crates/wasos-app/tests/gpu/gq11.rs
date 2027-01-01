use std::path::{Path, PathBuf};
use wasos_protocol::{
    AppRoute, GpuCommand, GpuHandle, GpuTextureFormat, Rect, VerifiedOrigin, encode_gpu_commands,
};

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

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

const SAMPLE_TEXEL_WGSL: &str = r#"
struct Uniform { coord: vec4u }
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: Uniform;
@vertex fn vs_main(@location(0) p: vec3f, @location(1) _uv: vec2f) -> @builtin(position) vec4f {
    return vec4f(p, 1.0);
}
@fragment fn fs_main() -> @location(0) vec4f {
    return textureLoad(tex, vec2i(i32(u.coord.x), i32(u.coord.y)), 0);
}
"#;

fn full_quad_pos3_uv2() -> Vec<u8> {
    let mut out = Vec::with_capacity(6 * 20);
    for (x, y) in [
        (-1.0_f32, -1.0_f32),
        (1.0, -1.0),
        (-1.0, 1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (1.0, 1.0),
    ] {
        for f in [x, y, 0.0, 0.0, 0.0] {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    out
}

fn draw_sample_cmds(pl: GpuHandle, bg: GpuHandle, vbuf: GpuHandle) -> Vec<u8> {
    encode_gpu_commands(&[
        GpuCommand::SetPipeline(pl),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: bg,
        },
        GpuCommand::SetVertexBuffer {
            slot: 0,
            buffer: vbuf,
        },
        GpuCommand::Draw {
            vertex_count: 6,
            first_vertex: 0,
            first_instance: 0,
            instance_count: 1,
        },
    ])
}

#[test]
fn gq11_texture_copy() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq11-copy").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let sh = SAMPLE_TEXEL_WGSL.as_bytes();
    let quad = full_quad_pos3_uv2();
    let draw = draw_sample_cmds(GpuHandle(7), GpuHandle(5), GpuHandle(3));
    // src (1): 8x8 azul (0,0,255,255). dst (2): 8x8 verde (0,255,0,255).
    // Copia 4x4 desde src(2,2) a dst(1,3) sin descargar píxeles al guest.
    let wat = format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_copy" (func $gpu_copy (param i64 i64 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{quad_esc}")
        (data (i32.const 1024) "{draw_esc}")
        (global $src (mut i32) (i32.const 0))
        (global $dst (mut i32) (i32.const 0))
        (global $ubuf (mut i32) (i32.const 0))
        (global $step (mut i32) (i32.const 0))
        ;; 16384: scratch desc/meta
        (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 16384) (local.get $w))
            (i32.store (i32.const 16388) (local.get $h))
            (i32.store (i32.const 16392) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 2) (i32.const 16384) (i32.const 12))))
        (func $wtex (param $h i32) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
            (i32.store (i32.const 16384) (local.get $bpr))
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 16384) (i32.const 4)))
        (func $ctex (param $s i32) (param $sx i32) (param $sy i32) (param $d i32) (param $dx i32) (param $dy i32) (param $w i32) (param $h i32) (result i32)
            (i32.store (i32.const 16384) (local.get $sx))
            (i32.store (i32.const 16388) (local.get $sy))
            (i32.store (i32.const 16392) (local.get $dx))
            (i32.store (i32.const 16396) (local.get $dy))
            (i32.store (i32.const 16400) (local.get $w))
            (i32.store (i32.const 16404) (local.get $h))
            (call $gpu_copy (i64.extend_i32_u (local.get $s)) (i64.extend_i32_u (local.get $d)) (i32.const 16384) (i32.const 24)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 16384) (local.get $u))
            (i32.store (i32.const 16388) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 16384) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $sh (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (func $bg (param $ptr i32) (param $cnt i32) (result i32)
            (local $i i32) (local $src i32) (local $dst i32)
            (memory.fill (i32.const 16384) (i32.const 0) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))
            (i32.store (i32.const 16384) (local.get $cnt))
            (local.set $i (i32.const 0))
            (block $done
                (loop $lp
                    (br_if $done (i32.ge_u (local.get $i) (local.get $cnt)))
                    (local.set $src (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 12))))
                    (local.set $dst (i32.add (i32.const 16388) (i32.mul (local.get $i) (i32.const 20))))
                    (i32.store (local.get $dst) (i32.load (local.get $src)))
                    (i32.store (i32.add (local.get $dst) (i32.const 4)) (i32.load (i32.add (local.get $src) (i32.const 4))))
                    (i32.store (i32.add (local.get $dst) (i32.const 8)) (i32.load (i32.add (local.get $src) (i32.const 8))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br $lp)))
            (i32.wrap_i64 (call $gpu_create (i32.const 4) (i32.const 16384) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))))
        (func $bgpl (param $sh i32) (param $lay i32) (param $fl i32) (param $bgs i32) (param $cnt i32) (result i32)
            (i32.store (i32.const 16384) (local.get $sh))
            (i32.store (i32.const 16388) (local.get $lay))
            (i32.store (i32.const 16392) (local.get $fl))
            (i32.store (i32.const 16396) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 16400) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (i32.wrap_i64 (call $gpu_create (i32.const 8) (i32.const 16384) (i32.add (i32.const 16) (i32.mul (local.get $cnt) (i32.const 4))))))
        (func $fill (param $ptr i32) (param $val i32)
            (local $i i32)
            (loop $l
                (i32.store (i32.add (local.get $ptr) (i32.shl (local.get $i) (i32.const 2))) (local.get $val))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $l (i32.lt_u (local.get $i) (i32.const 64)))))
        (func $pick (param $x i32) (param $y i32)
            (i32.store (i32.const 1700) (local.get $x))
            (i32.store (i32.const 1704) (local.get $y))
            (if (call $wbuf (global.get $ubuf) (i32.const 0) (i32.const 1700) (i32.const 16)) (then unreachable))
            (if (i32.wrap_i64 (call $sub (i32.const 1024) (i32.const {draw_len}) (i32.const 0))) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (local $src i32) (local $dst i32) (local $vb i32) (local $ub i32) (local $g i32) (local $s i32) (local $p i32)
            (local.set $src (call $tex (i32.const 8) (i32.const 8) (i32.const {rgba})))
            (local.set $dst (call $tex (i32.const 8) (i32.const 8) (i32.const {rgba})))
            (global.set $src (local.get $src))
            (global.set $dst (local.get $dst))
            (call $fill (i32.const 4096) (i32.const 0xffff0000)) ;; azul
            (call $fill (i32.const 8192) (i32.const 0xff00ff00)) ;; verde
            (if (call $wtex (local.get $src) (i32.const 32) (i32.const 4096) (i32.const 256)) (then unreachable))
            (if (call $wtex (local.get $dst) (i32.const 32) (i32.const 8192) (i32.const 256)) (then unreachable))
            ;; Pintar píxel único rojo en src(3,4) para verificar mapeo exacto de origen->destino (dst(2,5)).
            (i32.store (i32.add (i32.const 4096) (i32.mul (i32.add (i32.mul (i32.const 4) (i32.const 8)) (i32.const 3)) (i32.const 4))) (i32.const 0xff0000ff))
            (if (call $wtex (local.get $src) (i32.const 32) (i32.const 4096) (i32.const 256)) (then unreachable))

            (local.set $vb (call $buf (i32.const 1) (i32.const {quad_len})))
            (if (call $wbuf (local.get $vb) (i32.const 0) (i32.const 512) (i32.const {quad_len})) (then unreachable))
            (local.set $ub (call $buf (i32.const 2) (i32.const 16)))
            (global.set $ubuf (local.get $ub))

            (i32.store (i32.const 1536) (i32.const 0))
            (i32.store (i32.const 1540) (i32.const 4))
            (i32.store (i32.const 1544) (local.get $dst))
            (i32.store (i32.const 1548) (i32.const 1))
            (i32.store (i32.const 1552) (i32.const 1))
            (i32.store (i32.const 1556) (local.get $ub))
            (local.set $g (call $bg (i32.const 1536) (i32.const 2)))
            (local.set $s (call $sh (i32.const 0) (i32.const {sh_len})))
            (i32.store (i32.const 1600) (local.get $g))
            (local.set $p (call $bgpl (local.get $s) (i32.const 3) (i32.const 0) (i32.const 1600) (i32.const 1)))
            (if (i32.ne (local.get $p) (i32.const 7)) (then unreachable)))
        (func (export "wasos_frame") (param i32)
            (local $k i32)
            (local.set $k (global.get $step))
            (global.set $step (i32.add (local.get $k) (i32.const 1)))
            (if (i32.eq (local.get $k) (i32.const 0)) (then
                (if (call $ctex (global.get $src) (i32.const 2) (i32.const 2) (global.get $dst) (i32.const 1) (i32.const 3) (i32.const 4) (i32.const 4))
                    (then unreachable))))
            (if (i32.eq (local.get $k) (i32.const 1)) (then (call $pick (i32.const 1) (i32.const 3)))) ;; esquina copiada (azul)
            (if (i32.eq (local.get $k) (i32.const 2)) (then (call $pick (i32.const 2) (i32.const 5)))) ;; píxel rojo exacto src(3,4)->dst(2,5)
            (if (i32.eq (local.get $k) (i32.const 3)) (then (call $pick (i32.const 4) (i32.const 6)))) ;; esquina opuesta (azul)
            (if (i32.eq (local.get $k) (i32.const 4)) (then (call $pick (i32.const 0) (i32.const 3)))) ;; borde izq intacto (verde)
            (if (i32.eq (local.get $k) (i32.const 5)) (then (call $pick (i32.const 5) (i32.const 3)))) ;; borde der intacto (verde)
            (if (i32.eq (local.get $k) (i32.const 6)) (then (call $pick (i32.const 1) (i32.const 2)))) ;; borde sup intacto (verde)
            (if (i32.eq (local.get $k) (i32.const 7)) (then (call $pick (i32.const 1) (i32.const 7))))))"#,
        sh_esc = esc(sh),
        sh_len = sh.len(),
        quad_esc = esc(&quad),
        quad_len = quad.len(),
        draw_esc = esc(&draw),
        draw_len = draw.len(),
        rgba = GpuTextureFormat::Rgba8Unorm as u32,
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();

    // step 0: solo copy_texture (sin descarga al guest, tráfico de control fijo).
    #[cfg(debug_assertions)]
    {
        wasos_app::Host::sample_gpu_bridge(true);
        wasos_gpu::ProcessGpuService::sample_ipc(true);
    }
    host.step_interactive_session(s, app, surf, 16, 16).unwrap();
    #[cfg(debug_assertions)]
    {
        let bridge = wasos_app::Host::sample_gpu_bridge(false).unwrap();
        let ipc = wasos_gpu::ProcessGpuService::sample_ipc(false).unwrap();
        eprintln!(
            "GQ11 copy_texture: bridge={bridge:?} gpu_child_ctrl=({}, {})",
            ipc.0, ipc.1
        );
        assert_eq!(bridge, (1, 32));
        assert_eq!(ipc.0, 1);
        assert_eq!(ipc.1, 40);
    }

    let expected = [
        [0, 0, 255, 255], // (1,3) azul
        [255, 0, 0, 255], // (2,5) rojo exacto
        [0, 0, 255, 255], // (4,6) azul
        [0, 255, 0, 255], // (0,3) verde
        [0, 255, 0, 255], // (5,3) verde
        [0, 255, 0, 255], // (1,2) verde
        [0, 255, 0, 255], // (1,7) verde
    ];
    for (idx, exp) in expected.iter().enumerate() {
        host.step_interactive_session(s, app, surf, 16, 32 + idx as u64 * 16)
            .unwrap();
        let px = host.render_gpu_offscreen(s, 1, 1).unwrap();
        assert_eq!(px.as_slice(), exp.as_slice(), "fallo en step {}", idx + 1);
    }

    host.close_tab(tab).unwrap();
    host.shutdown();
}

#[test]
fn gq11_texture_owner_attack() {
    let dir = std::env::temp_dir().join(format!("wasos-gq11-attack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
    let helper = helper_binary();

    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let origin_a = VerifiedOrigin::local("gq11-owner-a").unwrap();
    let tab_a = host.open_tab(origin_a.clone()).unwrap();
    let sa = host.tab_session(tab_a).unwrap();
    let nav_gen = host
        .host_navigate(sa, origin_a, AppRoute::parse("/gq11.wasm").unwrap())
        .unwrap()
        .generation;
    let (_pb, src_handle) = host
        .media_open_mp4_fixture(sa, nav_gen, &mp4, &helper)
        .unwrap();
    let surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab_a).unwrap();

    let tab_b = host
        .open_tab(VerifiedOrigin::local("gq11-owner-b").unwrap())
        .unwrap();
    let sb = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_b).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab_a).unwrap();

    let sh = SAMPLE_TEXEL_WGSL.as_bytes();
    let quad = full_quad_pos3_uv2();
    let draw = draw_sample_cmds(GpuHandle(0), GpuHandle(0), GpuHandle(0));
    let pl_off = 1024 + 3 + 1;
    let bg_off = 1024 + 3 + 5 + 5;
    let vb_off = 1024 + 3 + 5 + 9 + 5;
    let wat_a = format!(
        r#"(module
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v1" "media_ctrl" (func $mctrl (param i64 i32 i64 i32 i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_copy" (func $gpu_copy (param i64 i64 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{quad_esc}")
        (data (i32.const 1024) "{draw_esc}")
        (global $rgba_id (mut i32) (i32.const 0))
        (global $dst_id (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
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
        (func $rt (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 16640) (local.get $w))
            (i32.store (i32.const 16644) (local.get $h))
            (i32.store (i32.const 16648) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 3) (i32.const 16640) (i32.const 12))))
        (func $wtex (param $h i32) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
            (i32.store (i32.const 16640) (local.get $bpr))
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 16640) (i32.const 4)))
        (func $ctex (param $s i32) (param $sx i32) (param $sy i32) (param $d i32) (param $dx i32) (param $dy i32) (param $w i32) (param $h i32) (result i32)
            (i32.store (i32.const 16640) (local.get $sx))
            (i32.store (i32.const 16644) (local.get $sy))
            (i32.store (i32.const 16648) (local.get $dx))
            (i32.store (i32.const 16652) (local.get $dy))
            (i32.store (i32.const 16656) (local.get $w))
            (i32.store (i32.const 16660) (local.get $h))
            (call $gpu_copy (i64.extend_i32_u (local.get $s)) (i64.extend_i32_u (local.get $d)) (i32.const 16640) (i32.const 24)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 16640) (local.get $u))
            (i32.store (i32.const 16644) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 16640) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $sh (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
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
        (func $bgpl (param $sh i32) (param $lay i32) (param $fl i32) (param $bgs i32) (param $cnt i32) (result i32)
            (i32.store (i32.const 16640) (local.get $sh))
            (i32.store (i32.const 16644) (local.get $lay))
            (i32.store (i32.const 16648) (local.get $fl))
            (i32.store (i32.const 16652) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 16656) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (i32.wrap_i64 (call $gpu_create (i32.const 8) (i32.const 16640) (i32.add (i32.const 16) (i32.mul (local.get $cnt) (i32.const 4))))))
        (func (export "wasos_init") (param i32 i32)
            (local $rgba i32) (local $r8 i32) (local $depth i32) (local $dst i32)
            (local $mh i64) (local $plane_y i32) (local $i i32)
            (local $vb i32) (local $ub i32) (local $g i32) (local $s i32) (local $p i32)
            (local.set $rgba (call $tex (i32.const 8) (i32.const 8) (i32.const {rgba})))
            (local.set $r8 (call $tex (i32.const 8) (i32.const 8) (i32.const {r8})))
            (local.set $depth (call $rt (i32.const 8) (i32.const 8) (i32.const {depth})))
            (local.set $dst (call $tex (i32.const 8) (i32.const 8) (i32.const {rgba})))
            (global.set $rgba_id (local.get $rgba))
            (global.set $dst_id (local.get $dst))

            (loop $l
                (i32.store (i32.add (i32.const 4096) (i32.shl (local.get $i) (i32.const 2))) (i32.const 0xff00ff00))
                (i32.store (i32.add (i32.const 8192) (i32.shl (local.get $i) (i32.const 2))) (i32.const 0xff0000ff))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $l (i32.lt_u (local.get $i) (i32.const 64))))
            (call $expect (call $wtex (local.get $dst) (i32.const 32) (i32.const 4096) (i32.const 256)) (i32.const 0))
            (call $expect (call $wtex (local.get $rgba) (i32.const 32) (i32.const 8192) (i32.const 256)) (i32.const 0))

            ;; Formato incompatible (Rgba8 <-> R8 y Depth32Float).
            (call $expect (call $ctex (local.get $rgba) (i32.const 0) (i32.const 0) (local.get $r8) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))
            (call $expect (call $ctex (local.get $r8) (i32.const 0) (i32.const 0) (local.get $dst) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))
            (call $expect (call $ctex (local.get $depth) (i32.const 0) (i32.const 0) (local.get $dst) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))
            (call $expect (call $ctex (local.get $rgba) (i32.const 0) (i32.const 0) (local.get $depth) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))

            ;; Solapamiento prohibido (misma textura).
            (call $expect (call $ctex (local.get $dst) (i32.const 0) (i32.const 0) (local.get $dst) (i32.const 1) (i32.const 1) (i32.const 4) (i32.const 4)) (i32.const -1))
            ;; Regiones desbordadas.
            (call $expect (call $ctex (local.get $rgba) (i32.const 6) (i32.const 0) (local.get $dst) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))
            (call $expect (call $ctex (local.get $rgba) (i32.const 0) (i32.const 0) (local.get $dst) (i32.const 6) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))
            (call $expect (call $ctex (local.get $rgba) (i32.const 0x7ffffff0) (i32.const 0) (local.get $dst) (i32.const 0) (i32.const 0) (i32.const 32) (i32.const 1)) (i32.const -1))

            ;; Muestrear dst(2,2) ANTES de abrir vídeo para conservar handles deterministas (1..=9).
            (local.set $vb (call $buf (i32.const 1) (i32.const {quad_len})))
            (call $expect (call $wbuf (local.get $vb) (i32.const 0) (i32.const 512) (i32.const {quad_len})) (i32.const 0))
            (local.set $ub (call $buf (i32.const 2) (i32.const 16)))
            (i32.store (i32.const 1700) (i32.const 2))
            (i32.store (i32.const 1704) (i32.const 2))
            (call $expect (call $wbuf (local.get $ub) (i32.const 0) (i32.const 1700) (i32.const 16)) (i32.const 0))
            (i32.store (i32.const 1536) (i32.const 0))
            (i32.store (i32.const 1540) (i32.const 4))
            (i32.store (i32.const 1544) (local.get $dst))
            (i32.store (i32.const 1548) (i32.const 1))
            (i32.store (i32.const 1552) (i32.const 1))
            (i32.store (i32.const 1556) (local.get $ub))
            (local.set $g (call $bg (i32.const 1536) (i32.const 2)))
            (local.set $s (call $sh (i32.const 0) (i32.const {sh_len})))
            (i32.store (i32.const 1600) (local.get $g))
            (local.set $p (call $bgpl (local.get $s) (i32.const 3) (i32.const 0) (i32.const 1600) (i32.const 1)))
            (if (i32.le_s (local.get $p) (i32.const 0)) (then unreachable))
            (i32.store (i32.const {pl_off}) (local.get $p))
            (i32.store (i32.const {bg_off}) (local.get $g))
            (i32.store (i32.const {vb_off}) (local.get $vb))

            ;; Plano de vídeo prestado: rechazado tanto como destino como origen (sin ampliar permisos).
            (local.set $mh (call $mopen (i64.const {src_handle})))
            (if (i64.le_s (local.get $mh) (i64.const 0)) (then unreachable))
            (call $expect (call $mctrl (local.get $mh) (i32.const 4) (i64.const 0) (i32.const 2048) (i32.const 20)) (i32.const 1))
            (local.set $plane_y (i32.load (i32.const 2048)))
            (call $expect (call $ctex (local.get $r8) (i32.const 0) (i32.const 0) (local.get $plane_y) (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1)) (i32.const -2))
            (call $expect (call $ctex (local.get $plane_y) (i32.const 0) (i32.const 0) (local.get $r8) (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1)) (i32.const -2))

            ;; Comprobar que dst sigue intacto (verde).
            (call $expect (i32.wrap_i64 (call $sub (i32.const 1024) (i32.const {draw_len}) (i32.const 0))) (i32.const 0)))
        (func (export "wasos_frame") (param i32)
            (i32.store8 (i32.const 3000) (global.get $rgba_id))
            (i32.store8 (i32.const 3001) (global.get $dst_id))
            (i32.store8 (i32.const 3002) (i32.const 0))
            (i32.store8 (i32.const 3003) (i32.const 255))
            (drop (call $present (i32.const 3000) (i32.const 1) (i32.const 1)))))"#,
        sh_esc = esc(sh),
        sh_len = sh.len(),
        quad_esc = esc(&quad),
        quad_len = quad.len(),
        draw_esc = esc(&draw),
        draw_len = draw.len(),
        rgba = GpuTextureFormat::Rgba8Unorm as u32,
        r8 = GpuTextureFormat::R8Unorm as u32,
        depth = GpuTextureFormat::Depth32Float as u32,
    );
    let wasm_a = wat::parse_str(wat_a).unwrap();
    let app_a = host.spawn_abi_app(sa, &wasm_a, 32, 32).unwrap();
    let rep = host
        .step_interactive_session(sa, app_a, surf_a, 16, 16)
        .unwrap();
    let px_ids = rep.presented.expect("handles de A").2;
    let (rgba_a, dst_a) = (px_ids[0] as i32, px_ids[1] as i32);
    assert!(rgba_a > 0 && dst_a > 0);

    // Sesión B intenta copiar usando texturas de sesión A -> -1 (InvalidArg, handle ausente en tabla de sesión B).
    let wat_b = format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_copy" (func $gpu_copy (param i64 i64 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 512) (local.get $w))
            (i32.store (i32.const 516) (local.get $h))
            (i32.store (i32.const 520) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 2) (i32.const 512) (i32.const 12))))
        (func $ctex (param $s i32) (param $sx i32) (param $sy i32) (param $d i32) (param $dx i32) (param $dy i32) (param $w i32) (param $h i32) (result i32)
            (i32.store (i32.const 512) (local.get $sx))
            (i32.store (i32.const 516) (local.get $sy))
            (i32.store (i32.const 520) (local.get $dx))
            (i32.store (i32.const 524) (local.get $dy))
            (i32.store (i32.const 528) (local.get $w))
            (i32.store (i32.const 532) (local.get $h))
            (call $gpu_copy (i64.extend_i32_u (local.get $s)) (i64.extend_i32_u (local.get $d)) (i32.const 512) (i32.const 24)))
        (func (export "wasos_init") (param i32 i32)
            (local $own i32)
            (local.set $own (call $tex (i32.const 8) (i32.const 8) (i32.const {rgba})))
            (if (i32.ne (call $ctex (i32.const {rgba_a}) (i32.const 0) (i32.const 0) (local.get $own) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))
                (then unreachable))
            (if (i32.ne (call $ctex (local.get $own) (i32.const 0) (i32.const 0) (i32.const {dst_a}) (i32.const 0) (i32.const 0) (i32.const 4) (i32.const 4)) (i32.const -1))
                (then unreachable)))
        (func (export "wasos_frame") (param i32)))"#,
        rgba = GpuTextureFormat::Rgba8Unorm as u32,
    );
    let wasm_b = wat::parse_str(wat_b).unwrap();
    host.activate_tab(tab_b).unwrap();
    let app_b = host.spawn_abi_app(sb, &wasm_b, 32, 32).unwrap();
    host.step_interactive_session(sb, app_b, surf_b, 16, 16)
        .unwrap();

    let px = host.render_gpu_offscreen(sa, 1, 1).unwrap();
    assert_eq!(px, vec![0, 255, 0, 255]);

    host.close_tab(tab_b).unwrap();
    host.close_tab(tab_a).unwrap();
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
