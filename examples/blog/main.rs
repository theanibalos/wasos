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
const SIDEBAR_W: i32 = 210;
const MOBILE_TOP_H: i32 = 56;
const WIDE_BREAKPOINT: i32 = 620;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

// Separado en BSS puro para que blog_v0.wasm pese solo decenas de KiB en disco.
static FB: Cell<[u32; MAX_W * MAX_H]> = Cell(UnsafeCell::new([0; MAX_W * MAX_H]));

struct State {
    w: i32,
    h: i32,
    article: usize,
    hover_article: i32,
    scroll_y: i32,
    max_scroll: i32,
    dirty: bool,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    w: 800,
    h: 520,
    article: 0,
    hover_article: -1,
    scroll_y: 0,
    max_scroll: 0,
    dirty: true,
}));

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

const COL_SIDEBAR: u32 = rgba(22, 27, 38, 255);
const COL_SIDEBAR_BORDER: u32 = rgba(42, 52, 72, 255);
const COL_CARD_ACTIVE: u32 = rgba(38, 82, 138, 255);
const COL_CARD_HOVER: u32 = rgba(34, 43, 60, 255);
const COL_CARD_IDLE: u32 = rgba(28, 35, 48, 255);
const COL_PAPER: u32 = rgba(247, 248, 250, 255);
const COL_PAPER_CARD: u32 = rgba(235, 239, 246, 255);
const COL_CODE_BG: u32 = rgba(26, 32, 44, 255);
const COL_CODE_FG: u32 = rgba(132, 232, 168, 255);
const COL_INK: u32 = rgba(26, 32, 44, 255);
const COL_MUTED: u32 = rgba(96, 110, 130, 255);
const COL_ACCENT: u32 = rgba(38, 98, 178, 255);
const COL_WHITE: u32 = rgba(242, 246, 252, 255);
const COL_BADGE_FG: u32 = rgba(162, 206, 255, 255);
const COL_TRACK: u32 = rgba(224, 229, 238, 255);
const COL_THUMB: u32 = rgba(140, 154, 176, 255);

struct Article {
    short_title: &'static str,
    title: &'static str,
    meta: &'static str,
    paragraphs: &'static [&'static str],
    code: &'static [&'static str],
    closing: &'static str,
}

