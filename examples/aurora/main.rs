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

const WGSL_AURORA: &str = r#"
struct Uniforms {
    p0: vec4<f32>, // time, aspect, mouse_x, mouse_y
    p1: vec4<f32>, // palette, speed, warp, ripple
}

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) col: vec3<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip_pos = vec4<f32>(in.pos, 1.0);
    out.uv = in.pos.xy;
    return out;
}

fn hash21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn palette_color(t: f32, pal: f32) -> vec3<f32> {
    let a = vec3<f32>(0.5, 0.5, 0.5);
    let b = vec3<f32>(0.5, 0.5, 0.5);
    let p = pal % 4.0;
    if (p < 0.5) {
        // Aurora Borealis (emerald, cyan, violet)
        return vec3<f32>(0.10, 0.48, 0.58)
            + vec3<f32>(0.36, 0.46, 0.40) * cos(6.28318 * (t + vec3<f32>(0.55, 0.22, 0.08)));
    } else if (p < 1.5) {
        // Cyberpunk Neon (magenta, cyan, electric blue)
        return a + b * cos(6.28318 * (t + vec3<f32>(0.85, 0.45, 0.12)));
    } else if (p < 2.5) {
        // Solar Flare (gold, coral, crimson)
        return vec3<f32>(0.55, 0.28, 0.16)
            + vec3<f32>(0.45, 0.36, 0.28) * cos(6.28318 * (t + vec3<f32>(0.02, 0.12, 0.28)));
    } else {
        // Deep Ocean (aqua, sapphire, pearl)
        return vec3<f32>(0.14, 0.38, 0.62)
            + vec3<f32>(0.24, 0.38, 0.36) * cos(6.28318 * (t + vec3<f32>(0.62, 0.48, 0.30)));
    }
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = u.p0.x;
    let aspect = u.p0.y;
    let mouse = vec2<f32>(u.p0.z * aspect, u.p0.w);
    let pal = u.p1.x;
    let warp = u.p1.z;
    let ripple = u.p1.w;

    var p = vec2<f32>(in.uv.x * aspect, in.uv.y);
    let d_mouse = length(p - mouse);
    let pull = exp(-d_mouse * 2.2) * (0.45 + 0.15 * sin(t * 2.0));
    p += (mouse - p) * pull * 0.6;

    // Expanding shockwave on click
    if (ripple > 0.001) {
        let wave_r = (1.0 - ripple) * 2.2;
        let ring = exp(-pow((d_mouse - wave_r) * 14.0, 2.0)) * ripple;
        p += normalize(p - mouse + vec2<f32>(0.0001, 0.0)) * ring * 0.16;
    }

    // Background night sky gradient
    let sky_t = clamp(in.uv.y * 0.5 + 0.5, 0.0, 1.0);
    var col = mix(vec3<f32>(0.015, 0.025, 0.055), vec3<f32>(0.005, 0.010, 0.028), sky_t);

    // Subtle twinkling stars
    let sg = p * 26.0;
    let cell = floor(sg);
    let local = fract(sg) - 0.5;
    let rnd = hash21(cell);
    if (rnd > 0.965) {
        let star_d = length(local);
        let twinkle = 0.55 + 0.45 * sin(t * (2.5 + rnd * 4.0) + rnd * 62.8);
        col += vec3<f32>(0.85, 0.92, 1.0) * smoothstep(0.11, 0.0, star_d) * twinkle;
    }

    // Layered domain-warped aurora curtains
    var q = p * vec2<f32>(1.15, 1.35);
    var glow = vec3<f32>(0.0);
    for (var i = 0; i < 4; i = i + 1) {
        let fi = f32(i);
        let freq = 1.6 + fi * 0.65;
        let ph = t * (0.45 + fi * 0.14) + fi * 1.9;
        let wave = sin(q.x * freq + ph + cos(q.y * 1.8 - ph * 0.7) * warp);
        let ribbon = sin(q.y * (1.9 + fi * 0.35) + wave * (1.1 + warp * 0.4) - ph * 0.3);
        let band = exp(-abs(ribbon) * (4.2 + fi * 0.9));
        let vertical = smoothstep(-0.95, 0.35, in.uv.y) * smoothstep(1.25, 0.05, in.uv.y);
        let c = palette_color(fi * 0.17 + q.x * 0.18 + t * 0.06, pal);
        glow += c * band * (0.42 + 0.12 * vertical);
        q = vec2<f32>(
            q.x * 0.92 - q.y * 0.38 + 0.18 * sin(t * 0.25 + fi),
            q.x * 0.38 + q.y * 0.92 + 0.12 * cos(t * 0.32 - fi)
        );
    }

    // Cursor energy orb
    let orb = exp(-d_mouse * 10.0) * 1.1 + exp(-d_mouse * 3.5) * 0.32;
    let orb_col = palette_color(t * 0.12, pal);
    glow += orb_col * orb;

    // Shockwave ring glow
    if (ripple > 0.001) {
        let wave_r = (1.0 - ripple) * 2.2;
        let ring = exp(-pow((d_mouse - wave_r) * 18.0, 2.0)) * ripple;
        glow += (orb_col + vec3<f32>(0.5)) * ring * 1.4;
    }

    // Filmic tone mapping
    col += glow;
    col = col / (vec3<f32>(1.0) + col * 0.65);
    col = pow(max(col, vec3<f32>(0.0)), vec3<f32>(0.92));

    return vec4<f32>(col, 1.0);
}
"#;

const QUAD_VERTS: [f32; 18] = [
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    3.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    -1.0, 3.0, 0.0, 0.0, 0.0, 0.0, //
];

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

