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
    fn gamepad_state(pad: i32, out_ptr: i32) -> i32;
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

// Geometria dinamica en BSS: hasta 16384 vertices (Pos3Normal3Color3 = 9 f32/vertice).
const MAX_VERTS: usize = 16_384;
const MAX_FLOATS: usize = MAX_VERTS * 9;
const VBUF_BYTES: i32 = (MAX_FLOATS * 4) as i32; // 589_824 B
const UBUF_BYTES: i32 = 128; // vp (64) + 4 * vec4 (64)

const MAZE_W: usize = 15;
const MAZE_H: usize = 15;
const TILE: f32 = 1.6;
const HALF_MAZE_W: f32 = (MAZE_W as f32) * TILE * 0.5;
const HALF_MAZE_H: f32 = (MAZE_H as f32) * TILE * 0.5;

const MAX_PARTICLES: usize = 64;
const TRAIL_LEN: usize = 6;
const GHOST_COUNT: usize = 4;
const POWER_DURATION: f32 = 8.0;

// Laberinto simetrico 15x15 sin callejones sin salida ni puntos inalcanzables.
// '#' muro, '.' pellet, 'o' power pellet, '=' puerta casa fantasmas, ' ' vacio / tunel.
const MAZE_TEMPLATE: [&[u8; MAZE_W]; MAZE_H] = [
    b"###############", // 0
    b"#o.....#.....o#", // 1
    b"#.##.#.#.#.##.#", // 2
    b"#.............#", // 3
    b"#.##.#...#.##.#", // 4
    b"#....#...#....#", // 5
    b"###..##=##..###", // 6
    b"   ..#   #..   ", // 7 (warp tunnel)
    b"###..#####..###", // 8
    b"#.............#", // 9
    b"#.##.##.##.##.#", // 10
    b"#o.#... ...#.o#", // 11 (spawn Pac-Man en 7,11)
    b"##.#.##.##.#.##", // 12
    b"#.............#", // 13
    b"###############", // 14
];

const WGSL_PACMAN: &str = r#"
struct Uniforms {
    vp: mat4x4<f32>,
    eye_pos: vec4<f32>,
    pac_light: vec4<f32>, // xyz = pos Pac-Man, w = energia power mode 0..1
    shockwave: vec4<f32>, // xy = centro xz, z = radio actual, w = intensidad 0..1
    fx: vec4<f32>,        // hit_flash, power_flash, time_sec, game_over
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

    let l = normalize(vec3<f32>(0.36, 0.90, 0.34));
    let h = normalize(l + v);
    let ndotl = max(dot(n, l), 0.0);
    let spec = pow(max(dot(n, h), 0.0), 32.0) * 0.45;
    let fres = pow(1.0 - max(dot(n, v), 0.0), 2.6);

    // Luz puntual dinamica que acompana a Pac-Man
    let to_pac = u.pac_light.xyz - in.world_pos;
    let pac_d2 = dot(to_pac, to_pac);
    let pac_l = to_pac / max(sqrt(pac_d2), 0.001);
    let pac_ndotl = max(dot(n, pac_l), 0.0);
    let atten = 1.0 / (1.0 + pac_d2 * 0.095);
    let power_mix = clamp(u.pac_light.w, 0.0, 1.0);
    let pulse_p = 0.5 + 0.5 * sin(u.fx.z * 11.0);
    let pac_tint = mix(
        vec3<f32>(1.0, 0.85, 0.25),
        mix(vec3<f32>(0.18, 0.95, 1.0), vec3<f32>(1.0, 0.25, 0.95), pulse_p),
        power_mix,
    );
    let pac_glow = pac_tint * atten * (0.28 + 0.72 * pac_ndotl) * (0.65 + 0.85 * power_mix);

    // Los colores > 0.92 se tratan como emisivos (neon, ojos, pellets, HUD)
    let max_c = max(in.col.r, max(in.col.g, in.col.b));
    let emissive = clamp((max_c - 0.92) * 1.45, 0.0, 1.0);

    let lit_col = in.col * (0.26 + 0.78 * ndotl)
        + in.col * pac_glow
        + vec3<f32>(1.0, 0.97, 0.90) * spec
        + in.col * fres * (0.38 + 0.28 * power_mix);

    var col = mix(lit_col, in.col * (1.05 + 0.22 * power_mix), emissive);

    // Onda de choque neon expansiva en suelo y muros
    if (u.shockwave.w > 0.005) {
        let d_ring = length(in.world_pos.xz - u.shockwave.xy);
        let ring = exp(-pow(abs(d_ring - u.shockwave.z) * 1.35, 2.0));
        let ring_col = mix(vec3<f32>(0.25, 0.95, 1.0), vec3<f32>(1.0, 0.88, 0.25), pulse_p);
        col = col + ring_col * ring * u.shockwave.w * 1.35;
    }

    // Flashes de impacto, power pellet y Game Over
    col = mix(col, vec3<f32>(1.0, 0.14, 0.18), clamp(u.fx.x * 0.58, 0.0, 0.65));
    col = col + vec3<f32>(0.28, 0.90, 1.0) * (u.fx.y * 0.28);
    if (u.fx.w > 0.5) {
        let pulse = 0.5 + 0.5 * sin(u.fx.z * 6.5);
        col = mix(col, col * vec3<f32>(1.0, 0.35, 0.40), 0.32 + 0.24 * pulse);
    }

    // Niebla sutil en bordes lejanos
    let fog_f = 1.0 - exp(-dist * dist * 0.00022);
    col = mix(col, vec3<f32>(0.03, 0.02, 0.09), clamp(fog_f, 0.0, 0.75));

