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
    fn log(ptr: i32, len: i32) -> i32;
    fn fs_pick_open(rights: i32) -> i64;
    fn fs_pick_poll() -> i64;
    fn fs_read(handle: i64, offset: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn fs_write(handle: i64, ptr: i32, len: i32) -> i32;
    fn fs_close(handle: i64) -> i32;
    fn clipboard_read(out_ptr: i32, out_cap: i32) -> i32;
    fn clipboard_write(ptr: i32, len: i32) -> i32;
    fn storage_get(key_ptr: i32, key_len: i32, out_ptr: i32, out_cap: i32) -> i32;
    fn storage_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
}

const MAX_W: usize = 1024;
const MAX_H: usize = 768;
const DOC_CAP: usize = 16384;
const INPUT_EV_BYTES: usize = 16;

const EV_KEY_DOWN: i32 = 1;
const EV_MOUSE_DOWN: i32 = 4;
const EV_TEXT: i32 = 6;
const EV_WHEEL: i32 = 7;
const EV_RESIZE: i32 = 8;

// Códigos de teclas usadas por atajos y edición.
const KEY_BACKSPACE: u32 = 8;
const KEY_ENTER: u32 = 13;
const KEY_C: u32 = b'c' as u32;
const KEY_E: u32 = b'e' as u32;
const KEY_O: u32 = b'o' as u32;
const KEY_S: u32 = b's' as u32;
const KEY_T: u32 = b't' as u32;
const KEY_V: u32 = b'v' as u32;

const FS_RIGHT_READ: i32 = 0;
const FS_RIGHT_WRITE: i32 = 1;
const FS_ABI_PENDING: i64 = 0;

const THEME_KEY: &[u8] = b"theme";
const THEME_DARK: &[u8] = b"dark";
const THEME_LIGHT: &[u8] = b"light";
const EDIT_SUFFIX: &[u8] = b" [edit]";

const BAR_H: usize = 40;
const STATUS_H: usize = 24;
const PAD_X: usize = 16;
const PAD_Y: usize = 14;
const CHAR_W: usize = 8;
const LINE_H: usize = 14;

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

static FB: Cell<[u32; MAX_W * MAX_H]> = Cell(UnsafeCell::new([0; MAX_W * MAX_H]));
static DOC: Cell<[u8; DOC_CAP]> = Cell(UnsafeCell::new([0; DOC_CAP]));
static TMP: Cell<[u8; 256]> = Cell(UnsafeCell::new([0; 256]));
static EV_BUF: Cell<[u8; INPUT_EV_BYTES]> = Cell(UnsafeCell::new([0; INPUT_EV_BYTES]));

struct State {
    w: usize,
    h: usize,
    doc_len: usize,
    scroll_lines: usize,
    fs_handle: i64,
    pick_pending: bool,
    pick_for_save: bool,
    light_theme: bool,
    pref_loaded: bool,
    typing_mode: bool,
    status: u8, // 0=ready, 1=opened, 2=copied, 3=edited, 4=write_denied, 5=write_ok, 6=theme_saved
    dirty: bool,
}

static STATE: Cell<State> = Cell(UnsafeCell::new(State {
    w: 640,
    h: 400,
    doc_len: 0,
    scroll_lines: 0,
    fs_handle: 0,
    pick_pending: false,
    pick_for_save: false,
    light_theme: false,
    pref_loaded: false,
    typing_mode: false,
    status: 0,
    dirty: true,
}));

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

