//! Plantilla mínima de aplicación WasOS usando `wasos-sdk`.
//!
//! Observa que aquí no hay ningún `extern "C"`, ni `unsafe`, ni WASI.
//! Si necesitas `alloc` (`Vec`, `String`, `Box`) para portar crates existentes sin WASI,
//! revisa la plantilla opcional `sdk/template-alloc/`.

#![no_std]

use wasos_sdk::{App, Canvas, export_app, input, log, rgba, storage};

const W: usize = 320;
const H: usize = 200;

struct TemplateApp {
    fb: [u32; W * H],
    x: u32,
    y: u32,
    accent: u32,
    clicks: u8,
}

impl TemplateApp {
    const fn new() -> Self {
        // Mantener `new()` todo en ceros para que LLVM coloque `fb` en `.bss`
        // (0 bytes en el `.wasm` en lugar de ~256 KiB de ceros en `.data`).
        Self {
            fb: [0; W * H],
            x: 0,
            y: 0,
            accent: 0,
            clicks: 0,
        }
    }
}

impl App for TemplateApp {
    fn init(&mut self, _width: u32, _height: u32) {
        self.x = 120;
        self.y = 70;
        self.accent = rgba(64, 180, 255, 255);
        let _ = log("wasos-template iniciada con wasos-sdk");
        let mut saved = [0u8; 1];
        if storage::get("clicks", &mut saved) == 1 {
            self.clicks = saved[0];
        }
    }

    fn frame(&mut self, _dt_ms: u32) {
        while let Some(ev) = input::poll() {
            match ev {
                input::Event::MouseDown { x, y } => {
                    self.x = x.min((W - 40) as u32);
                    self.y = y.min((H - 40) as u32);
                    self.clicks = self.clicks.wrapping_add(1);
                    self.accent = if self.clicks % 2 == 0 {
                        rgba(64, 180, 255, 255)
                    } else {
                        rgba(255, 160, 64, 255)
                    };
                    let _ = storage::set("clicks", &[self.clicks]);
                }
                input::Event::KeyDown(1) => self.x = self.x.saturating_sub(8),
                input::Event::KeyDown(2) => self.x = self.x.saturating_add(8).min((W - 40) as u32),
                input::Event::KeyDown(3) => self.y = self.y.saturating_sub(8),
                input::Event::KeyDown(4) => self.y = self.y.saturating_add(8).min((H - 40) as u32),
                _ => {}
            }
        }

        if let Some(mut canvas) = Canvas::new(&mut self.fb, W as u32, H as u32) {
            canvas.clear(rgba(18, 22, 30, 255));
            canvas.fill_rect(12, 12, (W - 24) as u32, 12, rgba(44, 54, 72, 255));
            canvas.fill_rect(self.x, self.y, 40, 40, self.accent);
            let _ = canvas.present();
        }
    }
}

export_app!(TemplateApp, TemplateApp::new());
