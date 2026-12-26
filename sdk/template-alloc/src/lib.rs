//! Plantilla opcional `no_std + alloc` para aplicaciones WasOS usando `wasos-sdk`.
//!
//! Demuestra el uso de `Vec` y `String` sobre memoria lineal mediante
//! `wasos_sdk::use_default_allocator!()` y desplazamiento rápido con `Canvas::scroll_y`
//! (`copy_within`), sin WASI, sin `std`, sin `extern "C"` y sin código inseguro en la app.

#![no_std]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use wasos_sdk::{App, Canvas, export_app, input, log, rgba, use_default_allocator};

use_default_allocator!();

const BG_COLOR: u32 = rgba(18, 22, 30, 255);
const BAND_COLOR: u32 = rgba(40, 200, 120, 255);
const ACCENT_COLOR: u32 = rgba(80, 160, 255, 255);

struct AllocTemplateApp {
    width: u32,
    height: u32,
    fb: Vec<u32>,
    history: Vec<String>,
    frames: u32,
}

impl AllocTemplateApp {
    const fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            fb: Vec::new(),
            history: Vec::new(),
            frames: 0,
        }
    }

    fn draw_initial(&mut self) {
        if let Some(mut canvas) = Canvas::new(&mut self.fb, self.width, self.height) {
            canvas.clear(BG_COLOR);
            canvas.fill_rect(0, 0, self.width, 8.min(self.height), BAND_COLOR);
            let stripe_w = 16.min(self.width) as usize;
            let stripe = vec![ACCENT_COLOR; stripe_w];
            canvas.blit_row(8, 2, &stripe);
            let _ = canvas.present();
        }
    }
}

impl App for AllocTemplateApp {
    fn init(&mut self, width: u32, height: u32) {
        let w = width.clamp(1, 320);
        let h = height.clamp(1, 200);
        self.width = w;
        self.height = h;
        self.fb = vec![BG_COLOR; (w as usize) * (h as usize)];
        self.history.clear();
        let msg = format!("template-alloc lista: {w}x{h}");
        let _ = log(&msg);
        self.history.push(msg);
        self.draw_initial();
    }

    fn frame(&mut self, _dt_ms: u32) {
        let mut dy: i32 = 0;
        while let Some(ev) = input::poll() {
            match ev {
                input::Event::KeyDown(4) => dy = dy.saturating_add(4),
                input::Event::KeyDown(3) => dy = dy.saturating_sub(4),
                input::Event::Wheel(delta) => dy = dy.saturating_add(delta.clamp(-16, 16)),
                _ => {}
            }
        }

        // Pequeña asignación/liberación por frame para ejercitar reutilización del heap.
        self.frames = self.frames.wrapping_add(1);
        let scratch = vec![self.frames; 16];
        let _checksum = scratch.iter().copied().sum::<u32>();

        if let Some(mut canvas) = Canvas::new(&mut self.fb, self.width, self.height) {
            if dy != 0 {
                canvas.scroll_y(dy, BG_COLOR);
                if self.history.len() >= 8 {
                    self.history.remove(0);
                }
                self.history
                    .push(format!("scroll dy={dy} f={}", self.frames));
            }
            let _ = canvas.present();
        }
    }
}

export_app!(AllocTemplateApp, AllocTemplateApp::new());
