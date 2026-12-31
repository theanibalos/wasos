//! Adaptador reutilizable `egui-wasos` sobre el contrato `wasos_v0` (`#![no_std]`).
//!
//! Vive completamente del lado del guest (sin `eframe`, sin `wasm-bindgen`, sin WASI
//! y sin acoplamiento al binario del host). Traduce entrada, reloj, primitivas GPU
//! (`alpha_blend`, `SetScissorRect`, `LineList`) y selector de archivos no bloqueante.

#![allow(dead_code)]

pub mod abi {
    #[link(wasm_import_module = "wasos_v1")]
    unsafe extern "C" {
        pub fn input_poll(out_ptr: i32) -> i32;
        pub fn time_now_ms() -> i64;
        pub fn log(ptr: i32, len: i32) -> i32;
        pub fn gpu_create_buffer(usage: i32, size: i32) -> i32;
        pub fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32;
        pub fn gpu_create_shader(ptr: i32, len: i32) -> i32;
        pub fn gpu_create_pipeline(shader: i32, layout: i32, flags: i32) -> i32;
        pub fn gpu_submit(ptr: i32, len: i32) -> i32;
        pub fn gpu_destroy(handle: i32) -> i32;
        pub fn fs_pick_open(rights: i32) -> i64;
        pub fn fs_pick_poll() -> i64;
        pub fn fs_pick_cancel() -> i32;
        pub fn fs_read(handle: i64, offset: i64, out_ptr: i32, out_cap: i32) -> i32;
        pub fn fs_close(handle: i64) -> i32;
    }

    pub fn log_str(msg: &str) {
        let bytes = msg.as_bytes();
        unsafe {
            let _ = log(bytes.as_ptr() as i32, bytes.len() as i32);
        }
    }
}

pub mod input {
    use super::abi;

    pub const KIND_KEY_DOWN: u32 = 1;
    pub const KIND_KEY_UP: u32 = 2;
    pub const KIND_MOUSE_MOVE: u32 = 3;
    pub const KIND_MOUSE_DOWN: u32 = 4;
    pub const KIND_MOUSE_UP: u32 = 5;
    pub const KIND_TEXT: u32 = 6;
    pub const KIND_WHEEL: u32 = 7;
    pub const KIND_RESIZE: u32 = 8;

    #[derive(Clone, Copy)]
    pub struct RawInput {
        pub width: u32,
        pub height: u32,
        pub pointer_x: i32,
        pub pointer_y: i32,
        pub pointer_down: bool,
        pub pointer_pressed: bool,
        pub pointer_released: bool,
        pub wheel_delta: i32,
        pub last_key_down: u32,
        pub last_char: u32,
        pub time_ms: i64,
    }

    impl RawInput {
        pub const fn new(width: u32, height: u32) -> Self {
            Self {
                width: if width == 0 { 1 } else { width },
                height: if height == 0 { 1 } else { height },
                pointer_x: 0,
                pointer_y: 0,
                pointer_down: false,
                pointer_pressed: false,
                pointer_released: false,
                wheel_delta: 0,
                last_key_down: 0,
                last_char: 0,
                time_ms: 0,
            }
        }

