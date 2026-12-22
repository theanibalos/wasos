#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn input_poll(out_ptr: i32) -> i32;
    fn gpu_create_buffer(usage: i32, size: i32) -> i32;
    fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32;
    fn gpu_create_texture(width: i32, height: i32, format: i32) -> i32;
    fn gpu_write_texture(handle: i32, bytes_per_row: i32, ptr: i32, len: i32) -> i32;
    fn gpu_create_texture_pipeline(
        shader: i32,
        layout: i32,
        flags: i32,
        planes_ptr: i32,
        plane_count: i32,
    ) -> i32;
    fn gpu_create_shader(ptr: i32, len: i32) -> i32;
    fn gpu_submit(ptr: i32, len: i32) -> i32;
    fn resource_info(index: i32, out_ptr: i32) -> i32;
    fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64;
    fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn resource_read_cancel(req_id: i64) -> i32;
    fn audio_open(
        sample_rate_hz: i32,
        channels: i32,
        sample_format: i32,
        ring_buffer_bytes: i32,
    ) -> i32;
    fn audio_write_pcm(stream_id: i32, ptr: i32, len: i32) -> i32;
    fn audio_clock_ms(stream_id: i32) -> i64;
    fn audio_close(stream_id: i32) -> i32;
    fn media_open(source_handle: i64) -> i64;
    fn media_info(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn media_set_paused(handle: i64, paused: i32) -> i32;
    fn media_seek(handle: i64, position_ms: i64) -> i32;
    fn media_poll_frame(handle: i64, out_meta_ptr: i32, out_meta_cap: i32) -> i32;
    fn media_release_frame(handle: i64, lease_id: i64, generation: i64) -> i32;
    fn media_close(handle: i64) -> i32;
}

const HDR_LEN: usize = 16;
const MAGIC: &[u8; 8] = b"WASAV01\0";
const MAX_W: usize = 64;
const MAX_H: usize = 64;
const MAX_FRAME_COUNT: u32 = 1024;
const MAX_FRAME_BYTES: usize = MAX_W * MAX_H + 2 * (MAX_W / 2) * (MAX_H / 2) + 7680;
const NONE: u32 = u32::MAX;

const SAMPLE_RATE: i32 = 48_000;
const CHANNELS: i32 = 2;
const FORMAT_PCM_I16: i32 = 1;
const RING_BYTES: i32 = 19_200; // 4800 frames = 100 ms

const TEX_R8_UNORM: i32 = 2;
const BUF_VERTEX: i32 = 1;
const PIPELINE_POS3_COLOR3: i32 = 1;

const PHASE_INIT: u8 = 0;
const PHASE_HDR: u8 = 1;
const PHASE_PLAY: u8 = 2;
const PHASE_STANDALONE: u8 = 3;
const PHASE_ERROR: u8 = 4;
const PHASE_MP4: u8 = 5;

const MEDIA_ABI_INFO_BYTES: i32 = 48;
const MEDIA_ABI_FRAME_META_BYTES: i32 = 32;
const MEDIA_ABI_OK: i32 = 0;
const MEDIA_ABI_EOF: i32 = 2;
const MEDIA_INFO_FLAG_HAS_VIDEO: u32 = 1;

const SW_W: usize = 16;
const SW_H: usize = 16;

const WGSL_YUV: &[u8] = b"@group(0) @binding(0) var y: texture_2d<f32>; @group(0) @binding(1) var u: texture_2d<f32>; @group(0) @binding(2) var v: texture_2d<f32>; @group(0) @binding(3) var smp: sampler; struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }; @vertex fn vs_main(@location(0) p: vec3f) -> VOut { var o: VOut; o.pos = vec4f(p, 1.); o.uv = vec2f((p.x + 1.) * 0.5, (1. - p.y) * 0.5); return o; } @fragment fn fs_main(i: VOut) -> @location(0) vec4f { let l = textureSample(y, smp, i.uv).r; let cb = textureSample(u, smp, i.uv).r - 0.5; let cr = textureSample(v, smp, i.uv).r - 0.5; return vec4f(l + 1.402 * cr, l - 0.344136 * cb - 0.714136 * cr, l + 1.772 * cb, 1.); }";