fn log_str(s: &[u8]) {
    unsafe {
        let _ = log(s.as_ptr() as i32, s.len() as i32);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    Copy,
    Paste,
    Save,
    SaveAs,
    Theme,
}

const BUTTONS: [(&str, Action, usize); 6] = [
    ("ABRIR", Action::Open, 60),
    ("COPIAR", Action::Copy, 66),
    ("PEGAR", Action::Paste, 58),
    ("GUARDAR", Action::Save, 74),
    ("G.COMO", Action::SaveAs, 66),
    ("TEMA", Action::Theme, 52),
];

fn hit_button(x: usize, y: usize) -> Option<Action> {
    if !(6..34).contains(&y) {
        return None;
    }
    let mut bx = 12usize;
    let mut i = 0usize;
    while i < BUTTONS.len() {
        let (_, action, bw) = BUTTONS[i];
        if x >= bx && x < bx + bw {
            return Some(action);
        }
        bx += bw + 8;
        i += 1;
    }
    None
}

fn load_pref(st: &mut State) {
    if st.pref_loaded {
        return;
    }
    st.pref_loaded = true;
    let tmp = unsafe { &mut *TMP.0.get() };
    let n = unsafe {
        storage_get(
            THEME_KEY.as_ptr() as i32,
            THEME_KEY.len() as i32,
            tmp.as_mut_ptr() as i32,
            tmp.len() as i32,
        )
    };
    if n == THEME_LIGHT.len() as i32 && &tmp[..THEME_LIGHT.len()] == THEME_LIGHT {
        st.light_theme = true;
        log_str(b"pref:light");
    } else if n == THEME_DARK.len() as i32 && &tmp[..THEME_DARK.len()] == THEME_DARK {
        st.light_theme = false;
        log_str(b"pref:dark");
    } else {
        st.light_theme = false;
        log_str(b"pref:default");
    }
    st.dirty = true;
}

fn read_from_handle(st: &mut State, handle: i64) {
    if st.fs_handle > 0 && st.fs_handle != handle {
        unsafe {
            let _ = fs_close(st.fs_handle);
        }
    }
    st.fs_handle = handle;
    let doc = unsafe { &mut *DOC.0.get() };
    let n = unsafe { fs_read(handle, 0, doc.as_mut_ptr() as i32, DOC_CAP as i32) };
    if n >= 0 {
        st.doc_len = (n as usize).min(DOC_CAP);
        st.scroll_lines = 0;
        st.status = 1;
        st.dirty = true;
        log_str(b"opened");
    } else {
        st.status = 0;
        log_str(b"open_err");
    }
}

fn insert_byte(st: &mut State, b: u8) {
    let doc = unsafe { &mut *DOC.0.get() };
    if st.doc_len < DOC_CAP {
        doc[st.doc_len] = b;
        st.doc_len += 1;
        st.status = 3;
        st.dirty = true;
    }
}

fn write_to_handle(st: &mut State, handle: i64) {
    let doc = unsafe { &*DOC.0.get() };
    let rc = unsafe { fs_write(handle, doc.as_ptr() as i32, st.doc_len as i32) };
    if rc >= 0 {
        if st.fs_handle > 0 && st.fs_handle != handle {
            unsafe {
                let _ = fs_close(st.fs_handle);
            }
        }
        st.fs_handle = handle;
        st.status = 5;
        st.dirty = true;
        log_str(b"write_ok");
    } else {
        st.status = 4;
        st.dirty = true;
        log_str(b"write_denied");
    }
}

fn do_action(st: &mut State, action: Action) {
    match action {
        Action::Open => {
            let h = unsafe { fs_pick_open(FS_RIGHT_READ) };
            if h > 0 {
                st.pick_pending = false;
                st.pick_for_save = false;
                read_from_handle(st, h);
            } else if h == FS_ABI_PENDING {
                st.pick_pending = true;
                st.pick_for_save = false;
                log_str(b"pick_pending");
            } else {
                st.pick_pending = false;
                st.pick_for_save = false;
                log_str(b"pick_denied");
            }
        }
        Action::SaveAs => {
            let h = unsafe { fs_pick_open(FS_RIGHT_WRITE) };
            if h > 0 {
                st.pick_pending = false;
                st.pick_for_save = false;
                write_to_handle(st, h);
            } else if h == FS_ABI_PENDING {
                st.pick_pending = true;
                st.pick_for_save = true;
                log_str(b"save_pick_pending");
            } else {
                st.pick_pending = false;
                st.pick_for_save = false;
                log_str(b"save_pick_denied");
            }
        }
        Action::Copy => {
            let doc = unsafe { &*DOC.0.get() };
            let rc = unsafe { clipboard_write(doc.as_ptr() as i32, st.doc_len as i32) };
            if rc >= 0 {
                st.status = 2;
                st.dirty = true;
                log_str(b"copied");
            } else {
                log_str(b"copy_denied");
            }
        }
        Action::Paste => {
            let doc = unsafe { &mut *DOC.0.get() };
            let avail = DOC_CAP.saturating_sub(st.doc_len);
            if avail > 0 {
                let n =
                    unsafe { clipboard_read(doc[st.doc_len..].as_mut_ptr() as i32, avail as i32) };
                if n > 0 {
                    st.doc_len = (st.doc_len + n as usize).min(DOC_CAP);
                    st.status = 3;
                    st.dirty = true;
                    log_str(b"pasted");
                }
            }
        }
        Action::Save => {
            if st.fs_handle <= 0 {
                st.status = 4;
                st.dirty = true;
                log_str(b"write_denied");
                return;
            }
            let doc = unsafe { &*DOC.0.get() };
            let rc = unsafe { fs_write(st.fs_handle, doc.as_ptr() as i32, st.doc_len as i32) };
            if rc >= 0 {
                st.status = 5;
                st.dirty = true;
                log_str(b"write_ok");
            } else {
                st.status = 4;
                st.dirty = true;
                log_str(b"write_denied");
            }
        }
        Action::Theme => {
            st.light_theme = !st.light_theme;
            let val = if st.light_theme {
                THEME_LIGHT
            } else {
                THEME_DARK
            };
            let rc = unsafe {
                storage_set(
                    THEME_KEY.as_ptr() as i32,
                    THEME_KEY.len() as i32,
                    val.as_ptr() as i32,
                    val.len() as i32,
                )
            };
            if rc == 0 {
                st.status = 6;
                log_str(b"theme_saved");
            } else {
                log_str(b"theme_unsaved");
            }
            st.dirty = true;
        }
    }
}

fn handle_key(st: &mut State, code: u32) {
    if code == KEY_BACKSPACE {
        if st.doc_len > 0 {
            st.doc_len -= 1;
            st.status = 3;
            st.dirty = true;
        }
        return;
    }
    if code == KEY_ENTER || code == 10 {
        insert_byte(st, b'\n');
        return;
    }
    if st.typing_mode {
        return;
    }
    let lower = if (b'A' as u32..=b'Z' as u32).contains(&code) {
        code + 32
    } else {
        code
    };
    match lower {
        KEY_O => do_action(st, Action::Open),
        KEY_C => do_action(st, Action::Copy),
        KEY_V => do_action(st, Action::Paste),
        KEY_E => {
            let doc = unsafe { &mut *DOC.0.get() };
            let copy_len = EDIT_SUFFIX.len().min(DOC_CAP.saturating_sub(st.doc_len));
            if copy_len > 0 {
                doc[st.doc_len..st.doc_len + copy_len].copy_from_slice(&EDIT_SUFFIX[..copy_len]);
                st.doc_len += copy_len;
                st.status = 3;
                st.dirty = true;
                log_str(b"edited");
            }
        }
        KEY_S | 4 => do_action(st, Action::Save),
        KEY_T => do_action(st, Action::Theme),
        _ => {}
    }
}

fn handle_text(st: &mut State, ch_code: u32) {
    match ch_code {
        8 | 127 => {
            if st.doc_len > 0 {
                st.doc_len -= 1;
                st.status = 3;
                st.dirty = true;
            }
        }
        10 | 13 => insert_byte(st, b'\n'),
        9 => {
            insert_byte(st, b' ');
            insert_byte(st, b' ');
        }
        32..=126 => insert_byte(st, ch_code as u8),
        _ => {}
    }
}

fn glyph_for(ch: char) -> [u8; 8] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x00],
        '"' => [0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x24, 0x7E, 0x24, 0x24, 0x7E, 0x24, 0x00, 0x00],
        '$' => [0x18, 0x3E, 0x58, 0x3C, 0x1A, 0x7C, 0x18, 0x00],
        '%' => [0x62, 0x64, 0x08, 0x10, 0x26, 0x46, 0x00, 0x00],
        '&' => [0x38, 0x44, 0x38, 0x54, 0x48, 0x48, 0x36, 0x00],
        '\'' => [0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        ')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        '*' => [0x00, 0x66, 0x3C, 0xFF, 0x3C, 0x66, 0x00, 0x00],
        '+' => [0x00, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x00, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        '/' => [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00, 0x00],
        ':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        ';' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x30, 0x00],
        '<' => [0x0C, 0x18, 0x30, 0x60, 0x30, 0x18, 0x0C, 0x00],
        '=' => [0x00, 0x00, 0x7E, 0x00, 0x7E, 0x00, 0x00, 0x00],
        '>' => [0x30, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x30, 0x00],
        '?' => [0x3C, 0x66, 0x06, 0x0C, 0x18, 0x00, 0x18, 0x00],
        '@' => [0x3C, 0x66, 0x6E, 0x6E, 0x60, 0x62, 0x3C, 0x00],
        '[' => [0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00],
        '\\' => [0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x00, 0x00],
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
        'F' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x60, 0x00],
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
        'V' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'W' => [0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00],
        'X' => [0x66, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66, 0x00],
        'Y' => [0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x18, 0x00],
        'Z' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x7E, 0x00],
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
        _ => [0x00, 0x3C, 0x24, 0x24, 0x24, 0x3C, 0x00, 0x00],
    }
}

