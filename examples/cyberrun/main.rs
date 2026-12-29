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
    fn audio_open(
        sample_rate_hz: i32,
        channels: i32,
        sample_format: i32,
        ring_buffer_bytes: i32,
    ) -> i32;
    fn audio_write_pcm(stream_id: i32, ptr: i32, len: i32) -> i32;
    fn audio_close(stream_id: i32) -> i32;
}

const SAMPLE_RATE: i32 = 48_000;
const CHANNELS: i32 = 2;
const FORMAT_PCM_I16: i32 = 1;
const RING_BYTES: i32 = 19_200; // 4800 stereo frames = 100 ms
const MAX_CHUNK_FRAMES: usize = 960;

// Geometría dinámica en BSS: hasta 4096 vértices (Pos3Normal3Color3 = 9 f32/vértice = 147_456 B).
const MAX_VERTS: usize = 4096;
const MAX_FLOATS: usize = MAX_VERTS * 9;
const VBUF_BYTES: i32 = (MAX_FLOATS * 4) as i32;
const UBUF_BYTES: i32 = 112; // mat4x4 (64) + 3 * vec4 (48)

const MAX_OBSTACLES: usize = 16;
const MAX_CRYSTALS: usize = 10;
const MAX_PARTICLES: usize = 28;
const MAX_LANES: usize = 5;
const LANE_CENTERS: [f32; MAX_LANES] = [-3.6, -1.8, 0.0, 1.8, 3.6];
const TRACK_HALF_W: f32 = 4.6;
const FAR_Z: f32 = -68.0;
const PLAYER_Z: f32 = 2.0;

// Bajo Outrun: Em -> C -> D -> Bm (incrementos u32 = freq * 2^32 / 48000).
const OUTRUN_BASS_INC: [u32; 4] = [
    3_686_978, // E1 (41.20 Hz)
    5_852_467, // C2 (65.41 Hz)
    6_569_426, // D2 (73.42 Hz)
    5_523_999, // B1 (61.74 Hz)
];

// Notas del chime de cristal (pentatónica Em alta).
const CHIME_BASE_INC: [u32; 5] = [
    58_989_148, // E5 (659.25 Hz)
    70_149_272, // G5 (783.99 Hz)
    78_741_066, // A5 (880.00 Hz)
    88_382_552, // B5 (987.77 Hz)
    105_105_424, // D6 (1174.66 Hz)
];

const WGSL_GAME: &str = r#"
struct Uniforms {
    vp: mat4x4<f32>,
    eye_pos: vec4<f32>,
    fog_col: vec4<f32>, // rgb + density en .w
    fx: vec4<f32>,      // hit_flash, turbo, time_sec, game_over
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
    out.clip_pos = u.vp * vec4<f32>(in.pos, 1.0);
    out.world_pos = in.pos;
    out.world_norm = in.norm;
    out.col = in.col;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.world_norm);
    let view_vec = u.eye_pos.xyz - in.world_pos;
    let dist = length(view_vec);
    let v = view_vec / max(dist, 0.001);

    let l = normalize(vec3<f32>(0.32, 0.88, 0.45));
    let h = normalize(l + v);
    let ndotl = max(dot(n, l), 0.0);
    let spec = pow(max(dot(n, h), 0.0), 28.0) * 0.48;
    let fres = pow(1.0 - max(dot(n, v), 0.0), 2.8);

    // Las caras con color > 1.0 son emisivas (neón, propulsores, cristales, HUD).
    let max_c = max(in.col.r, max(in.col.g, in.col.b));
    let emissive = clamp((max_c - 0.92) * 1.4, 0.0, 1.0);

    let lit_col = in.col * (0.28 + 0.82 * ndotl)
        + vec3<f32>(1.0, 0.95, 0.92) * spec
        + in.col * fres * (0.45 + 0.35 * u.fx.y);

    var col = mix(lit_col, in.col * (1.05 + 0.25 * u.fx.y), emissive);

    // Niebla exponencial hacia el horizonte synthwave
    let fog_f = 1.0 - exp(-dist * dist * u.fog_col.w);
    col = mix(col, u.fog_col.xyz, clamp(fog_f, 0.0, 0.94));

    // Flash rojo al recibir impacto + tinte cian suave en turbo + pulso rojo en Game Over
    col = mix(col, vec3<f32>(1.0, 0.12, 0.18), clamp(u.fx.x * 0.55, 0.0, 0.65));
    col = col + vec3<f32>(0.04, 0.16, 0.26) * (u.fx.y * 0.45);
    if (u.fx.w > 0.5) {
        let pulse = 0.5 + 0.5 * sin(u.fx.z * 6.0);
        col = mix(col, col * vec3<f32>(1.0, 0.35, 0.42), 0.35 + 0.25 * pulse);
    }

    // Tone mapping suave
    col = col / (col + vec3<f32>(0.55));
    col = col * 1.45;
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

static VERTS: Cell<[f32; MAX_FLOATS]> = Cell(UnsafeCell::new([0.0; MAX_FLOATS]));

#[derive(Clone, Copy)]
struct Obstacle {
    active: bool,
    x: f32,
    z: f32,
    hx: f32,
    hy: f32,
    hz: f32,
    kind: u8, // 0 = monolito, 1 = puerta alta
}