const ARTICLES: [Article; 3] = [
    Article {
        short_title: "1. Microkernel y ABI",
        title: "Como funciona WasOS por dentro",
        meta: "Arquitectura · Microkernel + Proveedores · M01-M16",
        paragraphs: &[
            "WasOS separa un nucleo minimo e intercambiable de todos los servicios de plataforma. Cada modulo externo (red TLS, superficies graficas, entrada, cache por contenido y ejecucion Wasm) entra unicamente por composicion opcional en wiring.rs.",
            "Cuando abres esta pagina, tu binario .wasm corre dentro de una sandbox Wasmtime sin acceso a archivos locales, sin red directa y con presupuesto estricto de memoria lineal y combustible por frame.",
            "Toda la comunicacion grafica ocurre mediante nuestro ABI wasos_v0 de solo 4 funciones importadas y eventos binarios de 16 bytes little-endian: teclado, puntero, texto, rueda del raton y cambio de resolucion.",
        ],
        code: &[
            "#[link(wasm_import_module = \"wasos_v0\")]",
            "unsafe extern \"C\" {",
            "  fn surface_present(ptr: i32, w: i32, h: i32) -> i32;",
            "  fn input_poll(out_ptr: i32) -> i32;",
            "}",
        ],
        closing: "Redimensiona la ventana ahora: el navegador envia AbiEventKind::Resize, la app recalcula saltos de linea en vivo y pasa de barra lateral a cabecera movil bajo 620 px.",
    },
    Article {
        short_title: "2. HTTPS y Cache SHA",
        title: "Carga segura por HTTPS y Cache SHA-256",
        meta: "Seguridad · rustls TLS 1.3 + ContentHash · M09-M11",
        paragraphs: &[
            "Ningun modulo .wasm se ejecuta sin pasar antes por validacion X.509 real sobre rustls, comprobacion exacta de Content-Length y bloqueo SSRF de direcciones privadas mediante is_public_ip.",
            "Cada descarga validada recibe su huella SHA-256 pura (FIPS 180-4) y se almacena atomicamente por etapas en wasos-cache. Al pulsar Atras o Adelante, el host sirve el binario verificado sin repetir la descarga TLS.",
            "Puedes lanzar tu propio servidor local con 'wasos-app --serve www --port 8443', editar o recompilar un archivo .wasm en ./www y pulsar R en la ventana para recargar en vivo desde disco.",
        ],
        code: &[
            "$ ./target/debug/wasos-app --serve www --port 8443",
            "$ ./target/debug/wasos-app --desktop https://wasos.local:8443/blog.wasm",
        ],
        closing: "Si una URL apunta a HTTP plano, a un certificado sin confianza o a un .wasm con imports prohibidos, el host cancela de forma atomica conservando viva la pestana actual.",
    },
    Article {
        short_title: "3. Sin DOM ni HTML",
        title: "Renderizado directo a GPU sin DOM ni CSS",
        meta: "Graficos · Textura Streaming SDL3 + Rust #![no_std]",
        paragraphs: &[
            "A diferencia de un navegador tradicional con millones de lineas en HTML, CSS y DOM, esta app dibuja sus propios pixeles en memoria lineal Wasm (~22 KiB en disco gracias al framebuffer en BSS) y SDL3 los sube a GPU con VSync.",
            "Cada evento de rueda del raton o tecla arriba/abajo desplaza el scroll suavemente con un coste determinista acotado por combustible. El cromo superior y la barra URL siguen bajo control exclusivo del host.",
            "Pulsa H en la ventana para probar el dialogo modal del host: ni el teclado ni la rueda se filtraran hacia la aplicacion mientras el host tenga el foco.",
        ],
        code: &[
            "Controles en esta vista:",
            "  Rueda / Arriba / Abajo : Scroll vertical",
            "  Izq / Der / Clic       : Cambiar de articulo",
            "  1 / 2 / 3              : Cambiar de pestana",
            "  L                      : Editar URL con flechas",
        ],
        closing: "Fin del articulo. Prueba cambiar entre [1] Blog, [2] Canvas y [3] Paddle arriba en la barra de pestanas o escribir https://wasos.local/evil.wasm en la barra de direcciones.",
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
    let mut py = y0;
    while py < y1 {
        let row = (py as usize) * (fb_w as usize);
        let mut px = x0;
        while px < x1 {
            // SAFETY: `px < fb_w <= MAX_W` y `py < fb_h <= MAX_H`.
            unsafe {
                *fb.get_unchecked_mut(row + (px as usize)) = col;
            }
            px += 1;
        }
        py += 1;
    }
}

fn glyph_for(ch: char) -> [u8; 8] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' | '¡' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x00],
        '"' => [0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x24, 0x7E, 0x24, 0x24, 0x7E, 0x24, 0x00, 0x00],
        '$' => [0x18, 0x3E, 0x60, 0x3C, 0x06, 0x7C, 0x18, 0x00],
        '(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        ')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        '+' => [0x00, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x00, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        '.' | '·' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        '/' => [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00, 0x00],
        ':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        ';' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x30, 0x00],
        '<' => [0x0C, 0x18, 0x30, 0x60, 0x30, 0x18, 0x0C, 0x00],
        '=' => [0x00, 0x00, 0x7E, 0x00, 0x7E, 0x00, 0x00, 0x00],
        '>' => [0x30, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x30, 0x00],
        '?' | '¿' => [0x3C, 0x66, 0x06, 0x0C, 0x18, 0x00, 0x18, 0x00],
        '[' => [0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00],
        '\\' => [0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x00, 0x00],
        ']' => [0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '\'' => [0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00],
        '~' => [0x00, 0x32, 0x4C, 0x00, 0x00, 0x00, 0x00, 0x00],
        '{' => [0x0E, 0x18, 0x18, 0x70, 0x18, 0x18, 0x0E, 0x00],
        '}' => [0x70, 0x18, 0x18, 0x0E, 0x18, 0x18, 0x70, 0x00],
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
        'A' | 'Á' => [0x18, 0x3C, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x00],
        'B' => [0x7C, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x7C, 0x00],
        'C' => [0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00],
        'D' => [0x78, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00],
        'E' | 'É' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x7E, 0x00],
        'F' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x60, 0x00],
        'G' => [0x3C, 0x66, 0x60, 0x6E, 0x66, 0x66, 0x3E, 0x00],
        'H' => [0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x00],
        'I' | 'Í' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'J' => [0x1E, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38, 0x00],
        'K' => [0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66, 0x00],
        'L' => [0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00],
        'M' => [0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63, 0x00],
        'N' | 'Ñ' => [0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x00],
        'O' | 'Ó' => [0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'P' => [0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x00],
        'Q' => [0x3C, 0x66, 0x66, 0x66, 0x6A, 0x6C, 0x36, 0x00],
        'R' => [0x7C, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66, 0x00],
        'S' => [0x3C, 0x66, 0x60, 0x3C, 0x06, 0x66, 0x3C, 0x00],
        'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        'U' | 'Ú' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'V' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'W' => [0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00],
        'X' => [0x66, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66, 0x00],
        'Y' => [0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x18, 0x00],
        'Z' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x7E, 0x00],
        'a' | 'á' => [0x00, 0x00, 0x3C, 0x06, 0x3E, 0x66, 0x3E, 0x00],
        'b' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x00],
        'c' => [0x00, 0x00, 0x3C, 0x60, 0x60, 0x60, 0x3C, 0x00],
        'd' => [0x06, 0x06, 0x3E, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'e' | 'é' => [0x00, 0x00, 0x3C, 0x66, 0x7E, 0x60, 0x3C, 0x00],
        'f' => [0x1C, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x30, 0x00],
        'g' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'h' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'i' | 'í' => [0x18, 0x00, 0x38, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'j' => [0x0C, 0x00, 0x1C, 0x0C, 0x0C, 0x6C, 0x38, 0x00],
        'k' => [0x60, 0x60, 0x66, 0x6C, 0x78, 0x6C, 0x66, 0x00],
        'l' => [0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'm' => [0x00, 0x00, 0x66, 0x7F, 0x6B, 0x63, 0x63, 0x00],
        'n' | 'ñ' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'o' | 'ó' => [0x00, 0x00, 0x3C, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'p' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60],
        'q' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x06],
        'r' => [0x00, 0x00, 0x6E, 0x70, 0x60, 0x60, 0x60, 0x00],
        's' => [0x00, 0x00, 0x3E, 0x60, 0x3C, 0x06, 0x7C, 0x00],
        't' => [0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x1C, 0x00],
        'u' | 'ú' | 'ü' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'v' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'w' => [0x00, 0x00, 0x63, 0x63, 0x6B, 0x7F, 0x36, 0x00],
        'x' => [0x00, 0x00, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x00],
        'y' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'z' => [0x00, 0x00, 0x7E, 0x0C, 0x18, 0x30, 0x7E, 0x00],
        _ => [0x7E, 0x42, 0x42, 0x42, 0x42, 0x42, 0x7E, 0x00],
    }
}