        pub fn poll(&mut self) {
            self.pointer_pressed = false;
            self.pointer_released = false;
            self.wheel_delta = 0;
            self.last_key_down = 0;
            self.last_char = 0;
            self.time_ms = unsafe { abi::time_now_ms() };

            let mut ev = [0u32; 4];
            for _ in 0..64 {
                let got = unsafe { abi::input_poll(ev.as_mut_ptr() as i32) };
                if got != 1 {
                    break;
                }
                match ev[0] {
                    KIND_KEY_DOWN => {
                        self.last_key_down = ev[1];
                    }
                    KIND_KEY_UP => {}
                    KIND_MOUSE_MOVE => {
                        self.pointer_x = ev[1] as i32;
                        self.pointer_y = ev[2] as i32;
                    }
                    KIND_MOUSE_DOWN => {
                        self.pointer_x = ev[1] as i32;
                        self.pointer_y = ev[2] as i32;
                        self.pointer_down = true;
                        self.pointer_pressed = true;
                    }
                    KIND_MOUSE_UP => {
                        self.pointer_x = ev[1] as i32;
                        self.pointer_y = ev[2] as i32;
                        self.pointer_down = false;
                        self.pointer_released = true;
                    }
                    KIND_TEXT => {
                        self.last_char = ev[3];
                    }
                    KIND_WHEEL => {
                        self.wheel_delta += ev[1] as i32;
                    }
                    KIND_RESIZE => {
                        if ev[1] > 0 && ev[2] > 0 {
                            self.width = ev[1];
                            self.height = ev[2];
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

pub mod gpu {
    use super::abi;

    pub const USAGE_VERTEX: i32 = 1;
    pub const USAGE_UNIFORM: i32 = 2;
    pub const USAGE_INDEX: i32 = 3;

    pub const LAYOUT_POS3_COLOR3: i32 = 1;
    pub const LAYOUT_POS3_NORMAL3_COLOR3: i32 = 2;

    pub const FLAG_DEPTH_TEST: i32 = 1;
    pub const FLAG_CULL_BACK: i32 = 2;
    pub const FLAG_ALPHA_BLEND: i32 = 4;
    pub const FLAG_LINE_LIST: i32 = 8;

    pub struct CmdEncoder<const N: usize> {
        buf: [u8; N],
        len: usize,
    }

    impl<const N: usize> CmdEncoder<N> {
        pub const fn new() -> Self {
            Self {
                buf: [0u8; N],
                len: 3,
            }
        }

        pub fn clear_cmds(&mut self) {
            self.len = 3;
        }

        fn push_u8(&mut self, v: u8) {
            if self.len < N {
                self.buf[self.len] = v;
                self.len += 1;
            }
        }

        fn push_bytes(&mut self, bytes: &[u8]) {
            let end = self.len + bytes.len();
            if end <= N {
                let mut i = 0;
                while i < bytes.len() {
                    self.buf[self.len + i] = bytes[i];
                    i += 1;
                }
                self.len = end;
            }
        }

        fn push_u32(&mut self, v: u32) {
            self.push_bytes(&v.to_le_bytes());
        }

        fn push_f32(&mut self, v: f32) {
            self.push_bytes(&v.to_le_bytes());
        }

        pub fn clear(&mut self, r: f32, g: f32, b: f32, a: f32) {
            self.push_u8(1);
            self.push_f32(r);
            self.push_f32(g);
            self.push_f32(b);
            self.push_f32(a);
        }

        pub fn set_pipeline(&mut self, pipeline: i32) {
            self.push_u8(2);
            self.push_u32(pipeline as u32);
        }

        pub fn set_vertex_buffer(&mut self, slot: u32, buffer: i32) {
            self.push_u8(3);
            self.push_u32(slot);
            self.push_u32(buffer as u32);
        }

        pub fn set_uniform_buffer(&mut self, binding: u32, buffer: i32) {
            self.push_u8(4);
            self.push_u32(binding);
            self.push_u32(buffer as u32);
        }

        pub fn set_index_buffer(&mut self, buffer: i32) {
            self.push_u8(5);
            self.push_u32(buffer as u32);
        }

        pub fn draw(&mut self, vertex_count: u32, first_vertex: u32) {
            self.push_u8(6);
            self.push_u32(vertex_count | (1 << 24));
            self.push_u32(first_vertex);
        }

        pub fn draw_indexed(&mut self, index_count: u32, first_index: u32) {
            self.push_u8(7);
            self.push_u32(index_count | (1 << 24));
            self.push_u32(first_index);
        }

        pub fn set_scissor_rect(&mut self, x: u32, y: u32, width: u32, height: u32) {
            if width == 0 || height == 0 {
                return;
            }
            self.push_u8(8);
            self.push_u32(x);
            self.push_u32(y);
            self.push_u32(width);
            self.push_u32(height);
        }

        pub fn submit(&mut self) -> i32 {
            if self.len <= 3 || self.len > 65536 {
                return -3;
            }
            self.buf[0] = 0x82;
            self.buf[1..3].copy_from_slice(&((self.len - 3) as u16).to_le_bytes());
            unsafe { abi::gpu_submit(self.buf.as_ptr() as i32, self.len as i32) }
        }
    }
}

pub mod fs {
    use super::abi;

    pub const RIGHTS_READ: i32 = 0;

    #[derive(Clone, Copy)]
    pub struct FilePicker {
        pending: bool,
        handle: i64,
        last_error: i64,
    }

    impl FilePicker {
        pub const fn new() -> Self {
            Self {
                pending: false,
                handle: 0,
                last_error: 0,
            }
        }

        pub fn request_open_read(&mut self) -> i64 {
            let res = unsafe { abi::fs_pick_open(RIGHTS_READ) };
            if res == 0 {
                self.pending = true;
                self.last_error = 0;
            } else if res > 0 {
                self.close();
                self.handle = res;
                self.pending = false;
                self.last_error = 0;
            } else {
                self.last_error = res;
            }
            res
        }

        pub fn poll(&mut self) -> Option<i64> {
            if !self.pending {
                return None;
            }
            let res = unsafe { abi::fs_pick_poll() };
            if res == 0 {
                return None;
            }
            self.pending = false;
            if res > 0 {
                self.close();
                self.handle = res;
                self.last_error = 0;
                Some(res)
            } else {
                self.last_error = res;
                None
            }
        }

        pub fn read_chunk(&self, offset: i64, out: &mut [u8]) -> i32 {
            if self.handle <= 0 {
                return -1;
            }
            unsafe {
                abi::fs_read(
                    self.handle,
                    offset,
                    out.as_mut_ptr() as i32,
                    out.len() as i32,
                )
            }
        }

        pub fn cancel(&mut self) {
            if self.pending {
                let _ = unsafe { abi::fs_pick_cancel() };
                self.pending = false;
            }
        }

        pub fn close(&mut self) {
            if self.handle > 0 {
                let _ = unsafe { abi::fs_close(self.handle) };
                self.handle = 0;
            }
        }

        pub const fn is_pending(&self) -> bool {
            self.pending
        }

        pub const fn handle(&self) -> i64 {
            self.handle
        }

        pub const fn last_error(&self) -> i64 {
            self.last_error
        }
    }
}

pub mod ui {
    use super::abi;
    use super::gpu::{CmdEncoder, FLAG_ALPHA_BLEND, LAYOUT_POS3_COLOR3, USAGE_UNIFORM, USAGE_VERTEX};
    use super::input::RawInput;

    const WGSL_UI_2D: &str = r#"
@group(0) @binding(0) var<uniform> screen: vec4f;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) col: vec3f,
    @location(1) alpha: f32,
}

@vertex
fn vs_main(@location(0) p: vec3f, @location(1) c: vec3f) -> VsOut {
    let nx = (p.x / max(screen.x, 1.0)) * 2.0 - 1.0;
    let ny = 1.0 - (p.y / max(screen.y, 1.0)) * 2.0;
    return VsOut(vec4f(nx, ny, 0.0, 1.0), c, p.z);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    return vec4f(in.col, in.alpha);
}
"#;

    // Hasta 128 quads * 6 vértices * 6 floats (Pos3Color3 donde pos.z almacena alpha).
    // Hasta 20 glifos de nueve rectángulos y los controles del panel.
    const MAX_UI_VERTS: usize = 192 * 6;
    const MAX_UI_FLOATS: usize = MAX_UI_VERTS * 6;

    pub struct EguiWasos {
        shader: i32,
        pipeline: i32,
        vbuf: i32,
        ubuf: i32,
        verts: [f32; MAX_UI_FLOATS],
        vert_count: usize,
        verts_dirty: bool,
        uploaded_count: usize,
        uploaded_size: Option<(u32, u32)>,
        screen_w: u32,
        screen_h: u32,
        scissor_x: u32,
        scissor_y: u32,
        scissor_w: u32,
        scissor_h: u32,
        pointer_x: i32,
        pointer_y: i32,
        pointer_down: bool,
        pointer_pressed: bool,
    }

    impl EguiWasos {
        pub const fn new() -> Self {
            Self {
                shader: 0,
                pipeline: 0,
                vbuf: 0,
                ubuf: 0,
                verts: [0.0; MAX_UI_FLOATS],
                vert_count: 0,
                verts_dirty: true,
                uploaded_count: 0,
                uploaded_size: None,
                screen_w: 1,
                screen_h: 1,
                scissor_x: 0,
                scissor_y: 0,
                scissor_w: 1,
                scissor_h: 1,
                pointer_x: 0,
                pointer_y: 0,
                pointer_down: false,
                pointer_pressed: false,
            }
        }

        pub fn init(&mut self, width: u32, height: u32) {
            self.screen_w = if width == 0 { 1 } else { width };
            self.screen_h = if height == 0 { 1 } else { height };
            self.verts_dirty = true;
            self.uploaded_size = None;
            let src = WGSL_UI_2D.as_bytes();
            self.shader = unsafe { abi::gpu_create_shader(src.as_ptr() as i32, src.len() as i32) };
            self.pipeline = unsafe {
                abi::gpu_create_pipeline(self.shader, LAYOUT_POS3_COLOR3, FLAG_ALPHA_BLEND)
            };
            self.vbuf = unsafe { abi::gpu_create_buffer(USAGE_VERTEX, (MAX_UI_FLOATS * 4) as i32) };
            self.ubuf = unsafe { abi::gpu_create_buffer(USAGE_UNIFORM, 16) };
        }

        pub fn begin_frame(&mut self, input: &RawInput) {
            self.screen_w = input.width;
            self.screen_h = input.height;
            self.scissor_x = 0;
            self.scissor_y = 0;
            self.scissor_w = input.width;
            self.scissor_h = input.height;
            self.pointer_x = input.pointer_x;
            self.pointer_y = input.pointer_y;
            self.pointer_down = input.pointer_down;
            self.pointer_pressed = input.pointer_pressed;
            self.vert_count = 0;
        }

        fn push_vert(&mut self, x: f32, y: f32, alpha: f32, col: [f32; 3]) {
            if self.vert_count >= MAX_UI_VERTS {
                return;
            }
            let base = self.vert_count * 6;
            let vertex = [x, y, alpha, col[0], col[1], col[2]];
            let previous = &mut self.verts[base..base + 6];
            if previous != vertex {
                self.verts_dirty = true;
                previous.copy_from_slice(&vertex);
            }
            self.vert_count += 1;
        }

        pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, col: [f32; 3], alpha: f32) {
            let x2 = x + w;
            let y2 = y + h;
            self.push_vert(x, y, alpha, col);
            self.push_vert(x, y2, alpha, col);
            self.push_vert(x2, y, alpha, col);
            self.push_vert(x2, y, alpha, col);
            self.push_vert(x, y2, alpha, col);
            self.push_vert(x2, y2, alpha, col);
        }

        pub fn panel(&mut self, x: u32, y: u32, w: u32, h: u32, bg: [f32; 3], alpha: f32) {
            self.scissor_x = x;
            self.scissor_y = y;
            self.scissor_w = w.min(self.screen_w.saturating_sub(x));
            self.scissor_h = h.min(self.screen_h.saturating_sub(y));
            self.rect(x as f32, y as f32, w as f32, h as f32, bg, alpha);
            // Borde superior sutil para legibilidad del panel.
            self.rect(x as f32, y as f32, w as f32, 2.0, [0.35, 0.55, 0.85], 0.90);
        }

        fn hit(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
            self.pointer_x >= x
                && self.pointer_x < x + w
                && self.pointer_y >= y
                && self.pointer_y < y + h
        }

        pub fn button(&mut self, x: u32, y: u32, w: u32, h: u32, active: bool, col: [f32; 3]) -> bool {
            let hovered = self.hit(x as i32, y as i32, w as i32, h as i32);
            let clicked = hovered && self.pointer_pressed;
            let tint = if active {
                col
            } else if hovered {
                [col[0] * 0.65, col[1] * 0.65, col[2] * 0.65]
            } else {
                [col[0] * 0.35, col[1] * 0.35, col[2] * 0.35]
            };
            self.rect(x as f32, y as f32, w as f32, h as f32, tint, 0.92);
            // Indicador lateral izquierdo de estado activo.
            let bar_col = if active {
                [0.95, 0.98, 1.0]
            } else {
                [0.35, 0.40, 0.48]
            };
            self.rect(x as f32, y as f32, 4.0, h as f32, bar_col, 0.98);
            clicked
        }

        pub fn checkbox(&mut self, x: u32, y: u32, size: u32, checked: &mut bool) -> bool {
            let clicked = self.hit(x as i32, y as i32, size as i32, size as i32)
                && self.pointer_pressed;
            if clicked {
                *checked = !*checked;
            }
            self.rect(
                x as f32,
                y as f32,
                size as f32,
                size as f32,
                [0.16, 0.20, 0.26],
                0.95,
            );
            if *checked && size > 6 {
                self.rect(
                    (x + 3) as f32,
                    (y + 3) as f32,
                    (size - 6) as f32,
                    (size - 6) as f32,
                    [0.20, 0.85, 0.55],
                    1.0,
                );
            }
            clicked
        }

        pub fn slider(&mut self, x: u32, y: u32, w: u32, h: u32, value: &mut f32) -> bool {
            let mut changed = false;
            if self.pointer_down && self.hit(x as i32, y as i32, w as i32, h as i32) && w > 0 {
                let raw = (self.pointer_x - x as i32) as f32 / w as f32;
                let clamped = if raw < 0.0 {
                    0.0
                } else if raw > 1.0 {
                    1.0
                } else {
                    raw
                };
                *value = clamped;
                changed = true;
            }
            self.rect(
                x as f32,
                y as f32,
                w as f32,
                h as f32,
                [0.14, 0.17, 0.22],
                0.95,
            );
            let fill_w = (w as f32) * (*value);
            if fill_w > 0.5 {
                self.rect(
                    x as f32,
                    y as f32,
                    fill_w,
                    h as f32,
                    [0.22, 0.62, 0.96],
                    0.95,
                );
            }
            changed
        }

        pub fn encode_overlay<const N: usize>(&mut self, enc: &mut CmdEncoder<N>) {
            if self.vert_count == 0 || self.pipeline <= 0 || self.vbuf <= 0 || self.ubuf <= 0 {
                return;
            }
            let size = (self.screen_w, self.screen_h);
            if self.uploaded_size != Some(size) {
                let uniform = [size.0 as f32, size.1 as f32, 0.0, 0.0];
                if unsafe { abi::gpu_write_buffer(self.ubuf, 0, uniform.as_ptr() as i32, 16) } != 0 {
                    return;
                }
                self.uploaded_size = Some(size);
            }
            if self.verts_dirty || self.vert_count > self.uploaded_count {
                let vbytes = self.vert_count * 6 * 4;
                let result = unsafe {
                    abi::gpu_write_buffer(self.vbuf, 0, self.verts.as_ptr() as i32, vbytes as i32)
                };
                if result != 0 {
                    return;
                }
                self.verts_dirty = false;
                self.uploaded_count = self.vert_count;
            }
            if self.scissor_w > 0 && self.scissor_h > 0 {
                enc.set_scissor_rect(
                    self.scissor_x,
                    self.scissor_y,
                    self.scissor_w,
                    self.scissor_h,
                );
            }
            enc.set_uniform_buffer(0, self.ubuf);
            enc.set_pipeline(self.pipeline);
            enc.set_vertex_buffer(0, self.vbuf);
            enc.draw(self.vert_count as u32, 0);
            enc.set_scissor_rect(0, 0, self.screen_w, self.screen_h);
        }

        pub fn destroy(&mut self) {
            unsafe {
                if self.pipeline > 0 {
                    let _ = abi::gpu_destroy(self.pipeline);
                    self.pipeline = 0;
                }
                if self.shader > 0 {
                    let _ = abi::gpu_destroy(self.shader);
                    self.shader = 0;
                }
                if self.vbuf > 0 {
                    let _ = abi::gpu_destroy(self.vbuf);
                    self.vbuf = 0;
                }
                if self.ubuf > 0 {
                    let _ = abi::gpu_destroy(self.ubuf);
                    self.ubuf = 0;
                }
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn demo_fps_button_and_vertex_reuse() {
        let mut input = RawInput::new(320, 240);
        let mut ui = EguiWasos::new();
        let mut meter = crate::Meter::new();
        input.pointer_x = 64;
        input.pointer_y = 178;
        input.pointer_pressed = true;
        ui.begin_frame(&input);
        meter.panel(&mut ui, 0);
        input.pointer_pressed = false;
        ui.begin_frame(&input);
        meter.panel(&mut ui, 500);
        assert_eq!(meter.values, Some([2, 500, 500]));

        // Simular una carga correcta. Un cuadro idéntico reutiliza los vértices.
        ui.verts_dirty = false;
        ui.begin_frame(&input);
        meter.panel(&mut ui, 520);
        assert!(!ui.verts_dirty);
        ui.begin_frame(&input);
        meter.panel(&mut ui, 1000);
        assert_eq!(meter.values, Some([4, 250, 480]));
        assert!(ui.verts_dirty);

        let visible = ui.vert_count;
        input.pointer_pressed = true;
        ui.begin_frame(&input);
        meter.panel(&mut ui, 1020);
        assert!(ui.vert_count < visible);
        assert_eq!(meter.values, None);
    }
}