fn fill_rect(fb: &mut [u32], fb_w: usize, fb_h: usize, x: usize, y: usize, w: usize, h: usize, c: u32) {
    let x1 = x.saturating_add(w).min(fb_w);
    let y1 = y.saturating_add(h).min(fb_h);
    let mut row = y;
    while row < y1 {
        let base = row * fb_w;
        let mut col = x;
        while col < x1 {
            fb[base + col] = c;
            col += 1;
        }
        row += 1;
    }
}

fn draw_char(
    fb: &mut [u32],
    fb_w: usize,
    fb_h: usize,
    x: usize,
    y: usize,
    ch: char,
    col: u32,
) {
    let bits = glyph_for(ch);
    let mut row = 0usize;
    while row < 8 {
        let mask = bits[row];
        if mask != 0 {
            let py = y + row;
            if py < fb_h {
                let mut bit = 0usize;
                while bit < 8 {
                    if (mask & (0x80 >> bit)) != 0 {
                        let px = x + bit;
                        if px < fb_w {
                            fb[py * fb_w + px] = col;
                        }
                    }
                    bit += 1;
                }
            }
        }
        row += 1;
    }
}

fn draw_text(
    fb: &mut [u32],
    fb_w: usize,
    fb_h: usize,
    mut x: usize,
    y: usize,
    text: &str,
    col: u32,
    max_x: usize,
) {
    for ch in text.chars() {
        if x + CHAR_W > max_x {
            break;
        }
        draw_char(fb, fb_w, fb_h, x, y, ch, col);
        x += CHAR_W;
    }
}

