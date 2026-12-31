#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn input_poll(out_ptr: i32) -> i32;
    fn nav_request(ptr: i32, len: i32, mode: i32) -> i32;
}

const MAX_W: usize = 1024;
const MAX_H: usize = 768;
const WIDE_BREAKPOINT: i32 = 620;
const HEADER_H: i32 = 64;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

// Separado en BSS puro para mantener el binario Wasm pequeño en disco.
static FB: Cell<[u32; MAX_W * MAX_H]> = Cell(UnsafeCell::new([0; MAX_W * MAX_H]));

struct State {
    w: i32,
    h: i32,
    hover: i32,
    scroll_y: i32,
    max_scroll: i32,
    dirty: bool,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    w: 800,
    h: 540,
    hover: -1,
    scroll_y: 0,
    max_scroll: 0,
    dirty: true,
}));

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

const COL_BG: u32 = rgba(16, 20, 28, 255);
const COL_HEADER: u32 = rgba(22, 28, 40, 255);
const COL_BORDER: u32 = rgba(46, 58, 80, 255);
const COL_CARD: u32 = rgba(28, 36, 50, 255);
const COL_CARD_HOVER: u32 = rgba(42, 62, 92, 255);
const COL_CARD_WARN: u32 = rgba(68, 36, 36, 255);
const COL_CARD_WARN_HOVER: u32 = rgba(94, 48, 48, 255);
const COL_CARD_EXT: u32 = rgba(32, 54, 72, 255);
const COL_CARD_EXT_HOVER: u32 = rgba(46, 82, 108, 255);
const COL_WHITE: u32 = rgba(242, 246, 252, 255);
const COL_MUTED: u32 = rgba(154, 170, 194, 255);
const COL_ACCENT: u32 = rgba(114, 188, 255, 255);
const COL_TAG_SAME: u32 = rgba(46, 128, 84, 255);
const COL_TAG_CROSS: u32 = rgba(196, 132, 24, 255);
const COL_TAG_ATK: u32 = rgba(178, 56, 56, 255);

#[derive(Clone, Copy)]
enum CardKind {
    SameOrigin,
    CrossOrigin,
    Attack,
}

struct AppCard {
    title: &'static str,
    desc: &'static str,
    target: &'static str,
    tag: &'static str,
    kind: CardKind,
}

const CARDS: [AppCard; 16] = [
    AppCard {
        title: "Blog WasOS",
        desc: "Lectura responsive #![no_std] con scroll y enlaces",
        target: "/blog.wasm",
        tag: "MISMO ORIGEN",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Canvas (Dibujo)",
        desc: "Lienzo interactivo 160x100 con pinceles RGBA",
        target: "/canvas.wasm",
        tag: "MISMO ORIGEN",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Juego Paddle",
        desc: "Arcade clasico en Wasm controlado por teclado/raton",
        target: "/paddle.wasm",
        tag: "MISMO ORIGEN",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Mini Cursor ABI",
        desc: "Demo ligera (5.5 KiB) de eventos wasos_v0",
        target: "/cursor.wasm",
        tag: "MISMO ORIGEN",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Pago / Externo",
        desc: "Salto a 127.0.0.1:8080 (pide confirmacion host)",
        target: "http://127.0.0.1:8080/paddle.wasm",
        tag: "OTRO ORIGEN",
        kind: CardKind::CrossOrigin,
    },
    AppCard {
        title: "Prueba Ataque",
        desc: "Intenta abrir /evil.wasm (bloqueo atomico sandbox)",
        target: "/evil.wasm",
        tag: "TEST BLOQUEO",
        kind: CardKind::Attack,
    },
    AppCard {
        title: "Escena 3D (GPU)",
        desc: "Motor Vulkan wgpu con Z-buffer, shaders WGSL y camara",
        target: "/scene3d.wasm",
        tag: "GPU VULKAN",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Cyberrun",
        desc: "Carrera en 3D",
        target: "/cyberrun.wasm",
        tag: "GPU",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Audio PCM",
        desc: "Prueba de sonido por pestana",
        target: "/audio.wasm",
        tag: "AUDIO",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Progresiva",
        desc: "Requiere un recurso montado",
        target: "/progressive.wasm",
        tag: "STREAM",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Player Media",
        desc: "Abre MP4, WebM, M4A y MP3 locales",
        target: "/player.wasm",
        tag: "MEDIA",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Editor Texto",
        desc: "Abrir texto, copiar y guardar tema (M28)",
        target: "/texto.wasm",
        tag: "ARCHIVO",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Pac-Man 3D",
        desc: "Arcade 3D GPU con audio synth, combos y camaras",
        target: "/pacman3d.wasm",
        tag: "GPU 3D",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "SDK egui 3D",
        desc: "Panel UI traslucido + cubo 3D (SDK01)",
        target: "/egui_demo.wasm",
        tag: "SDK",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "Dev Server KV",
        desc: "Almacen KV HTTP efimero 127.0.0.1:7788 (M36)",
        target: "/devserver.wasm",
        tag: "DEV LOCAL",
        kind: CardKind::SameOrigin,
    },
    AppCard {
        title: "SQLite",
        desc: "Base de datos SQLite en WebAssembly (no_std)",
        target: "/sqlite.wasm",
        tag: "DATOS",
        kind: CardKind::SameOrigin,
    },
];

