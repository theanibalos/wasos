#![cfg_attr(not(test), no_std)]

mod egui_wasos;
mod meter;
use meter::Meter;

use core::cell::UnsafeCell;
#[cfg(not(test))]
use core::panic::PanicInfo;
use egui_wasos::abi;
use egui_wasos::fs::FilePicker;
use egui_wasos::gpu::{
    CmdEncoder, FLAG_CULL_BACK, FLAG_DEPTH_TEST, FLAG_LINE_LIST, LAYOUT_POS3_COLOR3,
    LAYOUT_POS3_NORMAL3_COLOR3, USAGE_UNIFORM, USAGE_VERTEX,
};
use egui_wasos::input::RawInput;
use egui_wasos::ui::EguiWasos;

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

const WGSL_SOLID: &str = r#"
struct Uniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    tint: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) norm: vec3f,
    @location(1) col: vec3f,
}

@vertex
fn vs_main(@location(0) p: vec3f, @location(1) n: vec3f, @location(2) c: vec3f) -> VsOut {
    let wn = normalize((u.model * vec4f(n, 0.0)).xyz);
    return VsOut(u.mvp * vec4f(p, 1.0), wn, c * u.tint.xyz);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let l = normalize(vec3f(0.5, 0.8, 0.6));
    let diff = max(dot(normalize(in.norm), l), 0.0);
    return vec4f(in.col * (0.28 + 0.72 * diff), 1.0);
}
"#;

const WGSL_LINES: &str = r#"
struct Uniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    tint: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) col: vec3f,
}

@vertex
fn vs_main(@location(0) p: vec3f, @location(1) c: vec3f) -> VsOut {
    return VsOut(u.mvp * vec4f(p, 1.0), c);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    return vec4f(in.col, 1.0);
}
"#;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

// 36 vértices * 9 floats (Pos3Normal3Color3).
static SOLID_VERTS: Cell<[f32; 36 * 9]> = Cell(UnsafeCell::new([0.0; 36 * 9]));
// 12 aristas * 2 vértices * 6 floats (Pos3Color3).
static LINE_VERTS: Cell<[f32; 24 * 6]> = Cell(UnsafeCell::new([0.0; 24 * 6]));

struct AppState {
    meter: Meter,
    input: RawInput,
    ui: EguiWasos,
    picker: FilePicker,
    solid_pipe: i32,
    line_pipe: i32,
    solid_vb: i32,
    line_vb: i32,
    u3d_buf: i32,
    show_wireframe: bool,
    highlight_mode: bool,
    spin_speed: f32,
    angle: f32,
    enc: CmdEncoder<2048>,
}

static STATE: Cell<AppState> = Cell(UnsafeCell::new(AppState {
    meter: Meter::new(),
    input: RawInput::new(320, 240),
    ui: EguiWasos::new(),
    picker: FilePicker::new(),
    solid_pipe: 0,
    line_pipe: 0,
    solid_vb: 0,
    line_vb: 0,
    u3d_buf: 0,
    show_wireframe: true,
    highlight_mode: false,
    spin_speed: 0.45,
    angle: 0.55,
    enc: CmdEncoder::new(),
}));

#[cfg_attr(not(test), unsafe(no_mangle))]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    let st = unsafe { &mut *STATE.0.get() };
    let w = if width > 0 { width as u32 } else { 320 };
    let h = if height > 0 { height as u32 } else { 240 };
    st.input = RawInput::new(w, h);
    st.ui.init(w, h);
    st.meter = Meter::new();

    let solid = unsafe { &mut *SOLID_VERTS.0.get() };
    build_cube_solid(solid);
    let lines = unsafe { &mut *LINE_VERTS.0.get() };
    build_cube_wireframe(lines, 1.02, [0.10, 1.0, 0.45]);

    unsafe {
        let s_solid = abi::gpu_create_shader(
            WGSL_SOLID.as_bytes().as_ptr() as i32,
            WGSL_SOLID.len() as i32,
        );
        let s_lines = abi::gpu_create_shader(
            WGSL_LINES.as_bytes().as_ptr() as i32,
            WGSL_LINES.len() as i32,
        );
        st.solid_pipe = abi::gpu_create_pipeline(
            s_solid,
            LAYOUT_POS3_NORMAL3_COLOR3,
            FLAG_DEPTH_TEST | FLAG_CULL_BACK,
        );
        st.line_pipe = abi::gpu_create_pipeline(
            s_lines,
            LAYOUT_POS3_COLOR3,
            FLAG_DEPTH_TEST | FLAG_LINE_LIST,
        );
        st.solid_vb = abi::gpu_create_buffer(USAGE_VERTEX, (core::mem::size_of_val(solid)) as i32);
        st.line_vb = abi::gpu_create_buffer(USAGE_VERTEX, (core::mem::size_of_val(lines)) as i32);
        st.u3d_buf = abi::gpu_create_buffer(USAGE_UNIFORM, 144);
        let _ = abi::gpu_write_buffer(
            st.solid_vb,
            0,
            solid.as_ptr() as i32,
            core::mem::size_of_val(solid) as i32,
        );
        let _ = abi::gpu_write_buffer(
            st.line_vb,
            0,
            lines.as_ptr() as i32,
            core::mem::size_of_val(lines) as i32,
        );
    }
}