fn draw_char(
    fb: &mut [u32],
    fb_w: i32,
    fb_h: i32,
    x: i32,
    y: i32,
    ch: char,
    scale: i32,
    col: u32,
    clip_top: i32,
    clip_bot: i32,
) {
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
                        let px = x + bit * scale;
                        fill_rect(fb, fb_w, fb_h, px, py, scale, scale, col);
                    }
                    bit += 1;
                }
            }
        }
        row += 1;
    }
}

fn draw_text_line(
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
        if x + step > 0 {
            draw_char(fb, fb_w, fb_h, x, y, ch, scale, col, clip_top, clip_bot);
        }
        x += step;
    }
}

fn draw_wrapped(
    fb: &mut [u32],
    fb_w: i32,
    fb_h: i32,
    x: i32,
    mut y: i32,
    max_chars: usize,
    text: &str,
    scale: i32,
    line_h: i32,
    col: u32,
    clip_top: i32,
    clip_bot: i32,
    measure_only: bool,
) -> i32 {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let limit = if max_chars < 12 { 12 } else { max_chars };
    while i < len {
        while i < len && bytes[i] == b' ' {
            i += 1;
        }
        if i >= len {
            break;
        }
        let mut line_end = i;
        let mut char_count = 0usize;
        let mut last_space = None;
        let mut cur = i;
        while cur < len {
            let b = bytes[cur];
            // Solo contar inicios de caracter UTF-8 (no continuaciones 10xxxxxx).
            if (b & 0xC0) != 0x80 {
                if char_count >= limit {
                    break;
                }
                char_count += 1;
            }
            if b == b' ' {
                last_space = Some(cur);
            }
            cur += 1;
            line_end = cur;
        }
        // Asegurar fin en limite UTF-8 valido.
        while line_end < len && (bytes[line_end] & 0xC0) == 0x80 {
            line_end += 1;
        }
        if line_end < len
            && let Some(sp) = last_space
            && sp > i
        {
            line_end = sp;
        }
        if !measure_only
            && y + line_h > clip_top
            && y < clip_bot
            && let Ok(slice) = core::str::from_utf8(&bytes[i..line_end])
        {
            draw_text_line(
                fb,
                fb_w,
                fb_h,
                x,
                y,
                slice,
                scale,
                col,
                fb_w - 16,
                clip_top,
                clip_bot,
            );
        }
        y += line_h;
        i = line_end;
    }
    y
}