fn clamp(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn fill_rect(fb: &mut [u32], fb_w: i32, fb_h: i32, x: i32, y: i32, w: i32, h: i32, col: u32) {
    let x0 = clamp(x, 0, fb_w);
    let y0 = clamp(y, 0, fb_h);
    let x1 = clamp(x + w, 0, fb_w);
    let y1 = clamp(y + h, 0, fb_h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let stride = fb_w as usize;
    let start = y0 as usize * stride + x0 as usize;
    let width = (x1 - x0) as usize;
    // Construir una fila y repetirla con memory.copy sin tocar los márgenes.
    fb[start..start + width].fill(col);
    for y in y0 + 1..y1 {
        fb.copy_within(start..start + width, y as usize * stride + x0 as usize);
    }
}

fn glyph_for(ch: char) -> [u8; 8] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x00],
        '#' => [0x24, 0x7E, 0x24, 0x24, 0x7E, 0x24, 0x00, 0x00],
        '(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        ')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        '.' | '·' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        '/' => [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00, 0x00],
        ':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        '[' => [0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00],
        ']' => [0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '0' => [0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x3C, 0x00],
        '1' => [0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00],
        '2' => [0x3C, 0x66, 0x06, 0x1C, 0x30, 0x60, 0x7E, 0x00],
        '3' => [0x3C, 0x66, 0x06, 0x1C, 0x06, 0x66, 0x3C, 0x00],
        '4' => [0x0C, 0x1C, 0x3C, 0x6C, 0x7E, 0x0C, 0x0C, 0x00],
        '5' => [0x7E, 0x60, 0x7C, 0x06, 0x06, 0x66, 0x3C, 0x00],
        '6' => [0x3C, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x3C, 0x00],
        '7' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x30, 0x30, 0x00],
        '8' => [0x3C, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x3C, 0x00],
        '9' => [0x3C, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x3C, 0x00],
        'A' => [0x18, 0x3C, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x00],
        'B' => [0x7C, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x7C, 0x00],
        'C' => [0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00],
        'D' => [0x78, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00],
        'E' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x7E, 0x00],
        'G' => [0x3C, 0x66, 0x60, 0x6E, 0x66, 0x66, 0x3E, 0x00],
        'H' => [0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x00],
        'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'J' => [0x1E, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38, 0x00],
        'K' => [0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66, 0x00],
        'L' => [0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00],
        'M' => [0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63, 0x00],
        'N' => [0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x00],
        'O' => [0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'P' => [0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x00],
        'Q' => [0x3C, 0x66, 0x66, 0x66, 0x6A, 0x6C, 0x36, 0x00],
        'R' => [0x7C, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66, 0x00],
        'S' => [0x3C, 0x66, 0x60, 0x3C, 0x06, 0x66, 0x3C, 0x00],
        'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        'U' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'W' => [0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00],
        'a' => [0x00, 0x00, 0x3C, 0x06, 0x3E, 0x66, 0x3E, 0x00],
        'b' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x00],
        'c' => [0x00, 0x00, 0x3C, 0x60, 0x60, 0x60, 0x3C, 0x00],
        'd' => [0x06, 0x06, 0x3E, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'e' => [0x00, 0x00, 0x3C, 0x66, 0x7E, 0x60, 0x3C, 0x00],
        'f' => [0x1C, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x30, 0x00],
        'g' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'h' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'i' => [0x18, 0x00, 0x38, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'j' => [0x0C, 0x00, 0x1C, 0x0C, 0x0C, 0x6C, 0x38, 0x00],
        'k' => [0x60, 0x60, 0x66, 0x6C, 0x78, 0x6C, 0x66, 0x00],
        'l' => [0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'm' => [0x00, 0x00, 0x66, 0x7F, 0x6B, 0x63, 0x63, 0x00],
        'n' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'o' => [0x00, 0x00, 0x3C, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'p' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60],
        'q' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x06],
        'r' => [0x00, 0x00, 0x6E, 0x70, 0x60, 0x60, 0x60, 0x00],
        's' => [0x00, 0x00, 0x3E, 0x60, 0x3C, 0x06, 0x7C, 0x00],
        't' => [0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x1C, 0x00],
        'u' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'v' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'w' => [0x00, 0x00, 0x63, 0x63, 0x6B, 0x7F, 0x36, 0x00],
        'x' => [0x00, 0x00, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x00],
        'y' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'z' => [0x00, 0x00, 0x7E, 0x0C, 0x18, 0x30, 0x7E, 0x00],
        _ => [0x7E, 0x42, 0x42, 0x42, 0x42, 0x42, 0x7E, 0x00],
    }
}