#[cfg_attr(not(test), unsafe(no_mangle))]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    let st = unsafe { &mut *STATE.0.get() };
    st.input.poll();
    let _ = st.picker.poll();

    let dt = (dt_ms.clamp(0, 100) as f32) * 0.001;
    st.angle += dt * (0.3 + st.spin_speed * 2.0);

    if st.angle > core::f32::consts::PI {
        st.angle -= core::f32::consts::TAU;
    }

    // Panel UI inmediato superpuesto a la izquierda.
    st.ui.begin_frame(&st.input);
    let panel_bg = if st.highlight_mode {
        [0.14, 0.08, 0.16]
    } else {
        [0.06, 0.09, 0.14]
    };
    st.ui.panel(8, 8, 120, 224, panel_bg, 0.86);
    if st.ui.button(16, 20, 104, 32, st.show_wireframe, [0.12, 0.72, 0.42]) {
        st.show_wireframe = !st.show_wireframe;
    }
    if st.ui.button(16, 60, 104, 32, st.highlight_mode, [0.85, 0.45, 0.18]) {
        st.highlight_mode = !st.highlight_mode;
    }
    let _ = st.ui.slider(16, 100, 104, 20, &mut st.spin_speed);
    if st.ui.button(16, 128, 104, 32, st.picker.is_pending(), [0.24, 0.48, 0.86]) {
        let _ = st.picker.request_open_read();
    }

    st.meter.panel(&mut st.ui, st.input.time_ms);

    // Matrices MVP / Model del viewport 3D (ligeramente desplazado a la derecha del panel).
    let aspect = st.input.width as f32 / (st.input.height.max(1) as f32);
    let rot_y = mat4_rot_y(st.angle);
    let rot_x = mat4_rot_x(0.45);
    let model = mat4_mul(rot_y, rot_x);
    let view = mat4_translate(0.65, 0.0, -3.9);
    let proj = mat4_perspective(1.05, aspect, 0.1, 20.0);
    let mvp = mat4_mul(proj, mat4_mul(view, model));
    let tint: [f32; 4] = if st.highlight_mode {
        [1.0, 0.55, 0.30, 1.0]
    } else {
        [0.45, 0.72, 1.0, 1.0]
    };

    let mut uniform = [0f32; 36];
    uniform[0..16].copy_from_slice(&mvp);
    uniform[16..32].copy_from_slice(&model);
    uniform[32..36].copy_from_slice(&tint);
    unsafe {
        let _ = abi::gpu_write_buffer(st.u3d_buf, 0, uniform.as_ptr() as i32, 144);
    }

    let w = st.input.width;
    let h = st.input.height;
    st.enc.clear_cmds();
    st.enc.clear(0.05, 0.07, 0.11, 1.0);
    st.enc.set_scissor_rect(0, 0, w, h);

    // 1. Geometría 3D sólida.
    st.enc.set_uniform_buffer(0, st.u3d_buf);
    st.enc.set_pipeline(st.solid_pipe);
    st.enc.set_vertex_buffer(0, st.solid_vb);
    st.enc.draw(36, 0);

    // 2. Aristas wireframe (`LineList`) sobre el mismo viewport 3D.
    if st.show_wireframe {
        st.enc.set_pipeline(st.line_pipe);
        st.enc.set_vertex_buffer(0, st.line_vb);
        st.enc.draw(24, 0);
    }

    // 3. Overlay UI inmediato con alpha blending + SetScissorRect.
    st.ui.encode_overlay(&mut st.enc);

    let _ = st.enc.submit();
}

fn push_solid(buf: &mut [f32; 36 * 9], idx: &mut usize, p: [f32; 3], n: [f32; 3], c: [f32; 3]) {
    buf[*idx] = p[0];
    buf[*idx + 1] = p[1];
    buf[*idx + 2] = p[2];
    buf[*idx + 3] = n[0];
    buf[*idx + 4] = n[1];
    buf[*idx + 5] = n[2];
    buf[*idx + 6] = c[0];
    buf[*idx + 7] = c[1];
    buf[*idx + 8] = c[2];
    *idx += 9;
}

fn push_face(
    buf: &mut [f32; 36 * 9],
    idx: &mut usize,
    v0: [f32; 3],
    v1: [f32; 3],
    v2: [f32; 3],
    v3: [f32; 3],
    n: [f32; 3],
    c: [f32; 3],
) {
    push_solid(buf, idx, v0, n, c);
    push_solid(buf, idx, v1, n, c);
    push_solid(buf, idx, v2, n, c);
    push_solid(buf, idx, v0, n, c);
    push_solid(buf, idx, v2, n, c);
    push_solid(buf, idx, v3, n, c);
}

