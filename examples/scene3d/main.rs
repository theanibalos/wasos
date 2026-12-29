#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    fn input_poll(out_ptr: i32) -> i32;
    fn gpu_create_buffer(usage: i32, size: i32) -> i32;
    fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32;
    fn gpu_create_shader(ptr: i32, len: i32) -> i32;
    fn gpu_create_pipeline(shader: i32, layout: i32, flags: i32) -> i32;
    fn gpu_submit(ptr: i32, len: i32) -> i32;
}

const WGSL_SCENE: &str = r#"
struct Uniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    light_dir: vec4<f32>,
    eye_pos: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) norm: vec3<f32>,
    @location(2) col: vec3<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_norm: vec3<f32>,
    @location(2) col: vec3<f32>,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    let wp = u.model * vec4<f32>(in.pos, 1.0);
    out.clip_pos = u.mvp * vec4<f32>(in.pos, 1.0);
    out.world_pos = wp.xyz;
    out.world_norm = normalize((u.model * vec4<f32>(in.norm, 0.0)).xyz);
    out.col = in.col;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.world_norm);
    let l = normalize(u.light_dir.xyz);
    let v = normalize(u.eye_pos.xyz - in.world_pos);
    let h = normalize(l + v);

    let ndotl = max(dot(n, l), 0.0);
    let spec = pow(max(dot(n, h), 0.0), 36.0) * 0.55;
    let rim = pow(1.0 - max(dot(n, v), 0.0), 3.0) * 0.18;

    let lit = in.col * (0.20 + 0.85 * ndotl)
        + vec3<f32>(1.0, 0.96, 0.90) * spec
        + vec3<f32>(0.22, 0.48, 0.86) * rim;
    return vec4<f32>(clamp(lit, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

// Geometría estática máxima: 26 cubos * 36 vértices * 9 floats = 8424 floats.
const MAX_FLOATS: usize = 8640;
static VERTS: Cell<[f32; MAX_FLOATS]> = Cell(UnsafeCell::new([0.0; MAX_FLOATS]));

struct SceneState {
    vertex_count: u32,
    vbuf: i32,
    ubuf: i32,
    pipeline: i32,
    yaw: f32,
    pitch: f32,
    dist: f32,
    spin: f32,
    aspect: f32,
    dragging: bool,
    last_x: i32,
    last_y: i32,
    auto_spin: bool,
}

static STATE: Cell<SceneState> = Cell(UnsafeCell::new(SceneState {
    vertex_count: 0,
    vbuf: 0,
    ubuf: 0,
    pipeline: 0,
    yaw: 0.62,
    pitch: 0.42,
    dist: 5.4,
    spin: 0.0,
    aspect: 800.0 / 484.0,
    dragging: false,
    last_x: 0,
    last_y: 0,
    auto_spin: true,
}));

fn push_vert(verts: &mut [f32; MAX_FLOATS], idx: &mut usize, p: [f32; 3], n: [f32; 3], c: [f32; 3]) {
    if *idx + 9 > MAX_FLOATS {
        return;
    }
    verts[*idx] = p[0];
    verts[*idx + 1] = p[1];
    verts[*idx + 2] = p[2];
    verts[*idx + 3] = n[0];
    verts[*idx + 4] = n[1];
    verts[*idx + 5] = n[2];
    verts[*idx + 6] = c[0];
    verts[*idx + 7] = c[1];
    verts[*idx + 8] = c[2];
    *idx += 9;
}

fn push_quad(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    d: [f32; 3],
    n: [f32; 3],
    col: [f32; 3],
) {
    push_vert(verts, idx, a, n, col);
    push_vert(verts, idx, b, n, col);
    push_vert(verts, idx, c, n, col);
    push_vert(verts, idx, a, n, col);
    push_vert(verts, idx, c, n, col);
    push_vert(verts, idx, d, n, col);
}

#[allow(clippy::too_many_arguments)]
fn push_box(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    cx: f32,
    cy: f32,
    cz: f32,
    hx: f32,
    hy: f32,
    hz: f32,
    faces: [[f32; 3]; 6],
) {
    let x0 = cx - hx;
    let x1 = cx + hx;
    let y0 = cy - hy;
    let y1 = cy + hy;
    let z0 = cz - hz;
    let z1 = cz + hz;

    // +Z frente
    push_quad(verts, idx, [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [0.0, 0.0, 1.0], faces[0]);
    // -Z atrás
    push_quad(verts, idx, [x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [0.0, 0.0, -1.0], faces[1]);
    // +X derecha
    push_quad(verts, idx, [x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [1.0, 0.0, 0.0], faces[2]);
    // -X izquierda
    push_quad(verts, idx, [x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [-1.0, 0.0, 0.0], faces[3]);
    // +Y arriba
    push_quad(verts, idx, [x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0], [0.0, 1.0, 0.0], faces[4]);
    // -Y abajo
    push_quad(verts, idx, [x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1], [0.0, -1.0, 0.0], faces[5]);
}

fn sin_f32(mut x: f32) -> f32 {
    const PI: f32 = core::f32::consts::PI;
    const TWO_PI: f32 = core::f32::consts::TAU;
    const HALF_PI: f32 = core::f32::consts::FRAC_PI_2;
    while x > PI {
        x -= TWO_PI;
    }
    while x < -PI {
        x += TWO_PI;
    }
    if x > HALF_PI {
        x = PI - x;
    } else if x < -HALF_PI {
        x = -PI - x;
    }
    let x2 = x * x;
    let x3 = x * x2;
    let x5 = x3 * x2;
    let x7 = x5 * x2;
    let x9 = x7 * x2;
    x - x3 / 6.0 + x5 / 120.0 - x7 / 5040.0 + x9 / 362880.0
}

fn cos_f32(x: f32) -> f32 {
    sin_f32(x + core::f32::consts::FRAC_PI_2)
}

fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut g = x;
    let mut i = 0;
    while i < 8 {
        g = 0.5 * (g + x / g);
        i += 1;
    }
    g
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = sqrt_f32(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    if len <= 1e-6 {
        [0.0, 0.0, 1.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn mul_mat4(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    let mut c = 0;
    while c < 4 {
        let mut r = 0;
        while r < 4 {
            out[c * 4 + r] = a[r] * b[c * 4]
                + a[4 + r] * b[c * 4 + 1]
                + a[8 + r] * b[c * 4 + 2]
                + a[12 + r] * b[c * 4 + 3];
            r += 1;
        }
        c += 1;
    }
    out
}

fn perspective_rh(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let half = fov_y_rad * 0.5;
    let f = cos_f32(half) / sin_f32(half);
    let nf = 1.0 / (near - far);
    [
        f / aspect, 0.0, 0.0, 0.0,
        0.0, f, 0.0, 0.0,
        0.0, 0.0, far * nf, -1.0,
        0.0, 0.0, (near * far) * nf, 0.0,
    ]
}

fn look_at_rh(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = normalize3([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]]);
    let s = normalize3(cross3(f, up));
    let u = cross3(s, f);
    [
        s[0], u[0], -f[0], 0.0,
        s[1], u[1], -f[1], 0.0,
        s[2], u[2], -f[2], 0.0,
        -dot3(s, eye), -dot3(u, eye), dot3(f, eye), 1.0,
    ]
}

fn rot_y(angle: f32) -> [f32; 16] {
    let c = cos_f32(angle);
    let s = sin_f32(angle);
    [
        c, 0.0, -s, 0.0,
        0.0, 1.0, 0.0, 0.0,
        s, 0.0, c, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(w: i32, h: i32) {
    // SAFETY: Ejecución monohilo dentro de la instancia Wasm.
    let verts = unsafe { &mut *VERTS.0.get() };
    let st = unsafe { &mut *STATE.0.get() };
    if w > 0 && h > 0 {
        st.aspect = (w as f32) / (h as f32);
    }

    let mut idx = 0usize;
    // Cubo central vibrante
    push_box(
        verts,
        &mut idx,
        0.0,
        0.48,
        0.0,
        0.58,
        0.58,
        0.58,
        [
            [0.24, 0.72, 0.98],
            [0.16, 0.48, 0.88],
            [0.98, 0.46, 0.30],
            [0.88, 0.30, 0.56],
            [0.34, 0.92, 0.64],
            [0.94, 0.76, 0.24],
        ],
    );

    // 3 bloques satélites
    let sat1 = [[0.98, 0.62, 0.22]; 6];
    push_box(verts, &mut idx, -1.35, 0.75, 0.45, 0.26, 0.26, 0.26, sat1);
    let sat2 = [[0.32, 0.90, 0.68]; 6];
    push_box(verts, &mut idx, 1.38, 0.92, -0.35, 0.24, 0.34, 0.24, sat2);
    let sat3 = [[0.78, 0.48, 0.98]; 6];
    push_box(verts, &mut idx, 0.15, 1.38, -1.25, 0.28, 0.22, 0.28, sat3);

    // Personaje 3D original en movimiento (torso/abdomen frontal, cabeza y extremidades)
    let body_col = [[0.20, 0.56, 0.78]; 6];
    push_box(verts, &mut idx, 1.15, 0.18, 0.95, 0.26, 0.34, 0.18, body_col);
    let head_col = [[0.96, 0.80, 0.66]; 6];
    push_box(verts, &mut idx, 1.15, 0.72, 0.95, 0.18, 0.18, 0.18, head_col);
    let limb_col = [[0.14, 0.26, 0.42]; 6];
    push_box(verts, &mut idx, 0.82, 0.22, 0.95, 0.08, 0.26, 0.08, limb_col);
    push_box(verts, &mut idx, 1.48, 0.22, 0.95, 0.08, 0.26, 0.08, limb_col);
    push_box(verts, &mut idx, 1.01, -0.28, 0.95, 0.09, 0.18, 0.09, limb_col);
    push_box(verts, &mut idx, 1.29, -0.28, 0.95, 0.09, 0.18, 0.09, limb_col);

    // Base ajedrezada 4x4
    let mut gx = 0;
    while gx < 4 {
        let mut gz = 0;
        while gz < 4 {
            let cx = -1.35 + (gx as f32) * 0.90;
            let cz = -1.35 + (gz as f32) * 0.90;
            let light = (gx + gz) % 2 == 0;
            let top = if light {
                [0.26, 0.33, 0.46]
            } else {
                [0.12, 0.16, 0.24]
            };
            let side = [0.09, 0.12, 0.18];
            push_box(
                verts,
                &mut idx,
                cx,
                -0.55,
                cz,
                0.44,
                0.10,
                0.44,
                [side, side, side, side, top, side],
            );
            gz += 1;
        }
        gx += 1;
    }

    st.vertex_count = (idx / 9) as u32;
    let byte_len = (idx * 4) as i32;

    // SAFETY: Llamadas ABI acotadas por memoria lineal Wasm.
    unsafe {
        st.vbuf = gpu_create_buffer(1, byte_len);
        let _ = gpu_write_buffer(st.vbuf, 0, verts.as_ptr() as i32, byte_len);
        st.ubuf = gpu_create_buffer(2, 160);
        let shader = gpu_create_shader(WGSL_SCENE.as_ptr() as i32, WGSL_SCENE.len() as i32);
        st.pipeline = gpu_create_pipeline(shader, 2, 0b11);
    }
}

fn push_cmd_u32(buf: &mut [u8; 64], pos: &mut usize, v: u32) {
    let b = v.to_le_bytes();
    buf[*pos] = b[0];
    buf[*pos + 1] = b[1];
    buf[*pos + 2] = b[2];
    buf[*pos + 3] = b[3];
    *pos += 4;
}

fn push_cmd_f32(buf: &mut [u8; 64], pos: &mut usize, v: f32) {
    push_cmd_u32(buf, pos, v.to_bits());
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    // SAFETY: Ejecución monohilo dentro de la instancia Wasm.
    let st = unsafe { &mut *STATE.0.get() };

    let mut ev = [0u32; 4];
    // SAFETY: `ev` tiene exactamente 16 bytes.
    while unsafe { input_poll(ev.as_mut_ptr() as i32) } == 1 {
        let kind = ev[0];
        let a = ev[1] as i32;
        let b = ev[2] as i32;
        match kind {
            1 => match a {
                1 => {
                    st.yaw -= 0.12;
                    st.auto_spin = false;
                }
                2 => {
                    st.yaw += 0.12;
                    st.auto_spin = false;
                }
                3 => st.pitch = (st.pitch + 0.08).clamp(-1.15, 1.35),
                4 => st.pitch = (st.pitch - 0.08).clamp(-1.15, 1.35),
                _ => {}
            },
            4 => {
                st.dragging = true;
                st.last_x = a;
                st.last_y = b;
                st.auto_spin = false;
            }
            5 => {
                st.dragging = false;
            }
            3 => {
                if st.dragging {
                    let dx = (a - st.last_x) as f32;
                    let dy = (b - st.last_y) as f32;
                    st.yaw += dx * 0.012;
                    st.pitch = (st.pitch + dy * 0.010).clamp(-1.15, 1.35);
                    st.last_x = a;
                    st.last_y = b;
                }
            }
            7 => {
                st.dist = (st.dist - (a as f32) * 0.25).clamp(2.4, 11.0);
            }
            8 => {
                if a > 0 && b > 0 {
                    st.aspect = (a as f32) / (b as f32);
                }
            }
            _ => {}
        }
    }

    if st.auto_spin {
        st.spin += (dt_ms as f32) * 0.00085;
    }

    let cy = cos_f32(st.pitch);
    let sy = sin_f32(st.pitch);
    let cx = cos_f32(st.yaw);
    let sx = sin_f32(st.yaw);
    let eye = [st.dist * cy * sx, st.dist * sy + 0.35, st.dist * cy * cx];

    let model = rot_y(st.spin);
    let view = look_at_rh(eye, [0.0, 0.25, 0.0], [0.0, 1.0, 0.0]);
    let proj = perspective_rh(0.85, st.aspect, 0.1, 60.0);
    let vp = mul_mat4(&proj, &view);
    let mvp = mul_mat4(&vp, &model);

    let mut uniform_bytes = [0u8; 160];
    let mut off = 0usize;
    let mut i = 0usize;
    while i < 16 {
        let bytes = mvp[i].to_le_bytes();
        uniform_bytes[off..off + 4].copy_from_slice(&bytes);
        off += 4;
        i += 1;
    }
    i = 0;
    while i < 16 {
        let bytes = model[i].to_le_bytes();
        uniform_bytes[off..off + 4].copy_from_slice(&bytes);
        off += 4;
        i += 1;
    }
    for v in [0.58f32, 0.92, 0.65, 1.0, eye[0], eye[1], eye[2], 1.0] {
        let bytes = v.to_le_bytes();
        uniform_bytes[off..off + 4].copy_from_slice(&bytes);
        off += 4;
    }

    let mut cmds = [0u8; 64];
    let mut cpos = 3usize;
    // Clear
    cmds[cpos] = 1;
    cpos += 1;
    push_cmd_f32(&mut cmds, &mut cpos, 0.06);
    push_cmd_f32(&mut cmds, &mut cpos, 0.08);
    push_cmd_f32(&mut cmds, &mut cpos, 0.13);
    push_cmd_f32(&mut cmds, &mut cpos, 1.0);
    // SetPipeline
    cmds[cpos] = 2;
    cpos += 1;
    push_cmd_u32(&mut cmds, &mut cpos, st.pipeline as u32);
    // SetVertexBuffer
    cmds[cpos] = 3;
    cpos += 1;
    push_cmd_u32(&mut cmds, &mut cpos, 0);
    push_cmd_u32(&mut cmds, &mut cpos, st.vbuf as u32);
    // SetUniformBuffer
    cmds[cpos] = 4;
    cpos += 1;
    push_cmd_u32(&mut cmds, &mut cpos, 0);
    push_cmd_u32(&mut cmds, &mut cpos, st.ubuf as u32);
    // Draw
    cmds[cpos] = 6;
    cpos += 1;
    push_cmd_u32(&mut cmds, &mut cpos, st.vertex_count | (1 << 24));
    push_cmd_u32(&mut cmds, &mut cpos, 0);

    unsafe {
        let _ = gpu_write_buffer(st.ubuf, 0, uniform_bytes.as_ptr() as i32, 160);
        cmds[0] = 0x82;
        cmds[1..3].copy_from_slice(&((cpos - 3) as u16).to_le_bytes());
        let _ = gpu_submit(cmds.as_ptr() as i32, cpos as i32);
    }
}