// Triángulo a pantalla completa: [x, y, z, r, g, b] × 3 = 72 bytes.
const QUAD_VERTS: [f32; 18] = [
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    3.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    -1.0, 3.0, 0.0, 0.0, 0.0, 0.0, //
];

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

static HDR_BUF: Cell<[u8; HDR_LEN]> = Cell(UnsafeCell::new([0; HDR_LEN]));
static FRAME_BUF: Cell<[u8; MAX_FRAME_BYTES]> = Cell(UnsafeCell::new([0; MAX_FRAME_BYTES]));
static SW_FB: Cell<[u8; SW_W * SW_H * 4]> = Cell(UnsafeCell::new([0; SW_W * SW_H * 4]));

struct State {
    phase: u8,
    paused: bool,
    has_gpu: bool,
    res_id: u64,
    res_size: u64,
    width: usize,
    height: usize,
    y_len: usize,
    uv_len: usize,
    audio_bytes: usize,
    frame_size: usize,
    frame_count: u32,
    frame_ms: u32,
    next_fetch: u32,
    cached_frame: u32,
    shown_frame: u32,
    audio_fed_frame: u32,
    audio_written_bytes: usize,
    elapsed_ms: u64,
    inflight_req: i64,
    stream_id: i32,
    tex_y: i32,
    tex_u: i32,
    tex_v: i32,
    pipeline: i32,
    vbuf: i32,
    media_handle: i64,
    media_pos_ms: u64,
    media_eof: bool,
    error_shown: bool,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    phase: PHASE_INIT,
    paused: false,
    has_gpu: false,
    res_id: 0,
    res_size: 0,
    width: 0,
    height: 0,
    y_len: 0,
    uv_len: 0,
    audio_bytes: 0,
    frame_size: 0,
    frame_count: 0,
    frame_ms: 0,
    next_fetch: 0,
    cached_frame: NONE,
    shown_frame: NONE,
    audio_fed_frame: 0,
    audio_written_bytes: 0,
    elapsed_ms: 0,
    inflight_req: 0,
    stream_id: 0,
    tex_y: 0,
    tex_u: 0,
    tex_v: 0,
    pipeline: 0,
    vbuf: 0,
    media_handle: 0,
    media_pos_ms: 0,
    media_eof: false,
    error_shown: false,
}));