    // Tone mapping suave
    col = col / (col + vec3<f32>(0.55));
    col = col * 1.48;
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

static VERTS: Cell<[f32; MAX_FLOATS]> = Cell(UnsafeCell::new([0.0; MAX_FLOATS]));

// Direcciones: 0 = Ninguna, 1 = Izquierda (-X), 2 = Derecha (+X), 3 = Arriba (-Z), 4 = Abajo (+Z)
const DIR_NONE: u8 = 0;
const DIR_LEFT: u8 = 1;
const DIR_RIGHT: u8 = 2;
const DIR_UP: u8 = 3;
const DIR_DOWN: u8 = 4;

fn dir_vec(dir: u8) -> (i32, i32) {
    match dir {
        DIR_LEFT => (-1, 0),
        DIR_RIGHT => (1, 0),
        DIR_UP => (0, -1),
        DIR_DOWN => (0, 1),
        _ => (0, 0),
    }
}

fn dir_opposite(dir: u8) -> u8 {
    match dir {
        DIR_LEFT => DIR_RIGHT,
        DIR_RIGHT => DIR_LEFT,
        DIR_UP => DIR_DOWN,
        DIR_DOWN => DIR_UP,
        _ => DIR_NONE,
    }
}

fn dir_yaw(dir: u8) -> f32 {
    match dir {
        DIR_RIGHT => 0.0,
        DIR_DOWN => -core::f32::consts::FRAC_PI_2,
        DIR_LEFT => core::f32::consts::PI,
        DIR_UP => core::f32::consts::FRAC_PI_2,
        _ => 0.0,
    }
}

fn tile_to_world_x(tx: f32) -> f32 {
    (tx + 0.5) * TILE - HALF_MAZE_W
}

fn tile_to_world_z(ty: f32) -> f32 {
    (ty + 0.5) * TILE - HALF_MAZE_H
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GhostMode {
    InHouse,
    Normal,
    Frightened,
    Eaten,
}

#[derive(Clone, Copy)]
struct Ghost {
    x: f32,
    y: f32,
    dir: u8,
    mode: GhostMode,
    release_timer: f32,
    color: [f32; 3],
    accent: [f32; 3],
    scatter_tx: i32,
    scatter_ty: i32,
    last_turn_tx: i32,
    last_turn_ty: i32,
    bob_phase: f32,
}

impl Ghost {
    const fn empty() -> Self {
        Self {
            x: 7.0,
            y: 7.0,
            dir: DIR_UP,
            mode: GhostMode::InHouse,
            release_timer: 0.0,
            color: [1.0, 0.2, 0.2],
            accent: [1.5, 0.5, 0.5],
            scatter_tx: 13,
            scatter_ty: 1,
            last_turn_tx: -1,
            last_turn_ty: -1,
            bob_phase: 0.0,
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

#[derive(Clone, Copy)]
struct TrailSample {
    active: bool,
    x: f32,
    y: f32,
    yaw: f32,
    life: f32,
}

impl TrailSample {
    const fn empty() -> Self {
        Self {
            active: false,
            x: 7.0,
            y: 11.0,
            yaw: 0.0,
            life: 0.0,
        }
    }
}

struct GameState {
    vbuf: i32,
    ubuf: i32,
    pipeline: i32,
    stream_id: i32,
    aspect: f32,

    // Laberinto mutable (0=vacio, 1=muro, 2=pellet, 3=power pellet, 4=puerta)
    maze: [u8; MAZE_W * MAZE_H],
    pellets_left: u32,

    // Pac-Man
    pac_x: f32,
    pac_y: f32,
    pac_dir: u8,
    desired_dir: u8,
    pac_yaw: f32,
    pac_mouth_phase: f32,
    pac_squash: f32,
    pac_lean: f32,
    pac_chomp_boost: f32,
    trail_timer: f32,
    trail: [TrailSample; TRAIL_LEN],

    // Fantasmas
    ghosts: [Ghost; GHOST_COUNT],
    wave_timer: f32,
    chase_mode: bool,

    // Partida y game feel
    score: u32,
    high_score: u32,
    lives: i32,
    level: u32,
    power_timer: f32,
    ghost_combo: u32,
    pellet_streak: u32,
    pellet_streak_timer: f32,
    hitstop_timer: f32,
    hit_flash: f32,
    power_flash: f32,
    shake: f32,
    fov_punch: f32,
    shock_x: f32,
    shock_z: f32,
    shock_r: f32,
    shock_w: f32,
    respawn_timer: f32,
    level_clear_timer: f32,
    game_over: bool,
    cam_mode: u8,
    cam_eye: [f32; 3],
    cam_target: [f32; 3],
    cam_initialized: bool,
    gamepad_active: bool,
    gamepad_pulse: f32,
    prev_pad_buttons: u32,
    time_sec: f32,
    rng: u32,

    particles: [Particle; MAX_PARTICLES],

    // Audio PCM sintetizado (enteros puros, sin libm)
    sample_counter: u32,
    waka_env: i32,
    waka_phase: u32,
    waka_inc: u32,
    waka_alt: bool,
    waka_sweep: i32,
    chime_env: i32,
    chime_phase: u32,
    chime_inc: u32,
    chime_stage: u32,
    bass_phase: u32,
    bass_env: i32,
    bass_step: u32,
    death_env: i32,
    death_phase: u32,
    death_inc: u32,
    clear_env: i32,
    clear_phase: u32,
    clear_stage: u32,
    clear_timer: u32,

    pcm: [i16; MAX_CHUNK_FRAMES * 2],
}

static STATE: Cell<GameState> = Cell(UnsafeCell::new(GameState {
    vbuf: 0,
    ubuf: 0,
    pipeline: 0,
    stream_id: 0,
    aspect: 800.0 / 484.0,

    maze: [0; MAZE_W * MAZE_H],
    pellets_left: 0,

    pac_x: 7.0,
    pac_y: 11.0,
    pac_dir: DIR_RIGHT,
    desired_dir: DIR_RIGHT,
    pac_yaw: 0.0,
    pac_mouth_phase: 0.0,
    pac_squash: 0.0,
    pac_lean: 0.0,
    pac_chomp_boost: 0.0,
    trail_timer: 0.0,
    trail: [TrailSample::empty(); TRAIL_LEN],

    ghosts: [Ghost::empty(); GHOST_COUNT],
    wave_timer: 0.0,
    chase_mode: false,

    score: 0,
    high_score: 0,
    lives: 3,
    level: 1,
    power_timer: 0.0,
    ghost_combo: 0,
    pellet_streak: 0,
    pellet_streak_timer: 0.0,
    hitstop_timer: 0.0,
    hit_flash: 0.0,
    power_flash: 0.0,
    shake: 0.0,
    fov_punch: 0.0,
    shock_x: 0.0,
    shock_z: 0.0,
    shock_r: 0.0,
    shock_w: 0.0,
    respawn_timer: 0.0,
    level_clear_timer: 0.0,
    game_over: false,
    cam_mode: 0,
    cam_eye: [0.0, 18.0, 15.0],
    cam_target: [0.0, 0.0, 0.0],
    cam_initialized: false,
    gamepad_active: false,
    gamepad_pulse: 0.0,
    prev_pad_buttons: 0,
    time_sec: 0.0,
    rng: 0xDAC0_FEED,

    particles: [Particle::empty(); MAX_PARTICLES],

    sample_counter: 0,
    waka_env: 0,
    waka_phase: 0,
    waka_inc: 32_000_000,
    waka_alt: false,
    waka_sweep: 0,
    chime_env: 0,
    chime_phase: 0,
    chime_inc: 58_989_148,
    chime_stage: 0,
    bass_phase: 0,
    bass_env: 0,
    bass_step: 0,
    death_env: 0,
    death_phase: 0,
    death_inc: 52_000_000,
    clear_env: 0,
    clear_phase: 0,
    clear_stage: 0,
    clear_timer: 0,

    pcm: [0; MAX_CHUNK_FRAMES * 2],
}));

// ---- Matematicas #![no_std] puras (sin libm) ----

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

#[inline(always)]
fn abs_f32(v: f32) -> f32 {
    if v < 0.0 { -v } else { v }
}

#[inline(always)]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline(always)]
fn floor_f32(v: f32) -> f32 {
    let i = v as i32;
    if (i as f32) > v {
        (i - 1) as f32
    } else {
        i as f32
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

fn wrap_angle_diff(from: f32, to: f32) -> f32 {
    const PI: f32 = core::f32::consts::PI;
    const TWO_PI: f32 = core::f32::consts::TAU;
    let mut d = to - from;
    while d > PI {
        d -= TWO_PI;
    }
    while d < -PI {
        d += TWO_PI;
    }
    d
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
        (near * far) * nf,
        0.0,
    ]
}

fn look_at_rh(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = normalize3([
        target[0] - eye[0],
        target[1] - eye[1],
        target[2] - eye[2],
    ]);
    let s = normalize3(cross3(f, up));
    let u = cross3(s, f);
    [
        s[0],
        u[0],
        -f[0],
        0.0,
        s[1],
        u[1],
        -f[1],
        0.0,
        s[2],
        u[2],
        -f[2],
        0.0,
        -dot3(s, eye),
        -dot3(u, eye),
        dot3(f, eye),
        1.0,
    ]
}

fn rng_next(state: &mut u32) -> u32 {
    let mut x = *state;
    if x == 0 {
        x = 0xA3C5_9AC3;
    }
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x
}

fn rng_f32(state: &mut u32) -> f32 {
    ((rng_next(state) & 0xFFFF) as f32) / 65535.0
}

// ---- Primitivas 3D ----

#[inline(always)]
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

#[inline(always)]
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
    side: [f32; 3],
    top: [f32; 3],
) {
    let x0 = cx - hx;
    let x1 = cx + hx;
    let y0 = cy - hy;
    let y1 = cy + hy;
    let z0 = cz - hz;
    let z1 = cz + hz;
    push_quad(verts, idx, [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [0.0, 0.0, 1.0], side);
    push_quad(verts, idx, [x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [0.0, 0.0, -1.0], side);
    push_quad(verts, idx, [x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [1.0, 0.0, 0.0], side);
    push_quad(verts, idx, [x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [-1.0, 0.0, 0.0], side);
    push_quad(verts, idx, [x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0], [0.0, 1.0, 0.0], top);
    push_quad(verts, idx, [x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1], [0.0, -1.0, 0.0], side);
}

#[allow(clippy::too_many_arguments)]
fn push_open_box(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    cx: f32,
    cy: f32,
    cz: f32,
    hx: f32,
    hy: f32,
    hz: f32,
    side: [f32; 3],
    top: [f32; 3],
) {
    let x0 = cx - hx;
    let x1 = cx + hx;
    let y0 = cy - hy;
    let y1 = cy + hy;
    let z0 = cz - hz;
    let z1 = cz + hz;
    push_quad(verts, idx, [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [0.0, 0.0, 1.0], side);
    push_quad(verts, idx, [x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [0.0, 0.0, -1.0], side);
    push_quad(verts, idx, [x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [1.0, 0.0, 0.0], side);
    push_quad(verts, idx, [x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0], [-1.0, 0.0, 0.0], side);
    push_quad(verts, idx, [x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0], [0.0, 1.0, 0.0], top);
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
    rot: f32,
    col_hi: [f32; 3],
    col_lo: [f32; 3],
) {
    let top = [cx, cy + h, cz];
    let bot = [cx, cy - h, cz];
    let mut ring = [[0.0f32; 3]; 4];
    let mut i = 0;
    while i < 4 {
        let a = rot + (i as f32) * core::f32::consts::FRAC_PI_2;
        ring[i] = [cx + cos_f32(a) * r, cy, cz + sin_f32(a) * r];
        i += 1;
    }
    let mut i = 0;
    while i < 4 {
        let next = (i + 1) & 3;
        push_tri(verts, idx, ring[i], ring[next], top, col_hi);
        push_tri(verts, idx, ring[next], ring[i], bot, col_lo);
        i += 1;
    }
}

/// Cupula facetada que actua como mandibula superior/inferior articulada de Pac-Man.
#[allow(clippy::too_many_arguments)]
fn push_dome_jaw(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    center: [f32; 3],
    yaw: f32,
    mouth_angle: f32,
    sx: f32,
    sy: f32,
    sz: f32,
    radius: f32,
    is_upper: bool,
    col: [f32; 3],
    inner_col: [f32; 3],
) {
    let cy = cos_f32(yaw);
    let sy_r = sin_f32(yaw);
    let pitch = if is_upper { mouth_angle } else { -mouth_angle };
    let cp = cos_f32(pitch);
    let sp = sin_f32(pitch);

    // Transformar un punto en espacio local (+X frente, +Y arriba, +Z derecha) a mundo.
    let xform = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
        // Rotar por pitch en XY
        let px = lx * cp - ly * sp;
        let py = lx * sp + ly * cp;
        let pz = lz;
        // Squash & stretch
        let qx = px * sx;
        let qy = py * sy;
        let qz = pz * sz;
        // Rotar por yaw en XZ (yaw=0 apunta a +X, yaw=+pi/2 apunta a -Z)
        let wx = center[0] + qx * cy + qz * sy_r;
        let wy = center[1] + qy;
        let wz = center[2] - qx * sy_r + qz * cy;
        [wx, wy, wz]
    };

    let segs = 6usize;
    let sign = if is_upper { 1.0 } else { -1.0 };
    let lat_mid = sign * 0.56;
    let r_mid = radius * cos_f32(lat_mid);
    let y_mid = radius * sin_f32(lat_mid);
    let pole = xform(0.0, sign * radius, 0.0);

    let mut i = 0;
    while i < segs {
        let a0 = (i as f32) * core::f32::consts::TAU / (segs as f32);
        let a1 = ((i + 1) as f32) * core::f32::consts::TAU / (segs as f32);
        let c0 = cos_f32(a0);
        let s0 = sin_f32(a0);
        let c1 = cos_f32(a1);
        let s1 = sin_f32(a1);

        let e0 = xform(c0 * radius, 0.0, s0 * radius);
        let e1 = xform(c1 * radius, 0.0, s1 * radius);
        let m0 = xform(c0 * r_mid, y_mid, s0 * r_mid);
        let m1 = xform(c1 * r_mid, y_mid, s1 * r_mid);

        if is_upper {
            push_tri(verts, idx, e0, m0, m1, col);
            push_tri(verts, idx, e0, m1, e1, col);
            push_tri(verts, idx, m0, pole, m1, col);
            push_tri(verts, idx, center, e1, e0, inner_col);
        } else {
            push_tri(verts, idx, e0, m1, m0, col);
            push_tri(verts, idx, e0, e1, m1, col);
            push_tri(verts, idx, m0, m1, pole, col);
            push_tri(verts, idx, center, e0, e1, inner_col);
        }
        i += 1;
    }
}

/// Dibuja un digito de 7 segmentos 3D orientado con base (right, up, fwd).
#[allow(clippy::too_many_arguments)]
fn push_7seg_digit(
    verts: &mut [f32; MAX_FLOATS],
    idx: &mut usize,
    origin: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    fwd: [f32; 3],
    scale: f32,
    digit: u32,
    col: [f32; 3],
) {
    // Bits: a(0) b(1) c(2) d(3) e(4) f(5) g(6)
    const MASKS: [u8; 10] = [
        0b0111_111, // 0
        0b0000_110, // 1
        0b1011_011, // 2
        0b1001_111, // 3
        0b1100_110, // 4
        0b1101_101, // 5
        0b1111_101, // 6
        0b0000_111, // 7
        0b1111_111, // 8
        0b1101_111, // 9
    ];
    let mask = MASKS[(digit % 10) as usize];
    let t = scale * 0.14;
    let w = scale * 0.52;
    let h = scale * 0.52;

    let emit_seg = |verts: &mut [f32; MAX_FLOATS], idx: &mut usize, ox: f32, oy: f32, hw: f32, hh: f32| {
        let p = |sx: f32, sy: f32| -> [f32; 3] {
            let ux = ox + sx;
            let uy = oy + sy;
            [
                origin[0] + right[0] * ux + up[0] * uy,
                origin[1] + right[1] * ux + up[1] * uy,
                origin[2] + right[2] * ux + up[2] * uy,
            ]
        };
        let a = p(-hw, -hh);
        let b = p(hw, -hh);
        let c = p(hw, hh);
        let d = p(-hw, hh);
        push_quad(verts, idx, a, b, c, d, fwd, col);
    };

    if (mask & (1 << 0)) != 0 {
        emit_seg(verts, idx, 0.0, h * 2.0, w, t); // a
    }
    if (mask & (1 << 1)) != 0 {
        emit_seg(verts, idx, w, h * 1.5, t, h * 0.5); // b
    }
    if (mask & (1 << 2)) != 0 {
        emit_seg(verts, idx, w, h * 0.5, t, h * 0.5); // c
    }
    if (mask & (1 << 3)) != 0 {
        emit_seg(verts, idx, 0.0, 0.0, w, t); // d
    }
    if (mask & (1 << 4)) != 0 {
        emit_seg(verts, idx, -w, h * 0.5, t, h * 0.5); // e
    }
    if (mask & (1 << 5)) != 0 {
        emit_seg(verts, idx, -w, h * 1.5, t, h * 0.5); // f
    }
    if (mask & (1 << 6)) != 0 {
        emit_seg(verts, idx, 0.0, h, w, t); // g
    }
}

// ---- Logica del laberinto ----

fn cell_at(maze: &[u8; MAZE_W * MAZE_H], tx: i32, ty: i32) -> u8 {
    if ty < 0 || ty >= MAZE_H as i32 {
        return 1;
    }
    if tx < 0 || tx >= MAZE_W as i32 {
        // Tunel de teletransporte en la fila 7
        return if ty == 7 { 0 } else { 1 };
    }
    maze[(ty as usize) * MAZE_W + (tx as usize)]
}

fn is_walkable_pac(maze: &[u8; MAZE_W * MAZE_H], tx: i32, ty: i32) -> bool {
    let c = cell_at(maze, tx, ty);
    c != 1 && c != 4
}

fn is_walkable_ghost(maze: &[u8; MAZE_W * MAZE_H], tx: i32, ty: i32, allow_gate: bool) -> bool {
    let c = cell_at(maze, tx, ty);
    if c == 1 {
        return false;
    }
    if c == 4 && !allow_gate {
        return false;
    }
    true
}

fn spawn_particles(
    st: &mut GameState,
    wx: f32,
    wy: f32,
    wz: f32,
    count: usize,
    col: [f32; 3],
    speed: f32,
    size: f32,
) {
    let mut spawned = 0usize;
    let mut i = 0usize;
    while i < MAX_PARTICLES && spawned < count {
        if !st.particles[i].active {
            let ang = rng_f32(&mut st.rng) * core::f32::consts::TAU;
            let spd = speed * (0.35 + rng_f32(&mut st.rng) * 0.85);
            let up = 2.4 + rng_f32(&mut st.rng) * (speed * 0.75);
            let max_life = 0.28 + rng_f32(&mut st.rng) * 0.42;
            st.particles[i] = Particle {
                active: true,
                x: wx,
                y: wy,
                z: wz,
                vx: cos_f32(ang) * spd,
                vy: up,
                vz: sin_f32(ang) * spd,
                life: max_life,
                max_life,
                col,
                size: size * (0.7 + rng_f32(&mut st.rng) * 0.7),
            };
            spawned += 1;
        }
        i += 1;
    }
}

fn trigger_shockwave(st: &mut GameState, wx: f32, wz: f32, intensity: f32) {
    st.shock_x = wx;
    st.shock_z = wz;
    st.shock_r = 0.4;
    st.shock_w = intensity;
}

fn reset_entities(st: &mut GameState) {
    st.pac_x = 7.0;
    st.pac_y = 11.0;
    st.pac_dir = DIR_RIGHT;
    st.desired_dir = DIR_RIGHT;
    st.pac_yaw = 0.0;
    st.pac_squash = 0.0;
    st.pac_lean = 0.0;
    st.pac_chomp_boost = 0.0;
    st.power_timer = 0.0;
    st.ghost_combo = 0;
    st.wave_timer = 0.0;
    st.chase_mode = false;
    st.trail = [TrailSample::empty(); TRAIL_LEN];

    let colors = [
        ([1.05, 0.18, 0.24], [1.65, 0.45, 0.42], 13, 1, 0.0, 7.0, 5.0, GhostMode::Normal),  // Blinky
        ([1.05, 0.48, 0.88], [1.65, 0.75, 1.15], 1, 1, 1.5, 7.0, 7.0, GhostMode::InHouse),  // Pinky
        ([0.16, 0.92, 1.05], [0.55, 1.55, 1.65], 13, 13, 3.8, 6.0, 7.0, GhostMode::InHouse), // Inky
        ([1.05, 0.56, 0.14], [1.65, 0.88, 0.35], 1, 13, 6.0, 8.0, 7.0, GhostMode::InHouse),  // Clyde
    ];
    let mut i = 0;
    while i < GHOST_COUNT {
        let (col, acc, sx, sy, rel, gx, gy, mode) = colors[i];
        st.ghosts[i] = Ghost {
            x: gx,
            y: gy,
            dir: if i == 0 { DIR_LEFT } else { DIR_UP },
            mode,
            release_timer: rel,
            color: col,
            accent: acc,
            scatter_tx: sx,
            scatter_ty: sy,
            last_turn_tx: -1,
            last_turn_ty: -1,
            bob_phase: (i as f32) * 1.57,
        };
        i += 1;
    }
}

fn load_maze(st: &mut GameState) {
    let mut pellets = 0u32;
    let mut y = 0;
    while y < MAZE_H {
        let mut x = 0;
        while x < MAZE_W {
            let v = match MAZE_TEMPLATE[y][x] {
                b'#' => 1,
                b'.' => {
                    pellets += 1;
                    2
                }
                b'o' => {
                    pellets += 1;
                    3
                }
                b'=' => 4,
                _ => 0,
            };
            st.maze[y * MAZE_W + x] = v;
            x += 1;
        }
        y += 1;
    }
    st.pellets_left = pellets;
}

fn reset_game(st: &mut GameState) {
    st.score = 0;
    st.lives = 3;
    st.level = 1;
    st.game_over = false;
    st.respawn_timer = 0.0;
    st.level_clear_timer = 0.0;
    st.hitstop_timer = 0.0;
    st.hit_flash = 0.0;
    st.power_flash = 0.0;
    st.shake = 0.0;
    st.fov_punch = 0.0;
    st.shock_w = 0.0;
    st.pellet_streak = 0;
    st.pellet_streak_timer = 0.0;
    st.particles = [Particle::empty(); MAX_PARTICLES];
    load_maze(st);
    reset_entities(st);
}

fn add_score(st: &mut GameState, pts: u32) {
    st.score = st.score.saturating_add(pts);
    if st.score > st.high_score {
        st.high_score = st.score;
    }
}

// ---- Audio procedural estereo 48 kHz ----

fn trigger_waka(st: &mut GameState, is_power: bool) {
    st.waka_alt = !st.waka_alt;
    let streak_bonus = (st.pellet_streak.min(18) as u32) * 850_000;
    if is_power {
        st.waka_inc = 52_000_000 + streak_bonus;
        st.waka_sweep = -60_000;
        st.waka_env = 30_000;
        st.chime_inc = 48_000_000;
        st.chime_stage = 0;
        st.chime_env = 26_000;
    } else if st.waka_alt {
        st.waka_inc = 29_000_000 + streak_bonus;
        st.waka_sweep = 9_500;
        st.waka_env = 22_000;
    } else {
        st.waka_inc = 40_000_000 + streak_bonus;
        st.waka_sweep = -10_500;
        st.waka_env = 22_000;
    }
}

fn trigger_ghost_eat_sfx(st: &mut GameState, combo: u32) {
    let base = 54_000_000u32.saturating_add((combo.min(4)) * 9_500_000);
    st.chime_inc = base;
    st.chime_stage = 0;
    st.chime_phase = 0;
    st.chime_env = 30_000;
    st.waka_inc = 16_000_000;
    st.waka_sweep = -4_000;
    st.waka_env = 26_000;
}

fn trigger_death_sfx(st: &mut GameState) {
    st.death_env = 31_000;
    st.death_inc = 62_000_000;
    st.death_phase = 0;
}

fn trigger_clear_sfx(st: &mut GameState) {
    st.clear_env = 28_000;
    st.clear_stage = 0;
    st.clear_timer = 0;
    st.clear_phase = 0;
}

fn synth_audio(st: &mut GameState, frames: usize) {
    const POWER_BASS: [u32; 4] = [
        7_373_956, // E2
        8_769_316, // G2
        9_842_633, // A2
        11_047_819, // B2
    ];
    const CLEAR_NOTES: [u32; 6] = [
        46_819_884, // C5
        58_989_148, // E5
        70_149_272, // G5
        93_639_768, // C6
        78_741_066, // A5
        117_978_296, // E6
    ];

    let mut i = 0usize;
    while i < frames {
        st.sample_counter = st.sample_counter.wrapping_add(1);
        let mut mix: i32 = 0;

        // Pulso de bajo durante power mode
        if st.power_timer > 0.0 && !st.game_over && st.respawn_timer <= 0.0 {
            if st.sample_counter % 5_400 == 0 {
                st.bass_step = st.bass_step.wrapping_add(1);
                st.bass_env = 14_000;
            }
            let inc = POWER_BASS[(st.bass_step & 3) as usize];
            st.bass_phase = st.bass_phase.wrapping_add(inc);
            let sq = if (st.bass_phase & 0x8000_0000) != 0 { 1 } else { -1 };
            mix += (sq * st.bass_env) >> 2;
            if st.bass_env > 0 {
                st.bass_env = (st.bass_env - 4).max(0);
            }
        }

        // Waka-waka pitch-swept
        if st.waka_env > 0 {
            st.waka_phase = st.waka_phase.wrapping_add(st.waka_inc);
            let next_inc = (st.waka_inc as i64) + (st.waka_sweep as i64);
            st.waka_inc = clamp_i32(
                if next_inc > i32::MAX as i64 {
                    i32::MAX
                } else {
                    next_inc as i32
                },
                8_000_000,
                140_000_000,
            ) as u32;
            let tri = {
                let p = (st.waka_phase >> 16) as i32; // 0..65535
                if p < 32_768 { p - 16_384 } else { 49_152 - p }
            };
            mix += ((tri >> 4) * (st.waka_env >> 3)) >> 4;
            st.waka_env = (st.waka_env - 7).max(0);
        }

        // Chime arpegiado al comer fantasma / power pellet
        if st.chime_env > 0 {
            st.chime_phase = st.chime_phase.wrapping_add(st.chime_inc);
            let sq = if (st.chime_phase & 0x8000_0000) != 0 { 1 } else { -1 };
            mix += (sq * st.chime_env) >> 2;
            st.chime_env = (st.chime_env - 3).max(0);
            if st.sample_counter % 2_600 == 0 && st.chime_stage < 4 {
                st.chime_stage += 1;
                st.chime_inc = st.chime_inc.saturating_add(11_000_000);
            }
        }

        // Descenso warble de muerte
        if st.death_env > 0 {
            let vib = if ((st.sample_counter >> 9) & 1) == 0 { 3_500_000 } else { 0 };
            st.death_phase = st.death_phase.wrapping_add(st.death_inc.saturating_add(vib));
            let saw = ((st.death_phase >> 20) as i32) - 2048;
            mix += ((saw >> 2) * (st.death_env >> 3)) >> 4;
            st.death_inc = st.death_inc.saturating_sub(1_900).max(9_000_000);
            st.death_env = (st.death_env - 1).max(0);
        }

        // Fanfarria de nivel completado
        if st.clear_env > 0 {
            st.clear_timer += 1;
            let note_idx = (st.clear_stage as usize).min(CLEAR_NOTES.len() - 1);
            st.clear_phase = st.clear_phase.wrapping_add(CLEAR_NOTES[note_idx]);
            let sq = if (st.clear_phase & 0x8000_0000) != 0 { 1 } else { -1 };
            mix += (sq * st.clear_env) >> 2;
            if st.clear_timer >= 4_200 {
                st.clear_timer = 0;
                st.clear_stage += 1;
                if st.clear_stage >= CLEAR_NOTES.len() as u32 {
                    st.clear_env = 0;
                }
            }
        }

        let s = clamp_i32(mix, -28_000, 28_000) as i16;
        st.pcm[i * 2] = s;
        st.pcm[i * 2 + 1] = s;
        i += 1;
    }
}

// ---- Actualizacion de Pac-Man y Fantasmas ----

fn update_pacman(st: &mut GameState, dt: f32) {
    let base_spd = 5.45 + ((st.level - 1) as f32 * 0.25).min(1.5);
    let spd = if st.power_timer > 0.0 {
        base_spd * 1.12
    } else {
        base_spd
    };

    // Reversa instantanea de 180 grados con squash & stretch y polvo
    if st.desired_dir != DIR_NONE && st.desired_dir == dir_opposite(st.pac_dir) {
        st.pac_dir = st.desired_dir;
        st.pac_squash = 0.28;
        let wx = tile_to_world_x(st.pac_x);
        let wz = tile_to_world_z(st.pac_y);
        spawn_particles(st, wx, 0.22, wz, 5, [1.35, 1.15, 0.65], 2.8, 0.07);
    }

    let cx = floor_f32(st.pac_x + 0.5) as i32;
    let cy = floor_f32(st.pac_y + 0.5) as i32;
    let off_x = st.pac_x - (cx as f32);
    let off_y = st.pac_y - (cy as f32);

    // Corner cutting + turn buffering
    if st.desired_dir != DIR_NONE && st.desired_dir != st.pac_dir {
        let (dx, dy) = dir_vec(st.desired_dir);
        let near_center = if dx != 0 {
            abs_f32(off_y) < 0.38
        } else {
            abs_f32(off_x) < 0.38
        };
        if near_center && is_walkable_pac(&st.maze, cx + dx, cy + dy) {
            st.pac_dir = st.desired_dir;
            st.pac_lean = 0.32;
            st.pac_squash = 0.16;
            if dx != 0 {
                st.pac_y = lerp_f32(st.pac_y, cy as f32, 0.55);
            } else {
                st.pac_x = lerp_f32(st.pac_x, cx as f32, 0.55);
            }
        }
    }

    // Mover Pac-Man
    let (dx, dy) = dir_vec(st.pac_dir);
    if dx != 0 || dy != 0 {
        // Auto-alineado suave al eje del pasillo
        if dx != 0 {
            st.pac_y = lerp_f32(st.pac_y, cy as f32, clamp_f32(dt * 18.0, 0.0, 1.0));
        } else {
            st.pac_x = lerp_f32(st.pac_x, cx as f32, clamp_f32(dt * 18.0, 0.0, 1.0));
        }

        let next_x = st.pac_x + (dx as f32) * spd * dt;
        let next_y = st.pac_y + (dy as f32) * spd * dt;

        // Comprobar colision contra centro del tile en la direccion de avance
        let blocked = !is_walkable_pac(&st.maze, cx + dx, cy + dy);
        if blocked {
            if dx > 0 && next_x > cx as f32 {
                st.pac_x = cx as f32;
            } else if dx < 0 && next_x < cx as f32 {
                st.pac_x = cx as f32;
            } else if dy > 0 && next_y > cy as f32 {
                st.pac_y = cy as f32;
            } else if dy < 0 && next_y < cy as f32 {
                st.pac_y = cy as f32;
            } else {
                st.pac_x = next_x;
                st.pac_y = next_y;
            }
        } else {
            st.pac_x = next_x;
            st.pac_y = next_y;
        }
    }

    // Teletransporte del tunel horizontal en fila 7
    if st.pac_x < -0.5 {
        st.pac_x = (MAZE_W as f32) - 0.52;
        let wx = tile_to_world_x(st.pac_x);
        let wz = tile_to_world_z(st.pac_y);
        spawn_particles(st, wx, 0.65, wz, 14, [0.30, 1.45, 1.65], 5.5, 0.11);
        trigger_shockwave(st, wx, wz, 0.65);
    } else if st.pac_x > (MAZE_W as f32) - 0.5 {
        st.pac_x = -0.48;
        let wx = tile_to_world_x(st.pac_x);
        let wz = tile_to_world_z(st.pac_y);
        spawn_particles(st, wx, 0.65, wz, 14, [0.30, 1.45, 1.65], 5.5, 0.11);
        trigger_shockwave(st, wx, wz, 0.65);
    }

    // Interpolacion suave de orientacion y animacion de mandibula
    let target_yaw = dir_yaw(st.pac_dir);
    st.pac_yaw += wrap_angle_diff(st.pac_yaw, target_yaw) * clamp_f32(dt * 18.0, 0.0, 1.0);
    st.pac_mouth_phase += dt * (11.5 + st.pac_chomp_boost * 14.0);
    st.pac_chomp_boost = (st.pac_chomp_boost - dt * 3.5).max(0.0);
    st.pac_squash = (st.pac_squash - dt * 2.2).max(0.0);
    st.pac_lean = (st.pac_lean - dt * 2.8).max(0.0);

    // Afterimage trail
    st.trail_timer -= dt;
    if st.trail_timer <= 0.0 {
        st.trail_timer = 0.045;
        let mut ti = TRAIL_LEN - 1;
        while ti > 0 {
            st.trail[ti] = st.trail[ti - 1];
            ti -= 1;
        }
        st.trail[0] = TrailSample {
            active: true,
            x: st.pac_x,
            y: st.pac_y,
            yaw: st.pac_yaw,
            life: 1.0,
        };
    }
    let mut ti = 0;
    while ti < TRAIL_LEN {
        if st.trail[ti].active {
            st.trail[ti].life -= dt * 3.8;
            if st.trail[ti].life <= 0.0 {
                st.trail[ti].active = false;
            }
        }
        ti += 1;
    }

    // Comprobar recogida de pellets / power pellets
    let ptx = floor_f32(st.pac_x + 0.5) as i32;
    let pty = floor_f32(st.pac_y + 0.5) as i32;
    if ptx >= 0 && ptx < MAZE_W as i32 && pty >= 0 && pty < MAZE_H as i32 {
        let cell_idx = (pty as usize) * MAZE_W + (ptx as usize);
        let cell = st.maze[cell_idx];
        if cell == 2 || cell == 3 {
            st.maze[cell_idx] = 0;
            st.pellets_left = st.pellets_left.saturating_sub(1);
            st.pellet_streak = st.pellet_streak.saturating_add(1);
            st.pellet_streak_timer = 1.6;
            st.pac_chomp_boost = 1.0;
            st.pac_squash = 0.24;

            let wx = tile_to_world_x(ptx as f32);
            let wz = tile_to_world_z(pty as f32);

            if cell == 2 {
                add_score(st, 10);
                trigger_waka(st, false);
                spawn_particles(st, wx, 0.55, wz, 7, [1.65, 1.38, 0.30], 4.2, 0.08);
            } else {
                add_score(st, 50);
                trigger_waka(st, true);
                st.power_timer = POWER_DURATION;
                st.ghost_combo = 0;
                st.hitstop_timer = 0.055;
                st.power_flash = 0.85;
                st.shake = 0.55;
                st.fov_punch = 0.09;
                trigger_shockwave(st, wx, wz, 1.15);
                spawn_particles(st, wx, 0.70, wz, 22, [0.40, 1.55, 1.65], 7.5, 0.12);
                spawn_particles(st, wx, 0.70, wz, 10, [1.65, 1.38, 0.25], 5.5, 0.10);
                let mut gi = 0;
                while gi < GHOST_COUNT {
                    if st.ghosts[gi].mode == GhostMode::Normal {
                        st.ghosts[gi].mode = GhostMode::Frightened;
                        st.ghosts[gi].dir = dir_opposite(st.ghosts[gi].dir);
                        st.ghosts[gi].last_turn_tx = -1;
                        st.ghosts[gi].last_turn_ty = -1;
                    }
                    gi += 1;
                }
            }

            if st.pellets_left == 0 {
                st.level_clear_timer = 2.6;
                st.power_flash = 1.0;
                st.shake = 0.65;
                trigger_clear_sfx(st);
                trigger_shockwave(st, wx, wz, 1.4);
                spawn_particles(st, wx, 1.2, wz, 32, [1.65, 1.38, 0.25], 9.0, 0.14);
            }
        }
    }
}

fn ghost_target(st: &GameState, idx: usize) -> (i32, i32) {
    let g = st.ghosts[idx];
    if g.mode == GhostMode::Eaten {
        return (7, 5);
    }
    if !st.chase_mode {
        return (g.scatter_tx, g.scatter_ty);
    }
    let ptx = floor_f32(st.pac_x + 0.5) as i32;
    let pty = floor_f32(st.pac_y + 0.5) as i32;
    let (pdx, pdy) = dir_vec(st.pac_dir);
    match idx {
        0 => (ptx, pty),                                         // Blinky: directo
        1 => (ptx + pdx * 3, pty + pdy * 3),                     // Pinky: emboscada
        2 => (ptx - pdx * 2 + 1, pty - pdy * 2 - 1),             // Inky: flanqueo
        _ => {
            let dx = g.x - st.pac_x;
            let dy = g.y - st.pac_y;
            if dx * dx + dy * dy > 25.0 {
                (ptx, pty)
            } else {
                (g.scatter_tx, g.scatter_ty)
            }
        }
    }
}

fn update_ghosts(st: &mut GameState, dt: f32) {
    let mut gi = 0;
    while gi < GHOST_COUNT {
        st.ghosts[gi].bob_phase += dt * 4.5;

        if st.ghosts[gi].mode == GhostMode::InHouse {
            st.ghosts[gi].release_timer -= dt;
            if st.ghosts[gi].release_timer <= 0.0 {
                // Salir hacia la puerta (7, 5)
                let gx = st.ghosts[gi].x;
                let gy = st.ghosts[gi].y;
                if abs_f32(gx - 7.0) > 0.06 {
                    let step = 2.6 * dt;
                    if gx < 7.0 {
                        st.ghosts[gi].x = (gx + step).min(7.0);
                        st.ghosts[gi].dir = DIR_RIGHT;
                    } else {
                        st.ghosts[gi].x = (gx - step).max(7.0);
                        st.ghosts[gi].dir = DIR_LEFT;
                    }
                } else {
                    st.ghosts[gi].x = 7.0;
                    st.ghosts[gi].y = (gy - 3.0 * dt).max(5.0);
                    st.ghosts[gi].dir = DIR_UP;
                    if st.ghosts[gi].y <= 5.05 {
                        st.ghosts[gi].y = 5.0;
                        st.ghosts[gi].mode = if st.power_timer > 0.0 {
                            GhostMode::Frightened
                        } else {
                            GhostMode::Normal
                        };
                        st.ghosts[gi].dir = if (gi & 1) == 0 { DIR_LEFT } else { DIR_RIGHT };
                        st.ghosts[gi].last_turn_tx = -1;
                    }
                }
            }
            gi += 1;
            continue;
        }

        let base_spd = 4.2 + ((st.level - 1) as f32 * 0.22).min(1.4);
        let spd = match st.ghosts[gi].mode {
            GhostMode::Frightened => base_spd * 0.56,
            GhostMode::Eaten => base_spd * 2.1,
            _ => base_spd,
        };

        let tx = floor_f32(st.ghosts[gi].x + 0.5) as i32;
        let ty = floor_f32(st.ghosts[gi].y + 0.5) as i32;
        let allow_gate = st.ghosts[gi].mode == GhostMode::Eaten;

        // Volver a entrar en la casa si fue comido y llego a (7, 5)
        if st.ghosts[gi].mode == GhostMode::Eaten && tx == 7 && ty == 5 {
            st.ghosts[gi].x = 7.0;
            st.ghosts[gi].y = 7.0;
            st.ghosts[gi].mode = GhostMode::InHouse;
            st.ghosts[gi].release_timer = 1.6;
            st.ghosts[gi].last_turn_tx = -1;
            gi += 1;
            continue;
        }

        let near_center = abs_f32(st.ghosts[gi].x - tx as f32) < 0.14
            && abs_f32(st.ghosts[gi].y - ty as f32) < 0.14;

        if near_center
            && (tx != st.ghosts[gi].last_turn_tx || ty != st.ghosts[gi].last_turn_ty)
        {
            let opp = dir_opposite(st.ghosts[gi].dir);
            let (target_x, target_y) = ghost_target(st, gi);
            let mut best_dir = DIR_NONE;
            let mut best_score = 1_000_000.0f32;
            let mut valid_count = 0u32;
            let mut candidates = [DIR_NONE; 4];

            for d in [DIR_UP, DIR_LEFT, DIR_DOWN, DIR_RIGHT] {
                if d == opp {
                    continue;
                }
                let (dx, dy) = dir_vec(d);
                if !is_walkable_ghost(&st.maze, tx + dx, ty + dy, allow_gate) {
                    continue;
                }
                candidates[valid_count as usize] = d;
                valid_count += 1;
                let nx = (tx + dx - target_x) as f32;
                let ny = (ty + dy - target_y) as f32;
                let dist2 = nx * nx + ny * ny;
                if dist2 < best_score {
                    best_score = dist2;
                    best_dir = d;
                }
            }

            if valid_count == 0 {
                best_dir = opp;
            } else if st.ghosts[gi].mode == GhostMode::Frightened {
                let pick = (rng_next(&mut st.rng) % valid_count) as usize;
                best_dir = candidates[pick];
            }

            st.ghosts[gi].dir = best_dir;
            st.ghosts[gi].x = tx as f32;
            st.ghosts[gi].y = ty as f32;
            st.ghosts[gi].last_turn_tx = tx;
            st.ghosts[gi].last_turn_ty = ty;
        }

        let (dx, dy) = dir_vec(st.ghosts[gi].dir);
        st.ghosts[gi].x += (dx as f32) * spd * dt;
        st.ghosts[gi].y += (dy as f32) * spd * dt;

        // Tunel de teletransporte
        if st.ghosts[gi].x < -0.5 {
            st.ghosts[gi].x = (MAZE_W as f32) - 0.52;
            st.ghosts[gi].last_turn_tx = -1;
        } else if st.ghosts[gi].x > (MAZE_W as f32) - 0.5 {
            st.ghosts[gi].x = -0.48;
            st.ghosts[gi].last_turn_tx = -1;
        }

        // Colision Pac-Man vs Fantasma
        let cdx = st.ghosts[gi].x - st.pac_x;
        let cdy = st.ghosts[gi].y - st.pac_y;
        if cdx * cdx + cdy * cdy < 0.56 {
            let wx = tile_to_world_x(st.ghosts[gi].x);
            let wz = tile_to_world_z(st.ghosts[gi].y);
            match st.ghosts[gi].mode {
                GhostMode::Frightened => {
                    st.ghosts[gi].mode = GhostMode::Eaten;
                    st.ghost_combo = (st.ghost_combo + 1).min(4);
                    let pts = 200u32 << (st.ghost_combo - 1);
                    add_score(st, pts);
                    st.hitstop_timer = 0.095;
                    st.power_flash = 0.72;
                    st.shake = 0.78;
                    st.fov_punch = 0.11;
                    trigger_shockwave(st, wx, wz, 1.30);
                    trigger_ghost_eat_sfx(st, st.ghost_combo);
                    spawn_particles(st, wx, 0.85, wz, 24, st.ghosts[gi].accent, 8.2, 0.13);
                    spawn_particles(st, wx, 0.85, wz, 12, [1.65, 1.65, 1.65], 6.5, 0.09);
                }
                GhostMode::Normal => {
                    st.lives -= 1;
                    st.hitstop_timer = 0.14;
                    st.hit_flash = 1.0;
                    st.shake = 1.0;
                    st.fov_punch = -0.10;
                    trigger_shockwave(st, wx, wz, 1.2);
                    trigger_death_sfx(st);
                    spawn_particles(
                        st,
                        tile_to_world_x(st.pac_x),
                        0.75,
                        tile_to_world_z(st.pac_y),
                        34,
                        [1.65, 1.28, 0.18],
                        9.2,
                        0.13,
                    );
                    if st.lives <= 0 {
                        st.game_over = true;
                    } else {
                        st.respawn_timer = 1.5;
                    }
                    break;
                }
                _ => {}
            }
        }

        gi += 1;
    }
}

// ---- Construccion de la escena 3D ----

fn build_scene(st: &GameState, verts: &mut [f32; MAX_FLOATS], idx: &mut usize) {
    let power_active = st.power_timer > 0.0;
    let power_pulse = if power_active {
        0.5 + 0.5 * sin_f32(st.time_sec * 10.0)
    } else {
        0.0
    };

    // 1. Suelo del laberinto con baldosas sutiles
    let floor_hx = HALF_MAZE_W + 0.8;
    let floor_hz = HALF_MAZE_H + 0.8;
    push_quad(
        verts,
        idx,
        [-floor_hx, 0.0, floor_hz],
        [floor_hx, 0.0, floor_hz],
        [floor_hx, 0.0, -floor_hz],
        [-floor_hx, 0.0, -floor_hz],
        [0.0, 1.0, 0.0],
        [0.04, 0.05, 0.12],
    );

    // 2. Portales neon en las bocas del tunel (fila 7, x = 0 y x = 14)
    let pz = tile_to_world_z(7.0);
    let portal_col = [0.22, 1.25 + 0.30 * power_pulse, 1.65];
    for side in [-1.0f32, 1.0f32] {
        let px = side * (HALF_MAZE_W + 0.15);
        push_open_box(verts, idx, px, 0.85, pz - 0.72, 0.16, 0.85, 0.16, portal_col, portal_col);
        push_open_box(verts, idx, px, 0.85, pz + 0.72, 0.16, 0.85, 0.16, portal_col, portal_col);
        push_open_box(verts, idx, px, 1.62, pz, 0.16, 0.16, 0.88, portal_col, portal_col);
    }

    // 3. Muros 3D neon, puerta casa de fantasmas, pellets y power pellets
    let wall_body = if power_active {
        [
            lerp_f32(0.08, 0.24, power_pulse),
            lerp_f32(0.14, 0.08, power_pulse),
            lerp_f32(0.46, 0.56, power_pulse),
        ]
    } else {
        [0.08, 0.16, 0.44]
    };
    let wall_trim = if power_active {
        [
            lerp_f32(0.24, 1.38, power_pulse),
            lerp_f32(1.05, 0.32, power_pulse),
            1.58,
        ]
    } else {
        [0.24, 0.76, 1.48]
    };

    let mut y = 0;
    while y < MAZE_H {
        let mut x = 0;
        while x < MAZE_W {
            let cell = st.maze[y * MAZE_W + x];
            let wx = tile_to_world_x(x as f32);
            let wz = tile_to_world_z(y as f32);
            match cell {
                1 => {
                    push_open_box(
                        verts,
                        idx,
                        wx,
                        0.48,
                        wz,
                        TILE * 0.46,
                        0.48,
                        TILE * 0.46,
                        wall_body,
                        wall_trim,
                    );
                }
                2 => {
                    let bob = 0.48 + 0.06 * sin_f32(st.time_sec * 4.0 + (x as f32) * 0.6 + (y as f32) * 0.4);
                    push_octahedron(
                        verts,
                        idx,
                        wx,
                        bob,
                        wz,
                        0.19,
                        0.21,
                        st.time_sec * 2.2 + (x as f32),
                        [1.65, 1.42, 0.35],
                        [1.15, 0.85, 0.18],
                    );
                }
                3 => {
                    let p = 0.88 + 0.22 * sin_f32(st.time_sec * 9.0 + (x as f32));
                    let bob = 0.62 + 0.12 * sin_f32(st.time_sec * 5.0);
                    push_octahedron(
                        verts,
                        idx,
                        wx,
                        bob,
                        wz,
                        0.38 * p,
                        0.42 * p,
                        st.time_sec * 3.8,
                        [0.55, 1.65, 1.65],
                        [1.65, 1.32, 0.28],
                    );
                    push_octahedron(
                        verts,
                        idx,
                        wx,
                        bob,
                        wz,
                        0.24 * p,
                        0.26 * p,
                        -st.time_sec * 5.2,
                        [1.65, 1.65, 1.65],
                        [0.35, 1.45, 1.65],
                    );
                }
                4 => {
                    push_open_box(
                        verts,
                        idx,
                        wx,
                        0.42,
                        wz,
                        TILE * 0.48,
                        0.14,
                        0.12,
                        [1.55, 0.48, 1.15],
                        [1.65, 0.82, 1.38],
                    );
                }
                _ => {}
            }
            x += 1;
        }
        y += 1;
    }

    // 4. Afterimage trail de Pac-Man
    let mut ti = 0;
    while ti < TRAIL_LEN {
        let tr = st.trail[ti];
        if tr.active && st.respawn_timer <= 0.0 && !st.game_over {
            let twx = tile_to_world_x(tr.x);
            let twz = tile_to_world_z(tr.y);
            let r = 0.18 + 0.22 * tr.life;
            let tc = if power_active {
                [0.28 * tr.life + 0.15, 1.0 * tr.life + 0.1, 1.25 * tr.life + 0.15]
            } else {
                [1.1 * tr.life + 0.1, 0.82 * tr.life + 0.05, 0.12 * tr.life]
            };
            push_octahedron(verts, idx, twx, 0.50, twz, r, r, tr.yaw, tc, tc);
        }
        ti += 1;
    }

    // 5. Pac-Man 3D con mandibulas articuladas, squash & stretch y aura de power mode
    if st.respawn_timer <= 0.0 && !st.game_over {
        let pwx = tile_to_world_x(st.pac_x);
        let pwz = tile_to_world_z(st.pac_y);
        let mouth = 0.08 + 0.52 * abs_f32(sin_f32(st.pac_mouth_phase));
        let sy = 1.0 - st.pac_squash * 0.48;
        let sxz = 1.0 + st.pac_squash * 0.30;
        let bob = 0.62 + 0.06 * sin_f32(st.pac_mouth_phase * 2.0);
        let pac_col = if power_active && power_pulse > 0.6 {
            [1.65, 1.52, 0.55]
        } else {
            [1.48, 1.18, 0.10]
        };
        let inner_col = [0.78, 0.26, 0.08];

        push_dome_jaw(
            verts,
            idx,
            [pwx, bob, pwz],
            st.pac_yaw,
            mouth,
            sxz,
            sy,
            sxz,
            0.60,
            true,
            pac_col,
            inner_col,
        );
        push_dome_jaw(
            verts,
            idx,
            [pwx, bob, pwz],
            st.pac_yaw,
            mouth,
            sxz,
            sy,
            sxz,
            0.60,
            false,
            pac_col,
            inner_col,
        );

        // Ojos expresivos sobre la mandibula superior
        let cy = cos_f32(st.pac_yaw);
        let sy_r = sin_f32(st.pac_yaw);
        for ez in [-0.22f32, 0.22f32] {
            let lx = 0.34;
            let lz = ez;
            let ex = pwx + lx * cy + lz * sy_r;
            let ez_w = pwz - lx * sy_r + lz * cy;
            push_box(verts, idx, ex, bob + 0.42 * sy, ez_w, 0.08, 0.09, 0.08, [0.08, 0.08, 0.12], [0.08, 0.08, 0.12]);
        }

        // Anillo de aura cuando el power mode esta activo
        if power_active {
            let ring_col = [0.30, 1.48, 1.65];
            let mut ri = 0;
            while ri < 8 {
                let a = st.time_sec * 5.5 + (ri as f32) * core::f32::consts::TAU / 8.0;
                let rx = pwx + cos_f32(a) * 0.92;
                let rz = pwz + sin_f32(a) * 0.92;
                push_octahedron(verts, idx, rx, 0.28 + 0.12 * sin_f32(a * 2.0), rz, 0.11, 0.11, a, ring_col, ring_col);
                ri += 1;
            }
        }
    }

    // 6. Fantasmas 3D animados con falda ondulada y pupilas direccionales
    let mut gi = 0;
    while gi < GHOST_COUNT {
        let g = st.ghosts[gi];
        let gwx = tile_to_world_x(g.x);
        let gwz = tile_to_world_z(g.y);
        let bob = 0.56 + 0.08 * sin_f32(g.bob_phase);
        let jitter = if g.mode == GhostMode::Frightened && st.power_timer < 2.2 {
            sin_f32(st.time_sec * 36.0) * 0.07
        } else {
            0.0
        };
        let flash_white = g.mode == GhostMode::Frightened
            && st.power_timer < 2.2
            && (((st.time_sec * 10.0) as i32) & 1) == 0;

        let (body_col, top_col) = match g.mode {
            GhostMode::Frightened if flash_white => ([1.55, 1.55, 1.65], [1.65, 1.65, 1.65]),
            GhostMode::Frightened => ([0.14, 0.28, 1.48], [0.28, 0.58, 1.65]),
            _ => (g.color, g.accent),
        };

        if g.mode != GhostMode::Eaten {
            // Cuerpo principal
            push_box(verts, idx, gwx + jitter, bob + 0.08, gwz, 0.44, 0.42, 0.44, body_col, top_col);
            // Cupula superior
            push_box(verts, idx, gwx + jitter, bob + 0.52, gwz, 0.34, 0.14, 0.34, top_col, top_col);
            // Falda ondulada de 4 patas
            let mut li = 0;
            while li < 4 {
                let lx = if (li & 1) == 0 { -0.26 } else { 0.26 };
                let lz = if li < 2 { -0.26 } else { 0.26 };
                let wave = 0.08 * sin_f32(st.time_sec * 9.0 + (li as f32) * 1.4);
                push_box(
                    verts,
                    idx,
                    gwx + jitter + lx,
                    bob - 0.32 + wave,
                    gwz + lz,
                    0.15,
                    0.16,
                    0.15,
                    body_col,
                    body_col,
                );
                li += 1;
            }
        }

        // Ojos blancos y pupilas apuntando a la direccion de avance
        let (dx, dy) = dir_vec(g.dir);
        let look_x = (dx as f32) * 0.16;
        let look_z = (dy as f32) * 0.16;
        for eo in [-0.18f32, 0.18f32] {
            let ex = gwx + jitter + eo * (dy as f32) + look_x * 1.8;
            let ez = gwz + eo * (dx as f32) + look_z * 1.8;
            let eye_y = bob + 0.24;
            push_box(verts, idx, ex, eye_y, ez, 0.11, 0.12, 0.11, [1.65, 1.65, 1.65], [1.65, 1.65, 1.65]);
            push_box(
                verts,
                idx,
                ex + look_x * 0.7,
                eye_y,
                ez + look_z * 0.7,
                0.06,
                0.06,
                0.06,
                [0.06, 0.12, 0.45],
                [0.06, 0.12, 0.45],
            );
        }
        gi += 1;
    }

    // 7. Particulas 3D
    let mut pi = 0usize;
    while pi < MAX_PARTICLES {
        let pt = st.particles[pi];
        if pt.active {
            let s = pt.size * clamp_f32(pt.life / pt.max_life, 0.18, 1.0);
            push_box(verts, idx, pt.x, pt.y, pt.z, s, s, s, pt.col, pt.col);
        }
        pi += 1;
    }

    // 8. HUD 3D billboarded en la parte superior de la camara
    let fwd = normalize3([
        st.cam_target[0] - st.cam_eye[0],
        st.cam_target[1] - st.cam_eye[1],
        st.cam_target[2] - st.cam_eye[2],
    ]);
    let right = normalize3(cross3(fwd, [0.0, 1.0, 0.0]));
    let up = cross3(right, fwd);
    let to_cam = [-fwd[0], -fwd[1], -fwd[2]];

    let hud_center = [
        st.cam_eye[0] + fwd[0] * 6.5 + up[0] * 2.55,
        st.cam_eye[1] + fwd[1] * 6.5 + up[1] * 2.55,
        st.cam_eye[2] + fwd[2] * 6.5 + up[2] * 2.55,
    ];

    // Indicador de mando conectado (verde neon a la izquierda del score)
    if st.gamepad_active {
        let ox = -2.35;
        let gc = [
            hud_center[0] + right[0] * ox + up[0] * 0.14,
            hud_center[1] + right[1] * ox + up[1] * 0.14,
            hud_center[2] + right[2] * ox + up[2] * 0.14,
        ];
        let glow = 0.75 + 0.85 * st.gamepad_pulse;
        let hw = 0.22;
        let hh = 0.13;
        let a = [gc[0] - right[0] * hw - up[0] * hh, gc[1] - right[1] * hw - up[1] * hh, gc[2] - right[2] * hw - up[2] * hh];
        let b = [gc[0] + right[0] * hw - up[0] * hh, gc[1] + right[1] * hw - up[1] * hh, gc[2] + right[2] * hw - up[2] * hh];
        let c = [gc[0] + right[0] * hw + up[0] * hh, gc[1] + right[1] * hw + up[1] * hh, gc[2] + right[2] * hw + up[2] * hh];
        let d = [gc[0] - right[0] * hw + up[0] * hh, gc[1] - right[1] * hw + up[1] * hh, gc[2] - right[2] * hw + up[2] * hh];
        push_quad(verts, idx, a, b, c, d, to_cam, [0.18, 1.35 * glow, 0.45 * glow]);
    }

    // Digitos de puntuacion (6 digitos 7-segmento)
    let mut digits = [0u32; 6];
    let mut tmp = st.score.min(999_999);
    let mut di = 5isize;
    while di >= 0 {
        digits[di as usize] = tmp % 10;
        tmp /= 10;
        di -= 1;
    }
    let score_col = if power_active {
        [0.45, 1.55, 1.65]
    } else {
        [1.65, 1.42, 0.25]
    };
    let mut k = 0;
    while k < 6 {
        let ox = -1.6 + (k as f32) * 0.52;
        let orig = [
            hud_center[0] + right[0] * ox,
            hud_center[1] + right[1] * ox,
            hud_center[2] + right[2] * ox,
        ];
        push_7seg_digit(verts, idx, orig, right, up, to_cam, 0.30, digits[k], score_col);
        k += 1;
    }

    // Iconos de vidas a la derecha
    let mut li = 0;
    while li < st.lives.max(0) {
        let ox = 2.0 + (li as f32) * 0.42;
        let lp = [
            hud_center[0] + right[0] * ox + up[0] * 0.12,
            hud_center[1] + right[1] * ox + up[1] * 0.12,
            hud_center[2] + right[2] * ox + up[2] * 0.12,
        ];
        push_octahedron(verts, idx, lp[0], lp[1], lp[2], 0.13, 0.13, st.time_sec * 2.5, [1.65, 1.32, 0.18], [1.25, 0.85, 0.10]);
        li += 1;
    }

    // Barra de energia de Power Mode
    if power_active {
        let frac = clamp_f32(st.power_timer / POWER_DURATION, 0.0, 1.0);
        let half_w = 1.6 * frac;
        let bar_y = -0.22;
        let bc = [
            hud_center[0] + up[0] * bar_y,
            hud_center[1] + up[1] * bar_y,
            hud_center[2] + up[2] * bar_y,
        ];
        let a = [bc[0] - right[0] * half_w - up[0] * 0.06, bc[1] - right[1] * half_w - up[1] * 0.06, bc[2] - right[2] * half_w - up[2] * 0.06];
        let b = [bc[0] + right[0] * half_w - up[0] * 0.06, bc[1] + right[1] * half_w - up[1] * 0.06, bc[2] + right[2] * half_w - up[2] * 0.06];
        let c = [bc[0] + right[0] * half_w + up[0] * 0.06, bc[1] + right[1] * half_w + up[1] * 0.06, bc[2] + right[2] * half_w + up[2] * 0.06];
        let d = [bc[0] - right[0] * half_w + up[0] * 0.06, bc[1] - right[1] * half_w + up[1] * 0.06, bc[2] - right[2] * half_w + up[2] * 0.06];
        push_quad(verts, idx, a, b, c, d, to_cam, [0.35, 1.55, 1.65]);
    }

    // Alerta pulsante en Game Over (ESPACIO/ENTER/CLIC para reiniciar)
    if st.game_over {
        let p = 0.85 + 0.25 * sin_f32(st.time_sec * 9.0);
        push_octahedron(
            verts,
            idx,
            0.0,
            2.4,
            0.0,
            1.4 * p,
            1.8 * p,
            st.time_sec * 2.2,
            [1.65, 0.16, 0.24],
            [1.45, 0.45, 0.18],
        );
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
    // SAFETY: Ejecucion monohilo dentro de la instancia Wasm.
    let st = unsafe { &mut *STATE.0.get() };
    if w > 0 && h > 0 {
        st.aspect = (w as f32) / (h as f32);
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
        let shader = gpu_create_shader(WGSL_PACMAN.as_ptr() as i32, WGSL_PACMAN.len() as i32);
        // layout = 2 (Pos3Normal3Color3), flags = 0b01 (depth_test = true, cull_back = false)
        st.pipeline = gpu_create_pipeline(shader, 2, 0b01);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    // SAFETY: Ejecucion monohilo dentro de la instancia Wasm.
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
        let c = ev[3] as i32;
        match kind {
            1 => {
                match a {
                    1 => st.desired_dir = DIR_LEFT,
                    2 => st.desired_dir = DIR_RIGHT,
                    3 => st.desired_dir = DIR_UP,
                    4 => st.desired_dir = DIR_DOWN,
                    99 => st.cam_mode = (st.cam_mode + 1) % 3, // 'c'
                    32 | 13 => restart_pressed = true,         // Espacio / Enter
                    _ => {}
                }
            }
            4 => {
                if st.game_over {
                    restart_pressed = true;
                } else {
                    st.cam_mode = (st.cam_mode + 1) % 3;
                }
            }
            8 => {
                if a > 0 && b > 0 {
                    st.aspect = (a as f32) / (b as f32);
                }
            }
            11 => {
                // Gamepad buttons (A/Start reiniciar, B camara, D-pad direccion)
                st.gamepad_active = true;
                st.gamepad_pulse = 1.0;
                if c != 0 {
                    match b {
                        0 | 6 => restart_pressed = true,
                        1 => st.cam_mode = (st.cam_mode + 1) % 3,
                        11 => st.desired_dir = DIR_UP,
                        12 => st.desired_dir = DIR_DOWN,
                        13 => st.desired_dir = DIR_LEFT,
                        14 => st.desired_dir = DIR_RIGHT,
                        _ => {}
                    }
                }
            }
            12 => {
                // Gamepad axes (0 = X, 1 = Y), normalizados a -1000..=1000 por el host.
                let val = (c as i32) as i16;
                if val.abs() >= 150 {
                    st.gamepad_active = true;
                    st.gamepad_pulse = 1.0;
                }
                if b == 0 {
                    if val < -450 {
                        st.desired_dir = DIR_LEFT;
                    } else if val > 450 {
                        st.desired_dir = DIR_RIGHT;
                    }
                } else if b == 1 {
                    if val < -450 {
                        st.desired_dir = DIR_UP;
                    } else if val > 450 {
                        st.desired_dir = DIR_DOWN;
                    }
                }
            }
            _ => {}
        }
    }

    // Estado continuo por frame del mando 0 (cualquier mando SDL3, zona muerta propia del juego).
    let mut pad_raw = [0u8; 24];
    if unsafe { gamepad_state(0, pad_raw.as_mut_ptr() as i32) } == 1 {
        st.gamepad_active = true;
        let buttons = u32::from_le_bytes([pad_raw[4], pad_raw[5], pad_raw[6], pad_raw[7]]);
        let pressed = buttons & !st.prev_pad_buttons;
        st.prev_pad_buttons = buttons;
        if pressed != 0 {
            st.gamepad_pulse = 1.0;
        }
        if (pressed & ((1u32 << 0) | (1u32 << 6))) != 0 {
            restart_pressed = true;
        }
        if (pressed & (1u32 << 1)) != 0 {
            st.cam_mode = (st.cam_mode + 1) % 3;
        }
        if (buttons & (1u32 << 11)) != 0 {
            st.desired_dir = DIR_UP;
        } else if (buttons & (1u32 << 12)) != 0 {
            st.desired_dir = DIR_DOWN;
        } else if (buttons & (1u32 << 13)) != 0 {
            st.desired_dir = DIR_LEFT;
        } else if (buttons & (1u32 << 14)) != 0 {
            st.desired_dir = DIR_RIGHT;
        }
        let lx = i16::from_le_bytes([pad_raw[8], pad_raw[9]]);
        let ly = i16::from_le_bytes([pad_raw[10], pad_raw[11]]);
        let deadzone: i16 = 450;
        let ax = lx.abs();
        let ay = ly.abs();
        if ax >= deadzone || ay >= deadzone {
            st.gamepad_pulse = 1.0;
            if ax >= ay {
                st.desired_dir = if lx < 0 { DIR_LEFT } else { DIR_RIGHT };
            } else {
                st.desired_dir = if ly < 0 { DIR_UP } else { DIR_DOWN };
            }
        }
    } else {
        st.gamepad_active = false;
        st.prev_pad_buttons = 0;
    }

    st.gamepad_pulse = (st.gamepad_pulse - dt * 3.0).max(0.0);
    st.time_sec += dt;

    // Decaimiento de FX (siempre activo, incluso durante hitstop)
    st.hit_flash = (st.hit_flash - dt * 2.5).max(0.0);
    st.power_flash = (st.power_flash - dt * 2.2).max(0.0);
    st.shake = (st.shake - dt * 2.6).max(0.0);
    st.fov_punch *= 1.0 - clamp_f32(dt * 8.0, 0.0, 1.0);
    if st.shock_w > 0.0 {
        st.shock_r += dt * 16.0;
        st.shock_w = (st.shock_w - dt * 1.65).max(0.0);
    }

    // Actualizar particulas 3D incluso en hitstop
    let mut pi = 0usize;
    while pi < MAX_PARTICLES {
        if st.particles[pi].active {
            st.particles[pi].life -= dt;
            if st.particles[pi].life <= 0.0 {
                st.particles[pi].active = false;
            } else {
                st.particles[pi].vy -= 14.0 * dt;
                st.particles[pi].x += st.particles[pi].vx * dt;
                st.particles[pi].y += st.particles[pi].vy * dt;
                st.particles[pi].z += st.particles[pi].vz * dt;
                if st.particles[pi].y < 0.08 {
                    st.particles[pi].y = 0.08;
                    st.particles[pi].vy *= -0.45;
                }
            }
        }
        pi += 1;
    }

    if st.game_over {
        if restart_pressed {
            reset_game(st);
        }
    } else if st.level_clear_timer > 0.0 {
        st.level_clear_timer -= dt;
        if st.level_clear_timer <= 0.0 {
            st.level += 1;
            load_maze(st);
            reset_entities(st);
        }
    } else if st.respawn_timer > 0.0 {
        st.respawn_timer -= dt;
        if st.respawn_timer <= 0.0 {
            reset_entities(st);
        }
    } else if st.hitstop_timer > 0.0 {
        st.hitstop_timer = (st.hitstop_timer - dt).max(0.0);
    } else {
        if st.pellet_streak_timer > 0.0 {
            st.pellet_streak_timer -= dt;
            if st.pellet_streak_timer <= 0.0 {
                st.pellet_streak = 0;
            }
        }
        if st.power_timer > 0.0 {
            st.power_timer = (st.power_timer - dt).max(0.0);
            if st.power_timer <= 0.0 {
                st.ghost_combo = 0;
                let mut gi = 0;
                while gi < GHOST_COUNT {
                    if st.ghosts[gi].mode == GhostMode::Frightened {
                        st.ghosts[gi].mode = GhostMode::Normal;
                    }
                    gi += 1;
                }
            }
        }
        st.wave_timer += dt;
        if (!st.chase_mode && st.wave_timer > 7.0) || (st.chase_mode && st.wave_timer > 18.0) {
            st.chase_mode = !st.chase_mode;
            st.wave_timer = 0.0;
        }

        update_pacman(st, dt);
        if st.respawn_timer <= 0.0 && st.level_clear_timer <= 0.0 && !st.game_over {
            update_ghosts(st, dt);
        }
    }

    // Actualizar camara con 3 modos
    let pwx = tile_to_world_x(st.pac_x);
    let pwz = tile_to_world_z(st.pac_y);
    let (pdx, pdy) = dir_vec(st.pac_dir);
    let (goal_eye, goal_target) = match st.cam_mode {
        // 0: Arcade 3D dinamica con look-ahead
        0 => (
            [pwx * 0.36 + (pdx as f32) * 0.6, 17.5, 16.5 + pwz * 0.28],
            [pwx * 0.42 + (pdx as f32) * 1.1, 0.2, pwz * 0.42 + (pdy as f32) * 1.1],
        ),
        // 1: Cenital tactica
        1 => ([0.0, 27.5, 5.5], [0.0, 0.0, 0.6]),
        // 2: Persecucion cercana
        _ => (
            [pwx * 0.85, 8.8, pwz + 8.6],
            [pwx + (pdx as f32) * 1.4, 0.4, pwz + (pdy as f32) * 1.4],
        ),
    };
    if !st.cam_initialized {
        st.cam_eye = goal_eye;
        st.cam_target = goal_target;
        st.cam_initialized = true;
    } else {
        let smooth = clamp_f32(dt * 5.8, 0.0, 1.0);
        st.cam_eye[0] = lerp_f32(st.cam_eye[0], goal_eye[0], smooth);
        st.cam_eye[1] = lerp_f32(st.cam_eye[1], goal_eye[1], smooth);
        st.cam_eye[2] = lerp_f32(st.cam_eye[2], goal_eye[2], smooth);
        st.cam_target[0] = lerp_f32(st.cam_target[0], goal_target[0], smooth);
        st.cam_target[1] = lerp_f32(st.cam_target[1], goal_target[1], smooth);
        st.cam_target[2] = lerp_f32(st.cam_target[2], goal_target[2], smooth);
    }

    let shake_x = if st.shake > 0.0 {
        sin_f32(st.time_sec * 69.0) * st.shake * 0.45
    } else {
        0.0
    };
    let shake_y = if st.shake > 0.0 {
        cos_f32(st.time_sec * 57.0) * st.shake * 0.35
    } else {
        0.0
    };
    let eye = [st.cam_eye[0] + shake_x, st.cam_eye[1] + shake_y, st.cam_eye[2]];

    let mut idx = 0usize;
    build_scene(st, verts, &mut idx);

    let vert_count = (idx / 9) as u32;
    let byte_len = (idx * 4) as i32;

    let view = look_at_rh(eye, st.cam_target, [0.0, 1.0, 0.0]);
    let base_fov = match st.cam_mode {
        1 => 0.88,
        2 => 0.96,
        _ => 0.84,
    };
    let fov = clamp_f32(base_fov + st.fov_punch, 0.65, 1.25);
    let proj = perspective_rh(fov, st.aspect.max(0.2), 0.1, 100.0);
    let vp = mul_mat4(&proj, &view);

    let mut uniform_bytes = [0u8; UBUF_BYTES as usize];
    let mut off = 0usize;
    let mut m = 0usize;
    while m < 16 {
        uniform_bytes[off..off + 4].copy_from_slice(&vp[m].to_le_bytes());
        off += 4;
        m += 1;
    }
    let power_e = clamp_f32(st.power_timer / 2.0, 0.0, 1.0);
    let go_f = if st.game_over { 1.0 } else { 0.0 };
    for v in [
        eye[0], eye[1], eye[2], 1.0,
        pwx, 0.9, pwz, power_e,
        st.shock_x, st.shock_z, st.shock_r, st.shock_w,
        st.hit_flash, st.power_flash, st.time_sec, go_f,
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
    push_cmd_f32(&mut cmds, &mut cpos, 0.03);
    push_cmd_f32(&mut cmds, &mut cpos, 0.02);
    push_cmd_f32(&mut cmds, &mut cpos, 0.09);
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
    if vert_count > 0 {
        // Draw
        cmds[cpos] = 6;
        cpos += 1;
        push_cmd_u32(&mut cmds, &mut cpos, vert_count | (1 << 24));
        push_cmd_u32(&mut cmds, &mut cpos, 0);
    }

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