fn build_cube_solid(buf: &mut [f32; 36 * 9]) {
    let s = 0.85f32;
    let mut i = 0usize;
    let c = [0.88, 0.92, 0.98];
    // +Z
    push_face(buf, &mut i, [-s, -s, s], [s, -s, s], [s, s, s], [-s, s, s], [0.0, 0.0, 1.0], c);
    // -Z
    push_face(buf, &mut i, [s, -s, -s], [-s, -s, -s], [-s, s, -s], [s, s, -s], [0.0, 0.0, -1.0], c);
    // +X
    push_face(buf, &mut i, [s, -s, s], [s, -s, -s], [s, s, -s], [s, s, s], [1.0, 0.0, 0.0], c);
    // -X
    push_face(buf, &mut i, [-s, -s, -s], [-s, -s, s], [-s, s, s], [-s, s, -s], [-1.0, 0.0, 0.0], c);
    // +Y
    push_face(buf, &mut i, [-s, s, s], [s, s, s], [s, s, -s], [-s, s, -s], [0.0, 1.0, 0.0], c);
    // -Y
    push_face(buf, &mut i, [-s, -s, -s], [s, -s, -s], [s, -s, s], [-s, -s, s], [0.0, -1.0, 0.0], c);
}

fn build_cube_wireframe(buf: &mut [f32; 24 * 6], scale: f32, col: [f32; 3]) {
    let s = 0.85f32 * scale;
    let corners: [[f32; 3]; 8] = [
        [-s, -s, -s],
        [s, -s, -s],
        [s, s, -s],
        [-s, s, -s],
        [-s, -s, s],
        [s, -s, s],
        [s, s, s],
        [-s, s, s],
    ];
    let edges: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let mut i = 0usize;
    for (a, b) in edges {
        for p in [corners[a], corners[b]] {
            buf[i] = p[0];
            buf[i + 1] = p[1];
            buf[i + 2] = p[2];
            buf[i + 3] = col[0];
            buf[i + 4] = col[1];
            buf[i + 5] = col[2];
            i += 6;
        }
    }
}

// El giro llega acotado a [-π, π]. Reflejar antes de aproximar evita el salto en ±π.
fn sin_cos(mut x: f32) -> (f32, f32) {
    use core::f32::consts::{FRAC_PI_2, PI};
    let reflected = x.abs() > FRAC_PI_2;
    if reflected {
        x = PI.copysign(x) - x;
    }
    let z = x * x;
    let s = x * (1.0 - z / 6.0 * (1.0 - z / 20.0 * (1.0 - z / 42.0 * (1.0 - z / 72.0 * (1.0 - z / 110.0)))));
    let c = 1.0 - z / 2.0 * (1.0 - z / 12.0 * (1.0 - z / 30.0 * (1.0 - z / 56.0 * (1.0 - z / 90.0))));
    (s, if reflected { -c } else { c })
}

fn tan_half(x: f32) -> f32 {
    let (s, c) = sin_cos(x);
    s / c
}

fn mat4_mul(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    let mut out = [0f32; 16];
    let mut col = 0;
    while col < 4 {
        let mut row = 0;
        while row < 4 {
            out[col * 4 + row] = a[row] * b[col * 4]
                + a[4 + row] * b[col * 4 + 1]
                + a[8 + row] * b[col * 4 + 2]
                + a[12 + row] * b[col * 4 + 3];
            row += 1;
        }
        col += 1;
    }
    out
}

fn mat4_translate(x: f32, y: f32, z: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
    ]
}

fn mat4_rot_y(angle: f32) -> [f32; 16] {
    let (s, c) = sin_cos(angle);
    [
        c, 0.0, -s, 0.0, 0.0, 1.0, 0.0, 0.0, s, 0.0, c, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn mat4_rot_x(angle: f32) -> [f32; 16] {
    let (s, c) = sin_cos(angle);
    [
        1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn mat4_perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let f = 1.0 / tan_half(fov_y * 0.5);
    let nf = 1.0 / (near - far);
    [
        f / aspect,
        0.0,
        0.0,
        0.0,
        0.0,
        f,
        0.0,
        0.0,
        0.0,
        0.0,
        far * nf,
        -1.0,
        0.0,
        0.0,
        (far * near) * nf,
        0.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_frame_meter() {
        let mut meter = Meter::new();
        meter.toggle(100);
        for i in 1..=25 {
            meter.sample(100 + i * 20);
        }
        assert_eq!(meter.values, Some([50, 20, 20]));
        meter.sample(1100);
        assert_eq!(meter.values, Some([2, 500, 500]));
    }

    #[test]
    fn demo_frame_meter_isolation() {
        let mut meter = Meter::new();
        meter.sample(500);
        assert_eq!(meter.values, None);
        meter.toggle(500);
        meter.sample(400);
        meter.sample(900);
        assert_eq!(meter.values, Some([2, 500, 500]));
        meter.toggle(901);
        meter.sample(2000);
        assert_eq!(meter.values, None);
        meter.toggle(3000);
        meter.sample(3016);
        assert_eq!(meter.values, None);
    }

    #[test]
    fn demo_rotation_continuity() {
        for i in -10000..=10000 {
            let x = i as f32 * core::f32::consts::PI / 10000.0;
            let (s, c) = sin_cos(x);
            assert!((s - x.sin()).abs() < 0.00001 && (c - x.cos()).abs() < 0.00001);
        }
    }
}
