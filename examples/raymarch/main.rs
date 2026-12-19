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

// 120 BPM = 2 beats/seg = 8 semicorcheas/seg = 6000 muestras/semicorchea a 48 kHz.
const SAMPLES_PER_16TH: u32 = 6_000;

// Incrementos de fase u32 = freq_hz * 2^32 / 48000.
// Progresión 4 compases: Am -> F -> C -> G (64 semicorcheas = 1 ciclo).
const BASS_INC: [u32; 4] = [
    4_921_317, // A1  (55.00 Hz)
    3_906_052, // F1  (43.65 Hz)
    5_852_467, // C2  (65.41 Hz)
    4_384_411, // G1  (49.00 Hz)
];

// Acordes de pad (tríadas en octava 3).
const PAD_INC: [[u32; 3]; 4] = [
    [19_685_267, 23_409_867, 29_494_574], // Am: A3, C4, E4
    [15_624_209, 19_685_267, 23_409_867], // F:  F3, A3, C4
    [23_409_867, 29_494_574, 35_074_636], // C:  C4, E4, G4
    [17_537_318, 22_095_638, 26_276_356], // G:  G3, B3, D4
];

// Arpegios de 8 pasos (octavas 4 y 5).
const ARP_INC: [[u32; 8]; 4] = [
    [
        39_370_533, 46_819_734, 58_989_148, 78_741_066,
        58_989_148, 46_819_734, 44_191_276, 46_819_734,
    ], // Am
    [
        31_248_418, 39_370_533, 46_819_734, 62_496_836,
        46_819_734, 39_370_533, 35_074_636, 39_370_533,
    ], // F
    [
        46_819_734, 58_989_148, 70_149_272, 93_639_468,
        70_149_272, 58_989_148, 52_552_712, 58_989_148,
    ], // C
    [
        35_074_636, 44_191_276, 52_552_712, 70_149_272,
        52_552_712, 44_191_276, 39_370_533, 44_191_276,
    ], // G
];

const BELL_INC: [u32; 3] = [
    78_741_066,  // A5 (880 Hz)
    117_978_296, // E6 (1318.5 Hz)
    93_639_468,  // C6 (1046.5 Hz)
];

