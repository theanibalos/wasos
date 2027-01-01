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

// Shader que muestrea un único texel exacto (x, y) de una textura RGBA8 y lo pinta en pantalla.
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
fn gq09_texture_region() {
    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("gq09-region").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    // Textura RGBA8 de 2048x2048 = 16 MiB. Inicializamos un cuadro 128x128 en (960, 960) con verde
    // y luego actualizamos (992, 992, 64, 64) con azul (16 KiB útiles), más un parche 2x2 con relleno de fila.
    let quad = full_quad_pos3_uv2();
    let sh = SAMPLE_TEXEL_WGSL.as_bytes();
    let draw = draw_sample_cmds(GpuHandle(6), GpuHandle(4), GpuHandle(2));

    let seq_wat = format!(
        r#"(module
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (memory (export "memory") 4)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{quad_esc}")
        (data (i32.const 1024) "{draw_esc}")
        (global $tex (mut i32) (i32.const 0))
        (global $ubuf (mut i32) (i32.const 0))
        (global $step (mut i32) (i32.const 0))
        ;; 4096: scratch desc/meta
        (func $tex (param $w i32) (param $h i32) (param $fmt i32) (result i32)
            (i32.store (i32.const 4096) (local.get $w))
            (i32.store (i32.const 4100) (local.get $h))
            (i32.store (i32.const 4104) (local.get $fmt))
            (i32.wrap_i64 (call $gpu_create (i32.const 2) (i32.const 4096) (i32.const 12))))
        (func $wreg (param $h i32) (param $x i32) (param $y i32) (param $w i32) (param $ht i32) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
            (i32.store (i32.const 4096) (local.get $x))
            (i32.store (i32.const 4100) (local.get $y))
            (i32.store (i32.const 4104) (local.get $w))
            (i32.store (i32.const 4108) (local.get $ht))
            (i32.store (i32.const 4112) (local.get $bpr))
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 4096) (i32.const 20)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 4096) (local.get $u))
            (i32.store (i32.const 4100) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 4096) (i32.const 8))))
        (func $wbuf (param $h i32) (param $off i32) (param $ptr i32) (param $len i32) (result i32)
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.extend_i32_u (local.get $off)) (local.get $ptr) (local.get $len) (i32.const 0) (i32.const 0)))
        (func $sh (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (func $bg (param $ptr i32) (param $cnt i32) (result i32)
            (local $i i32) (local $src i32) (local $dst i32)
            (memory.fill (i32.const 4096) (i32.const 0) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))
            (i32.store (i32.const 4096) (local.get $cnt))
            (local.set $i (i32.const 0))
            (block $done
                (loop $lp
                    (br_if $done (i32.ge_u (local.get $i) (local.get $cnt)))
                    (local.set $src (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 12))))
                    (local.set $dst (i32.add (i32.const 4100) (i32.mul (local.get $i) (i32.const 20))))
                    (i32.store (local.get $dst) (i32.load (local.get $src)))
                    (i32.store (i32.add (local.get $dst) (i32.const 4)) (i32.load (i32.add (local.get $src) (i32.const 4))))
                    (i32.store (i32.add (local.get $dst) (i32.const 8)) (i32.load (i32.add (local.get $src) (i32.const 8))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br $lp)))
            (i32.wrap_i64 (call $gpu_create (i32.const 4) (i32.const 4096) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))))
        (func $bgpl (param $sh i32) (param $lay i32) (param $fl i32) (param $bgs i32) (param $cnt i32) (result i32)
            (i32.store (i32.const 4096) (local.get $sh))
            (i32.store (i32.const 4100) (local.get $lay))
            (i32.store (i32.const 4104) (local.get $fl))
            (i32.store (i32.const 4108) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 4112) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (i32.wrap_i64 (call $gpu_create (i32.const 8) (i32.const 4096) (i32.add (i32.const 16) (i32.mul (local.get $cnt) (i32.const 4))))))
        (func $fill_rgba (param $ptr i32) (param $pixels i32) (param $val i32)
            (local $i i32)
            (loop $l
                (i32.store (i32.add (local.get $ptr) (i32.shl (local.get $i) (i32.const 2))) (local.get $val))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $l (i32.lt_u (local.get $i) (local.get $pixels)))))
        (func $pick (param $x i32) (param $y i32)
            (i32.store (i32.const 1700) (local.get $x))
            (i32.store (i32.const 1704) (local.get $y))
            (if (call $wbuf (global.get $ubuf) (i32.const 0) (i32.const 1700) (i32.const 16)) (then unreachable))
            (if (i32.wrap_i64 (call $sub (i32.const 1024) (i32.const {draw_len}) (i32.const 0))) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (local $t i32) (local $vb i32) (local $ub i32) (local $g i32) (local $s i32) (local $p i32)
            (local.set $t (call $tex (i32.const 2048) (i32.const 2048) (i32.const {rgba})))
            (if (i32.ne (local.get $t) (i32.const 1)) (then unreachable))
            (global.set $tex (local.get $t))

            (local.set $vb (call $buf (i32.const 1) (i32.const {quad_len})))
            (if (call $wbuf (local.get $vb) (i32.const 0) (i32.const 512) (i32.const {quad_len})) (then unreachable))

            (local.set $ub (call $buf (i32.const 2) (i32.const 16)))
            (global.set $ubuf (local.get $ub))

            (i32.store (i32.const 1536) (i32.const 0))
            (i32.store (i32.const 1540) (i32.const 4))
            (i32.store (i32.const 1544) (local.get $t))
            (i32.store (i32.const 1548) (i32.const 1))
            (i32.store (i32.const 1552) (i32.const 1))
            (i32.store (i32.const 1556) (local.get $ub))
            (local.set $g (call $bg (i32.const 1536) (i32.const 2)))
            (if (i32.ne (local.get $g) (i32.const 4)) (then unreachable))

            (local.set $s (call $sh (i32.const 0) (i32.const {sh_len})))
            (i32.store (i32.const 1600) (local.get $g))
            (local.set $p (call $bgpl (local.get $s) (i32.const 3) (i32.const 0) (i32.const 1600) (i32.const 1)))
            (if (i32.ne (local.get $p) (i32.const 6)) (then unreachable))

            ;; Inicializar región de fondo 128x128 verde en (960, 960).
            (call $fill_rgba (i32.const 8192) (i32.const 16384) (i32.const 0xff00ff00))
            (if (call $wreg (local.get $t) (i32.const 960) (i32.const 960) (i32.const 128) (i32.const 128) (i32.const 512) (i32.const 8192) (i32.const 65536))
                (then unreachable)))
        (func (export "wasos_frame") (param i32)
            (local $k i32)
            (local.set $k (global.get $step))
            (global.set $step (i32.add (local.get $k) (i32.const 1)))
            ;; step 0: subir únicamente 64x64 azul (16 KiB útiles) en (992, 992) y muestrear interior (992, 992).
            (if (i32.eq (local.get $k) (i32.const 0)) (then
                (call $fill_rgba (i32.const 8192) (i32.const 4096) (i32.const 0xffff0000))
                (if (call $wreg (global.get $tex) (i32.const 992) (i32.const 992) (i32.const 64) (i32.const 64) (i32.const 256) (i32.const 8192) (i32.const 16384))
                    (then unreachable))))
            ;; step 1..=4: bordes exteriores intactos (verde).
            (if (i32.eq (local.get $k) (i32.const 1)) (then (call $pick (i32.const 991) (i32.const 992))))
            (if (i32.eq (local.get $k) (i32.const 2)) (then (call $pick (i32.const 1056) (i32.const 992))))
            (if (i32.eq (local.get $k) (i32.const 3)) (then (call $pick (i32.const 992) (i32.const 991))))
            (if (i32.eq (local.get $k) (i32.const 4)) (then (call $pick (i32.const 992) (i32.const 1056))))
            ;; step 5..=6: interior modificado (azul) en dos esquinas opuestas.
            (if (i32.eq (local.get $k) (i32.const 5)) (then (call $pick (i32.const 992) (i32.const 992))))
            (if (i32.eq (local.get $k) (i32.const 6)) (then (call $pick (i32.const 1055) (i32.const 1055))))
            ;; step 7: parche 2x2 rojo con stride con relleno (bytes_per_row=12, 4 B de relleno tras la fila 0).
            (if (i32.eq (local.get $k) (i32.const 7)) (then
                (i32.store (i32.const 8192) (i32.const 0xff0000ff))
                (i32.store (i32.const 8196) (i32.const 0xff0000ff))
                (i32.store (i32.const 8200) (i32.const 0xdeadbeef))
                (i32.store (i32.const 8204) (i32.const 0xff0000ff))
                (i32.store (i32.const 8208) (i32.const 0xff0000ff))
                (if (call $wreg (global.get $tex) (i32.const 1000) (i32.const 1000) (i32.const 2) (i32.const 2) (i32.const 12) (i32.const 8192) (i32.const 20))
                    (then unreachable))
                (call $pick (i32.const 1001) (i32.const 1001))))
            ;; step 8: verificar que el píxel a la derecha del parche 2x2 sigue azul.
            (if (i32.eq (local.get $k) (i32.const 8)) (then (call $pick (i32.const 1002) (i32.const 1001))))))"#,
        sh_esc = esc(sh),
        sh_len = sh.len(),
        quad_esc = esc(&quad),
        quad_len = quad.len(),
        draw_esc = esc(&draw),
        draw_len = draw.len(),
        rgba = GpuTextureFormat::Rgba8Unorm as u32,
    );
    let wasm = wat::parse_str(seq_wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();

    // step 0: medir el tráfico exacto de la actualización parcial 64x64 sobre textura 2048x2048 (16 MiB).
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
        let useful_bytes = 64 * 64 * 4;
        let full_image_bytes = 2048 * 2048 * 4;
        let bridge_header = bridge.1 - useful_bytes;
        eprintln!(
            "GQ09 partial 64x64 on 2048x2048: useful={useful_bytes}B full={full_image_bytes}B \
             bridge=({} calls, {}B, header={}B) gpu_child_ctrl=({} calls, {}B)",
            bridge.0, bridge.1, bridge_header, ipc.0, ipc.1
        );
        assert_eq!(bridge.0, 1);
        assert_eq!(bridge.1, 24 + useful_bytes);
        assert_eq!(ipc.0, 1);
        // En Linux con memfd upload_shm: solo 36 B de control en el socket (0 B de píxeles).
        #[cfg(target_os = "linux")]
        assert_eq!(ipc.1, 36);
        assert!(bridge.1 < full_image_bytes / 500);
    }

    let expected = [
        [0, 255, 0, 255], // step 1: (991, 992) borde izquierdo intacto (verde)
        [0, 255, 0, 255], // step 2: (1056, 992) borde derecho intacto (verde)
        [0, 255, 0, 255], // step 3: (992, 991) borde superior intacto (verde)
        [0, 255, 0, 255], // step 4: (992, 1056) borde inferior intacto (verde)
        [0, 0, 255, 255], // step 5: (992, 992) esquina interior (azul)
        [0, 0, 255, 255], // step 6: (1055, 1055) esquina opuesta (azul)
        [255, 0, 0, 255], // step 7: (1001, 1001) parche 2x2 con stride con relleno (rojo)
        [0, 0, 255, 255], // step 8: (1002, 1001) vecino derecho del parche 2x2 (azul)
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
fn gq09_region_overflow_attack() {
    let dir = std::env::temp_dir().join(format!("wasos-gq09-attack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mp4 = generate_solid_mp4(&dir, "red.mp4", "red");
    let helper = helper_binary();

    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let origin_a = VerifiedOrigin::local("gq09-owner-a").unwrap();
    let tab_a = host.open_tab(origin_a.clone()).unwrap();
    let sa = host.tab_session(tab_a).unwrap();
    let nav_gen = host
        .host_navigate(sa, origin_a, AppRoute::parse("/gq09.wasm").unwrap())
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
        .open_tab(VerifiedOrigin::local("gq09-owner-b").unwrap())
        .unwrap();
    let sb = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_b).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab_a).unwrap();

    let quad = full_quad_pos3_uv2();
    let sh = SAMPLE_TEXEL_WGSL.as_bytes();
    // Placeholder handles: se parchean en memoria Wasm con los handles reales devueltos por el proveedor.
    let draw = draw_sample_cmds(GpuHandle(0), GpuHandle(0), GpuHandle(0));
    let pl_off = 1024 + 3 + 1;
    let bg_off = 1024 + 3 + 5 + 5;
    let vb_off = 1024 + 3 + 5 + 9 + 5;
    // Sesión A crea textura 8x8 verde, muestrea (2,2), prueba desbordamientos, paso corto,
    // y plano de vídeo prestado (media_video_planes -> readonly).
    let wat_a = format!(
        r#"(module
        (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
        (import "wasos_v1" "media_ctrl" (func $mctrl (param i64 i32 i64 i32 i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{sh_esc}")
        (data (i32.const 512) "{quad_esc}")
        (data (i32.const 1024) "{draw_esc}")
        (global $tex_id (mut i32) (i32.const 0))
        (global $next_req (mut i64) (i64.const 1))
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
        (func $wreg (param $h i32) (param $x i32) (param $y i32) (param $w i32) (param $ht i32) (param $bpr i32) (param $ptr i32) (param $len i32) (result i32)
            (i32.store (i32.const 16640) (local.get $x))
            (i32.store (i32.const 16644) (local.get $y))
            (i32.store (i32.const 16648) (local.get $w))
            (i32.store (i32.const 16652) (local.get $ht))
            (i32.store (i32.const 16656) (local.get $bpr))
            (call $gpu_write (i64.extend_i32_u (local.get $h)) (i64.const 0) (local.get $ptr) (local.get $len) (i32.const 16640) (i32.const 20)))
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
        (func $expect (param i32 i32) (if (i32.ne (local.get 0) (local.get 1)) (then unreachable)))
        (func (export "wasos_init") (param i32 i32)
            (local $t i32) (local $vb i32) (local $ub i32) (local $g i32) (local $s i32) (local $p i32)
            (local $i i32) (local $mh i64) (local $plane_y i32)
            (local.set $t (call $tex (i32.const 8) (i32.const 8) (i32.const {rgba})))
            (if (i32.le_s (local.get $t) (i32.const 0)) (then unreachable))
            (global.set $tex_id (local.get $t))

            ;; Rellenar 8x8 verde (0xff00ff00) en offset 4096.
            (loop $l
                (i32.store (i32.add (i32.const 4096) (i32.shl (local.get $i) (i32.const 2))) (i32.const 0xff00ff00))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $l (i32.lt_u (local.get $i) (i32.const 64))))
            (call $expect (call $wreg (local.get $t) (i32.const 0) (i32.const 0) (i32.const 8) (i32.const 8) (i32.const 32) (i32.const 4096) (i32.const 256)) (i32.const 0))

            ;; Datos de ataque (rojo) en offset 8192.
            (i32.store (i32.const 8192) (i32.const 0xff0000ff))
            (i32.store (i32.const 8196) (i32.const 0xff0000ff))
            (i32.store (i32.const 8200) (i32.const 0xff0000ff))
            (i32.store (i32.const 8204) (i32.const 0xff0000ff))

            ;; Sumas desbordadas y fuera de dimensiones.
            (call $expect (call $wreg (local.get $t) (i32.const 0x7ffffff0) (i32.const 0) (i32.const 32) (i32.const 1) (i32.const 128) (i32.const 8192) (i32.const 128)) (i32.const -1))
            (call $expect (call $wreg (local.get $t) (i32.const 0) (i32.const 0x7ffffff0) (i32.const 1) (i32.const 32) (i32.const 4) (i32.const 8192) (i32.const 128)) (i32.const -1))
            (call $expect (call $wreg (local.get $t) (i32.const 6) (i32.const 0) (i32.const 3) (i32.const 1) (i32.const 12) (i32.const 8192) (i32.const 12)) (i32.const -1))
            (call $expect (call $wreg (local.get $t) (i32.const 0) (i32.const 6) (i32.const 1) (i32.const 3) (i32.const 4) (i32.const 8192) (i32.const 12)) (i32.const -1))
            (call $expect (call $wreg (local.get $t) (i32.const -1) (i32.const 0) (i32.const 1) (i32.const 1) (i32.const 4) (i32.const 8192) (i32.const 4)) (i32.const -1))
            (call $expect (call $wreg (local.get $t) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 4) (i32.const 8192) (i32.const 4)) (i32.const -1))
            ;; Paso corto (width=2 RGBA necesita >= 8, se pasa 4).
            (call $expect (call $wreg (local.get $t) (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 2) (i32.const 4) (i32.const 8192) (i32.const 16)) (i32.const -1))
            ;; Datos cortos (2x2 stride 8 necesita 16, se pasa 12).
            (call $expect (call $wreg (local.get $t) (i32.const 0) (i32.const 0) (i32.const 2) (i32.const 2) (i32.const 8) (i32.const 8192) (i32.const 12)) (i32.const -1))
            ;; Stride gigante con height=1.
            (call $expect (call $wreg (local.get $t) (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1) (i32.const 0x7fffffff) (i32.const 8192) (i32.const 4)) (i32.const -1))

            ;; Preparar muestreo de (2, 2) ANTES de abrir vídeo para conservar handles deterministas (1..=6).
            (local.set $vb (call $buf (i32.const 1) (i32.const {quad_len})))
            (call $expect (call $wbuf (local.get $vb) (i32.const 0) (i32.const 512) (i32.const {quad_len})) (i32.const 0))
            (local.set $ub (call $buf (i32.const 2) (i32.const 16)))
            (i32.store (i32.const 1700) (i32.const 2))
            (i32.store (i32.const 1704) (i32.const 2))
            (call $expect (call $wbuf (local.get $ub) (i32.const 0) (i32.const 1700) (i32.const 16)) (i32.const 0))
            (i32.store (i32.const 1536) (i32.const 0))
            (i32.store (i32.const 1540) (i32.const 4))
            (i32.store (i32.const 1544) (local.get $t))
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

            ;; Plano de vídeo prestado: rechazo con -2 (PermissionDenied).
            (local.set $mh (call $mopen (i64.const {src_handle})))
            (if (i64.le_s (local.get $mh) (i64.const 0)) (then unreachable))
            (call $expect (call $mctrl (local.get $mh) (i32.const 4) (i64.const 0) (i32.const 2048) (i32.const 20)) (i32.const 1))
            (local.set $plane_y (i32.load (i32.const 2048)))
            (call $expect (call $wreg (local.get $plane_y) (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 1) (i32.const 1) (i32.const 8192) (i32.const 1)) (i32.const -2))

            ;; Emitir dibujo para confirmar que ningún ataque alteró la textura.
            (call $expect (i32.wrap_i64 (call $sub (i32.const 1024) (i32.const {draw_len}) (i32.const 0))) (i32.const 0)))
        (func (export "wasos_frame") (param i32)
            (i32.store8 (i32.const 3000) (global.get $tex_id))
            (i32.store8 (i32.const 3001) (i32.const 0))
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
    );
    let wasm_a = wat::parse_str(wat_a).unwrap();
    let app_a = host.spawn_abi_app(sa, &wasm_a, 32, 32).unwrap();
    let rep = host
        .step_interactive_session(sa, app_a, surf_a, 16, 16)
        .unwrap();
    let tex_a = rep.presented.expect("handle de textura de A").2[0] as i32;
    assert!(tex_a > 0);

    // Sesión B intenta escribir sobre la textura de sesión A -> -1 (InvalidArg, handle ausente en tabla de sesión B).
    let wat_b = format!(
        r#"(module
        (import "wasos_v1" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "wasos_init") (param i32 i32)
            (i32.store (i32.const 0) (i32.const 0xff0000ff))
            (i32.store (i32.const 64) (i32.const 2))
            (i32.store (i32.const 68) (i32.const 2))
            (i32.store (i32.const 72) (i32.const 1))
            (i32.store (i32.const 76) (i32.const 1))
            (i32.store (i32.const 80) (i32.const 4))
            (if (i32.ne (call $gpu_write (i64.const {tex_a}) (i64.const 0) (i32.const 0) (i32.const 4) (i32.const 64) (i32.const 20)) (i32.const -1))
                (then unreachable)))
        (func (export "wasos_frame") (param i32)))"#
    );
    let wasm_b = wat::parse_str(wat_b).unwrap();
    host.activate_tab(tab_b).unwrap();
    let app_b = host.spawn_abi_app(sb, &wasm_b, 32, 32).unwrap();
    host.step_interactive_session(sb, app_b, surf_b, 16, 16)
        .unwrap();

    // Los píxeles de A permanecen verdes.
    let px = host.render_gpu_offscreen(sa, 1, 1).unwrap();
    assert_eq!(px, vec![0, 255, 0, 255]);

    host.close_tab(tab_b).unwrap();
    host.close_tab(tab_a).unwrap();
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