struct State {
    w: f32,
    h: f32,
    time_s: f32,
    mouse_x: f32,
    mouse_y: f32,
    target_mx: f32,
    target_my: f32,
    palette: u32,
    speed: f32,
    warp: f32,
    ripple: f32,
    paused: bool,
    pipeline: i32,
    vbuf: i32,
    ubuf: i32,
    ready: bool,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    w: 800.0,
    h: 540.0,
    time_s: 0.0,
    mouse_x: 0.0,
    mouse_y: 0.05,
    target_mx: 0.0,
    target_my: 0.05,
    palette: 0,
    speed: 1.0,
    warp: 1.05,
    ripple: 0.0,
    paused: false,
    pipeline: 0,
    vbuf: 0,
    ubuf: 0,
    ready: false,
}));

#[inline(always)]
fn push_u32(buf: &mut [u8], pos: &mut usize, v: u32) {
    let b = v.to_le_bytes();
    buf[*pos..*pos + 4].copy_from_slice(&b);
    *pos += 4;
}

#[inline(always)]
fn push_f32(buf: &mut [u8], pos: &mut usize, v: f32) {
    push_u32(buf, pos, v.to_bits());
}

fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    // SAFETY: Módulo Wasm monohilo.
    unsafe {
        let st = &mut *STATE.0.get();
        st.w = width.max(160) as f32;
        st.h = height.max(100) as f32;

        let shader = gpu_create_shader(WGSL_AURORA.as_ptr() as i32, WGSL_AURORA.len() as i32);
        let pipeline = gpu_create_pipeline(shader, 1, 0);
        let vbytes = (QUAD_VERTS.len() * 4) as i32;
        let vbuf = gpu_create_buffer(1, vbytes);
        let ubuf = gpu_create_buffer(2, 32);
        if shader > 0 && pipeline > 0 && vbuf > 0 && ubuf > 0 {
            let _ = gpu_write_buffer(vbuf, 0, QUAD_VERTS.as_ptr() as i32, vbytes);
            st.pipeline = pipeline;
            st.vbuf = vbuf;
            st.ubuf = ubuf;
            st.ready = true;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    let mut ev = [0u32; 4];
    // SAFETY: Módulo Wasm monohilo.
    unsafe {
        let st = &mut *STATE.0.get();
        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1];
            let b = ev[2];
            match kind {
                1 => match a {
                    1 => st.speed = clamp(st.speed - 0.2, 0.2, 3.0),
                    2 => st.speed = clamp(st.speed + 0.2, 0.2, 3.0),
                    3 => st.warp = clamp(st.warp + 0.18, 0.2, 2.8),
                    4 => st.warp = clamp(st.warp - 0.18, 0.2, 2.8),
                    32 => st.paused = !st.paused,
                    _ => {}
                },
                3 => {
                    st.target_mx = ((a as f32) / st.w.max(1.0)) * 2.0 - 1.0;
                    st.target_my = 1.0 - ((b as f32) / st.h.max(1.0)) * 2.0;
                }
                4 => {
                    st.target_mx = ((a as f32) / st.w.max(1.0)) * 2.0 - 1.0;
                    st.target_my = 1.0 - ((b as f32) / st.h.max(1.0)) * 2.0;
                    st.palette = (st.palette + 1) % 4;
                    st.ripple = 1.0;
                }
                8 => {
                    st.w = (a as i32).max(160) as f32;
                    st.h = (b as i32).max(100) as f32;
                }
                _ => {}
            }
        }

        let dt = clamp(dt_ms as f32 / 1000.0, 0.0, 0.05);
        if !st.paused {
            st.time_s += dt * st.speed;
        }
        // Seguimiento suave del cursor
        let follow = clamp(dt * 9.0, 0.0, 1.0);
        st.mouse_x += (st.target_mx - st.mouse_x) * follow;
        st.mouse_y += (st.target_my - st.mouse_y) * follow;
        st.ripple = (st.ripple - dt * 1.15).max(0.0);

        if !st.ready {
            return;
        }

        let uniforms: [f32; 8] = [
            st.time_s,
            st.w / st.h.max(1.0),
            st.mouse_x,
            st.mouse_y,
            st.palette as f32,
            st.speed,
            st.warp,
            st.ripple,
        ];
        let _ = gpu_write_buffer(st.ubuf, 0, uniforms.as_ptr() as i32, 32);

        let mut cmds = [0u8; 64];
        let mut cpos = 0usize;
        // Clear
        cmds[cpos] = 1;
        cpos += 1;
        push_f32(&mut cmds, &mut cpos, 0.01);
        push_f32(&mut cmds, &mut cpos, 0.02);
        push_f32(&mut cmds, &mut cpos, 0.05);
        push_f32(&mut cmds, &mut cpos, 1.0);
        // SetPipeline
        cmds[cpos] = 2;
        cpos += 1;
        push_u32(&mut cmds, &mut cpos, st.pipeline as u32);
        // SetVertexBuffer
        cmds[cpos] = 3;
        cpos += 1;
        push_u32(&mut cmds, &mut cpos, 0);
        push_u32(&mut cmds, &mut cpos, st.vbuf as u32);
        // SetUniformBuffer
        cmds[cpos] = 4;
        cpos += 1;
        push_u32(&mut cmds, &mut cpos, 0);
        push_u32(&mut cmds, &mut cpos, st.ubuf as u32);
        // Draw
        cmds[cpos] = 6;
        cpos += 1;
        push_u32(&mut cmds, &mut cpos, 3);
        push_u32(&mut cmds, &mut cpos, 0);

        let _ = gpu_submit(cmds.as_ptr() as i32, cpos as i32);
    }
}