const WGSL_RAYMARCH: &str = r#"
struct Uniforms {
    p0: vec4<f32>, // time_sec, aspect, bass_energy, beat_pulse
    p1: vec4<f32>, // cam_yaw, cam_pitch, cam_dist, shockwave
    p2: vec4<f32>, // color_shift, morph_amt, arp_energy, preset_id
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

fn rot2(a: f32) -> mat2x2<f32> {
    let c = cos(a);
    let s = sin(a);
    return mat2x2<f32>(c, -s, s, c);
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

fn sd_sphere(p: vec3<f32>, r: f32) -> f32 {
    return length(p) - r;
}

fn sd_octahedron(p_in: vec3<f32>, s: f32) -> f32 {
    let p = abs(p_in);
    return (p.x + p.y + p.z - s) * 0.57735027;
}

fn sd_torus(p: vec3<f32>, t: vec2<f32>) -> f32 {
    let q = vec2<f32>(length(p.xz) - t.x, p.y);
    return length(q) - t.y;
}

struct Palette {
    primary: vec3<f32>,
    secondary: vec3<f32>,
    accent: vec3<f32>,
    sky_lo: vec3<f32>,
    sky_hi: vec3<f32>,
}

fn get_palette(preset: f32, shift: f32) -> Palette {
    var pal: Palette;
    let pid = i32(round(preset));
    if (pid == 1) {
        // Solar Gold / Crimson
        pal.primary = vec3<f32>(1.0, 0.72, 0.16);
        pal.secondary = vec3<f32>(0.98, 0.18, 0.30);
        pal.accent = vec3<f32>(1.0, 0.92, 0.52);
        pal.sky_lo = vec3<f32>(0.18, 0.04, 0.08);
        pal.sky_hi = vec3<f32>(0.04, 0.02, 0.06);
    } else if (pid == 2) {
        // Emerald / Violet
        pal.primary = vec3<f32>(0.10, 0.96, 0.62);
        pal.secondary = vec3<f32>(0.64, 0.24, 1.0);
        pal.accent = vec3<f32>(0.45, 1.0, 0.85);
        pal.sky_lo = vec3<f32>(0.04, 0.13, 0.12);
        pal.sky_hi = vec3<f32>(0.04, 0.02, 0.10);
    } else {
        // Cyber Cyan / Magenta
        pal.primary = vec3<f32>(0.10, 0.88, 1.0);
        pal.secondary = vec3<f32>(1.0, 0.18, 0.72);
        pal.accent = vec3<f32>(0.72, 0.56, 1.0);
        pal.sky_lo = vec3<f32>(0.06, 0.08, 0.18);
        pal.sky_hi = vec3<f32>(0.02, 0.02, 0.07);
    }
    let mix_amt = 0.18 * (0.5 + 0.5 * sin(shift * 6.2831853));
    pal.primary = mix(pal.primary, pal.accent, mix_amt);
    return pal;
}

// Retorna vec2(distancia, material_id): 1.0 = núcleo, 2.0 = anillo/satélites, 3.0 = suelo.
fn map_scene(p: vec3<f32>) -> vec2<f32> {
    let t = u.p0.x;
    let bass = u.p0.z;
    let beat = u.p0.w;
    let morph = u.p2.y;
    let arp = u.p2.z;
    let pid = u.p2.w;

    // Núcleo central morphing
    var cp = p - vec3<f32>(0.0, 0.18 * sin(t * 1.15), 0.0);
    let rxz = rot2(t * 0.45 + pid * 1.1);
    let rxy = rot2(t * 0.31);
    let cp_xz = rxz * cp.xz;
    cp = vec3<f32>(cp_xz.x, cp.y, cp_xz.y);
    let cp_xy = rxy * cp.xy;
    cp = vec3<f32>(cp_xy.x, cp_xy.y, cp.z);

    // Onda gyroid sutil modulada por el bajo
    let gyroid = sin(cp.x * 3.4 + t) * cos(cp.y * 3.4 - t * 0.7) * sin(cp.z * 3.4 + t * 0.5);
    let disp = gyroid * (0.045 + 0.075 * bass);

    let d_sph = sd_sphere(cp, 0.92 + 0.16 * bass + 0.06 * beat) + disp;
    let d_oct = sd_octahedron(cp, 1.18 + 0.22 * beat) + disp * 0.6;

    // Toro retorcido
    var tp = cp;
    let tw = rot2(tp.y * 1.45 + t * 0.9);
    let tw_xz = tw * tp.xz;
    tp = vec3<f32>(tw_xz.x, tp.y, tw_xz.y);
    let d_tor = sd_torus(tp, vec2<f32>(1.18 + 0.12 * bass, 0.24 + 0.05 * beat));

    let k = 0.28 + 0.20 * morph;
    var core_d = smin(d_sph, d_oct, k);
    if (pid > 0.5 && pid < 1.5) {
        core_d = smin(d_oct, d_tor, 0.34);
    } else if (pid >= 1.5) {
        core_d = smin(d_sph, d_tor, 0.32);
    } else {
        core_d = smin(core_d, d_tor, 0.24 + 0.12 * (0.5 + 0.5 * sin(t * 0.5)));
    }

    // Anillo orbital principal
    var rp = p;
    let r_tilt = rot2(0.45 + 0.15 * sin(t * 0.7));
    let rp_yz = r_tilt * rp.yz;
    rp = vec3<f32>(rp.x, rp_yz.x, rp_yz.y);
    let r_spin = rot2(-t * 0.8);
    let rp_xz = r_spin * rp.xz;
    rp = vec3<f32>(rp_xz.x, rp.y, rp_xz.y);
    let d_ring = sd_torus(rp, vec2<f32>(2.15 + 0.12 * arp, 0.055 + 0.025 * beat));

    // 4 satélites orbitales
    var d_sat = 100.0;
    for (var i = 0; i < 4; i = i + 1) {
        let fi = f32(i);
        let ang = t * (0.75 + 0.10 * fi) + fi * 1.5707963;
        let rad = 2.05 + 0.25 * sin(t * 1.3 + fi * 2.0) + 0.18 * bass;
        let spos = vec3<f32>(cos(ang) * rad, 0.42 * sin(ang * 2.0 + t), sin(ang) * rad);
        let sr = 0.14 + 0.05 * arp + 0.03 * beat;
        d_sat = min(d_sat, sd_sphere(p - spos, sr));
    }

    let d_orbit = min(d_ring, d_sat);
    let d_floor = p.y + 1.6;

    var res = vec2<f32>(core_d, 1.0);
    if (d_orbit < res.x) {
        res = vec2<f32>(d_orbit, 2.0);
    }
    if (d_floor < res.x) {
        res = vec2<f32>(d_floor, 3.0);
    }
    return res;
}

fn calc_normal(p: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(0.0025, -0.0025);
    return normalize(
        e.xyy * map_scene(p + e.xyy).x +
        e.yyx * map_scene(p + e.yyx).x +
        e.yxy * map_scene(p + e.yxy).x +
        e.xxx * map_scene(p + e.xxx).x
    );
}

fn calc_ao(p: vec3<f32>, n: vec3<f32>) -> f32 {
    var occ = 0.0;
    var sca = 1.0;
    for (var i = 1; i <= 4; i = i + 1) {
        let h = 0.08 + 0.16 * f32(i);
        let d = map_scene(p + n * h).x;
        occ = occ + (h - d) * sca;
        sca = sca * 0.65;
    }
    return clamp(1.0 - 1.6 * occ, 0.15, 1.0);
}

fn sky_color(rd: vec3<f32>, pal: Palette, t: f32, beat: f32) -> vec3<f32> {
    let h = clamp(rd.y * 0.5 + 0.5, 0.0, 1.0);
    var col = mix(pal.sky_lo, pal.sky_hi, pow(h, 0.7));
    // Horizonte luminoso
    let horizon = exp(-abs(rd.y + 0.03) * 9.0);
    col = col + mix(pal.secondary, pal.primary, 0.45) * horizon * (0.42 + 0.28 * beat);
    // Sol synthwave lejano
    let sun_dir = normalize(vec3<f32>(0.0, 0.16, -1.0));
    let sd = max(dot(rd, sun_dir), 0.0);
    let sun_disc = smoothstep(0.968, 0.976, sd);
    let stripes = smoothstep(0.15, 0.35, sin((rd.y - 0.06) * 140.0 + t * 0.5));
    let sun_col = mix(pal.secondary, pal.accent, clamp(rd.y * 4.5, 0.0, 1.0));
    col = col + sun_col * sun_disc * mix(0.25, 1.0, stripes) * 0.85;
    col = col + pal.secondary * pow(sd, 12.0) * 0.22;
    return col;
}

fn floor_grid_color(p: vec3<f32>, pal: Palette, t: f32, shock: f32, beat: f32, bass: f32) -> vec3<f32> {
    let g_uv = p.xz * 1.15;
    let f = abs(fract(g_uv - 0.5) - 0.5);
    let line_x = smoothstep(0.055, 0.008, f.x);
    let line_z = smoothstep(0.055, 0.008, f.y);
    let grid = max(line_x, line_z);

    let r = length(p.xz);
    let fade = exp(-r * 0.095);
    let pulse_ring = exp(-pow(abs(r - (1.8 + fract(t * 0.28) * 10.0)), 2.0) * 2.4) * (0.4 + 0.6 * bass);

    // Onda expansiva disparada por clic
    let shock_r = (1.0 - shock) * 14.0;
    let shock_band = exp(-pow(abs(r - shock_r), 2.0) * 3.5) * shock * 2.4;

    var base = vec3<f32>(0.018, 0.020, 0.036);
    let grid_col = mix(pal.primary, pal.secondary, clamp(r * 0.09, 0.0, 1.0));
    base = base + grid_col * grid * fade * (0.95 + 0.65 * beat);
    base = base + pal.accent * pulse_ring * fade * 0.55;
    base = base + pal.accent * shock_band * fade;
    return base;
}

fn aces_tonemap(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = u.p0.x;
    let aspect = max(u.p0.y, 0.2);
    let bass = u.p0.z;
    let beat = u.p0.w;
    let yaw = u.p1.x;
    let pitch = u.p1.y;
    let dist = u.p1.z;
    let shock = u.p1.w;
    let color_shift = u.p2.x;
    let arp = u.p2.z;
    let pid = u.p2.w;

    let pal = get_palette(pid, color_shift);

    // Cámara orbital
    let cp = cos(pitch);
    let sp = sin(pitch);
    let cy = cos(yaw);
    let sy = sin(yaw);
    let ro = vec3<f32>(dist * cp * sy, dist * sp + 0.15, dist * cp * cy);
    let look_at = vec3<f32>(0.0, 0.0, 0.0);
    let fwd = normalize(look_at - ro);
    let right = normalize(cross(fwd, vec3<f32>(0.0, 1.0, 0.0)));
    let up = cross(right, fwd);

    let p = vec2<f32>(in.uv.x * aspect, in.uv.y);
    let rd = normalize(fwd * 1.65 + right * p.x + up * p.y);

    // Raymarching con acumulación de glow volumétrico
    var tot_d = 0.0;
    var mat = 0.0;
    var glow = vec3<f32>(0.0);
    var hit = false;
    for (var i = 0; i < 64; i = i + 1) {
        let pos = ro + rd * tot_d;
        let res = map_scene(pos);
        let d = res.x;
        let glow_step = 0.012 / (0.045 + abs(d) * 3.8);
        if (res.y < 1.5) {
            glow = glow + pal.primary * glow_step * (0.35 + 0.65 * bass);
        } else if (res.y < 2.5) {
            glow = glow + pal.secondary * glow_step * (0.45 + 0.65 * arp);
        }
        if (d < 0.0022) {
            mat = res.y;
            hit = true;
            break;
        }
        tot_d = tot_d + max(d * 0.92, 0.012);
        if (tot_d > 28.0) {
            break;
        }
    }

    var col = sky_color(rd, pal, t, beat);
    if (hit) {
        let pos = ro + rd * tot_d;
        let n = calc_normal(pos);
        let v = -rd;
        let light_dir = normalize(vec3<f32>(0.55, 0.85, 0.45));
        let h = normalize(light_dir + v);
        let ndotl = max(dot(n, light_dir), 0.0);
        let spec = pow(max(dot(n, h), 0.0), 42.0);
        let fres = pow(1.0 - max(dot(n, v), 0.0), 3.0);
        let ao = calc_ao(pos, n);

        if (mat < 1.5) {
            // Núcleo metálico iridiscente
            let irid = mix(pal.primary, pal.secondary, clamp(0.5 + 0.5 * dot(n, vec3<f32>(0.6, 0.8, 0.0)), 0.0, 1.0));
            let core_base = irid * (0.18 + 0.85 * ndotl) * ao;
            let rim = mix(pal.accent, pal.secondary, 0.35) * fres * (1.25 + 0.9 * beat);
            col = core_base + vec3<f32>(1.0, 0.97, 0.92) * spec * 1.15 + rim;
            col = col + pal.primary * (0.10 + 0.25 * bass);
        } else if (mat < 2.5) {
            // Anillo y satélites emisivos
            let base = mix(pal.secondary, pal.accent, 0.35 + 0.4 * arp);
            col = base * (0.55 + 0.85 * ndotl + 1.1 * fres) + vec3<f32>(1.0) * spec * 0.8;
            col = col * (1.0 + 0.6 * beat);
        } else {
            // Suelo cibernético reflectante
            let grid_col = floor_grid_color(pos, pal, t, shock, beat, bass);
            let refl_dir = reflect(rd, vec3<f32>(0.0, 1.0, 0.0));
            var refl = sky_color(refl_dir, pal, t, beat) * 0.55;
            // Reflejo barato de 1 paso hacia el núcleo para dar profundidad
            var rt = 0.25;
            for (var j = 0; j < 18; j = j + 1) {
                let rpos = pos + refl_dir * rt;
                let rr = map_scene(rpos);
                if (rr.x < 0.025 && rr.y < 2.5) {
                    refl = refl + mix(pal.primary, pal.secondary, clamp(rr.y - 1.0, 0.0, 1.0)) * 0.95;
                    break;
                }
                rt = rt + max(rr.x * 1.1, 0.08);
                if (rt > 10.0) {
                    break;
                }
            }
            let fres_floor = clamp(0.18 + 0.65 * pow(1.0 - max(dot(n, v), 0.0), 2.8), 0.0, 0.82);
            col = mix(grid_col, refl, fres_floor * 0.62);
        }

        // Niebla atmosférica hacia el cielo
        let fog = 1.0 - exp(-tot_d * tot_d * 0.0055);
        col = mix(col, sky_color(rd, pal, t, beat), clamp(fog, 0.0, 1.0));
    }

    // Suma glow volumétrico + tonemap + viñeta suave
    col = col + glow * 0.42;
    col = aces_tonemap(col);
    let vig = 1.0 - 0.28 * dot(in.uv, in.uv);
    col = col * clamp(vig, 0.55, 1.0);
    // Ligera corrección gamma para mejor contraste en Rgba8Unorm
    col = pow(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(0.92));

    return vec4<f32>(col, 1.0);
}
"#;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

// Quad pantalla completa (Pos3Color3 = 6 floats * 6 vértices = 36 floats = 144 bytes).
const QUAD_VERTS: [f32; 36] = [
    // Triángulo 1 (CCW)
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0,
     1.0, -1.0, 0.0, 1.0, 0.0, 0.0,
     1.0,  1.0, 0.0, 1.0, 1.0, 0.0,
    // Triángulo 2 (CCW)
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0,
     1.0,  1.0, 0.0, 1.0, 1.0, 0.0,
    -1.0,  1.0, 0.0, 0.0, 1.0, 0.0,
];

struct State {
    vbuf: i32,
    ubuf: i32,
    pipeline: i32,
    stream_id: i32,

    // Cámara e interacción
    yaw: f32,
    pitch: f32,
    dist: f32,
    aspect: f32,
    dragging: bool,
    drag_moved: bool,
    down_x: i32,
    down_y: i32,
    last_x: i32,
    last_y: i32,
    preset_id: u32,
    shockwave: f32,
    color_shift: f32,
    time_sec: f32,

    // Secuenciador y sintetizador (aritmética entera pura, sin libm)
    sample_counter: u32,
    step_16th: u32,
    bass_phase: u32,
    bass_env: i32,
    bass_lp: i32,
    pad_phase_l: [u32; 3],
    pad_phase_r: [u32; 3],
    arp_phase: u32,
    arp_env: i32,
    bell_phase: [u32; 3],
    bell_env: i32,
    beat_pulse: i32,
    last_bass_peak: i32,
    last_arp_peak: i32,

    pcm: [i16; MAX_CHUNK_FRAMES * 2],
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    vbuf: 0,
    ubuf: 0,
    pipeline: 0,
    stream_id: 0,

    yaw: 0.45,
    pitch: 0.24,
    dist: 4.8,
    aspect: 800.0 / 484.0,
    dragging: false,
    drag_moved: false,
    down_x: 0,
    down_y: 0,
    last_x: 0,
    last_y: 0,
    preset_id: 0,
    shockwave: 0.0,
    color_shift: 0.0,
    time_sec: 0.0,

    sample_counter: 0,
    step_16th: 0,
    bass_phase: 0,
    bass_env: 0,
    bass_lp: 0,
    pad_phase_l: [0; 3],
    pad_phase_r: [0; 3],
    arp_phase: 0,
    arp_env: 0,
    bell_phase: [0; 3],
    bell_env: 0,
    beat_pulse: 0,
    last_bass_peak: 0,
    last_arp_peak: 0,

    pcm: [0; MAX_CHUNK_FRAMES * 2],
}));