fn draw_text(
    fb: &mut [u32],
    fb_w: i32,
    fb_h: i32,
    mut x: i32,
    y: i32,
    text: &str,
    scale: i32,
    col: u32,
    max_x: i32,
    clip_top: i32,
    clip_bot: i32,
) {
    let step = 8 * scale;
    for ch in text.chars() {
        if x + step > max_x {
            break;
        }
        let bits = glyph_for(ch);
        let mut row = 0i32;
        while row < 8 {
            let mask = bits[row as usize];
            if mask != 0 {
                let py = y + row * scale;
                if py + scale > clip_top && py < clip_bot {
                    let mut bit = 0i32;
                    while bit < 8 {
                        if (mask & (0x80 >> bit)) != 0 {
                            fill_rect(fb, fb_w, fb_h, x + bit * scale, py, scale, scale, col);
                        }
                        bit += 1;
                    }
                }
            }
            row += 1;
        }
        x += step;
    }
}

fn card_rect(st: &State, idx: usize) -> (i32, i32, i32, i32) {
    let cols = if st.w >= WIDE_BREAKPOINT { 2 } else { 1 };
    let pad = 24;
    let gap = 14;
    let card_w = if cols == 2 {
        (st.w - pad * 2 - gap) / 2
    } else {
        st.w - pad * 2
    };
    let card_h = 96;
    let col = (idx as i32) % cols;
    let row = (idx as i32) / cols;
    let x = pad + col * (card_w + gap);
    let y = HEADER_H + 22 + row * (card_h + gap) - st.scroll_y;
    (x, y, card_w, card_h)
}

fn hit_card(st: &State, px: i32, py: i32) -> i32 {
    if py < HEADER_H {
        return -1;
    }
    let mut idx = 0usize;
    while idx < CARDS.len() {
        let (x, y, w, h) = card_rect(st, idx);
        if px >= x && px < x + w && py >= y && py < y + h {
            return idx as i32;
        }
        idx += 1;
    }
    -1
}