impl Obstacle {
    const fn empty() -> Self {
        Self {
            active: false,
            x: 0.0,
            z: 0.0,
            hx: 0.6,
            hy: 0.8,
            hz: 0.6,
            kind: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Crystal {
    active: bool,
    x: f32,
    z: f32,
    spin: f32,
}

impl Crystal {
    const fn empty() -> Self {
        Self {
            active: false,
            x: 0.0,
            z: 0.0,
            spin: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct Particle {
    active: bool,
    x: f32,
    y: f32,
    z: f32,
    vx: f32,
    vy: f32,
    vz: f32,
    life: f32,
    max_life: f32,
    col: [f32; 3],
    size: f32,
}

impl Particle {
    const fn empty() -> Self {
        Self {
            active: false,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            vx: 0.0,
            vy: 0.0,
            vz: 0.0,
            life: 0.0,
            max_life: 1.0,
            col: [1.0, 1.0, 1.0],
            size: 0.1,
        }
    }
}

struct GameState {
    vbuf: i32,
    ubuf: i32,
    pipeline: i32,
    stream_id: i32,
    vp_w: f32,
    vp_h: f32,
    aspect: f32,

    // Jugador y controles
    player_x: f32,
    player_vx: f32,
    player_roll: f32,
    mouse_steer_active: bool,
    mouse_target_x: f32,
    key_left: bool,
    key_right: bool,
    key_up: bool,
    key_down: bool,
    mouse_down: bool,

    // Estado de partida
    rng: u32,
    time_sec: f32,
    scroll: f32,
    speed: f32,
    distance: f32,
    score: u32,
    combo: u32,
    combo_timer: f32,
    shields: i32,
    invuln: f32,
    hit_flash: f32,
    shake: f32,
    game_over: bool,
    obs_timer: f32,
    crys_timer: f32,

    obstacles: [Obstacle; MAX_OBSTACLES],
    crystals: [Crystal; MAX_CRYSTALS],
    particles: [Particle; MAX_PARTICLES],

    // Audio en vivo (aritmética entera pura, sin libm)
    sample_counter: u32,
    step_16th: u32,
    bass_phase: u32,
    bass_env: i32,
    bass_lp: i32,
    eng_phase: u32,
    chime_phase: u32,
    chime_inc: u32,
    chime_env: i32,
    chime_stage: u32,
    hit_env: i32,
    hit_phase: u32,
    hit_rng: u32,
    go_env: i32,
    go_phase: u32,
    go_inc: u32,
    launch_env: i32,
    launch_phase: u32,

    pcm: [i16; MAX_CHUNK_FRAMES * 2],
}

static STATE: Cell<GameState> = Cell(UnsafeCell::new(GameState {
    vbuf: 0,
    ubuf: 0,
    pipeline: 0,
    stream_id: 0,
    vp_w: 800.0,
    vp_h: 484.0,
    aspect: 800.0 / 484.0,

    player_x: 0.0,
    player_vx: 0.0,
    player_roll: 0.0,
    mouse_steer_active: false,
    mouse_target_x: 0.0,
    key_left: false,
    key_right: false,
    key_up: false,
    key_down: false,
    mouse_down: false,

    rng: 0xC0DE_CAFE,
    time_sec: 0.0,
    scroll: 0.0,
    speed: 22.0,
    distance: 0.0,
    score: 0,
    combo: 1,
    combo_timer: 0.0,
    shields: 3,
    invuln: 0.0,
    hit_flash: 0.0,
    shake: 0.0,
    game_over: false,
    obs_timer: 0.55,
    crys_timer: 0.90,

    obstacles: [Obstacle::empty(); MAX_OBSTACLES],
    crystals: [Crystal::empty(); MAX_CRYSTALS],
    particles: [Particle::empty(); MAX_PARTICLES],

    sample_counter: 0,
    step_16th: 0,
    bass_phase: 0,
    bass_env: 0,
    bass_lp: 0,
    eng_phase: 0,
    chime_phase: 0,
    chime_inc: 58_989_148,
    chime_env: 0,
    chime_stage: 0,
    hit_env: 0,
    hit_phase: 0,
    hit_rng: 0x1357_9BDF,
    go_env: 0,
    go_phase: 0,
    go_inc: 28_000_000,
    launch_env: 0,
    launch_phase: 0,

    pcm: [0; MAX_CHUNK_FRAMES * 2],
}));

// ---- Matemáticas #![no_std] puras (sin libm) ----

#[inline(always)]
fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

#[inline(always)]
fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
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
    x - x3 / 6.0 + x5 / 120.0 - x7 / 5040.0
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
        [0.0, 1.0, 0.0]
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

fn look_at_rh(eye: [f32; 3], center: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = normalize3([center[0] - eye[0], center[1] - eye[1], center[2] - eye[2]]);
    let s = normalize3(cross3(f, up));
    let u = cross3(s, f);
    [
        s[0], u[0], -f[0], 0.0,
        s[1], u[1], -f[1], 0.0,
        s[2], u[2], -f[2], 0.0,
        -dot3(s, eye), -dot3(u, eye), dot3(f, eye), 1.0,
    ]
}

fn next_rand(rng: &mut u32) -> u32 {
    let mut x = *rng;
    if x == 0 {
        x = 0x9E37_79B9;
    }
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *rng = x;
    x
}

fn rand_unit(rng: &mut u32) -> f32 {
    ((next_rand(rng) & 0xFFFF) as f32) / 65_535.0
}

// ---- Emisión de geometría 3D ----

#[inline(always)]
fn push_vert(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    p: [f32; 3],
    n: [f32; 3],
    c: [f32; 3],
) {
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

#[allow(clippy::too_many_arguments)]
fn push_tri(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    col: [f32; 3],
) {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = normalize3(cross3(ab, ac));
    push_vert(verts, idx, a, n, col);
    push_vert(verts, idx, b, n, col);
    push_vert(verts, idx, c, n, col);
}

#[allow(clippy::too_many_arguments)]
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
    side_col: [f32; 3],
    top_col: [f32; 3],
) {
    let (x0, x1) = (cx - hx, cx + hx);
    let (y0, y1) = (cy - hy, cy + hy);
    let (z0, z1) = (cz - hz, cz + hz);
    push_quad(verts, idx, [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [0.0, 0.0, 1.0], side_col);
    push_quad(verts, idx, [x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [0.0, 0.0, -1.0], side_col);
    push_quad(verts, idx, [x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [1.0, 0.0, 0.0], side_col);
    push_quad(verts, idx, [x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [-1.0, 0.0, 0.0], side_col);
    push_quad(verts, idx, [x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0], [0.0, 1.0, 0.0], top_col);
    push_quad(verts, idx, [x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1], [0.0, -1.0, 0.0], side_col);
}

#[allow(clippy::too_many_arguments)]
fn push_octahedron(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    cx: f32,
    cy: f32,
    cz: f32,
    r: f32,
    h: f32,
    angle: f32,
    col_a: [f32; 3],
    col_b: [f32; 3],
) {
    let ca = cos_f32(angle);
    let sa = sin_f32(angle);
    let p0 = [cx + r * ca, cy, cz + r * sa];
    let p1 = [cx - r * sa, cy, cz + r * ca];
    let p2 = [cx - r * ca, cy, cz - r * sa];
    let p3 = [cx + r * sa, cy, cz - r * ca];
    let top = [cx, cy + h, cz];
    let bot = [cx, cy - h, cz];

    push_tri(verts, idx, p0, p1, top, col_a);
    push_tri(verts, idx, p1, p2, top, col_b);
    push_tri(verts, idx, p2, p3, top, col_a);
    push_tri(verts, idx, p3, p0, top, col_b);

    push_tri(verts, idx, p1, p0, bot, col_b);
    push_tri(verts, idx, p2, p1, bot, col_a);
    push_tri(verts, idx, p3, p2, bot, col_b);
    push_tri(verts, idx, p0, p3, bot, col_a);
}

#[inline(always)]
fn rot_roll_shift(local: [f32; 3], cx: f32, cy: f32, cz: f32, cr: f32, sr: f32) -> [f32; 3] {
    [
        cx + local[0] * cr - local[1] * sr,
        cy + local[0] * sr + local[1] * cr,
        cz + local[2],
    ]
}

fn push_ship(verts: &mut [f32; MAX_FLOATS], idx: &mut usize, st: &GameState) {
    let cx = st.player_x;
    let cy = 0.56 + 0.08 * sin_f32(st.time_sec * 4.2);
    let cz = PLAYER_Z;
    let cr = cos_f32(st.player_roll);
    let sr = sin_f32(st.player_roll);
    let turbo = if st.key_up || st.mouse_down { 1.0 } else { 0.0 };

    let tf = |p: [f32; 3]| rot_roll_shift(p, cx, cy, cz, cr, sr);

    let nose = tf([0.0, 0.02, -1.35]);
    let top_mid = tf([0.0, 0.28, -0.05]);
    let top_back = tf([0.0, 0.20, 0.72]);
    let side_l = tf([-0.34, 0.0, 0.55]);
    let side_r = tf([0.34, 0.0, 0.55]);
    let bot_back = tf([0.0, -0.14, 0.65]);

    let wing_l_front = tf([-0.26, -0.02, -0.15]);
    let wing_l_tip = tf([-1.05, -0.10, 0.62]);
    let wing_l_rear = tf([-0.28, -0.02, 0.66]);
    let wing_r_front = tf([0.26, -0.02, -0.15]);
    let wing_r_tip = tf([1.05, -0.10, 0.62]);
    let wing_r_rear = tf([0.28, -0.02, 0.66]);

    let hull_hi = [0.22, 0.76, 1.08];
    let hull_mid = [0.14, 0.42, 0.85];
    let hull_dark = [0.08, 0.16, 0.34];
    let wing_col = [0.12, 0.56, 0.92];
    let trim_col = [1.25, 0.28, 0.85];
    let canopy_col = [0.95, 1.30, 1.45];

    // Fuselaje
    push_tri(verts, idx, nose, top_mid, side_l, hull_hi);
    push_tri(verts, idx, nose, side_r, top_mid, hull_hi);
    push_tri(verts, idx, top_mid, top_back, side_l, hull_mid);
    push_tri(verts, idx, top_mid, side_r, top_back, hull_mid);
    push_tri(verts, idx, nose, side_l, bot_back, hull_dark);
    push_tri(verts, idx, nose, bot_back, side_r, hull_dark);
    push_tri(verts, idx, side_l, top_back, bot_back, hull_dark);
    push_tri(verts, idx, top_back, side_r, bot_back, hull_dark);

    // Cabina cristalina
    let c_front = tf([0.0, 0.16, -0.58]);
    let c_l = tf([-0.14, 0.12, -0.05]);
    let c_r = tf([0.14, 0.12, -0.05]);
    let c_peak = tf([0.0, 0.34, 0.08]);
    push_tri(verts, idx, c_front, c_peak, c_l, canopy_col);
    push_tri(verts, idx, c_front, c_r, c_peak, canopy_col);

    // Alas barridas + punta neón
    push_tri(verts, idx, wing_l_front, wing_l_rear, wing_l_tip, wing_col);
    push_tri(verts, idx, wing_r_front, wing_r_tip, wing_r_rear, wing_col);
    let fl_tip_up = tf([-1.05, 0.20, 0.72]);
    let fr_tip_up = tf([1.05, 0.20, 0.72]);
    push_tri(verts, idx, wing_l_tip, wing_l_rear, fl_tip_up, trim_col);
    push_tri(verts, idx, wing_r_rear, wing_r_tip, fr_tip_up, trim_col);

    // Llamas gemelas de los propulsores
    let flame_len = 0.65 + 0.55 * turbo + 0.18 * sin_f32(st.time_sec * 36.0);
    let flame_col = if turbo > 0.5 {
        [0.45, 1.45, 1.65]
    } else {
        [1.45, 0.68, 0.25]
    };
    for side in [-0.22f32, 0.22f32] {
        let a = tf([side - 0.10, 0.03, 0.68]);
        let b = tf([side + 0.10, 0.03, 0.68]);
        let c = tf([side, 0.14, 0.68]);
        let tip = tf([side, 0.04, 0.68 + flame_len]);
        push_tri(verts, idx, a, b, tip, flame_col);
        push_tri(verts, idx, b, c, tip, flame_col);
        push_tri(verts, idx, c, a, tip, flame_col);
    }
}

fn push_hud(verts: &mut [f32; MAX_FLOATS], idx: &mut usize, st: &GameState) {
    // HUD 3D flotante integrado sobre la popa/plano frontal de cámara
    let hud_z = 3.2;
    let hud_y = 2.65;

    // 3 indicadores de escudo (izquierda)
    let mut s = 0i32;
    while s < 3 {
        let x = -2.2 + (s as f32) * 0.42;
        let col = if s < st.shields {
            [0.25, 1.38, 1.55]
        } else {
            [0.18, 0.12, 0.20]
        };
        push_box(verts, idx, x, hud_y, hud_z, 0.14, 0.08, 0.04, col, col);
        s += 1;
    }

    // Barra de velocidad / combo (centro)
    let fill = clamp_f32((st.speed - 16.0) / 30.0, 0.12, 1.0);
    let bar_col = if st.key_up || st.mouse_down {
        [0.45, 1.55, 1.65]
    } else if st.combo > 3 {
        [1.55, 1.12, 0.22]
    } else {
        [1.32, 0.25, 0.92]
    };
    push_box(verts, idx, 0.0, hud_y, hud_z, 0.95 * fill, 0.055, 0.04, bar_col, bar_col);

    // Pips de progreso de puntuación (derecha, cada 100 pts)
    let pips = clamp_i32((st.score / 100) as i32, 0, 5);
    let mut p = 0i32;
    while p < 5 {
        let x = 1.45 + (p as f32) * 0.26;
        let col = if p < pips {
            [1.52, 1.28, 0.22]
        } else {
            [0.14, 0.16, 0.26]
        };
        push_box(verts, idx, x, hud_y, hud_z, 0.085, 0.085, 0.04, col, col);
        p += 1;
    }
}

fn spawn_particles(
    st: &mut GameState,
    x: f32,
    y: f32,
    z: f32,
    count: usize,
    col: [f32; 3],
    power: f32,
) {
    let mut spawned = 0usize;
    let mut i = 0usize;
    while i < MAX_PARTICLES && spawned < count {
        if !st.particles[i].active {
            let a = rand_unit(&mut st.rng) * core::f32::consts::TAU;
            let spd = (0.35 + rand_unit(&mut st.rng) * 0.95) * power;
            let life = 0.35 + rand_unit(&mut st.rng) * 0.45;
            st.particles[i] = Particle {
                active: true,
                x,
                y,
                z,
                vx: cos_f32(a) * spd,
                vy: (0.4 + rand_unit(&mut st.rng) * 1.1) * power,
                vz: sin_f32(a) * spd * 0.6,
                life,
                max_life: life,
                col,
                size: 0.09 + rand_unit(&mut st.rng) * 0.12,
            };
            spawned += 1;
        }
        i += 1;
    }
}

fn reset_game(st: &mut GameState) {
    st.player_x = 0.0;
    st.player_vx = 0.0;
    st.player_roll = 0.0;
    st.scroll = 0.0;
    st.speed = 22.0;
    st.distance = 0.0;
    st.score = 0;
    st.combo = 1;
    st.combo_timer = 0.0;
    st.shields = 3;
    st.invuln = 0.8;
    st.hit_flash = 0.0;
    st.shake = 0.0;
    st.game_over = false;
    st.obs_timer = 0.50;
    st.crys_timer = 0.80;
    st.obstacles = [Obstacle::empty(); MAX_OBSTACLES];
    st.crystals = [Crystal::empty(); MAX_CRYSTALS];
    st.particles = [Particle::empty(); MAX_PARTICLES];
    st.launch_env = 28_000;
    st.launch_phase = 0;
}

// ---- Síntesis de audio en tiempo real (48 kHz estéreo, entero puro) ----

#[inline(always)]
fn saw_i16(phase: u32) -> i32 {
    ((phase >> 17) as i32) - 16_384
}

#[inline(always)]
fn tri_i16(phase: u32) -> i32 {
    let p = (phase >> 16) as i32;
    if p < 32_768 {
        p - 16_384
    } else {
        (65_535 - p) - 16_384
    }
}

fn synth_audio(st: &mut GameState, frames: usize) {
    let pcm_ptr = st.pcm.as_mut_ptr();
    // La cadencia del bajo acelera ligeramente con la velocidad de la nave
    let step_len = clamp_i32(7200 - (st.speed as i32) * 58, 3800, 6600) as u32;
    let eng_inc = (4_200_000u32).wrapping_add(((st.speed as u32) * 145_000).min(12_000_000));

    let mut i = 0usize;
    while i < frames {
        if st.sample_counter == 0 {
            let step = st.step_16th & 31;
            if (step & 1) == 0 {
                st.bass_env = if (step & 3) == 0 { 26_000 } else { 18_500 };
            }
        }

        let bar = ((st.step_16th >> 3) & 3) as usize;
        let bass_inc = if (st.step_16th & 1) == 1 {
            OUTRUN_BASS_INC[bar] * 2
        } else {
            OUTRUN_BASS_INC[bar]
        };

        // 1. Bajo Outrun con filtro pasa-bajos entero (más suave si Game Over)
        let b_raw = saw_i16(st.bass_phase);
        st.bass_phase = st.bass_phase.wrapping_add(bass_inc);
        let cutoff = if st.game_over {
            24
        } else {
            34 + ((st.bass_env >> 8) & 110)
        };
        st.bass_lp += ((b_raw - st.bass_lp) * cutoff) >> 8;
        let bass_vol = if st.game_over { 12 } else { 32 };
        let bass_sig = ((st.bass_lp * (st.bass_env >> 7)) >> 9) * bass_vol / 32;

        // 2. Zumbido armónico de motor
        let eng_sig = if st.game_over {
            0
        } else {
            let e = tri_i16(st.eng_phase);
            st.eng_phase = st.eng_phase.wrapping_add(eng_inc);
            e >> 4
        };

        // 3. Chime de cristal (3 notas rápidas ascendentes)
        let mut chime_sig = 0i32;
        if st.chime_env > 20 {
            chime_sig = (tri_i16(st.chime_phase) * (st.chime_env >> 7)) >> 9;
            st.chime_phase = st.chime_phase.wrapping_add(st.chime_inc);
        }

        // 4. Impacto de escudo (ruido blanco + golpe grave)
        let mut hit_sig = 0i32;
        if st.hit_env > 20 {
            let noise = ((next_rand(&mut st.hit_rng) & 0xFFFF) as i32) - 32_768;
            let thud = tri_i16(st.hit_phase);
            st.hit_phase = st.hit_phase.wrapping_add(6_200_000);
            hit_sig = (((noise >> 2) + (thud >> 1)) * (st.hit_env >> 7)) >> 8;
        }

        // 5. Descenso de Game Over
        let mut go_sig = 0i32;
        if st.go_env > 20 {
            go_sig = (saw_i16(st.go_phase) * (st.go_env >> 7)) >> 9;
            st.go_phase = st.go_phase.wrapping_add(st.go_inc);
        }

        // 6. Acorde de despegue al reiniciar
        let mut launch_sig = 0i32;
        if st.launch_env > 20 {
            let a = tri_i16(st.launch_phase);
            let b = tri_i16(st.launch_phase.wrapping_mul(3) >> 1);
            st.launch_phase = st.launch_phase.wrapping_add(29_494_574);
            launch_sig = (((a + b) >> 1) * (st.launch_env >> 7)) >> 9;
        }

        // Ligero paneo estéreo según la posición de la nave
        let pan = clamp_i32((st.player_x * 16.0) as i32, -64, 64);
        let fx_sig = chime_sig + hit_sig + go_sig + launch_sig;
        let l = clamp_i32(bass_sig + eng_sig + ((fx_sig * (128 - pan)) >> 7), -28_000, 28_000) as i16;
        let r = clamp_i32(bass_sig + eng_sig + ((fx_sig * (128 + pan)) >> 7), -28_000, 28_000) as i16;

        // SAFETY: `i < frames <= MAX_CHUNK_FRAMES`, buffer de tamaño `MAX_CHUNK_FRAMES * 2`.
        unsafe {
            core::ptr::write(pcm_ptr.add(i * 2), l);
            core::ptr::write(pcm_ptr.add(i * 2 + 1), r);
        }

        if (i & 31) == 0 {
            st.bass_env = (st.bass_env * 249) >> 8;
            st.hit_env = (st.hit_env * 244) >> 8;
            st.launch_env = (st.launch_env * 250) >> 8;
            if st.go_env > 0 {
                st.go_env = (st.go_env * 253) >> 8;
                st.go_inc = st.go_inc.saturating_sub(28_000).max(2_200_000);
            }
            if st.chime_env > 0 {
                st.chime_env = (st.chime_env * 248) >> 8;
                st.chime_stage = st.chime_stage.wrapping_add(1);
                if st.chime_stage == 40 || st.chime_stage == 80 {
                    st.chime_inc = st.chime_inc.saturating_add(st.chime_inc / 4);
                }
            }
        }

        st.sample_counter += 1;
        if st.sample_counter >= step_len {
            st.sample_counter = 0;
            st.step_16th = st.step_16th.wrapping_add(1);
        }
        i += 1;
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
pub extern "C" fn wasos_init(w: i32, h: i32) {
    // SAFETY: Ejecución monohilo dentro de la instancia Wasm.
    let st = unsafe { &mut *STATE.0.get() };
    if w > 0 && h > 0 {
        st.vp_w = w as f32;
        st.vp_h = h as f32;
        st.aspect = st.vp_w / st.vp_h;
    }
    reset_game(st);

    // SAFETY: Llamadas ABI acotadas por memoria lineal Wasm.
    unsafe {
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
        }
        let sid = audio_open(SAMPLE_RATE, CHANNELS, FORMAT_PCM_I16, RING_BYTES);
        st.stream_id = if sid > 0 { sid } else { 0 };

        st.vbuf = gpu_create_buffer(1, VBUF_BYTES);
        st.ubuf = gpu_create_buffer(2, UBUF_BYTES);
        let shader = gpu_create_shader(WGSL_GAME.as_ptr() as i32, WGSL_GAME.len() as i32);
        // layout = 2 (Pos3Normal3Color3), flags = 0b01 (depth_test = true, cull_back = false)
        st.pipeline = gpu_create_pipeline(shader, 2, 0b01);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    // SAFETY: Ejecución monohilo dentro de la instancia Wasm.
    let st = unsafe { &mut *STATE.0.get() };
    let verts = unsafe { &mut *VERTS.0.get() };
    let dt_clamped = clamp_i32(dt_ms, 1, 50);
    let dt = (dt_clamped as f32) * 0.001;

    let mut ev = [0u32; 4];
    let mut restart_pressed = false;
    // SAFETY: `ev` tiene exactamente 16 bytes.
    while unsafe { input_poll(ev.as_mut_ptr() as i32) } == 1 {
        let kind = ev[0];
        let a = ev[1] as i32;
        let b = ev[2] as i32;
        match kind {
            1 => {
                restart_pressed = true;
                match a {
                    1 => {
                        st.key_left = true;
                        st.mouse_steer_active = false;
                    }
                    2 => {
                        st.key_right = true;
                        st.mouse_steer_active = false;
                    }
                    3 => st.key_up = true,
                    4 => st.key_down = true,
                    _ => {}
                }
            }
            2 => match a {
                1 => st.key_left = false,
                2 => st.key_right = false,
                3 => st.key_up = false,
                4 => st.key_down = false,
                _ => {}
            },
            3 => {
                if st.vp_w > 1.0 {
                    let nx = ((a as f32) / st.vp_w) * 2.0 - 1.0;
                    st.mouse_target_x = clamp_f32(nx * 4.4, -4.1, 4.1);
                    st.mouse_steer_active = true;
                }
            }
            4 => {
                st.mouse_down = true;
                restart_pressed = true;
            }
            5 => {
                st.mouse_down = false;
            }
            8 => {
                if a > 0 && b > 0 {
                    st.vp_w = a as f32;
                    st.vp_h = b as f32;
                    st.aspect = st.vp_w / st.vp_h;
                }
            }
            _ => {}
        }
    }

    st.time_sec += dt;

    if st.game_over {
        if restart_pressed {
            reset_game(st);
        } else {
            st.speed *= 0.94;
        }
    } else {
        // Velocidad base progresiva + turbo / freno
        let base_spd = clamp_f32(22.0 + st.distance * 0.018, 22.0, 38.0);
        let target_spd = if st.key_up || st.mouse_down {
            base_spd + 13.0
        } else if st.key_down {
            (base_spd - 8.0).max(14.0)
        } else {
            base_spd
        };
        st.speed += (target_spd - st.speed) * clamp_f32(dt * 5.0, 0.0, 1.0);

        // Movimiento lateral (teclado o seguimiento suave del ratón)
        let steer_dir = (if st.key_right { 1.0 } else { 0.0 }) - (if st.key_left { 1.0 } else { 0.0 });
        if steer_dir != 0.0 {
            st.player_vx += steer_dir * 42.0 * dt;
            st.player_vx *= 0.88;
        } else if st.mouse_steer_active {
            let err = st.mouse_target_x - st.player_x;
            st.player_vx = clamp_f32(err * 9.0, -14.0, 14.0);
        } else {
            st.player_vx *= 0.82;
        }
        st.player_x = clamp_f32(st.player_x + st.player_vx * dt, -4.05, 4.05);
        let roll_goal = clamp_f32(-st.player_vx * 0.068, -0.58, 0.58);
        st.player_roll += (roll_goal - st.player_roll) * clamp_f32(dt * 12.0, 0.0, 1.0);

        st.scroll += st.speed * dt;
        st.distance += st.speed * dt;
        if st.combo_timer > 0.0 {
            st.combo_timer -= dt;
            if st.combo_timer <= 0.0 {
                st.combo = 1;
            }
        }
        if st.invuln > 0.0 {
            st.invuln = (st.invuln - dt).max(0.0);
        }
        if st.hit_flash > 0.0 {
            st.hit_flash = (st.hit_flash - dt * 2.6).max(0.0);
        }
        if st.shake > 0.0 {
            st.shake = (st.shake - dt * 2.4).max(0.0);
        }

        // Spawner procedural de obstáculos
        st.obs_timer -= dt;
        if st.obs_timer <= 0.0 {
            let interval = clamp_f32(0.88 - st.distance * 0.0005, 0.36, 0.88);
            st.obs_timer = interval * (0.75 + rand_unit(&mut st.rng) * 0.45);
            let count = if (next_rand(&mut st.rng) & 3) == 0 { 2 } else { 1 };
            let mut k = 0;
            while k < count {
                let lane = (next_rand(&mut st.rng) as usize) % MAX_LANES;
                let mut i = 0;
                while i < MAX_OBSTACLES {
                    if !st.obstacles[i].active {
                        let tall = (next_rand(&mut st.rng) & 1) == 0;
                        st.obstacles[i] = Obstacle {
                            active: true,
                            x: LANE_CENTERS[lane],
                            z: FAR_Z - (k as f32) * 3.0,
                            hx: if tall { 0.62 } else { 0.72 },
                            hy: if tall { 1.65 } else { 0.82 },
                            hz: 0.62,
                            kind: if tall { 1 } else { 0 },
                        };
                        break;
                    }
                    i += 1;
                }
                k += 1;
            }
        }

        // Spawner de cristales de energía
        st.crys_timer -= dt;
        if st.crys_timer <= 0.0 {
            st.crys_timer = 0.65 + rand_unit(&mut st.rng) * 0.75;
            let lane = (next_rand(&mut st.rng) as usize) % MAX_LANES;
            let mut i = 0;
            while i < MAX_CRYSTALS {
                if !st.crystals[i].active {
                    st.crystals[i] = Crystal {
                        active: true,
                        x: LANE_CENTERS[lane],
                        z: FAR_Z - 4.0,
                        spin: rand_unit(&mut st.rng) * core::f32::consts::TAU,
                    };
                    break;
                }
                i += 1;
            }
        }

        // Actualizar obstáculos y colisiones
        let mut oi = 0usize;
        while oi < MAX_OBSTACLES {
            if st.obstacles[oi].active {
                st.obstacles[oi].z += st.speed * dt;
                let ob = st.obstacles[oi];
                if ob.z > 8.0 {
                    st.obstacles[oi].active = false;
                } else if st.invuln <= 0.0
                    && (ob.z - PLAYER_Z).abs() < ob.hz + 0.65
                    && (ob.x - st.player_x).abs() < ob.hx + 0.62
                {
                    st.obstacles[oi].active = false;
                    st.shields -= 1;
                    st.combo = 1;
                    st.hit_flash = 1.0;
                    st.shake = 1.0;
                    st.hit_env = 32_767;
                    st.invuln = 1.25;
                    spawn_particles(st, ob.x, 0.8, ob.z, 14, [1.55, 0.25, 0.55], 7.5);
                    if st.shields <= 0 {
                        st.game_over = true;
                        st.go_env = 30_000;
                        st.go_inc = 26_000_000;
                        spawn_particles(st, st.player_x, 0.7, PLAYER_Z, 24, [1.65, 0.55, 0.22], 10.0);
                    }
                }
            }
            oi += 1;
        }

        // Actualizar cristales y recogida
        let mut ci = 0usize;
        while ci < MAX_CRYSTALS {
            if st.crystals[ci].active {
                st.crystals[ci].z += st.speed * dt;
                st.crystals[ci].spin += dt * 3.8;
                let cr = st.crystals[ci];
                if cr.z > 8.0 {
                    st.crystals[ci].active = false;
                } else if (cr.z - PLAYER_Z).abs() < 1.25 && (cr.x - st.player_x).abs() < 1.05 {
                    st.crystals[ci].active = false;
                    st.combo = (st.combo + 1).min(8);
                    st.combo_timer = 3.2;
                    st.score = st.score.saturating_add(25 * st.combo);
                    st.chime_inc = CHIME_BASE_INC[(st.combo as usize - 1) % CHIME_BASE_INC.len()];
                    st.chime_env = 28_000;
                    st.chime_stage = 0;
                    st.chime_phase = 0;
                    spawn_particles(st, cr.x, 0.85, cr.z, 10, [1.55, 1.32, 0.28], 5.8);
                }
            }
            ci += 1;
        }
    }

    // Actualizar partículas 3D
    let mut pi = 0usize;
    while pi < MAX_PARTICLES {
        if st.particles[pi].active {
            st.particles[pi].life -= dt;
            if st.particles[pi].life <= 0.0 {
                st.particles[pi].active = false;
            } else {
                st.particles[pi].vy -= 12.0 * dt;
                st.particles[pi].x += st.particles[pi].vx * dt;
                st.particles[pi].y += st.particles[pi].vy * dt;
                st.particles[pi].z += (st.particles[pi].vz + st.speed * 0.25) * dt;
                if st.particles[pi].y < 0.05 {
                    st.particles[pi].y = 0.05;
                    st.particles[pi].vy *= -0.45;
                }
            }
        }
        pi += 1;
    }

    // ---- Construir escena 3D dinámica ----
    let mut idx = 0usize;

    // 1. Pista principal oscura
    push_quad(
        verts,
        &mut idx,
        [-TRACK_HALF_W, 0.0, 12.0],
        [TRACK_HALF_W, 0.0, 12.0],
        [TRACK_HALF_W, 0.0, FAR_Z],
        [-TRACK_HALF_W, 0.0, FAR_Z],
        [0.0, 1.0, 0.0],
        [0.05, 0.04, 0.12],
    );

    // 2. Líneas de carril longitudinales emisivas
    let lane_div_col = [0.24, 0.82, 1.25];
    for lx in [-2.7f32, -0.9, 0.9, 2.7] {
        push_quad(
            verts,
            &mut idx,
            [lx - 0.04, 0.015, 10.0],
            [lx + 0.04, 0.015, 10.0],
            [lx + 0.04, 0.015, FAR_Z],
            [lx - 0.04, 0.015, FAR_Z],
            [0.0, 1.0, 0.0],
            lane_div_col,
        );
    }

    // 3. Barras transversales en movimiento (sensación de velocidad)
    let grid_step = 4.0f32;
    let offset = st.scroll - ((st.scroll / grid_step) as i32 as f32) * grid_step;
    let mut gz = -66.0 + offset;
    let bar_col = [1.18, 0.22, 0.88];
    while gz < 10.0 {
        push_quad(
            verts,
            &mut idx,
            [-TRACK_HALF_W, 0.02, gz + 0.10],
            [TRACK_HALF_W, 0.02, gz + 0.10],
            [TRACK_HALF_W, 0.02, gz - 0.10],
            [-TRACK_HALF_W, 0.02, gz - 0.10],
            [0.0, 1.0, 0.0],
            bar_col,
        );
        gz += grid_step;
    }

    // 4. Raíles laterales brillantes
    for side in [-1.0f32, 1.0f32] {
        let rx = side * (TRACK_HALF_W + 0.25);
        push_box(
            verts,
            &mut idx,
            rx,
            0.22,
            -28.0,
            0.20,
            0.22,
            40.0,
            [1.30, 0.26, 0.90],
            [0.35, 1.18, 1.45],
        );
    }

    // 5. Pórticos/arcos neón pasando por la autopista
    let arch_step = 18.0f32;
    let arch_off = st.scroll - ((st.scroll / arch_step) as i32 as f32) * arch_step;
    let mut az = -64.0 + arch_off;
    while az < 8.0 {
        let pillar_col = [0.16, 0.20, 0.42];
        let beam_col = [0.22, 1.18, 1.45];
        push_box(verts, &mut idx, -5.8, 3.0, az, 0.42, 3.0, 0.42, pillar_col, beam_col);
        push_box(verts, &mut idx, 5.8, 3.0, az, 0.42, 3.0, 0.42, pillar_col, beam_col);
        push_box(verts, &mut idx, 0.0, 5.8, az, 6.2, 0.24, 0.34, beam_col, beam_col);
        az += arch_step;
    }

    // 6. Sol synthwave lejano
    push_octahedron(
        verts,
        &mut idx,
        0.0,
        4.2,
        -76.0,
        9.5,
        9.5,
        0.0,
        [1.55, 0.42, 0.55],
        [1.65, 0.92, 0.24],
    );

    // 7. Obstáculos
    let mut oi = 0usize;
    while oi < MAX_OBSTACLES {
        let ob = st.obstacles[oi];
        if ob.active {
            let (side_col, top_col) = if ob.kind == 1 {
                ([1.32, 0.16, 0.42], [1.65, 0.48, 0.78])
            } else {
                ([1.38, 0.24, 0.22], [1.65, 0.72, 0.22])
            };
            push_box(verts, &mut idx, ob.x, ob.hy, ob.z, ob.hx, ob.hy, ob.hz, side_col, top_col);
        }
        oi += 1;
    }

    // 8. Cristales giratorios
    let mut ci = 0usize;
    while ci < MAX_CRYSTALS {
        let cr = st.crystals[ci];
        if cr.active {
            let bob = 0.85 + 0.20 * sin_f32(cr.spin * 1.4);
            push_octahedron(
                verts,
                &mut idx,
                cr.x,
                bob,
                cr.z,
                0.42,
                0.62,
                cr.spin,
                [1.65, 1.32, 0.25],
                [0.45, 1.48, 1.55],
            );
        }
        ci += 1;
    }

    // 9. Partículas
    let mut pi = 0usize;
    while pi < MAX_PARTICLES {
        let pt = st.particles[pi];
        if pt.active {
            let s = pt.size * clamp_f32(pt.life / pt.max_life, 0.15, 1.0);
            push_box(verts, &mut idx, pt.x, pt.y, pt.z, s, s, s, pt.col, pt.col);
        }
        pi += 1;
    }

    // 10. Nave del jugador (con parpadeo breve durante invulnerabilidad)
    let blink_visible = st.invuln <= 0.0 || (((st.time_sec * 16.0) as i32) & 1) == 0;
    if !st.game_over && blink_visible {
        push_ship(verts, &mut idx, st);
    } else if st.game_over {
        // Monolito central pulsante de alerta al perder (cualquier tecla/clic reinicia)
        let p = 0.85 + 0.15 * sin_f32(st.time_sec * 9.0);
        push_octahedron(
            verts,
            &mut idx,
            0.0,
            1.6,
            -1.0,
            1.05 * p,
            1.45 * p,
            st.time_sec * 1.8,
            [1.65, 0.16, 0.24],
            [1.45, 0.45, 0.18],
        );
    }

    // 11. HUD 3D flotante (escudos, barra de velocidad/combo, pips de puntuación)
    push_hud(verts, &mut idx, st);

    let vert_count = (idx / 9) as u32;
    let byte_len = (idx * 4) as i32;

    // Cámara tercera persona con leve seguimiento y shake al impactar
    let shake_x = if st.shake > 0.0 {
        sin_f32(st.time_sec * 67.0) * st.shake * 0.28
    } else {
        0.0
    };
    let shake_y = if st.shake > 0.0 {
        cos_f32(st.time_sec * 59.0) * st.shake * 0.22
    } else {
        0.0
    };
    let eye = [
        st.player_x * 0.45 + shake_x,
        3.25 + shake_y,
        7.8,
    ];
    let view = look_at_rh(eye, [st.player_x * 0.28, 0.9, -12.0], [0.0, 1.0, 0.0]);
    let fov = if st.key_up || st.mouse_down { 1.04 } else { 0.94 };
    let proj = perspective_rh(fov, st.aspect.max(0.2), 0.1, 110.0);
    let vp = mul_mat4(&proj, &view);

    let mut uniform_bytes = [0u8; UBUF_BYTES as usize];
    let mut off = 0usize;
    let mut m = 0usize;
    while m < 16 {
        uniform_bytes[off..off + 4].copy_from_slice(&vp[m].to_le_bytes());
        off += 4;
        m += 1;
    }
    let turbo_f = if st.key_up || st.mouse_down { 1.0 } else { 0.0 };
    let go_f = if st.game_over { 1.0 } else { 0.0 };
    for v in [
        eye[0], eye[1], eye[2], 1.0,
        0.10, 0.03, 0.16, 0.00055,
        st.hit_flash, turbo_f, st.time_sec, go_f,
    ] {
        uniform_bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
        off += 4;
    }

    // Sintetizar audio PCM
    let frames = clamp_i32(48 * dt_clamped, 1, MAX_CHUNK_FRAMES as i32) as usize;
    synth_audio(st, frames);
    if st.stream_id > 0 {
        let pcm_bytes = (frames * 4) as i32;
        // SAFETY: `st.pcm` tiene capacidad `MAX_CHUNK_FRAMES * 2` muestras i16.
        unsafe {
            let _ = audio_write_pcm(st.stream_id, st.pcm.as_ptr() as i32, pcm_bytes);
        }
    }

    let mut cmds = [0u8; 64];
    let mut cpos = 3usize;
    // Clear
    cmds[cpos] = 1;
    cpos += 1;
    push_cmd_f32(&mut cmds, &mut cpos, 0.08);
    push_cmd_f32(&mut cmds, &mut cpos, 0.02);
    push_cmd_f32(&mut cmds, &mut cpos, 0.14);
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
    push_cmd_u32(&mut cmds, &mut cpos, vert_count | (1 << 24));
    push_cmd_u32(&mut cmds, &mut cpos, 0);

    // SAFETY: Llamadas ABI acotadas sobre memoria lineal Wasm.
    unsafe {
        if byte_len > 0 {
            let _ = gpu_write_buffer(st.vbuf, 0, verts.as_ptr() as i32, byte_len);
        }
        let _ = gpu_write_buffer(st.ubuf, 0, uniform_bytes.as_ptr() as i32, UBUF_BYTES);
        cmds[0] = 0x82;
        cmds[1..3].copy_from_slice(&((cpos - 3) as u16).to_le_bytes());
        let _ = gpu_submit(cmds.as_ptr() as i32, cpos as i32);
    }
}