#[inline(always)]
fn clamp_i32(val: i32, lo: i32, hi: i32) -> i32 {
    if val < lo {
        lo
    } else if val > hi {
        hi
    } else {
        val
    }
}

#[inline(always)]
fn clamp_f32(val: f32, lo: f32, hi: f32) -> f32 {
    if val < lo {
        lo
    } else if val > hi {
        hi
    } else {
        val
    }
}

/// Onda sierra suavizada en rango aproximado [-16384, 16383].
#[inline(always)]
fn saw_i16(phase: u32) -> i32 {
    ((phase >> 17) as i32) - 16_384
}

/// Onda triangular pura en rango [-16384, 16383].
#[inline(always)]
fn tri_i16(phase: u32) -> i32 {
    let p = (phase >> 16) as i32; // 0..65535
    if p < 32_768 {
        p - 16_384
    } else {
        (65_535 - p) - 16_384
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

fn trigger_chime(st: &mut State) {
    st.shockwave = 1.0;
    st.bell_env = 32_767;
    st.bell_phase = [0; 3];
    st.preset_id = (st.preset_id + 1) % 3;
}

fn synth_audio(st: &mut State, frames: usize) {
    let mut bass_peak = 0i32;
    let mut arp_peak = 0i32;
    let pcm_ptr = st.pcm.as_mut_ptr();

    let mut i = 0usize;
    while i < frames {
        if st.sample_counter == 0 {
            let step = st.step_16th & 63;
            let bar = (step >> 4) as usize;
            let sub = step & 3;
            if sub == 0 {
                // Golpe de negra (beat)
                st.bass_env = 32_767;
                st.beat_pulse = 32_767;
            } else if sub == 2 {
                // Contratiempo synthwave más suave
                st.bass_env = 22_000;
            }
            st.arp_env = if (step & 1) == 0 { 26_000 } else { 19_000 };
            let _ = bar;
        }

        let step = st.step_16th & 63;
        let bar = (step >> 4) as usize;
        let arp_idx = (step & 7) as usize;

        // 1. Sub-bajo + sierra filtrada (1-polo entero)
        let bass_inc = BASS_INC[bar];
        let b_tri = tri_i16(st.bass_phase);
        let b_saw = saw_i16(st.bass_phase.wrapping_add(bass_inc));
        let b_raw = (b_tri * 2 + b_saw) / 3;
        st.bass_phase = st.bass_phase.wrapping_add(bass_inc);
        let cutoff = 28 + ((st.bass_env >> 8) & 127); // 28..155 / 256
        st.bass_lp += ((b_raw - st.bass_lp) * cutoff) >> 8;
        let bass_sig = (st.bass_lp * (st.bass_env >> 6)) >> 9;
        let abs_bass = bass_sig.abs();
        if abs_bass > bass_peak {
            bass_peak = abs_bass;
        }

        // 2. Pad estéreo ligeramente desafinado (tríada)
        let pad_chord = PAD_INC[bar];
        let mut pad_l = 0i32;
        let mut pad_r = 0i32;
        let mut v = 0usize;
        while v < 3 {
            let inc = pad_chord[v];
            let detune = 36_000 + (v as u32) * 14_000;
            pad_l += tri_i16(st.pad_phase_l[v]);
            pad_r += tri_i16(st.pad_phase_r[v]);
            st.pad_phase_l[v] = st.pad_phase_l[v].wrapping_add(inc.wrapping_sub(detune));
            st.pad_phase_r[v] = st.pad_phase_r[v].wrapping_add(inc.wrapping_add(detune));
            v += 1;
        }
        pad_l = (pad_l * 3) >> 5;
        pad_r = (pad_r * 3) >> 5;

        // 3. Arpegio de semicorcheas con paneo alternado L/R
        let arp_inc = ARP_INC[bar][arp_idx];
        let arp_raw = (saw_i16(st.arp_phase) + tri_i16(st.arp_phase)) >> 1;
        st.arp_phase = st.arp_phase.wrapping_add(arp_inc);
        let arp_sig = (arp_raw * (st.arp_env >> 7)) >> 9;
        let abs_arp = arp_sig.abs();
        if abs_arp > arp_peak {
            arp_peak = abs_arp;
        }
        let (arp_l, arp_r) = if (step & 1) == 0 {
            ((arp_sig * 3) >> 2, arp_sig >> 2)
        } else {
            (arp_sig >> 2, (arp_sig * 3) >> 2)
        };

        // 4. Campana cristalina disparada al hacer clic
        let mut bell_sig = 0i32;
        if st.bell_env > 16 {
            let b0 = tri_i16(st.bell_phase[0]);
            let b1 = tri_i16(st.bell_phase[1]);
            let b2 = tri_i16(st.bell_phase[2]);
            st.bell_phase[0] = st.bell_phase[0].wrapping_add(BELL_INC[0]);
            st.bell_phase[1] = st.bell_phase[1].wrapping_add(BELL_INC[1]);
            st.bell_phase[2] = st.bell_phase[2].wrapping_add(BELL_INC[2]);
            bell_sig = (((b0 + b1 + b2) / 3) * (st.bell_env >> 7)) >> 9;
        }

        // Mezcla estéreo con saturación dura segura
        let l = clamp_i32((bass_sig * 5) / 8 + pad_l + arp_l + bell_sig, -28_000, 28_000) as i16;
        let r = clamp_i32((bass_sig * 5) / 8 + pad_r + arp_r + bell_sig, -28_000, 28_000) as i16;
        // SAFETY: `i < frames <= MAX_CHUNK_FRAMES`, buffer de tamaño `MAX_CHUNK_FRAMES * 2`.
        unsafe {
            core::ptr::write(pcm_ptr.add(i * 2), l);
            core::ptr::write(pcm_ptr.add(i * 2 + 1), r);
        }

        // Decaimiento exponencial ligero de envolventes
        if (i & 31) == 0 {
            st.bass_env = (st.bass_env * 251) >> 8;
            st.arp_env = (st.arp_env * 246) >> 8;
            st.bell_env = (st.bell_env * 253) >> 8;
            st.beat_pulse = (st.beat_pulse * 248) >> 8;
        }

        st.sample_counter += 1;
        if st.sample_counter >= SAMPLES_PER_16TH {
            st.sample_counter = 0;
            st.step_16th = st.step_16th.wrapping_add(1);
        }
        i += 1;
    }

    st.last_bass_peak = (st.last_bass_peak * 3 + bass_peak) >> 2;
    st.last_arp_peak = (st.last_arp_peak * 3 + arp_peak) >> 2;
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(w: i32, h: i32) {
    // SAFETY: Ejecución monohilo dentro de la instancia Wasm.
    let st = unsafe { &mut *STATE.0.get() };
    if w > 0 && h > 0 {
        st.aspect = (w as f32) / (h as f32);
    }
    st.time_sec = 0.0;
    st.shockwave = 0.0;
    st.color_shift = 0.0;
    st.preset_id = 0;
    st.sample_counter = 0;
    st.step_16th = 0;

    // SAFETY: Llamadas ABI acotadas sobre memoria lineal Wasm.
    unsafe {
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
        }
        let sid = audio_open(SAMPLE_RATE, CHANNELS, FORMAT_PCM_I16, RING_BYTES);
        st.stream_id = if sid > 0 { sid } else { 0 };

        let vbytes = (QUAD_VERTS.len() * 4) as i32;
        st.vbuf = gpu_create_buffer(1, vbytes);
        let _ = gpu_write_buffer(st.vbuf, 0, QUAD_VERTS.as_ptr() as i32, vbytes);
        st.ubuf = gpu_create_buffer(2, 48); // 3 * vec4<f32>
        let shader = gpu_create_shader(WGSL_RAYMARCH.as_ptr() as i32, WGSL_RAYMARCH.len() as i32);
        st.pipeline = gpu_create_pipeline(shader, 1, 0);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    // SAFETY: Ejecución monohilo dentro de la instancia Wasm.
    let st = unsafe { &mut *STATE.0.get() };
    let dt_clamped = clamp_i32(dt_ms, 1, 100);
    let dt_sec = (dt_clamped as f32) * 0.001;

    let mut ev = [0u32; 4];
    // SAFETY: `ev` tiene exactamente 16 bytes.
    while unsafe { input_poll(ev.as_mut_ptr() as i32) } == 1 {
        let kind = ev[0];
        let a = ev[1] as i32;
        let b = ev[2] as i32;
        match kind {
            1 => match a {
                1 => {
                    st.yaw -= 0.14;
                    st.step_16th = st.step_16th.wrapping_add(16);
                }
                2 => {
                    st.yaw += 0.14;
                    st.step_16th = st.step_16th.wrapping_add(16);
                }
                3 => st.pitch = clamp_f32(st.pitch + 0.08, -0.45, 1.15),
                4 => st.pitch = clamp_f32(st.pitch - 0.08, -0.45, 1.15),
                _ => {}
            },
            4 => {
                st.dragging = true;
                st.drag_moved = false;
                st.down_x = a;
                st.down_y = b;
                st.last_x = a;
                st.last_y = b;
            }
            3 => {
                if st.dragging {
                    let dx = a - st.last_x;
                    let dy = b - st.last_y;
                    if (a - st.down_x).abs() + (b - st.down_y).abs() > 6 {
                        st.drag_moved = true;
                    }
                    st.yaw += (dx as f32) * 0.011;
                    st.pitch = clamp_f32(st.pitch + (dy as f32) * 0.009, -0.45, 1.15);
                    st.last_x = a;
                    st.last_y = b;
                }
            }
            5 => {
                if st.dragging && !st.drag_moved {
                    trigger_chime(st);
                }
                st.dragging = false;
            }
            7 => {
                st.dist = clamp_f32(st.dist - (a as f32) * 0.25, 2.5, 9.5);
            }
            8 => {
                if a > 0 && b > 0 {
                    st.aspect = (a as f32) / (b as f32);
                }
            }
            _ => {}
        }
    }

    st.time_sec += dt_sec;
    st.color_shift += dt_sec * 0.12;
    if !st.dragging {
        st.yaw += dt_sec * 0.22;
    }
    if st.shockwave > 0.0 {
        st.shockwave = clamp_f32(st.shockwave - dt_sec * 0.85, 0.0, 1.0);
    }

    // Sintetizar audio PCM 48 kHz estéreo
    let frames = clamp_i32(48 * dt_clamped, 1, MAX_CHUNK_FRAMES as i32) as usize;
    synth_audio(st, frames);
    if st.stream_id > 0 {
        let byte_len = (frames * 4) as i32;
        // SAFETY: `st.pcm` tiene capacidad para `MAX_CHUNK_FRAMES * 2` muestras i16.
        unsafe {
            let _ = audio_write_pcm(st.stream_id, st.pcm.as_ptr() as i32, byte_len);
        }
    }

    // Parámetros reactivos normalizados [0.0, 1.0] para el shader
    let bass_energy = clamp_f32((st.last_bass_peak as f32) / 14_000.0, 0.0, 1.0);
    let beat_pulse = clamp_f32((st.beat_pulse as f32) / 32_767.0, 0.0, 1.0);
    let arp_energy = clamp_f32((st.last_arp_peak as f32) / 10_000.0, 0.0, 1.0);
    let morph_amt = ((st.step_16th & 15) as f32) / 15.0;

    let uniforms: [f32; 12] = [
        // p0
        st.time_sec,
        st.aspect,
        bass_energy,
        beat_pulse,
        // p1
        st.yaw,
        st.pitch,
        st.dist,
        st.shockwave,
        // p2
        st.color_shift,
        morph_amt,
        arp_energy,
        st.preset_id as f32,
    ];

    let mut cmds = [0u8; 64];
    let mut cpos = 0usize;
    // Clear
    cmds[cpos] = 1;
    cpos += 1;
    push_cmd_f32(&mut cmds, &mut cpos, 0.02);
    push_cmd_f32(&mut cmds, &mut cpos, 0.02);
    push_cmd_f32(&mut cmds, &mut cpos, 0.06);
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
    // Draw (6 vértices = fullscreen quad)
    cmds[cpos] = 6;
    cpos += 1;
    push_cmd_u32(&mut cmds, &mut cpos, 6);
    push_cmd_u32(&mut cmds, &mut cpos, 0);

    // SAFETY: `uniforms` ocupa 48 bytes y `cmds` hasta `cpos <= 64` bytes.
    unsafe {
        let _ = gpu_write_buffer(st.ubuf, 0, uniforms.as_ptr() as i32, 48);
        let _ = gpu_submit(cmds.as_ptr() as i32, cpos as i32);
    }
}