fn layout_and_draw(st: &mut State, fb: &mut [u32]) {
    let w = st.w;
    let h = st.h;
    let wide = w >= WIDE_BREAKPOINT;
    let art = &ARTICLES[st.article];

    let pane_x = if wide { SIDEBAR_W } else { 0 };
    let pane_y = if wide { 0 } else { MOBILE_TOP_H };
    let pane_w = w - pane_x;
    let pane_h = h - pane_y;
    let pad_x = if wide { 28 } else { 16 };
    let text_x = pane_x + pad_x;
    let text_w = (pane_w - pad_x * 2 - 14).max(96);
    let body_chars = (text_w / 8) as usize;
    let title_chars = (text_w / 16) as usize;

    // Pase 1: medir altura total del articulo para acotar scroll_y.
    let mut cy = 22i32;
    cy = draw_wrapped(
        fb,
        w,
        h,
        text_x,
        cy,
        title_chars,
        art.title,
        2,
        20,
        COL_INK,
        0,
        0,
        true,
    );
    cy += 24; // meta + separador
    for p in art.paragraphs {
        cy = draw_wrapped(fb, w, h, text_x, cy, body_chars, p, 1, 13, COL_INK, 0, 0, true);
        cy += 10;
    }
    cy += 8 + (art.code.len() as i32) * 14 + 24;
    cy = draw_wrapped(
        fb,
        w,
        h,
        text_x,
        cy,
        body_chars,
        art.closing,
        1,
        13,
        COL_INK,
        0,
        0,
        true,
    );
    cy += 40;

    st.max_scroll = (cy - pane_h).max(0);
    st.scroll_y = clamp(st.scroll_y, 0, st.max_scroll);

    // Pintar fondo del panel de lectura.
    fill_rect(fb, w, h, pane_x, pane_y, pane_w, pane_h, COL_PAPER);

    // Pase 2: dibujar contenido del articulo con recorte en pane_y..h.
    let clip_top = pane_y;
    let clip_bot = h;
    let mut y = pane_y + 22 - st.scroll_y;

    y = draw_wrapped(
        fb,
        w,
        h,
        text_x,
        y,
        title_chars,
        art.title,
        2,
        20,
        COL_INK,
        clip_top,
        clip_bot,
        false,
    );
    y += 4;
    if y + 12 > clip_top && y < clip_bot {
        draw_text_line(
            fb,
            w,
            h,
            text_x,
            y,
            art.meta,
            1,
            COL_ACCENT,
            w - 16,
            clip_top,
            clip_bot,
        );
    }
    y += 14;
    if y + 2 > clip_top && y < clip_bot {
        fill_rect(fb, w, h, text_x, y, text_w, 2, COL_TRACK);
    }
    y += 12;

    for p in art.paragraphs {
        y = draw_wrapped(
            fb,
            w,
            h,
            text_x,
            y,
            body_chars,
            p,
            1,
            13,
            COL_INK,
            clip_top,
            clip_bot,
            false,
        );
        y += 10;
    }

    let code_h = (art.code.len() as i32) * 14 + 16;
    let code_top = clamp(y, clip_top, clip_bot);
    let code_bot = clamp(y + code_h, clip_top, clip_bot);
    if code_bot > code_top {
        fill_rect(
            fb,
            w,
            h,
            text_x,
            code_top,
            text_w,
            code_bot - code_top,
            COL_CODE_BG,
        );
    }
    let mut code_y = y + 8;
    for line in art.code {
        draw_text_line(
            fb,
            w,
            h,
            text_x + 10,
            code_y,
            line,
            1,
            COL_CODE_FG,
            text_x + text_w - 6,
            clip_top,
            clip_bot,
        );
        code_y += 14;
    }
    y += code_h + 14;

    let close_top = clamp(y, clip_top, clip_bot);
    let close_bot = clamp(y + 44, clip_top, clip_bot);
    if close_bot > close_top {
        fill_rect(
            fb,
            w,
            h,
            text_x,
            close_top,
            text_w,
            close_bot - close_top,
            COL_PAPER_CARD,
        );
    }
    let _ = draw_wrapped(
        fb,
        w,
        h,
        text_x + 8,
        y + 8,
        body_chars.saturating_sub(2),
        art.closing,
        1,
        13,
        COL_MUTED,
        clip_top,
        clip_bot,
        false,
    );

    // Barra de scroll vertical en el borde derecho.
    if st.max_scroll > 0 && pane_h > 32 {
        let track_x = w - 8;
        fill_rect(fb, w, h, track_x, pane_y + 4, 4, pane_h - 8, COL_TRACK);
        let total_content = (pane_h + st.max_scroll).max(1);
        let thumb_h = (((pane_h - 8) * pane_h) / total_content).max(20);
        let usable = (pane_h - 8 - thumb_h).max(1);
        let thumb_y = pane_y + 4 + (usable * st.scroll_y) / st.max_scroll;
        fill_rect(fb, w, h, track_x, thumb_y, 4, thumb_h, COL_THUMB);
    }

    // Navegacion responsive (barra lateral en escritorio >= 620 px, cabecera movil < 620 px).
    if wide {
        fill_rect(fb, w, h, 0, 0, SIDEBAR_W, h, COL_SIDEBAR);
        fill_rect(fb, w, h, SIDEBAR_W - 1, 0, 1, h, COL_SIDEBAR_BORDER);
        draw_text_line(fb, w, h, 16, 18, "WASOS BLOG", 2, COL_WHITE, SIDEBAR_W - 12, 0, h);
        draw_text_line(
            fb,
            w,
            h,
            16,
            38,
            "Escritorio 2 columnas",
            1,
            COL_BADGE_FG,
            SIDEBAR_W - 12,
            0,
            h,
        );

        let mut idx = 0usize;
        while idx < ARTICLES.len() {
            let card_y = 66 + (idx as i32) * 52;
            let bg = if idx == st.article {
                COL_CARD_ACTIVE
            } else if idx as i32 == st.hover_article {
                COL_CARD_HOVER
            } else {
                COL_CARD_IDLE
            };
            fill_rect(fb, w, h, 12, card_y, SIDEBAR_W - 24, 42, bg);
            draw_text_line(
                fb,
                w,
                h,
                20,
                card_y + 10,
                ARTICLES[idx].short_title,
                1,
                COL_WHITE,
                SIDEBAR_W - 18,
                0,
                h,
            );
            draw_text_line(
                fb,
                w,
                h,
                20,
                card_y + 24,
                if idx == st.article {
                    "Leyendo ahora"
                } else {
                    "Clic para abrir"
                },
                1,
                COL_BADGE_FG,
                SIDEBAR_W - 18,
                0,
                h,
            );
            idx += 1;
        }
        // Boton hipervinculo de regreso al directorio.
        fill_rect(fb, w, h, 12, 226, SIDEBAR_W - 24, 28, COL_ACCENT);
        draw_text_line(
            fb,
            w,
            h,
            22,
            236,
            "<- Directorio (/index)",
            1,
            COL_WHITE,
            SIDEBAR_W - 16,
            0,
            h,
        );
        draw_text_line(
            fb,
            w,
            h,
            16,
            h - 32,
            "Rueda/Flechas: scroll",
            1,
            COL_MUTED,
            SIDEBAR_W - 10,
            0,
            h,
        );
        draw_text_line(
            fb,
            w,
            h,
            16,
            h - 20,
            "wasos_v0 TLS #![no_std]",
            1,
            COL_MUTED,
            SIDEBAR_W - 10,
            0,
            h,
        );
    } else {
        fill_rect(fb, w, h, 0, 0, w, MOBILE_TOP_H, COL_SIDEBAR);
        fill_rect(fb, w, h, 0, MOBILE_TOP_H - 1, w, 1, COL_SIDEBAR_BORDER);
        draw_text_line(
            fb,
            w,
            h,
            12,
            8,
            "WASOS BLOG · Vista Movil",
            1,
            COL_BADGE_FG,
            w - 110,
            0,
            MOBILE_TOP_H,
        );
        fill_rect(fb, w, h, w - 98, 4, 88, 16, COL_ACCENT);
        draw_text_line(
            fb,
            w,
            h,
            w - 92,
            8,
            "<- Index",
            1,
            COL_WHITE,
            w - 12,
            0,
            MOBILE_TOP_H,
        );
        let tab_w = ((w - 24) / 3).max(40);
        let mut idx = 0usize;
        while idx < ARTICLES.len() {
            let tx = 10 + (idx as i32) * (tab_w + 2);
            let bg = if idx == st.article {
                COL_CARD_ACTIVE
            } else {
                COL_CARD_IDLE
            };
            fill_rect(fb, w, h, tx, 24, tab_w - 4, 24, bg);
            draw_text_line(
                fb,
                w,
                h,
                tx + 6,
                32,
                ARTICLES[idx].short_title,
                1,
                COL_WHITE,
                tx + tab_w - 8,
                0,
                MOBILE_TOP_H,
            );
            idx += 1;
        }
    }
}