fn render(st: &State) {
    let fb = unsafe { &mut *FB.0.get() };
    let w = st.w.clamp(160, MAX_W);
    let h = st.h.clamp(100, MAX_H);
    let bg = if st.light_theme {
        rgba(248, 249, 252, 255)
    } else {
        rgba(18, 22, 30, 255)
    };
    let bar = if st.light_theme {
        rgba(224, 232, 242, 255)
    } else {
        rgba(28, 36, 50, 255)
    };
    let btn_bg = if st.light_theme {
        rgba(202, 214, 232, 255)
    } else {
        rgba(44, 58, 82, 255)
    };
    let ink = if st.light_theme {
        rgba(22, 28, 40, 255)
    } else {
        rgba(228, 236, 248, 255)
    };
    let muted = if st.light_theme {
        rgba(96, 108, 128, 255)
    } else {
        rgba(136, 152, 178, 255)
    };
    let (accent, status_label) = match st.status {
        1 => (rgba(46, 152, 92, 255), "ABIERTO"),
        2 => (rgba(64, 138, 214, 255), "COPIADO"),
        3 => (rgba(214, 158, 46, 255), "EDITADO"),
        4 => (rgba(196, 62, 62, 255), "SOLO LECTURA"),
        5 => (rgba(46, 180, 120, 255), "GUARDADO"),
        6 => (rgba(132, 102, 210, 255), "TEMA GUARDADO"),
        _ => (rgba(88, 108, 140, 255), "LISTO"),
    };

    fill_rect(fb, w, h, 0, 0, w, h, bg);
    // Barra superior de botones
    fill_rect(fb, w, h, 0, 0, w, BAR_H, bar);
    fill_rect(fb, w, h, 0, BAR_H, w, 3, accent);

    let mut bx = 12usize;
    let mut i = 0usize;
    while i < BUTTONS.len() {
        let (label, _, bw) = BUTTONS[i];
        if bx + bw <= w {
            fill_rect(fb, w, h, bx, 6, bw, 28, btn_bg);
            draw_text(fb, w, h, bx + 8, 16, label, ink, bx + bw - 4);
        }
        bx += bw + 8;
        i += 1;
    }

    // Barra inferior de estado
    let status_y = h.saturating_sub(STATUS_H);
    fill_rect(fb, w, h, 0, status_y, w, STATUS_H, bar);
    draw_text(fb, w, h, 12, status_y + 8, status_label, accent, w - 12);
    let mode_hint = if st.typing_mode {
        "MODO ESCRIBIR (usa botones arriba)"
    } else {
        "Clic en el area para escribir"
    };
    draw_text(fb, w, h, 150, status_y + 8, mode_hint, muted, w - 12);

    // Área de texto con caracteres reales y cursor
    let doc = unsafe { &*DOC.0.get() };
    let text_top = BAR_H + 3 + PAD_Y;
    let text_bottom = status_y.saturating_sub(6);
    let max_x = w.saturating_sub(PAD_X);

    if st.doc_len == 0 {
        draw_text(
            fb,
            w,
            h,
            PAD_X,
            text_top,
            "Escribe aqui, pega (V) o abre un archivo (O)...",
            muted,
            max_x,
        );
        fill_rect(fb, w, h, PAD_X, text_top, 2, 11, accent);
    } else {
        let mut line_idx = 0usize;
        let mut x = PAD_X;
        let mut idx = 0usize;
        while idx < st.doc_len {
            let b = doc[idx];
            if b == b'\n' {
                x = PAD_X;
                line_idx += 1;
                idx += 1;
                continue;
            }
            if x + CHAR_W > max_x {
                x = PAD_X;
                line_idx += 1;
            }
            if line_idx >= st.scroll_lines {
                let py = text_top + (line_idx - st.scroll_lines) * LINE_H;
                if py + 10 <= text_bottom {
                    let ch = if (32..=126).contains(&b) {
                        b as char
                    } else {
                        '?'
                    };
                    draw_char(fb, w, h, x, py, ch, ink);
                }
            }
            x += CHAR_W;
            idx += 1;
        }
        if line_idx >= st.scroll_lines {
            let cy = text_top + (line_idx - st.scroll_lines) * LINE_H;
            if cy + 10 <= text_bottom {
                fill_rect(fb, w, h, x, cy, 2, 11, accent);
            }
        }
    }

    unsafe {
        let _ = surface_present(fb.as_ptr() as i32, w as i32, h as i32);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    let st = unsafe { &mut *STATE.0.get() };
    if st.fs_handle > 0 {
        unsafe {
            let _ = fs_close(st.fs_handle);
        }
    }
    st.w = (width.max(160) as usize).min(MAX_W);
    st.h = (height.max(100) as usize).min(MAX_H);
    st.doc_len = 0;
    st.scroll_lines = 0;
    st.fs_handle = 0;
    st.pick_pending = false;
    st.pick_for_save = false;
    st.pref_loaded = false;
    st.typing_mode = false;
    st.status = 0;
    st.dirty = true;
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let st = unsafe { &mut *STATE.0.get() };
    load_pref(st);

    if st.pick_pending {
        let h = unsafe { fs_pick_poll() };
        if h > 0 {
            let for_save = st.pick_for_save;
            st.pick_pending = false;
            st.pick_for_save = false;
            if for_save {
                write_to_handle(st, h);
            } else {
                read_from_handle(st, h);
            }
        } else if h != FS_ABI_PENDING {
            st.pick_pending = false;
            st.pick_for_save = false;
            log_str(b"pick_cancelled");
        }
    }

    let ev_buf = unsafe { &mut *EV_BUF.0.get() };
    loop {
        let rc = unsafe { input_poll(ev_buf.as_mut_ptr() as i32) };
        if rc <= 0 {
            break;
        }
        let kind = i32::from_le_bytes([ev_buf[0], ev_buf[1], ev_buf[2], ev_buf[3]]);
        let a = u32::from_le_bytes([ev_buf[4], ev_buf[5], ev_buf[6], ev_buf[7]]);
        let b = i32::from_le_bytes([ev_buf[8], ev_buf[9], ev_buf[10], ev_buf[11]]);
        let c = u32::from_le_bytes([ev_buf[12], ev_buf[13], ev_buf[14], ev_buf[15]]);
        match kind {
            EV_KEY_DOWN => handle_key(st, a),
            EV_MOUSE_DOWN => {
                let py = b.max(0) as usize;
                if let Some(action) = hit_button(a as usize, py) {
                    do_action(st, action);
                } else if py > BAR_H && py < st.h.saturating_sub(STATUS_H) && !st.typing_mode {
                    st.typing_mode = true;
                    st.dirty = true;
                }
            }
            EV_TEXT => handle_text(st, c),
            EV_WHEEL => {
                let delta = a as i32;
                if delta > 0 {
                    st.scroll_lines = st.scroll_lines.saturating_sub(delta as usize);
                } else if delta < 0 {
                    st.scroll_lines = st.scroll_lines.saturating_add((-delta) as usize);
                }
                st.dirty = true;
            }
            EV_RESIZE => {
                let nw = (a as usize).clamp(160, MAX_W);
                let nh = (b.max(100) as usize).min(MAX_H);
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
        st.dirty = false;
        render(st);
    }
}