#[inline(always)]
fn read_u16_le(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

#[inline(always)]
fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

#[inline(always)]
fn read_u64_le(bytes: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[inline(always)]
fn read_i64_le(bytes: &[u8], off: usize) -> i64 {
    i64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[inline(always)]
fn write_u32_le(dst: &mut [u8], off: usize, val: u32) {
    let b = val.to_le_bytes();
    dst[off] = b[0];
    dst[off + 1] = b[1];
    dst[off + 2] = b[2];
    dst[off + 3] = b[3];
}

unsafe fn present_solid(color: [u8; 4]) {
    // SAFETY: Módulo Wasm de un solo hilo; buffer `SW_FB` de tamaño fijo.
    let fb = unsafe { &mut *SW_FB.0.get() };
    let mut i = 0usize;
    while i < fb.len() {
        fb[i] = color[0];
        fb[i + 1] = color[1];
        fb[i + 2] = color[2];
        fb[i + 3] = color[3];
        i += 4;
    }
    let _ = unsafe { surface_present(fb.as_ptr() as i32, SW_W as i32, SW_H as i32) };
}

unsafe fn enter_error(st: &mut State) {
    // SAFETY: Cancela la lectura en curso y cierra el stream de audio propio.
    unsafe {
        if st.inflight_req > 0 {
            let _ = resource_read_cancel(st.inflight_req);
            st.inflight_req = 0;
        }
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
            st.stream_id = 0;
        }
        st.phase = PHASE_ERROR;
        if !st.error_shown {
            st.error_shown = true;
            present_solid([120, 24, 24, 255]);
        }
    }
}

unsafe fn setup_gpu(st: &mut State) -> bool {
    // SAFETY: Punteros válidos en memoria lineal del módulo Wasm.
    unsafe {
        let ty = gpu_create_texture(st.width as i32, st.height as i32, TEX_R8_UNORM);
        let tu = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        let tv = gpu_create_texture((st.width / 2) as i32, (st.height / 2) as i32, TEX_R8_UNORM);
        if ty <= 0 || tu <= 0 || tv <= 0 {
            return false;
        }
        let shader = gpu_create_shader(WGSL_YUV.as_ptr() as i32, WGSL_YUV.len() as i32);
        if shader <= 0 {
            return false;
        }
        let planes = [ty as u32, tu as u32, tv as u32];
        let pipeline = gpu_create_texture_pipeline(
            shader,
            PIPELINE_POS3_COLOR3,
            0,
            planes.as_ptr() as i32,
            3,
        );
        if pipeline <= 0 {
            return false;
        }
        let vbytes = QUAD_VERTS.len() * 4;
        let vbuf = gpu_create_buffer(BUF_VERTEX, vbytes as i32);
        if vbuf <= 0 {
            return false;
        }
        if gpu_write_buffer(vbuf, 0, QUAD_VERTS.as_ptr() as i32, vbytes as i32) != 0 {
            return false;
        }
        st.tex_y = ty;
        st.tex_u = tu;
        st.tex_v = tv;
        st.pipeline = pipeline;
        st.vbuf = vbuf;
        true
    }
}

unsafe fn submit_gpu(st: &State) -> bool {
    let mut cmds = [0u8; 23];
    // SetPipeline (tag 2, handle u32)
    cmds[0] = 2;
    write_u32_le(&mut cmds, 1, st.pipeline as u32);
    // SetVertexBuffer (tag 3, slot u32, buffer u32)
    cmds[5] = 3;
    write_u32_le(&mut cmds, 6, 0);
    write_u32_le(&mut cmds, 10, st.vbuf as u32);
    // Draw (tag 6, vertex_count u32, first_vertex u32)
    cmds[14] = 6;
    write_u32_le(&mut cmds, 15, 3);
    write_u32_le(&mut cmds, 19, 0);
    // SAFETY: `cmds` contiene exactamente 23 bytes válidos.
    unsafe { gpu_submit(cmds.as_ptr() as i32, cmds.len() as i32) == 0 }
}

unsafe fn upload_and_present(st: &mut State, buf: &[u8; MAX_FRAME_BYTES]) {
    let y_off = 0usize;
    let u_off = st.y_len;
    let v_off = st.y_len + st.uv_len;
    // SAFETY: Rangos ya validados contra `MAX_FRAME_BYTES`.
    unsafe {
        if st.has_gpu {
            let ok_y = gpu_write_texture(
                st.tex_y,
                st.width as i32,
                buf.as_ptr().add(y_off) as i32,
                st.y_len as i32,
            ) == 0;
            let ok_u = gpu_write_texture(
                st.tex_u,
                (st.width / 2) as i32,
                buf.as_ptr().add(u_off) as i32,
                st.uv_len as i32,
            ) == 0;
            let ok_v = gpu_write_texture(
                st.tex_v,
                (st.width / 2) as i32,
                buf.as_ptr().add(v_off) as i32,
                st.uv_len as i32,
            ) == 0;
            if ok_y && ok_u && ok_v && submit_gpu(st) {
                return;
            }
            st.has_gpu = false;
        }
        // Fallback software básico si el host carece de GPU.
        let l = buf[y_off] as i32;
        let cb = buf[u_off] as i32 - 128;
        let cr = buf[v_off] as i32 - 128;
        let clamp_u8 = |v: i32| -> u8 {
            if v < 0 {
                0
            } else if v > 255 {
                255
            } else {
                v as u8
            }
        };
        let r = clamp_u8(l + (359 * cr) / 256);
        let g = clamp_u8(l - (88 * cb + 183 * cr) / 256);
        let b = clamp_u8(l + (454 * cb) / 256);
        present_solid([r, g, b, 255]);
    }
}

unsafe fn start_frame_fetch(st: &mut State, frame_idx: u32) -> bool {
    let off = (HDR_LEN as u64) + (frame_idx as u64) * (st.frame_size as u64);
    // SAFETY: `off + frame_size <= res_size` validado al abrir la cabecera.
    let req = unsafe { resource_read_start(st.res_id as i64, off as i64, st.frame_size as i32) };
    if req <= 0 {
        return false;
    }
    st.inflight_req = req;
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_width: i32, _height: i32) {
    // SAFETY: Módulo Wasm de un solo hilo; reinicia el estado.
    unsafe {
        let st = &mut *STATE.0.get();
        if st.inflight_req > 0 {
            let _ = resource_read_cancel(st.inflight_req);
            st.inflight_req = 0;
        }
        if st.stream_id > 0 {
            let _ = audio_close(st.stream_id);
            st.stream_id = 0;
        }
        if st.media_handle > 0 {
            let _ = media_close(st.media_handle);
            st.media_handle = 0;
        }
        st.phase = PHASE_INIT;
        st.paused = false;
        st.has_gpu = false;
        st.res_id = 0;
        st.res_size = 0;
        st.next_fetch = 0;
        st.cached_frame = NONE;
        st.shown_frame = NONE;
        st.audio_fed_frame = 0;
        st.audio_written_bytes = 0;
        st.elapsed_ms = 0;
        st.media_pos_ms = 0;
        st.media_eof = false;
        st.error_shown = false;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(dt_ms: i32) {
    let mut ev = [0u32; 4];
    let mut info = [0u8; 16];
    // SAFETY: Módulo Wasm de un solo hilo con buffers fijos en BSS.
    unsafe {
        let st = &mut *STATE.0.get();
        let hdr = &mut *HDR_BUF.0.get();
        let buf = &mut *FRAME_BUF.0.get();

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1];
            let is_toggle =
                (kind == 1 && (a == 32 || a == b'p' as u32 || a == b'P' as u32)) || kind == 4;
            if is_toggle && st.phase == PHASE_PLAY {
                st.paused = !st.paused;
                if st.paused && st.inflight_req > 0 {
                    let _ = resource_read_cancel(st.inflight_req);
                    st.inflight_req = 0;
                }
            } else if is_toggle && st.phase == PHASE_MP4 && st.media_handle > 0 {
                if st.media_eof {
                    if media_seek(st.media_handle, 0) >= 0 {
                        st.media_pos_ms = 0;
                        st.media_eof = false;
                        st.paused = false;
                        let _ = media_set_paused(st.media_handle, 0);
                    }
                } else {
                    st.paused = !st.paused;
                    let _ = media_set_paused(st.media_handle, if st.paused { 1 } else { 0 });
                }
            } else if kind == 1 && st.phase == PHASE_MP4 && st.media_handle > 0 {
                // wasos-display: 1 = Left/A, 2 = Right/D
                let seek_delta: Option<i64> = if a == 2 || a == 0x4000_004f {
                    Some(5_000)
                } else if a == 1 || a == 0x4000_0050 {
                    Some(-5_000)
                } else {
                    None
                };
                if let Some(delta) = seek_delta {
                    let target = (st.media_pos_ms as i64 + delta).max(0);
                    if media_seek(st.media_handle, target) >= 0 {
                        st.media_pos_ms = target as u64;
                        st.media_eof = false;
                        if st.paused {
                            st.paused = false;
                            let _ = media_set_paused(st.media_handle, 0);
                        }
                    }
                }
            }
        }

        if st.phase == PHASE_ERROR {
            if !st.error_shown {
                st.error_shown = true;
                present_solid([120, 24, 24, 255]);
            }
            return;
        }

        if st.phase == PHASE_MP4 {
            let mut m_info = [0u8; 48];
            if media_info(st.media_handle, m_info.as_mut_ptr() as i32, MEDIA_ABI_INFO_BYTES) < 0 {
                let _ = media_close(st.media_handle);
                st.media_handle = 0;
                enter_error(st);
                return;
            }
            st.media_pos_ms = read_u64_le(&m_info, 24);
            let flags = read_u32_le(&m_info, 4);
            let has_video = (flags & MEDIA_INFO_FLAG_HAS_VIDEO) != 0;
            let mut meta = [0u8; 32];
            let rc = media_poll_frame(
                st.media_handle,
                meta.as_mut_ptr() as i32,
                MEDIA_ABI_FRAME_META_BYTES,
            );
            if rc == MEDIA_ABI_OK {
                let lease_id = read_i64_le(&meta, 0);
                let generation = read_i64_le(&meta, 16);
                let _ = media_release_frame(st.media_handle, lease_id, generation);
            } else if rc == MEDIA_ABI_EOF {
                st.media_eof = true;
            } else if rc < 0 {
                let _ = media_close(st.media_handle);
                st.media_handle = 0;
                enter_error(st);
                return;
            }
            if !has_video {
                let color = if st.media_eof {
                    [48, 56, 72, 255]
                } else if st.paused {
                    [168, 120, 32, 255]
                } else {
                    [28, 120, 108, 255]
                };
                present_solid(color);
            }
            return;
        }

        if st.phase == PHASE_INIT {
            // Intentar primero la concesión MP4 explícita del laboratorio (`MED05A`).
            // Si no hay concesión o falta el proveedor `media`, conservar el flujo WASAV01.
            let mh = media_open(1);
            if mh > 0 {
                st.media_handle = mh;
                st.phase = PHASE_MP4;
                return;
            }
            let rc = resource_info(0, info.as_mut_ptr() as i32);
            if rc != 1 {
                st.phase = PHASE_STANDALONE;
                present_solid([28, 86, 122, 255]);
                return;
            }
            st.res_id = read_u64_le(&info, 0);
            st.res_size = read_u64_le(&info, 8);
            if st.res_id == 0 || st.res_size < HDR_LEN as u64 {
                enter_error(st);
                return;
            }
            let req = resource_read_start(st.res_id as i64, 0, HDR_LEN as i32);
            if req <= 0 {
                enter_error(st);
                return;
            }
            st.inflight_req = req;
            st.phase = PHASE_HDR;
            return;
        }

        if st.phase == PHASE_STANDALONE {
            present_solid([28, 86, 122, 255]);
            return;
        }

        if st.phase == PHASE_HDR {
            let rc = resource_read_poll(st.inflight_req, hdr.as_mut_ptr() as i32, HDR_LEN as i32);
            if rc == 0 {
                return;
            }
            st.inflight_req = 0;
            if rc != HDR_LEN as i32 {
                enter_error(st);
                return;
            }
            let mut i = 0usize;
            while i < 8 {
                if hdr[i] != MAGIC[i] {
                    enter_error(st);
                    return;
                }
                i += 1;
            }
            let w = read_u16_le(hdr, 8) as usize;
            let h = read_u16_le(hdr, 10) as usize;
            let frame_count = read_u16_le(hdr, 12) as u32;
            let frame_ms = read_u16_le(hdr, 14) as u32;
            if !(2..=MAX_W).contains(&w)
                || !(2..=MAX_H).contains(&h)
                || (w & 1) != 0
                || (h & 1) != 0
                || !(1..=MAX_FRAME_COUNT).contains(&frame_count)
                || !(5..=40).contains(&frame_ms)
            {
                enter_error(st);
                return;
            }
            let y_len = w * h;
            let uv_len = (w / 2) * (h / 2);
            let audio_frames = ((SAMPLE_RATE as u32) * frame_ms) / 1_000;
            let audio_bytes = (audio_frames as usize) * 4;
            let frame_size = y_len + 2 * uv_len + audio_bytes;
            if frame_size > MAX_FRAME_BYTES {
                enter_error(st);
                return;
            }
            let expected_size = (HDR_LEN as u64) + (frame_count as u64) * (frame_size as u64);
            if expected_size != st.res_size {
                enter_error(st);
                return;
            }
            st.width = w;
            st.height = h;
            st.y_len = y_len;
            st.uv_len = uv_len;
            st.audio_bytes = audio_bytes;
            st.frame_size = frame_size;
            st.frame_count = frame_count;
            st.frame_ms = frame_ms;
            st.has_gpu = setup_gpu(st);
            let sid = audio_open(SAMPLE_RATE, CHANNELS, FORMAT_PCM_I16, RING_BYTES);
            st.stream_id = if sid > 0 { sid } else { 0 };
            st.phase = PHASE_PLAY;
            st.next_fetch = 0;
            if !start_frame_fetch(st, 0) {
                enter_error(st);
            }
            return;
        }

        // PHASE_PLAY
        if st.paused {
            if st.has_gpu && st.shown_frame != NONE {
                let _ = submit_gpu(st);
            }
            return;
        }

        let clock_ms = if st.stream_id > 0 {
            let c = audio_clock_ms(st.stream_id);
            if c > 0 { c as u64 } else { 0 }
        } else {
            st.elapsed_ms = st.elapsed_ms.saturating_add(dt_ms.max(0) as u64);
            st.elapsed_ms
        };
        let target_frame =
            ((clock_ms / (st.frame_ms as u64)) as u32).min(st.frame_count.saturating_sub(1));

        if st.inflight_req > 0 {
            let rc =
                resource_read_poll(st.inflight_req, buf.as_mut_ptr() as i32, st.frame_size as i32);
            if rc < 0 {
                st.inflight_req = 0;
                enter_error(st);
                return;
            }
            if rc == st.frame_size as i32 {
                st.inflight_req = 0;
                st.cached_frame = st.next_fetch;
                st.audio_written_bytes = 0;
            } else if rc > 0 {
                st.inflight_req = 0;
                enter_error(st);
                return;
            }
        }

        if st.cached_frame != NONE && st.audio_fed_frame == st.cached_frame {
            if st.stream_id > 0 && st.audio_written_bytes < st.audio_bytes {
                let off = st.y_len + 2 * st.uv_len + st.audio_written_bytes;
                let rem = st.audio_bytes - st.audio_written_bytes;
                let wrote = audio_write_pcm(
                    st.stream_id,
                    buf.as_ptr().add(off) as i32,
                    rem as i32,
                );
                if wrote < 0 {
                    enter_error(st);
                    return;
                }
                st.audio_written_bytes += (wrote as usize) * 4;
            }
            if st.stream_id == 0 || st.audio_written_bytes >= st.audio_bytes {
                st.audio_fed_frame = st.cached_frame + 1;
            }
        }

        if st.cached_frame != NONE
            && st.cached_frame != st.shown_frame
            && (st.shown_frame == NONE || st.cached_frame <= target_frame)
        {
            upload_and_present(st, buf);
            st.shown_frame = st.cached_frame;
        } else if st.has_gpu && st.shown_frame != NONE {
            let _ = submit_gpu(st);
        }

        if st.inflight_req == 0 && st.cached_frame != st.next_fetch {
            if !start_frame_fetch(st, st.next_fetch) {
                enter_error(st);
            }
        } else if st.inflight_req == 0
            && st.cached_frame != NONE
            && st.cached_frame == st.shown_frame
            && st.audio_fed_frame == st.cached_frame + 1
            && st.next_fetch + 1 < st.frame_count
        {
            st.next_fetch += 1;
            if !start_frame_fetch(st, st.next_fetch) {
                enter_error(st);
            }
        }
    }
}