fn hit_back_link(st: &State, x: i32, y: i32) -> bool {
    if st.w >= WIDE_BREAKPOINT {
        x >= 12 && x < SIDEBAR_W - 12 && y >= 226 && y < 254
    } else {
        x >= st.w - 98 && x < st.w - 10 && y >= 4 && y < 20
    }
}

fn hit_article(st: &State, x: i32, y: i32) -> i32 {
    if st.w >= WIDE_BREAKPOINT {
        if x < 12 || x >= SIDEBAR_W - 12 {
            return -1;
        }
        let mut idx = 0i32;
        while idx < 3 {
            let card_y = 66 + idx * 52;
            if y >= card_y && y < card_y + 42 {
                return idx;
            }
            idx += 1;
        }
        -1
    } else {
        if y < 24 || y >= 48 || x < 10 {
            return -1;
        }
        let tab_w = ((st.w - 24) / 3).max(40);
        let idx = (x - 10) / (tab_w + 2);
        if (0..3).contains(&idx) { idx } else { -1 }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    // SAFETY: Módulo Wasm de un solo hilo.
    unsafe {
        let st = &mut *STATE.0.get();
        st.w = clamp(width, 320, MAX_W as i32);
        st.h = clamp(height, 200, MAX_H as i32);
        st.article = 0;
        st.hover_article = -1;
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
    // SAFETY: Módulo Wasm de un solo hilo con buffer `ev` válido de 16 bytes.
    unsafe {
        let st = &mut *STATE.0.get();
        let fb = &mut *FB.0.get();

        while input_poll(ev.as_mut_ptr() as i32) == 1 {
            let kind = ev[0];
            let a = ev[1] as i32;
            let b = ev[2] as i32;
            match kind {
                // KeyDown
                1 => match a {
                    1 => {
                        st.article = if st.article == 0 { 2 } else { st.article - 1 };
                        st.scroll_y = 0;
                        st.dirty = true;
                    }
                    2 => {
                        st.article = (st.article + 1) % ARTICLES.len();
                        st.scroll_y = 0;
                        st.dirty = true;
                    }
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
                // MouseMove
                3 => {
                    let h_idx = hit_article(st, a, b);
                    if h_idx != st.hover_article {
                        st.hover_article = h_idx;
                        st.dirty = true;
                    }
                }
                // MouseDown
                4 => {
                    if hit_back_link(st, a, b) {
                        let target = b"/index.wasm";
                        let _ = nav_request(target.as_ptr() as i32, target.len() as i32, 0);
                    } else {
                        let clicked = hit_article(st, a, b);
                        if clicked >= 0 && (clicked as usize) != st.article {
                            st.article = clicked as usize;
                            st.scroll_y = 0;
                            st.dirty = true;
                        }
                    }
                }
                // Wheel
                7 => {
                    let next = clamp(st.scroll_y - a * 28, 0, st.max_scroll);
                    if next != st.scroll_y {
                        st.scroll_y = next;
                        st.dirty = true;
                    }
                }
                // Resize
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
            layout_and_draw(st, fb);
            surface_present(fb.as_ptr() as i32, st.w, st.h);
            st.dirty = false;
        }
    }
}