fn draw_ui(st: &mut State, fb: &mut [u32]) {
    let cols = if st.w >= WIDE_BREAKPOINT { 2 } else { 1 };
    let rows = ((CARDS.len() as i32) + cols - 1) / cols;
    let content_h = 22 + rows * (96 + 14) + 24;
    let pane_h = (st.h - HEADER_H).max(1);
    st.max_scroll = (content_h - pane_h).max(0);
    st.scroll_y = clamp(st.scroll_y, 0, st.max_scroll);

    fill_rect(fb, st.w, st.h, 0, 0, st.w, st.h, COL_BG);

    let mut idx = 0usize;
    while idx < CARDS.len() {
        let card = &CARDS[idx];
        let (cx, cy, cw, ch) = card_rect(st, idx);
        let hovered = st.hover == idx as i32;
        if cy + ch > HEADER_H && cy < st.h {
            let bg = match (card.kind, hovered) {
                (CardKind::SameOrigin, true) => COL_CARD_HOVER,
                (CardKind::SameOrigin, false) => COL_CARD,
                (CardKind::CrossOrigin, true) => COL_CARD_EXT_HOVER,
                (CardKind::CrossOrigin, false) => COL_CARD_EXT,
                (CardKind::Attack, true) => COL_CARD_WARN_HOVER,
                (CardKind::Attack, false) => COL_CARD_WARN,
            };
            let tag_col = match card.kind {
                CardKind::SameOrigin => COL_TAG_SAME,
                CardKind::CrossOrigin => COL_TAG_CROSS,
                CardKind::Attack => COL_TAG_ATK,
            };
            fill_rect(fb, st.w, st.h, cx, cy, cw, ch, bg);
            fill_rect(fb, st.w, st.h, cx, cy, 4, ch, tag_col);

            let badge_w = (card.tag.len() as i32) * 8 + 12;
            fill_rect(
                fb,
                st.w,
                st.h,
                cx + cw - badge_w - 10,
                cy + 10,
                badge_w,
                16,
                tag_col,
            );
            draw_text(
                fb,
                st.w,
                st.h,
                cx + cw - badge_w - 4,
                cy + 14,
                card.tag,
                1,
                COL_WHITE,
                cx + cw - 8,
                HEADER_H,
                st.h,
            );

            draw_text(
                fb,
                st.w,
                st.h,
                cx + 14,
                cy + 14,
                card.title,
                2,
                COL_WHITE,
                cx + cw - badge_w - 16,
                HEADER_H,
                st.h,
            );
            draw_text(
                fb,
                st.w,
                st.h,
                cx + 14,
                cy + 44,
                card.desc,
                1,
                COL_MUTED,
                cx + cw - 12,
                HEADER_H,
                st.h,
            );
            draw_text(
                fb,
                st.w,
                st.h,
                cx + 14,
                cy + 68,
                card.target,
                1,
                COL_ACCENT,
                cx + cw - 12,
                HEADER_H,
                st.h,
            );
        }
        idx += 1;
    }

    // Cabecera fija arriba del contenido.
    fill_rect(fb, st.w, st.h, 0, 0, st.w, HEADER_H, COL_HEADER);
    fill_rect(fb, st.w, st.h, 0, HEADER_H - 1, st.w, 1, COL_BORDER);
    draw_text(
        fb,
        st.w,
        st.h,
        24,
        14,
        "DIRECTORIO WASOS",
        2,
        COL_WHITE,
        st.w - 20,
        0,
        HEADER_H,
    );
    draw_text(
        fb,
        st.w,
        st.h,
        24,
        38,
        "Hipervinculos wasos_v0 · Clic para abrir .wasm",
        1,
        COL_ACCENT,
        st.w - 20,
        0,
        HEADER_H,
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    // SAFETY: Módulo Wasm de un solo hilo.
    unsafe {
        let st = &mut *STATE.0.get();
        st.w = clamp(width, 320, MAX_W as i32);
        st.h = clamp(height, 200, MAX_H as i32);
        st.hover = -1;
        st.scroll_y = 0;
        st.max_scroll = 0;
        st.dirty = true;
    }
}

// Después de cada frame solo necesitamos nueva entrada o un cambio de ventana.
#[unsafe(no_mangle)]
pub extern "C" fn wasos_on_demand() {}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut ev = [0u32; 4];
    // SAFETY: Módulo Wasm de un solo hilo.
    unsafe {
        let st = &mut *STATE.0.get();
        let fb = &mut *FB.0.get();

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1] as i32;
            let b = ev[2] as i32;
            match kind {
                1 => match a {
                    3 => {
                        let next = clamp(st.scroll_y - 36, 0, st.max_scroll);
                        if next != st.scroll_y {
                            st.scroll_y = next;
                            st.dirty = true;
                        }
                    }
                    4 => {
                        let next = clamp(st.scroll_y + 36, 0, st.max_scroll);
                        if next != st.scroll_y {
                            st.scroll_y = next;
                            st.dirty = true;
                        }
                    }
                    _ => {}
                },
                3 => {
                    let h_idx = hit_card(st, a, b);
                    if h_idx != st.hover {
                        st.hover = h_idx;
                        st.dirty = true;
                    }
                }
                4 => {
                    let clicked = hit_card(st, a, b);
                    if clicked >= 0 {
                        let target = CARDS[clicked as usize].target;
                        let _ = nav_request(target.as_ptr() as i32, target.len() as i32, 0);
                    }
                }
                7 => {
                    let next = clamp(st.scroll_y - a * 28, 0, st.max_scroll);
                    if next != st.scroll_y {
                        st.scroll_y = next;
                        st.dirty = true;
                    }
                }
                8 => {
                    let nw = clamp(a, 320, MAX_W as i32);
                    let nh = clamp(b, 200, MAX_H as i32);
                    if nw != st.w || nh != st.h {
                        st.w = nw;
                        st.h = nh;
                        st.dirty = true;
                    }
                }
                _ => {}
            }
        }

        if st.dirty {
            draw_ui(st, fb);
            surface_present(fb.as_ptr() as i32, st.w, st.h);
            st.dirty = false;
        }
    }
}
