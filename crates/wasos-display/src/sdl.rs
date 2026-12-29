use crate::chrome_rgba::{
    ChromeRenderKey, ChromeUiState, ConfirmModalSpec, ErrorCardHit, LoadingModalSpec, ModalHit,
    ModalUiState, hit_test_confirm_modal, hit_test_error_card, hit_test_loading_modal,
    render_chrome_rgba_with_ui, render_confirm_modal_rgba_focused,
    render_empty_content_rgba_with_state, render_loading_modal_rgba,
};
use crate::layout::{
    ChromeHit, content_viewport, hit_test_chrome_with_alert, map_address_scancode_full,
    map_confirm_scancode_with_mods, map_mouse_button, map_pointer_in_window,
    map_shortcut_scancode_with_mods, map_wheel, sanitize_address_text, sanitize_ime_commit,
    sanitize_ime_preedit, validate_sized_buffer,
};
use crate::overlay::{
    SecurityPopoverHit, SecurityPopoverSpec, ToastHit, ToastSpec, hit_test_toast,
    render_security_popover_rgba_default, render_toast_rgba_default, security_popover_layout,
    toast_layout,
};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex};
use wasos_protocol::{
    ChromeBarState, ChromeTabBarItem, DisplayConfig, DisplayError, DisplayEvent, InputEvent,
    NativeWindowHandle, PointerAction,
};

/// Resultado del diálogo nativo de archivos de SDL3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeDialogOutcome {
    Selected(PathBuf),
    Cancelled,
    Error,
}

/// Controlador no bloqueante para un diálogo nativo abierto en SDL3.
/// Comparte un `Arc<Mutex<_>>` con la devolución de llamada para seguir siendo
/// seguro incluso si la ventana se destruye antes de que termine el diálogo del SO.
pub struct NativeFileDialogHandle {
    result: Arc<Mutex<Option<NativeDialogOutcome>>>,
}

impl NativeFileDialogHandle {
    pub fn try_poll(&self) -> Option<NativeDialogOutcome> {
        let mut slot = self.result.lock().unwrap_or_else(|e| e.into_inner());
        slot.take()
    }
}

type SdlDialogFileCallback = Option<unsafe extern "C" fn(*mut c_void, *const *const c_char, c_int)>;

unsafe extern "C" fn native_file_dialog_callback(
    userdata: *mut c_void,
    filelist: *const *const c_char,
    _filter: c_int,
) {
    if userdata.is_null() {
        return;
    }
    // SAFETY: `userdata` fue creado con `Arc::into_raw` al lanzar el diálogo y SDL3
    // garantiza invocar este callback exactamente una vez por diálogo.
    let shared = unsafe { Arc::from_raw(userdata.cast::<Mutex<Option<NativeDialogOutcome>>>()) };
    let outcome = if filelist.is_null() {
        NativeDialogOutcome::Error
    } else {
        // SAFETY: SDL3 garantiza un arreglo terminado en NULL cuando `filelist` no es NULL.
        let first = unsafe { *filelist };
        if first.is_null() {
            NativeDialogOutcome::Cancelled
        } else {
            // SAFETY: Al no ser NULL `filelist[0]`, existe al menos la posición `filelist[1]`.
            let second = unsafe { *filelist.add(1) };
            if !second.is_null() {
                NativeDialogOutcome::Error
            } else {
                // SAFETY: `first` es una cadena C válida durante la invocación del callback.
                match unsafe { CStr::from_ptr(first) }.to_str() {
                    Ok(s) if !s.is_empty() => NativeDialogOutcome::Selected(PathBuf::from(s)),
                    _ => NativeDialogOutcome::Error,
                }
            }
        }
    };
    let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(outcome);
}

const SDL_INIT_VIDEO: u32 = 0x0000_0020;
const SDL_INIT_GAMEPAD: u32 = 0x0000_2000;
const SDL_WINDOW_RESIZABLE: u64 = 0x0000_0000_0000_0020;
const SDL_WINDOW_VULKAN: u64 = 0x0000_0000_1000_0000;
const SDL_PIXELFORMAT_RGBA32: u32 = 0x1676_2004; // SDL_PIXELFORMAT_ABGR8888 en little-endian
const SDL_TEXTUREACCESS_STATIC: c_int = 0;
const SDL_TEXTUREACCESS_STREAMING: c_int = 1;
const SDL_SCALEMODE_NEAREST: c_int = 0;
const SDL_BLENDMODE_BLEND: u32 = 0x0000_0001;

const SDL_EVENT_CLIPBOARD_UPDATE: u32 = 0x900;
const SDL_EVENT_WINDOW_FOCUS_GAINED: u32 = 0x20f;
const SDL_EVENT_WINDOW_FOCUS_LOST: u32 = 0x210;
const SDL_EVENT_QUIT: u32 = 0x100;
const SDL_EVENT_KEY_DOWN: u32 = 0x300;
const SDL_EVENT_KEY_UP: u32 = 0x301;
const SDL_EVENT_TEXT_EDITING: u32 = 0x302;
const SDL_EVENT_TEXT_INPUT: u32 = 0x303;
const SDL_EVENT_MOUSE_MOTION: u32 = 0x400;
const SDL_EVENT_MOUSE_BUTTON_DOWN: u32 = 0x401;
const SDL_EVENT_MOUSE_BUTTON_UP: u32 = 0x402;
const SDL_EVENT_MOUSE_WHEEL: u32 = 0x403;
const SDL_EVENT_GAMEPAD_AXIS_MOTION: u32 = 0x650;
const SDL_EVENT_GAMEPAD_BUTTON_DOWN: u32 = 0x651;
const SDL_EVENT_GAMEPAD_BUTTON_UP: u32 = 0x652;
const SDL_EVENT_GAMEPAD_ADDED: u32 = 0x653;
const SDL_EVENT_GAMEPAD_REMOVED: u32 = 0x654;
const SDL_EVENT_DROP_FILE: u32 = 0x1000;
const SDL_BUTTON_LEFT: u8 = 1;
const SDL_BUTTON_MIDDLE: u8 = 2;
const SDL_KMOD_SHIFT: u16 = 0x0003;
const SDL_KMOD_CTRL: u16 = 0x00C0;
const SDL_KMOD_ALT: u16 = 0x0300;
const SDL_SYSTEM_CURSOR_DEFAULT: c_int = 0;
const SDL_SYSTEM_CURSOR_TEXT: c_int = 1;
const SDL_SYSTEM_CURSOR_POINTER: c_int = 11;

enum SdlWindowRaw {}
enum SdlRendererRaw {}
enum SdlTextureRaw {}
enum SdlCursorRaw {}

#[repr(C)]
struct SdlFRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlKeyboardEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    which: u32,
    scancode: u32,
    key: u32,
    r#mod: u16,
    raw: u16,
    down: bool,
    repeat: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlMouseMotionEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    which: u32,
    state: u32,
    x: f32,
    y: f32,
    xrel: f32,
    yrel: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlMouseButtonEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    which: u32,
    button: u8,
    down: bool,
    clicks: u8,
    padding: u8,
    x: f32,
    y: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlMouseWheelEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    which: u32,
    x: f32,
    y: f32,
    direction: u32,
    mouse_x: f32,
    mouse_y: f32,
    integer_x: i32,
    integer_y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlTextEditingEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    text: *const c_char,
    start: c_int,
    length: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlTextInputEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    text: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadDeviceEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadButtonEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    button: u8,
    down: bool,
    padding1: u8,
    padding2: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlGamepadAxisEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    which: u32,
    axis: u8,
    padding1: u8,
    padding2: u8,
    padding3: u8,
    value: i16,
    padding4: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SdlDropEvent {
    kind: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    x: f32,
    y: f32,
    source: *const c_char,
    data: *const c_char,
}

#[repr(C)]
struct SdlGamepadRaw {
    _private: [u8; 0],
}

#[repr(C)]
union SdlEvent {
    kind: u32,
    key: SdlKeyboardEvent,
    editing: SdlTextEditingEvent,
    text: SdlTextInputEvent,
    motion: SdlMouseMotionEvent,
    button: SdlMouseButtonEvent,
    wheel: SdlMouseWheelEvent,
    gamepad_device: SdlGamepadDeviceEvent,
    gamepad_button: SdlGamepadButtonEvent,
    gamepad_axis: SdlGamepadAxisEvent,
    drop: SdlDropEvent,
    padding: [u8; 128],
}

// SDL3 SDL_DisplayMode. El modo pertenece a SDL y solo se consulta en el hilo de vídeo.
#[repr(C)]
struct SdlDisplayMode {
    display_id: u32,
    format: u32,
    w: c_int,
    h: c_int,
    pixel_density: f32,
    refresh_rate: f32,
    refresh_rate_numerator: c_int,
    refresh_rate_denominator: c_int,
    internal: *mut c_void,
}

#[link(name = "SDL3")]
unsafe extern "C" {
    fn SDL_Init(flags: u32) -> bool;
    fn SDL_InitSubSystem(flags: u32) -> bool;
    fn SDL_Quit();
    fn SDL_GetGamepads(count: *mut c_int) -> *mut u32;
    fn SDL_OpenGamepad(instance_id: u32) -> *mut SdlGamepadRaw;
    fn SDL_CloseGamepad(gamepad: *mut SdlGamepadRaw);
    fn SDL_GetGamepadButton(gamepad: *mut SdlGamepadRaw, button: c_int) -> bool;
    fn SDL_GetGamepadAxis(gamepad: *mut SdlGamepadRaw, axis: c_int) -> i16;
    fn SDL_CreateWindow(title: *const c_char, w: c_int, h: c_int, flags: u64) -> *mut SdlWindowRaw;
    fn SDL_CreateRenderer(window: *mut SdlWindowRaw, name: *const c_char) -> *mut SdlRendererRaw;
    fn SDL_GetDisplayForWindow(window: *mut SdlWindowRaw) -> u32;
    fn SDL_GetCurrentDisplayMode(display_id: u32) -> *const SdlDisplayMode;
    fn SDL_GetWindowSize(window: *mut SdlWindowRaw, w: *mut c_int, h: *mut c_int) -> bool;
    fn SDL_GetWindowSizeInPixels(window: *mut SdlWindowRaw, w: *mut c_int, h: *mut c_int) -> bool;
    fn SDL_GetWindowProperties(window: *mut SdlWindowRaw) -> u32;
    fn SDL_GetPointerProperty(
        props: u32,
        name: *const c_char,
        default_value: *mut c_void,
    ) -> *mut c_void;
    fn SDL_GetNumberProperty(props: u32, name: *const c_char, default_value: i64) -> i64;
    fn SDL_SetWindowMinimumSize(window: *mut SdlWindowRaw, min_w: c_int, min_h: c_int) -> bool;
    fn SDL_SetWindowFullscreen(window: *mut SdlWindowRaw, fullscreen: bool) -> bool;
    fn SDL_SetWindowRelativeMouseMode(window: *mut SdlWindowRaw, enabled: bool) -> bool;
    fn SDL_GetRenderVSync(renderer: *mut SdlRendererRaw, vsync: *mut c_int) -> bool;
    fn SDL_SetRenderVSync(renderer: *mut SdlRendererRaw, vsync: c_int) -> bool;
    fn SDL_CreateTexture(
        renderer: *mut SdlRendererRaw,
        format: u32,
        access: c_int,
        w: c_int,
        h: c_int,
    ) -> *mut SdlTextureRaw;
    fn SDL_SetTextureScaleMode(texture: *mut SdlTextureRaw, scale_mode: c_int) -> bool;
    fn SDL_SetTextureBlendMode(texture: *mut SdlTextureRaw, blend_mode: u32) -> bool;
    fn SDL_GetTextureProperties(texture: *mut SdlTextureRaw) -> u32;
    fn SDL_EGL_GetCurrentDisplay() -> *mut c_void;
    fn SDL_EGL_GetProcAddress(proc_name: *const c_char) -> *mut c_void;
    fn SDL_GL_GetProcAddress(proc_name: *const c_char) -> *mut c_void;
    fn SDL_UpdateTexture(
        texture: *mut SdlTextureRaw,
        rect: *const c_void,
        pixels: *const c_void,
        pitch: c_int,
    ) -> bool;
    fn SDL_SetRenderDrawColor(renderer: *mut SdlRendererRaw, r: u8, g: u8, b: u8, a: u8) -> bool;
    fn SDL_RenderClear(renderer: *mut SdlRendererRaw) -> bool;
    fn SDL_RenderFillRect(renderer: *mut SdlRendererRaw, rect: *const SdlFRect) -> bool;
    fn SDL_RenderTexture(
        renderer: *mut SdlRendererRaw,
        texture: *mut SdlTextureRaw,
        srcrect: *const SdlFRect,
        dstrect: *const SdlFRect,
    ) -> bool;
    fn SDL_CreateSystemCursor(id: c_int) -> *mut SdlCursorRaw;
    fn SDL_SetCursor(cursor: *mut SdlCursorRaw) -> bool;
    fn SDL_DestroyCursor(cursor: *mut SdlCursorRaw);
    fn SDL_RenderPresent(renderer: *mut SdlRendererRaw) -> bool;
    fn SDL_PollEvent(event: *mut SdlEvent) -> bool;
    fn SDL_WaitEventTimeout(event: *mut SdlEvent, timeout_ms: i32) -> bool;
    fn SDL_StartTextInput(window: *mut SdlWindowRaw) -> bool;
    fn SDL_HasClipboardText() -> bool;
    fn SDL_GetClipboardText() -> *mut c_char;
    fn SDL_SetClipboardText(text: *const c_char) -> bool;
    fn SDL_free(mem: *mut c_void);
    fn SDL_DestroyTexture(texture: *mut SdlTextureRaw);
    fn SDL_DestroyRenderer(renderer: *mut SdlRendererRaw);
    fn SDL_DestroyWindow(window: *mut SdlWindowRaw);
    fn SDL_ShowOpenFileDialog(
        callback: SdlDialogFileCallback,
        userdata: *mut c_void,
        window: *mut SdlWindowRaw,
        filters: *const c_void,
        nfilters: c_int,
        default_location: *const c_char,
        allow_many: bool,
    );
    fn SDL_ShowSaveFileDialog(
        callback: SdlDialogFileCallback,
        userdata: *mut c_void,
        window: *mut SdlWindowRaw,
        filters: *const c_void,
        nfilters: c_int,
        default_location: *const c_char,
    );
    fn SDL_ShowOpenFolderDialog(
        callback: SdlDialogFileCallback,
        userdata: *mut c_void,
        window: *mut SdlWindowRaw,
        default_location: *const c_char,
        allow_many: bool,
    );
    fn SDL_GetTicks() -> u64;
    fn SDL_Delay(ms: u32);
}

fn preferred_render_driver() -> Option<CString> {
    match std::env::var("SDL_RENDER_DRIVER").ok() {
        Some(val) if !val.is_empty() && !val.eq_ignore_ascii_case("auto") => CString::new(val).ok(),
        _ => None,
    }
}

fn c_text(raw: &str) -> CString {
    let clean: Vec<u8> = raw.bytes().map(|b| if b == 0 { b' ' } else { b }).collect();
    CString::new(clean).unwrap_or_else(|_| CString::new("").unwrap())
}

fn validate_content_rect(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    rect: (u32, u32, u32, u32),
) -> Result<(), DisplayError> {
    let (x, y, w, h) = rect;
    if win_w == 0 || win_h <= chrome_h || w == 0 || h == 0 || y < chrome_h {
        return Err(DisplayError::InvalidConfig);
    }
    if x.checked_add(w).is_none_or(|r| r > win_w) || y.checked_add(h).is_none_or(|b| b > win_h) {
        return Err(DisplayError::InvalidConfig);
    }
    Ok(())
}

/// Ventana nativa SDL3 GPU con cromo confiable del host y textura streaming RGBA.
pub struct SdlWindow {
    clipboard_update: bool,
    present_us: Option<u64>,
    cfg: DisplayConfig,
    window: *mut SdlWindowRaw,
    renderer: *mut SdlRendererRaw,
    texture: *mut SdlTextureRaw,
    overlay_texture: *mut SdlTextureRaw,
    overlay_w: u32,
    overlay_h: u32,
    chrome_texture: *mut SdlTextureRaw,
    chrome_tex_size: (u32, u32),
    chrome_key: Option<ChromeRenderKey>,
    modal_texture: *mut SdlTextureRaw,
    modal_tex_size: (u32, u32),
    toast_texture: *mut SdlTextureRaw,
    toast_tex_size: (u32, u32),
    toast_key: Option<(ToastSpec, Option<ToastHit>)>,
    popover_texture: *mut SdlTextureRaw,
    popover_tex_size: (u32, u32),
    popover_key: Option<(SecurityPopoverSpec, Option<SecurityPopoverHit>)>,
    empty_texture: *mut SdlTextureRaw,
    empty_tex_size: (u32, u32),
    cursor_default: *mut SdlCursorRaw,
    cursor_text: *mut SdlCursorRaw,
    cursor_pointer: *mut SdlCursorRaw,
    active_cursor: u8,
    dmabuf_texture: *mut SdlTextureRaw,
    dmabuf_egl_image: *mut c_void,
    dmabuf_gen: u64,
    dmabuf_size: (u32, u32),
    egl_drm_id: Option<Option<(u32, u32)>>,
    tex_w: u32,
    tex_h: u32,
    content_w: u32,
    content_h: u32,
    last_win_size: (u32, u32),
    address_editing: bool,
    address_dragging: bool,
    confirm_pending: bool,
    has_alert: bool,
    error_card_mode: (bool, bool),
    hover_chrome: Option<ChromeHit>,
    pressed_chrome: Option<ChromeHit>,
    hover_modal: Option<ModalHit>,
    pressed_modal: Option<ModalHit>,
    focused_modal: Option<ModalHit>,
    hover_error_card: Option<ErrorCardHit>,
    hover_toast: Option<ToastHit>,
    hover_popover: Option<SecurityPopoverHit>,
    chrome_ui: ChromeUiState,
    modal_spec: Option<ConfirmModalSpec>,
    loading_spec: Option<LoadingModalSpec>,
    toast_spec: Option<ToastSpec>,
    popover_spec: Option<SecurityPopoverSpec>,
    modal_enter_ms: Option<u64>,
    modal_nudge_ms: Option<u64>,
    fullscreen: bool,
    mouse_captured: bool,
    mouse_remainder: (f32, f32),
    gamepads: [Option<(u32, *mut SdlGamepadRaw)>; 4],
    last_gamepad_axes: [[i16; 8]; 4],
}

fn open_existing_gamepads() -> [Option<(u32, *mut SdlGamepadRaw)>; 4] {
    let mut gamepads = [None; 4];
    let mut count: c_int = 0;
    // SAFETY: SDL asigna el array de IDs y se libera con `SDL_free` si no es nulo.
    let ids = unsafe { SDL_GetGamepads(&mut count) };
    if ids.is_null() {
        return gamepads;
    }
    let n = count.max(0) as usize;
    let mut slot = 0usize;
    for i in 0..n {
        if slot >= gamepads.len() {
            break;
        }
        // SAFETY: `ids` contiene `count` elementos válidos devueltos por `SDL_GetGamepads`.
        let id = unsafe { *ids.add(i) };
        let ptr = unsafe { SDL_OpenGamepad(id) };
        if !ptr.is_null() {
            gamepads[slot] = Some((id, ptr));
            slot += 1;
        }
    }
    // SAFETY: `ids` proviene de `SDL_GetGamepads` y no es nulo.
    unsafe { SDL_free(ids as *mut c_void) };
    gamepads
}

fn relative_delta(delta: f32, remainder: &mut f32) -> i32 {
    let total = delta + *remainder;
    let whole = total.round() as i32;
    *remainder = total - whole as f32;
    whole
}

impl SdlWindow {
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub fn set_fullscreen(&mut self, enabled: bool) -> bool {
        // SAFETY: `self.window` es un puntero válido mientras `SdlWindow` está viva.
        let ok = unsafe { SDL_SetWindowFullscreen(self.window, enabled) };
        if ok {
            self.fullscreen = enabled;
        }
        ok
    }

    pub fn toggle_fullscreen(&mut self) -> bool {
        self.set_fullscreen(!self.fullscreen)
    }

    /// Lee el portapapeles del SO (OS03). No borra ni modifica el portapapeles al cerrar la ventana.
    /// Agrupa notificaciones sin leer el portapapeles en cada vuelta.
    pub fn take_clipboard_update(&mut self) -> bool {
        std::mem::take(&mut self.clipboard_update)
    }

    pub fn clipboard_text(&self) -> Option<String> {
        // SAFETY: SDL3 devuelve un puntero asignado por SDL que liberamos siempre con `SDL_free`.
        unsafe {
            if !SDL_HasClipboardText() {
                return None;
            }
            let ptr = SDL_GetClipboardText();
            if ptr.is_null() {
                return None;
            }
            let raw = CStr::from_ptr(ptr).to_str().ok().map(str::to_owned);
            SDL_free(ptr.cast::<c_void>());
            raw.filter(|s| s.len() <= wasos_protocol::MAX_CLIPBOARD_BYTES)
        }
    }

    /// Escribe texto UTF-8 en el portapapeles del SO (OS03) sin volcar su contenido a logs.
    pub fn set_clipboard_text(&self, text: &str) -> bool {
        if wasos_protocol::validate_clipboard_text(text, wasos_protocol::MAX_CLIPBOARD_BYTES)
            .is_err()
        {
            return false;
        }
        let Ok(cstr) = CString::new(text) else {
            return false;
        };
        // SAFETY: `cstr` es UTF-8 válido sin NUL interior.
        unsafe { SDL_SetClipboardText(cstr.as_ptr()) }
    }
    pub const fn sdl_event_size() -> usize {
        std::mem::size_of::<SdlEvent>()
    }

    pub fn config(&self) -> DisplayConfig {
        self.cfg
    }

    pub fn open(title: &str, cfg: DisplayConfig) -> Result<Self, DisplayError> {
        let cfg = DisplayConfig::new(cfg.width, cfg.height, cfg.chrome_height, cfg.scale)?;
        let c_title = c_text(title);

        // SAFETY: Llamada FFI directa a SDL3 inicializando vídeo en el hilo principal.
        let ok = unsafe { SDL_Init(SDL_INIT_VIDEO) };
        if !ok {
            return Err(DisplayError::InitFailed);
        }
        let _ = unsafe { SDL_InitSubSystem(SDL_INIT_GAMEPAD) };
        let gamepads = open_existing_gamepads();

        // SAFETY: Crea la ventana y usa el renderer por defecto de SDL3 (acelerado),
        // salvo que se indique explícitamente `SDL_RENDER_DRIVER`.
        let window = unsafe {
            SDL_CreateWindow(
                c_title.as_ptr(),
                cfg.window_width() as c_int,
                cfg.window_height() as c_int,
                SDL_WINDOW_RESIZABLE,
            )
        };
        if window.is_null() {
            // SAFETY: Limpia subsistema SDL tras fallo de creación de ventana.
            unsafe { SDL_Quit() };
            return Err(DisplayError::WindowFailed);
        }

        let driver = preferred_render_driver();
        let driver_ptr = driver.as_ref().map_or(ptr::null(), |d| d.as_ptr());
        // SAFETY: `window` es válido; `driver_ptr` es NULL o una cadena C válida.
        let mut renderer = unsafe { SDL_CreateRenderer(window, driver_ptr) };
        if renderer.is_null() && !driver_ptr.is_null() {
            // SAFETY: Si el driver preferido falla, permite que SDL3 elija uno compatible.
            renderer = unsafe { SDL_CreateRenderer(window, ptr::null()) };
        }
        if renderer.is_null() {
            // SAFETY: Libera ventana y subsistema SDL tras fallo de renderer.
            unsafe {
                SDL_DestroyWindow(window);
                SDL_Quit();
            }
            return Err(DisplayError::WindowFailed);
        }

        // SAFETY: `window` y `renderer` son válidos y propiedad exclusiva de este `SdlWindow`.
        unsafe {
            let _ = SDL_SetWindowMinimumSize(window, 320, (cfg.chrome_height + 200) as c_int);
            let _ = SDL_SetRenderVSync(renderer, 1);
        }

        // SAFETY: Crea una textura streaming RGBA32 con dimensiones exactas del framebuffer guest.
        let texture = unsafe {
            SDL_CreateTexture(
                renderer,
                SDL_PIXELFORMAT_RGBA32,
                SDL_TEXTUREACCESS_STREAMING,
                cfg.width as c_int,
                cfg.height as c_int,
            )
        };
        if texture.is_null() {
            // SAFETY: Libera renderer, ventana y subsistema SDL en caso de error.
            unsafe {
                SDL_DestroyRenderer(renderer);
                SDL_DestroyWindow(window);
                SDL_Quit();
            }
            return Err(DisplayError::WindowFailed);
        }

        // SAFETY: Escalado nearest-neighbor sobre `texture` válida y cursores estándar SDL3.
        let (cursor_default, cursor_text, cursor_pointer) = unsafe {
            let _ = SDL_SetTextureScaleMode(texture, SDL_SCALEMODE_NEAREST);
            let _ = SDL_StartTextInput(window);
            (
                SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_DEFAULT),
                SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_TEXT),
                SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_POINTER),
            )
        };

        Ok(Self {
            cfg,
            window,
            renderer,
            clipboard_update: true,
            present_us: None,
            texture,
            overlay_texture: ptr::null_mut(),
            overlay_w: 0,
            overlay_h: 0,
            chrome_texture: ptr::null_mut(),
            chrome_tex_size: (0, 0),
            chrome_key: None,
            modal_texture: ptr::null_mut(),
            modal_tex_size: (0, 0),
            toast_texture: ptr::null_mut(),
            toast_tex_size: (0, 0),
            toast_key: None,
            popover_texture: ptr::null_mut(),
            popover_tex_size: (0, 0),
            popover_key: None,
            empty_texture: ptr::null_mut(),
            empty_tex_size: (0, 0),
            cursor_default,
            cursor_text,
            cursor_pointer,
            active_cursor: 0,
            dmabuf_texture: ptr::null_mut(),
            dmabuf_egl_image: ptr::null_mut(),
            dmabuf_gen: 0,
            dmabuf_size: (0, 0),
            egl_drm_id: None,
            tex_w: cfg.width,
            tex_h: cfg.height,
            content_w: cfg.width,
            content_h: cfg.height,
            last_win_size: (cfg.window_width(), cfg.window_height()),
            address_editing: false,
            address_dragging: false,
            confirm_pending: false,
            has_alert: false,
            error_card_mode: (false, false),
            hover_chrome: None,
            pressed_chrome: None,
            hover_modal: None,
            pressed_modal: None,
            focused_modal: None,
            hover_error_card: None,
            hover_toast: None,
            hover_popover: None,
            chrome_ui: ChromeUiState::default(),
            modal_spec: None,
            loading_spec: None,
            toast_spec: None,
            popover_spec: None,
            modal_enter_ms: None,
            modal_nudge_ms: None,
            fullscreen: false,
            mouse_captured: false,
            mouse_remainder: (0.0, 0.0),
            gamepads,
            last_gamepad_axes: [[0; 8]; 4],
        })
    }

    pub fn open_gpu_window(title: &str, cfg: DisplayConfig) -> Result<Self, DisplayError> {
        let cfg = DisplayConfig::new(cfg.width, cfg.height, cfg.chrome_height, cfg.scale)?;
        let c_title = c_text(title);

        // SAFETY: Llamada FFI directa a SDL3 inicializando vídeo en el hilo principal.
        if !unsafe { SDL_Init(SDL_INIT_VIDEO) } {
            return Err(DisplayError::InitFailed);
        }
        let _ = unsafe { SDL_InitSubSystem(SDL_INIT_GAMEPAD) };
        let gamepads = open_existing_gamepads();

        // SAFETY: Crea una ventana Vulkan sin SDL_Renderer para presentación directa con wgpu.
        let window = unsafe {
            SDL_CreateWindow(
                c_title.as_ptr(),
                cfg.window_width() as c_int,
                cfg.window_height() as c_int,
                SDL_WINDOW_RESIZABLE | SDL_WINDOW_VULKAN,
            )
        };
        if window.is_null() {
            // SAFETY: Limpia subsistema SDL tras fallo de ventana Vulkan.
            unsafe { SDL_Quit() };
            return Err(DisplayError::WindowFailed);
        }

        // SAFETY: `window` es válido y propiedad exclusiva de este `SdlWindow`.
        let (cursor_default, cursor_text, cursor_pointer) = unsafe {
            let _ = SDL_SetWindowMinimumSize(window, 320, (cfg.chrome_height + 200) as c_int);
            let _ = SDL_StartTextInput(window);
            (
                SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_DEFAULT),
                SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_TEXT),
                SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_POINTER),
            )
        };

        Ok(Self {
            cfg,
            window,
            renderer: ptr::null_mut(),
            clipboard_update: true,
            present_us: None,
            texture: ptr::null_mut(),
            overlay_texture: ptr::null_mut(),
            overlay_w: 0,
            overlay_h: 0,
            chrome_texture: ptr::null_mut(),
            chrome_tex_size: (0, 0),
            chrome_key: None,
            modal_texture: ptr::null_mut(),
            modal_tex_size: (0, 0),
            toast_texture: ptr::null_mut(),
            toast_tex_size: (0, 0),
            toast_key: None,
            popover_texture: ptr::null_mut(),
            popover_tex_size: (0, 0),
            popover_key: None,
            empty_texture: ptr::null_mut(),
            empty_tex_size: (0, 0),
            cursor_default,
            cursor_text,
            cursor_pointer,
            active_cursor: 0,
            dmabuf_texture: ptr::null_mut(),
            dmabuf_egl_image: ptr::null_mut(),
            dmabuf_gen: 0,
            dmabuf_size: (0, 0),
            egl_drm_id: None,
            tex_w: cfg.width,
            tex_h: cfg.height,
            content_w: cfg.width,
            content_h: cfg.height,
            last_win_size: (cfg.window_width(), cfg.window_height()),
            address_editing: false,
            address_dragging: false,
            confirm_pending: false,
            has_alert: false,
            error_card_mode: (false, false),
            hover_chrome: None,
            pressed_chrome: None,
            hover_modal: None,
            pressed_modal: None,
            focused_modal: None,
            hover_error_card: None,
            hover_toast: None,
            hover_popover: None,
            chrome_ui: ChromeUiState::default(),
            modal_spec: None,
            loading_spec: None,
            toast_spec: None,
            popover_spec: None,
            modal_enter_ms: None,
            modal_nudge_ms: None,
            fullscreen: false,
            mouse_captured: false,
            mouse_remainder: (0.0, 0.0),
            gamepads,
            last_gamepad_axes: [[0; 8]; 4],
        })
    }

    pub fn set_mouse_captured(&mut self, captured: bool) {
        if self.mouse_captured == captured {
            return;
        }
        // SAFETY: `self.window` es una ventana SDL3 válida propiedad de `SdlWindow`.
        if unsafe { SDL_SetWindowRelativeMouseMode(self.window, captured) } {
            self.mouse_captured = captured;
            self.mouse_remainder = (0.0, 0.0);
        }
    }

    pub fn is_mouse_captured(&self) -> bool {
        self.mouse_captured
    }

    pub fn connected_gamepads(&self) -> usize {
        self.gamepads.iter().filter(|g| g.is_some()).count()
    }

    pub fn gamepad_states(&self) -> [wasos_protocol::GamepadSnapshot; 4] {
        let mut out = [wasos_protocol::GamepadSnapshot::empty(); 4];
        for (slot, entry) in self.gamepads.iter().enumerate() {
            let Some((_, ptr)) = *entry else {
                continue;
            };
            let mut buttons = 0u32;
            for b in 0..26u8 {
                // SAFETY: `ptr` es un `SDL_Gamepad*` válido propiedad de `SdlWindow`.
                if unsafe { SDL_GetGamepadButton(ptr, c_int::from(b)) } {
                    buttons |= 1u32 << b;
                }
            }
            let mut axes = [0i16; 8];
            for (a, dst) in axes.iter_mut().take(6).enumerate() {
                // SAFETY: `ptr` es un `SDL_Gamepad*` válido propiedad de `SdlWindow`.
                let raw = unsafe { SDL_GetGamepadAxis(ptr, a as c_int) };
                *dst = crate::layout::normalize_gamepad_axis(raw);
            }
            out[slot] = wasos_protocol::GamepadSnapshot {
                connected: true,
                buttons,
                axes,
            };
        }
        out
    }

    pub fn set_content_size(&mut self, width: u32, height: u32) {
        self.content_w = width.max(1);
        self.content_h = height.max(1);
    }

    pub fn window_size(&self) -> (u32, u32) {
        self.current_window_size()
    }

    pub fn pixel_size(&self) -> (u32, u32) {
        let mut w: c_int = 0;
        let mut h: c_int = 0;
        // SAFETY: `self.window` está viva durante `&self`; `w` y `h` son punteros válidos.
        if unsafe { SDL_GetWindowSizeInPixels(self.window, &mut w, &mut h) } && w > 0 && h > 0 {
            (w as u32, h as u32)
        } else {
            self.current_window_size()
        }
    }

    pub fn ui_scale(&self) -> f32 {
        crate::theme::compute_ui_scale(self.pixel_size(), self.current_window_size())
    }

    pub fn native_handle(&self) -> Option<NativeWindowHandle> {
        // SAFETY: `self.window` es válido; los nombres de propiedades son literales NUL-terminated.
        unsafe {
            let props = SDL_GetWindowProperties(self.window);
            if props == 0 {
                return None;
            }
            let wl_disp = SDL_GetPointerProperty(
                props,
                c"SDL.window.wayland.display".as_ptr(),
                ptr::null_mut(),
            );
            let wl_surf = SDL_GetPointerProperty(
                props,
                c"SDL.window.wayland.surface".as_ptr(),
                ptr::null_mut(),
            );
            if !wl_disp.is_null() && !wl_surf.is_null() {
                return Some(NativeWindowHandle::Wayland {
                    display: wl_disp as usize,
                    surface: wl_surf as usize,
                });
            }
            let x11_disp =
                SDL_GetPointerProperty(props, c"SDL.window.x11.display".as_ptr(), ptr::null_mut());
            let x11_win = SDL_GetNumberProperty(props, c"SDL.window.x11.window".as_ptr(), 0);
            if x11_win > 0 {
                return Some(NativeWindowHandle::X11 {
                    display: x11_disp as usize,
                    window: x11_win as u64,
                });
            }
            None
        }
    }

    pub fn set_confirm_pending(&mut self, pending: bool) {
        if pending && !self.confirm_pending {
            self.modal_enter_ms = Some(self.ticks_ms());
            self.modal_nudge_ms = None;
            self.hover_modal = None;
            self.pressed_modal = None;
            self.focused_modal = Some(ModalHit::Accept);
        } else if !pending {
            self.modal_enter_ms = None;
            self.modal_nudge_ms = None;
            self.hover_modal = None;
            self.pressed_modal = None;
            self.focused_modal = None;
        }
        self.confirm_pending = pending;
    }

    pub fn set_confirm_modal(&mut self, spec: Option<ConfirmModalSpec>) {
        self.set_confirm_pending(spec.is_some());
        self.modal_spec = spec;
    }

    pub fn set_loading_modal(&mut self, spec: Option<LoadingModalSpec>) {
        if spec.is_none() && self.loading_spec.is_some() {
            self.hover_modal = None;
            self.pressed_modal = None;
        }
        self.loading_spec = spec;
    }

    pub fn set_toast(&mut self, spec: Option<ToastSpec>) {
        if spec.is_none() {
            self.hover_toast = None;
        }
        self.toast_spec = spec;
    }

    pub fn hover_toast(&self) -> Option<ToastHit> {
        self.hover_toast
    }

    pub fn set_security_popover(&mut self, spec: Option<SecurityPopoverSpec>) {
        if spec.is_none() {
            self.hover_popover = None;
        }
        self.popover_spec = spec;
    }

    pub fn hover_popover(&self) -> Option<SecurityPopoverHit> {
        self.hover_popover
    }

    pub fn focused_modal(&self) -> Option<ModalHit> {
        self.focused_modal
    }

    pub fn cycle_modal_focus(&mut self, reverse: bool) {
        if !self.confirm_pending {
            return;
        }
        self.focused_modal = match (self.focused_modal, reverse) {
            (Some(ModalHit::Accept), _) => Some(ModalHit::Deny),
            (Some(ModalHit::Deny), _) => Some(ModalHit::Accept),
            _ if reverse => Some(ModalHit::Deny),
            _ => Some(ModalHit::Accept),
        };
    }

    pub fn set_has_alert(&mut self, has_alert: bool) {
        self.has_alert = has_alert;
    }

    pub fn set_error_card_mode(&mut self, is_error: bool, show_allow_net: bool) {
        self.error_card_mode = (is_error, show_allow_net);
        if !is_error {
            self.hover_error_card = None;
        }
    }

    pub fn hover_error_card(&self) -> Option<ErrorCardHit> {
        self.hover_error_card
    }

    pub fn set_chrome_ui_state(&mut self, mut ui: ChromeUiState) {
        ui.hover = self.hover_chrome;
        ui.pressed = self.pressed_chrome;
        self.chrome_ui = ui;
    }

    pub fn current_chrome_ui_state(&self) -> ChromeUiState {
        let mut ui = self.chrome_ui.clone();
        ui.hover = self.hover_chrome;
        ui.pressed = self.pressed_chrome;
        ui
    }

    pub fn current_modal_ui_state(&self, now_ms: u64) -> ModalUiState {
        let enter_t = self.modal_enter_ms.map_or(1.0, |t0| {
            ((now_ms.saturating_sub(t0)) as f32 / 140.0).clamp(0.0, 1.0)
        });
        let nudge_t = self.modal_nudge_ms.map_or(0.0, |t0| {
            let elapsed = now_ms.saturating_sub(t0) as f32 / 240.0;
            if elapsed >= 1.0 { 0.0 } else { elapsed }
        });
        ModalUiState {
            hover: self.hover_modal,
            pressed: self.pressed_modal,
            enter_t,
            nudge_t,
        }
    }

    pub fn is_animating(&self, now_ms: u64) -> bool {
        if let Some(t0) = self.modal_enter_ms
            && now_ms.saturating_sub(t0) < 160
        {
            return true;
        }
        if let Some(t0) = self.modal_nudge_ms
            && now_ms.saturating_sub(t0) < 260
        {
            return true;
        }
        self.chrome_ui.aot_flash > 0.01
            || self.chrome_ui.loading_progress.is_some()
            || self.loading_spec.is_some()
    }

    fn apply_cursor(&mut self, kind: u8) {
        if self.active_cursor == kind {
            return;
        }
        self.active_cursor = kind;
        let ptr = match kind {
            1 => self.cursor_text,
            2 => self.cursor_pointer,
            _ => self.cursor_default,
        };
        if !ptr.is_null() {
            // SAFETY: Puntero de cursor creado por `SDL_CreateSystemCursor` y propiedad de `self`.
            unsafe {
                let _ = SDL_SetCursor(ptr);
            }
        }
    }

    pub fn content_size(&self) -> (u32, u32) {
        let (win_w, win_h) = self.current_window_size();
        (win_w, win_h.saturating_sub(self.cfg.chrome_height).max(1))
    }

    pub fn set_address_editing(&mut self, editing: bool) {
        self.address_editing = editing;
        if !editing {
            self.address_dragging = false;
        }
    }

    fn current_window_size(&self) -> (u32, u32) {
        let mut w: c_int = 0;
        let mut h: c_int = 0;
        // SAFETY: `self.window` está viva durante `&self`; `w` y `h` son punteros válidos.
        if unsafe { SDL_GetWindowSize(self.window, &mut w, &mut h) } && w > 0 && h > 0 {
            (w as u32, h as u32)
        } else {
            (self.cfg.window_width(), self.cfg.window_height())
        }
    }

    /// None indica que SDL no entregó eventos. Un lote vacío puede exigir repintar
    /// la ventana (por ejemplo, al exponerla) aunque no genere entrada para el guest.
    pub fn wait_events(&mut self, tab_count: usize, timeout_ms: u16) -> Option<Vec<DisplayEvent>> {
        let mut first = SdlEvent { padding: [0; 128] };
        // SAFETY: almacenamiento de SDL_Event válido en el hilo de vídeo.
        if !unsafe { SDL_WaitEventTimeout(&mut first, i32::from(timeout_ms)) } {
            return None;
        }
        Some(self.collect_events(tab_count, Some(first)))
    }

    pub fn poll_events(&mut self, tab_count: usize) -> Vec<DisplayEvent> {
        self.collect_events(tab_count, None)
    }

    fn collect_events(&mut self, tab_count: usize, first: Option<SdlEvent>) -> Vec<DisplayEvent> {
        let (win_w, win_h) = self.current_window_size();
        let active_cfg = DisplayConfig {
            width: self.content_w,
            height: self.content_h,
            chrome_height: self.cfg.chrome_height,
            scale: 1,
        };
        let mut out = Vec::new();
        if (win_w, win_h) != self.last_win_size {
            self.last_win_size = (win_w, win_h);
            out.push(DisplayEvent::WindowResized {
                width: win_w,
                height: win_h.saturating_sub(self.cfg.chrome_height).max(1),
            });
        }
        let mut ready = first.is_some();
        let mut ev = first.unwrap_or(SdlEvent { padding: [0; 128] });
        // SAFETY: `ev` tiene el tamaño y alineación exactos del `SDL_Event` de SDL3 (128 bytes).
        while ready || unsafe { SDL_PollEvent(&mut ev) } {
            ready = false;
            // SAFETY: Todos los miembros comparten el prefijo `kind: u32`.
            let kind = unsafe { ev.kind };
            match kind {
                SDL_EVENT_CLIPBOARD_UPDATE | SDL_EVENT_WINDOW_FOCUS_GAINED => {
                    self.clipboard_update = true;
                }
                SDL_EVENT_WINDOW_FOCUS_LOST => {
                    self.set_mouse_captured(false);
                }
                SDL_EVENT_QUIT => out.push(DisplayEvent::Quit),
                SDL_EVENT_DROP_FILE => {
                    if self.confirm_pending {
                        continue;
                    }
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_DROP_FILE`.
                    let data = unsafe { ev.drop.data };
                    if data.is_null() {
                        continue;
                    }
                    // SAFETY: Cadena UTF-8 NUL-terminated propiedad de SDL durante `SDL_PollEvent`.
                    if let Ok(path) = unsafe { CStr::from_ptr(data) }.to_str()
                        && !path.is_empty()
                        && path.len() <= crate::layout::MAX_DROPPED_PATH_BYTES
                    {
                        out.push(DisplayEvent::FileDropped(path.to_owned()));
                    }
                }
                SDL_EVENT_TEXT_EDITING => {
                    if self.confirm_pending || self.address_editing {
                        continue;
                    }
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_TEXT_EDITING`.
                    let edit = unsafe { ev.editing };
                    if edit.text.is_null() {
                        out.push(DisplayEvent::ImeCancel);
                        continue;
                    }
                    // SAFETY: Cadena válida propiedad de SDL durante `SDL_PollEvent`.
                    let raw = unsafe { CStr::from_ptr(edit.text) }.to_string_lossy();
                    match sanitize_ime_preedit(&raw, edit.start) {
                        Some((text, cursor_bytes)) => {
                            out.push(DisplayEvent::ImePreedit { text, cursor_bytes });
                        }
                        None => out.push(DisplayEvent::ImeCancel),
                    }
                }
                SDL_EVENT_TEXT_INPUT => {
                    if self.confirm_pending || self.popover_spec.is_some() {
                        continue;
                    }
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_TEXT_INPUT`; `text` apunta a UTF-8 NUL-terminated temporal.
                    let ptr = unsafe { ev.text.text };
                    if !ptr.is_null() {
                        // SAFETY: Cadena válida propiedad de SDL durante el bucle de `SDL_PollEvent`.
                        let raw = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
                        if self.address_editing {
                            if let Some(clean) = sanitize_address_text(&raw) {
                                out.push(DisplayEvent::AddressText(clean));
                            }
                        } else if let Some(clean) = sanitize_ime_commit(&raw) {
                            out.push(DisplayEvent::ImeCommit(clean));
                        }
                    }
                }
                SDL_EVENT_KEY_DOWN | SDL_EVENT_KEY_UP => {
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_KEY_*`.
                    let k = unsafe { ev.key };
                    if k.scancode == crate::SCANCODE_ESCAPE && k.down && self.mouse_captured {
                        self.set_mouse_captured(false);
                        continue;
                    }
                    if self.confirm_pending {
                        if let Some(mapped) = map_confirm_scancode_with_mods(
                            k.scancode,
                            k.down,
                            (k.r#mod & SDL_KMOD_SHIFT) != 0,
                        ) {
                            match mapped {
                                DisplayEvent::ModalFocusNext => self.cycle_modal_focus(false),
                                DisplayEvent::ModalFocusPrev => self.cycle_modal_focus(true),
                                DisplayEvent::HostConfirm
                                    if self.focused_modal == Some(ModalHit::Deny) =>
                                {
                                    out.push(DisplayEvent::HostDeny);
                                }
                                other => out.push(other),
                            }
                        }
                    } else if self.popover_spec.is_some() {
                        if k.down && k.scancode == crate::SCANCODE_ESCAPE {
                            out.push(DisplayEvent::CloseSecurityPopover);
                        }
                    } else if self.loading_spec.is_some() {
                        if k.down && k.scancode == crate::SCANCODE_ESCAPE {
                            out.push(DisplayEvent::HostDeny);
                        }
                    } else if self.address_editing {
                        if let Some(mapped) = map_address_scancode_full(
                            k.scancode,
                            k.down,
                            (k.r#mod & SDL_KMOD_CTRL) != 0,
                            (k.r#mod & SDL_KMOD_SHIFT) != 0,
                            (k.r#mod & SDL_KMOD_ALT) != 0,
                        ) {
                            out.push(mapped);
                        }
                    } else if (!k.repeat
                        || matches!(
                            k.scancode,
                            crate::SCANCODE_BACKSPACE
                                | crate::SCANCODE_RETURN
                                | crate::SCANCODE_DELETE
                        ))
                        && let Some(mapped) = map_shortcut_scancode_with_mods(
                            k.scancode,
                            k.down,
                            (k.r#mod & SDL_KMOD_CTRL) != 0,
                            (k.r#mod & SDL_KMOD_SHIFT) != 0,
                            (k.r#mod & SDL_KMOD_ALT) != 0,
                        )
                    {
                        out.push(mapped);
                    }
                }
                SDL_EVENT_MOUSE_MOTION => {
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_MOUSE_MOTION`.
                    let m = unsafe { ev.motion };
                    if self.mouse_captured {
                        let dx = relative_delta(m.xrel, &mut self.mouse_remainder.0);
                        let dy = relative_delta(m.yrel, &mut self.mouse_remainder.1);
                        if dx != 0 || dy != 0 {
                            out.push(DisplayEvent::Input(InputEvent::pointer_delta(dx, dy)));
                        }
                        continue;
                    }
                    let hit_ch = hit_test_chrome_with_alert(
                        self.cfg,
                        win_w,
                        tab_count,
                        self.has_alert,
                        m.x,
                        m.y,
                    );
                    self.hover_chrome = hit_ch;

                    if self.confirm_pending {
                        let mhit =
                            hit_test_confirm_modal(win_w, win_h, self.cfg.chrome_height, m.x, m.y);
                        self.hover_modal = mhit;
                        let cursor = if matches!(mhit, Some(ModalHit::Accept | ModalHit::Deny)) {
                            2
                        } else if matches!(hit_ch, Some(ChromeHit::AddressBar)) {
                            1
                        } else if hit_ch.is_some() {
                            2
                        } else {
                            0
                        };
                        self.apply_cursor(cursor);
                        continue;
                    }
                    if self.loading_spec.is_some() {
                        let mhit =
                            hit_test_loading_modal(win_w, win_h, self.cfg.chrome_height, m.x, m.y);
                        self.hover_modal = mhit;
                        let cursor = if mhit == Some(ModalHit::Deny) || hit_ch.is_some() {
                            2
                        } else {
                            0
                        };
                        self.apply_cursor(cursor);
                        continue;
                    }
                    self.hover_modal = None;

                    if let Some(spec) = &self.popover_spec {
                        let phit = spec.hit(win_w, win_h, self.cfg.chrome_height, m.x, m.y);
                        self.hover_popover = Some(phit);
                        let cursor = if !matches!(
                            phit,
                            SecurityPopoverHit::Card | SecurityPopoverHit::Outside
                        ) || hit_ch.is_some()
                        {
                            2
                        } else {
                            0
                        };
                        self.apply_cursor(cursor);
                        continue;
                    }
                    self.hover_popover = None;

                    if let Some(ref toast) = self.toast_spec {
                        let thit = hit_test_toast(
                            win_w,
                            win_h,
                            self.cfg.chrome_height,
                            toast.action_label.is_some(),
                            m.x,
                            m.y,
                        );
                        self.hover_toast = thit;
                        if thit.is_some() {
                            self.apply_cursor(
                                if matches!(thit, Some(ToastHit::Action | ToastHit::Close)) {
                                    2
                                } else {
                                    0
                                },
                            );
                            continue;
                        }
                    } else {
                        self.hover_toast = None;
                    }

                    if !self.popover_spec.is_some() && self.address_editing && self.address_dragging
                    {
                        self.apply_cursor(1);
                        out.push(DisplayEvent::AddressMouseDrag {
                            x: m.x.max(0.0).round() as u32,
                        });
                        continue;
                    }

                    let err_hit = if self.error_card_mode.0 {
                        hit_test_error_card(
                            win_w,
                            win_h,
                            self.cfg.chrome_height,
                            self.error_card_mode.0,
                            self.error_card_mode.1,
                            m.x,
                            m.y,
                        )
                    } else {
                        None
                    };
                    self.hover_error_card = err_hit;

                    let cursor = match hit_ch {
                        Some(ChromeHit::AddressBar) => 1,
                        Some(_) => 2,
                        None if err_hit.is_some() => 2,
                        None => 0,
                    };
                    self.apply_cursor(cursor);

                    if self.address_editing {
                        continue;
                    }
                    if let Some((gx, gy)) =
                        map_pointer_in_window(active_cfg, win_w, win_h, m.x, m.y)
                    {
                        out.push(DisplayEvent::Input(InputEvent::pointer(
                            gx,
                            gy,
                            PointerAction::Move,
                        )));
                    }
                }
                SDL_EVENT_MOUSE_BUTTON_DOWN | SDL_EVENT_MOUSE_BUTTON_UP => {
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_MOUSE_BUTTON_*`.
                    let b = unsafe { ev.button };
                    let Some(mapped_button) = map_mouse_button(b.button) else {
                        continue;
                    };
                    if self.mouse_captured && !self.confirm_pending && !self.address_editing {
                        let action = if b.down {
                            PointerAction::Down
                        } else {
                            PointerAction::Up
                        };
                        if let Ok(input_ev) = InputEvent::pointer_button(
                            active_cfg.width / 2,
                            active_cfg.height / 2,
                            action,
                            mapped_button,
                        ) {
                            out.push(DisplayEvent::Input(input_ev));
                        }
                        continue;
                    }
                    if b.button == SDL_BUTTON_MIDDLE {
                        if b.down
                            && let Some(ChromeHit::Tab(idx)) = hit_test_chrome_with_alert(
                                self.cfg,
                                win_w,
                                tab_count,
                                self.has_alert,
                                b.x,
                                b.y,
                            )
                        {
                            out.push(DisplayEvent::CloseTab(idx));
                            continue;
                        }
                        if !self.confirm_pending
                            && !self.address_editing
                            && let Some((gx, gy)) =
                                map_pointer_in_window(active_cfg, win_w, win_h, b.x, b.y)
                        {
                            let action = if b.down {
                                PointerAction::Down
                            } else {
                                PointerAction::Up
                            };
                            if let Ok(input_ev) =
                                InputEvent::pointer_button(gx, gy, action, mapped_button)
                            {
                                out.push(DisplayEvent::Input(input_ev));
                            }
                        }
                        continue;
                    }
                    if b.button != SDL_BUTTON_LEFT {
                        if !self.confirm_pending
                            && !self.address_editing
                            && let Some((gx, gy)) =
                                map_pointer_in_window(active_cfg, win_w, win_h, b.x, b.y)
                        {
                            let action = if b.down {
                                PointerAction::Down
                            } else {
                                PointerAction::Up
                            };
                            if let Ok(input_ev) =
                                InputEvent::pointer_button(gx, gy, action, mapped_button)
                            {
                                out.push(DisplayEvent::Input(input_ev));
                            }
                        }
                        continue;
                    }

                    let hit_ch = hit_test_chrome_with_alert(
                        self.cfg,
                        win_w,
                        tab_count,
                        self.has_alert,
                        b.x,
                        b.y,
                    );

                    if !b.down {
                        self.pressed_chrome = None;
                        if self.address_dragging {
                            self.address_dragging = false;
                            out.push(DisplayEvent::AddressMouseUp);
                            continue;
                        }
                        if self.confirm_pending {
                            let prev_pressed = self.pressed_modal.take();
                            let up_hit = hit_test_confirm_modal(
                                win_w,
                                win_h,
                                self.cfg.chrome_height,
                                b.x,
                                b.y,
                            );
                            if prev_pressed == up_hit {
                                match up_hit {
                                    Some(ModalHit::Accept) => out.push(DisplayEvent::HostConfirm),
                                    Some(ModalHit::Deny) => out.push(DisplayEvent::HostDeny),
                                    _ => {}
                                }
                            }
                            continue;
                        }
                        if self.loading_spec.is_some() {
                            let prev_pressed = self.pressed_modal.take();
                            let up_hit = hit_test_loading_modal(
                                win_w,
                                win_h,
                                self.cfg.chrome_height,
                                b.x,
                                b.y,
                            );
                            if prev_pressed == up_hit && up_hit == Some(ModalHit::Deny) {
                                out.push(DisplayEvent::HostDeny);
                            }
                            continue;
                        }
                    } else if let Some(hit) = hit_ch {
                        self.pressed_chrome = Some(hit);
                        if hit == ChromeHit::AddressBar && self.address_editing {
                            self.address_dragging = true;
                            out.push(DisplayEvent::AddressMouseDown {
                                x: b.x.max(0.0).round() as u32,
                                clicks: b.clicks.max(1),
                            });
                            continue;
                        }
                        out.push(match hit {
                            ChromeHit::Tab(idx) => DisplayEvent::SwitchTab(idx),
                            ChromeHit::CloseTab(idx) => DisplayEvent::CloseTab(idx),
                            ChromeHit::NewTab => DisplayEvent::NewTab,
                            ChromeHit::Airgap => DisplayEvent::ToggleAirgap,
                            ChromeHit::BackgroundPin => DisplayEvent::ToggleBackgroundPin,
                            ChromeHit::SecurityPill => DisplayEvent::ToggleSecurityPopover,
                            ChromeHit::Back => DisplayEvent::NavBack,
                            ChromeHit::Forward => DisplayEvent::NavForward,
                            ChromeHit::Reload => DisplayEvent::NavReload,
                            ChromeHit::AddressBar => DisplayEvent::FocusAddressBar,
                            ChromeHit::DismissAlert => DisplayEvent::DismissAlert,
                        });
                        continue;
                    }

                    if self.confirm_pending {
                        if b.down {
                            let mhit = hit_test_confirm_modal(
                                win_w,
                                win_h,
                                self.cfg.chrome_height,
                                b.x,
                                b.y,
                            );
                            self.pressed_modal = mhit;
                            if mhit == Some(ModalHit::Backdrop) {
                                self.modal_nudge_ms = Some(self.ticks_ms());
                            }
                        }
                        continue;
                    }
                    if self.loading_spec.is_some() {
                        if b.down {
                            self.pressed_modal = hit_test_loading_modal(
                                win_w,
                                win_h,
                                self.cfg.chrome_height,
                                b.x,
                                b.y,
                            );
                        }
                        continue;
                    }
                    if let Some(spec) = &self.popover_spec {
                        if b.down {
                            let phit = spec.hit(win_w, win_h, self.cfg.chrome_height, b.x, b.y);
                            match phit {
                                SecurityPopoverHit::Outside | SecurityPopoverHit::Close => {
                                    out.push(DisplayEvent::CloseSecurityPopover);
                                }
                                SecurityPopoverHit::Egress(mode) => {
                                    out.push(DisplayEvent::SetEgressMode(mode));
                                }
                                SecurityPopoverHit::ToggleBackgroundPin => {
                                    out.push(DisplayEvent::ToggleBackgroundPin);
                                }
                                SecurityPopoverHit::ToggleWasiLite => {
                                    out.push(DisplayEvent::ToggleWasiLite);
                                }
                                SecurityPopoverHit::ToggleComputeGpu => {
                                    out.push(DisplayEvent::ToggleComputeGpu);
                                }
                                SecurityPopoverHit::PurgeAot => {
                                    out.push(DisplayEvent::CloseSecurityPopover);
                                    out.push(DisplayEvent::PurgeAotCache);
                                }
                                SecurityPopoverHit::OpenGpuMenu => {
                                    out.push(DisplayEvent::OpenGpuMenu)
                                }
                                SecurityPopoverHit::GpuRow(i) => {
                                    out.push(DisplayEvent::SelectGpuRow(i))
                                }
                                SecurityPopoverHit::Card => {}
                            }
                        }
                        continue;
                    }
                    if let Some(ref toast) = self.toast_spec
                        && let Some(thit) = hit_test_toast(
                            win_w,
                            win_h,
                            self.cfg.chrome_height,
                            toast.action_label.is_some(),
                            b.x,
                            b.y,
                        )
                    {
                        if b.down {
                            match thit {
                                ToastHit::Close => out.push(DisplayEvent::DismissAlert),
                                ToastHit::Action => out.push(DisplayEvent::ToastAction),
                                ToastHit::Body => {}
                            }
                        }
                        continue;
                    }
                    if self.address_editing {
                        if b.down {
                            out.push(DisplayEvent::AddressCancel);
                        }
                        continue;
                    }
                    if b.down
                        && self.error_card_mode.0
                        && let Some(ehit) = hit_test_error_card(
                            win_w,
                            win_h,
                            self.cfg.chrome_height,
                            self.error_card_mode.0,
                            self.error_card_mode.1,
                            b.x,
                            b.y,
                        )
                    {
                        out.push(match ehit {
                            ErrorCardHit::Retry => DisplayEvent::ErrorCardRetry,
                            ErrorCardHit::AllowNetwork => DisplayEvent::ErrorCardAllowNetwork,
                        });
                        continue;
                    }
                    if let Some((gx, gy)) =
                        map_pointer_in_window(active_cfg, win_w, win_h, b.x, b.y)
                    {
                        let action = if b.down {
                            PointerAction::Down
                        } else {
                            PointerAction::Up
                        };
                        out.push(DisplayEvent::Input(InputEvent::pointer(gx, gy, action)));
                    }
                }
                SDL_EVENT_MOUSE_WHEEL => {
                    if self.confirm_pending || self.address_editing {
                        continue;
                    }
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_MOUSE_WHEEL`.
                    let w = unsafe { ev.wheel };
                    let in_content = self.mouse_captured
                        || map_pointer_in_window(active_cfg, win_w, win_h, w.mouse_x, w.mouse_y)
                            .is_some();
                    if in_content && let Some(input_ev) = map_wheel(w.y, w.direction) {
                        out.push(DisplayEvent::Input(input_ev));
                    }
                }
                SDL_EVENT_GAMEPAD_ADDED => {
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_GAMEPAD_ADDED`.
                    let dev = unsafe { ev.gamepad_device };
                    if let Some(slot) = self
                        .gamepads
                        .iter()
                        .position(|g| g.is_some_and(|(id, _)| id == dev.which))
                    {
                        out.push(DisplayEvent::GamepadConnected(slot as u8));
                    } else if let Some(slot) = self.gamepads.iter().position(|g| g.is_none()) {
                        let ptr = unsafe { SDL_OpenGamepad(dev.which) };
                        if !ptr.is_null() {
                            self.gamepads[slot] = Some((dev.which, ptr));
                            self.last_gamepad_axes[slot] = [0; 8];
                            out.push(DisplayEvent::GamepadConnected(slot as u8));
                        }
                    }
                }
                SDL_EVENT_GAMEPAD_REMOVED => {
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_GAMEPAD_REMOVED`.
                    let dev = unsafe { ev.gamepad_device };
                    if let Some(slot) = self
                        .gamepads
                        .iter()
                        .position(|g| g.is_some_and(|(id, _)| id == dev.which))
                        && let Some((_, ptr)) = self.gamepads[slot].take()
                    {
                        self.last_gamepad_axes[slot] = [0; 8];
                        unsafe { SDL_CloseGamepad(ptr) };
                        out.push(DisplayEvent::GamepadDisconnected(slot as u8));
                    }
                }
                SDL_EVENT_GAMEPAD_BUTTON_DOWN | SDL_EVENT_GAMEPAD_BUTTON_UP => {
                    if self.address_editing || self.confirm_pending {
                        continue;
                    }
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_GAMEPAD_BUTTON_*`.
                    let gb = unsafe { ev.gamepad_button };
                    if let Some(slot) = self
                        .gamepads
                        .iter()
                        .position(|g| g.is_some_and(|(id, _)| id == gb.which))
                        && let Ok(input_ev) = wasos_protocol::InputEvent::gamepad_button(
                            slot as u8, gb.button, gb.down,
                        )
                    {
                        out.push(DisplayEvent::Input(input_ev));
                    }
                }
                SDL_EVENT_GAMEPAD_AXIS_MOTION => {
                    if self.address_editing || self.confirm_pending {
                        continue;
                    }
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_GAMEPAD_AXIS_MOTION`.
                    let ga = unsafe { ev.gamepad_axis };
                    let value = crate::layout::normalize_gamepad_axis(ga.value);
                    let axis_idx = ga.axis as usize;
                    if let Some(slot) = self
                        .gamepads
                        .iter()
                        .position(|g| g.is_some_and(|(id, _)| id == ga.which))
                        && axis_idx < 8
                        && self.last_gamepad_axes[slot][axis_idx] != value
                        && let Ok(input_ev) =
                            wasos_protocol::InputEvent::gamepad_axis(slot as u8, ga.axis, value)
                    {
                        self.last_gamepad_axes[slot][axis_idx] = value;
                        out.push(DisplayEvent::Input(input_ev));
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub fn present(
        &mut self,
        tabs: &[ChromeTabBarItem],
        active_origin: &str,
        host_dialog: bool,
        rgba: &[u8],
    ) -> Result<(), DisplayError> {
        let bar = ChromeBarState {
            address_text: active_origin.to_owned(),
            address_editing: false,
            address_cursor: 0,
            host_dialog,
            egress_mode: wasos_protocol::EgressMode::Standard,
            background_pinned: false,
            badge: "LOCAL".to_owned(),
            alert: None,
            confirm_prompt: None,
        };
        self.present_browser(tabs, &bar, rgba)
    }

    pub fn present_browser(
        &mut self,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
        rgba: &[u8],
    ) -> Result<(), DisplayError> {
        self.present_browser_sized(tabs, bar, self.cfg.width, self.cfg.height, rgba)
    }

    pub fn present_browser_sized(
        &mut self,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
        fb_w: u32,
        fb_h: u32,
        rgba: &[u8],
    ) -> Result<(), DisplayError> {
        validate_sized_buffer(fb_w, fb_h, rgba.len())?;

        if (fb_w, fb_h) != (self.tex_w, self.tex_h) || self.texture.is_null() {
            // SAFETY: `self.renderer` es válido y se recrea la textura streaming al nuevo tamaño del guest.
            let next_tex = unsafe {
                SDL_CreateTexture(
                    self.renderer,
                    SDL_PIXELFORMAT_RGBA32,
                    SDL_TEXTUREACCESS_STREAMING,
                    fb_w as c_int,
                    fb_h as c_int,
                )
            };
            if next_tex.is_null() {
                return Err(DisplayError::RenderFailed);
            }
            // SAFETY: `next_tex` es nueva y `self.texture` previa sigue siendo propiedad exclusiva de `self`.
            unsafe {
                let _ = SDL_SetTextureScaleMode(next_tex, SDL_SCALEMODE_NEAREST);
                if !self.texture.is_null() {
                    SDL_DestroyTexture(self.texture);
                }
            }
            self.texture = next_tex;
            self.tex_w = fb_w;
            self.tex_h = fb_h;
        }
        self.content_w = fb_w;
        self.content_h = fb_h;

        let pitch = (fb_w * 4) as c_int;
        // SAFETY: `self.texture` corresponde a `(fb_w, fb_h)` y `rgba.len()` se verificó igual a `fb_w * fb_h * 4`.
        let updated = unsafe {
            SDL_UpdateTexture(
                self.texture,
                ptr::null(),
                rgba.as_ptr().cast::<c_void>(),
                pitch,
            )
        };
        if !updated {
            return Err(DisplayError::RenderFailed);
        }

        let (win_w_u32, win_h_u32) = self.current_window_size();
        let active_cfg = DisplayConfig {
            width: fb_w,
            height: fb_h,
            chrome_height: self.cfg.chrome_height,
            scale: 1,
        };
        let viewport = content_viewport(active_cfg, win_w_u32, win_h_u32);

        // SAFETY: `self.renderer` y `self.texture` están vivos durante `&mut self`.
        let rendered = unsafe {
            let mut ok = SDL_SetRenderDrawColor(self.renderer, 18, 22, 28, 255);
            ok &= SDL_RenderClear(self.renderer);
            if let Some(vp) = viewport {
                let content_rect = SdlFRect {
                    x: vp.x as f32,
                    y: vp.y as f32,
                    w: vp.w as f32,
                    h: vp.h as f32,
                };
                ok &= SDL_RenderTexture(self.renderer, self.texture, ptr::null(), &content_rect);
            }
            ok &= self.render_chrome(win_w_u32, tabs, bar);
            ok &= self.render_modal_overlay(win_w_u32, win_h_u32);
            ok &= self.render_isolation_border(win_w_u32, win_h_u32, bar.egress_mode);
            ok &= self.present_frame();
            ok
        };

        if rendered {
            Ok(())
        } else {
            Err(DisplayError::RenderFailed)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present_browser_composited(
        &mut self,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
        scene_w: u32,
        scene_h: u32,
        scene_rgba: &[u8],
        scene_dst: (u32, u32, u32, u32),
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), DisplayError> {
        if self.renderer.is_null() {
            return Err(DisplayError::RenderFailed);
        }
        let (win_w_u32, win_h_u32) = self.current_window_size();
        validate_sized_buffer(scene_w, scene_h, scene_rgba.len())?;
        validate_content_rect(win_w_u32, win_h_u32, self.cfg.chrome_height, scene_dst)?;
        if let Some((ow, oh, orgba, odst)) = overlay {
            validate_sized_buffer(ow, oh, orgba.len())?;
            validate_content_rect(win_w_u32, win_h_u32, self.cfg.chrome_height, odst)?;
        }

        if (scene_w, scene_h) != (self.tex_w, self.tex_h) || self.texture.is_null() {
            // SAFETY: `self.renderer` es válido y se recrea la textura streaming al nuevo tamaño de escena.
            let next_tex = unsafe {
                SDL_CreateTexture(
                    self.renderer,
                    SDL_PIXELFORMAT_RGBA32,
                    SDL_TEXTUREACCESS_STREAMING,
                    scene_w as c_int,
                    scene_h as c_int,
                )
            };
            if next_tex.is_null() {
                return Err(DisplayError::RenderFailed);
            }
            // SAFETY: `next_tex` es nueva; destruimos la anterior si existía.
            unsafe {
                let _ = SDL_SetTextureScaleMode(next_tex, SDL_SCALEMODE_NEAREST);
                if !self.texture.is_null() {
                    SDL_DestroyTexture(self.texture);
                }
            }
            self.texture = next_tex;
            self.tex_w = scene_w;
            self.tex_h = scene_h;
        }
        let scene_pitch = (scene_w * 4) as c_int;
        // SAFETY: `self.texture` corresponde a `(scene_w, scene_h)` y `scene_rgba.len()` está validado.
        if !unsafe {
            SDL_UpdateTexture(
                self.texture,
                ptr::null(),
                scene_rgba.as_ptr().cast::<c_void>(),
                scene_pitch,
            )
        } {
            return Err(DisplayError::RenderFailed);
        }

        let overlay_rect = if let Some((ow, oh, orgba, odst)) = overlay {
            if (ow, oh) != (self.overlay_w, self.overlay_h) || self.overlay_texture.is_null() {
                // SAFETY: `self.renderer` es válido y se recrea la textura de overlay RGBA.
                let next_ov = unsafe {
                    SDL_CreateTexture(
                        self.renderer,
                        SDL_PIXELFORMAT_RGBA32,
                        SDL_TEXTUREACCESS_STREAMING,
                        ow as c_int,
                        oh as c_int,
                    )
                };
                if next_ov.is_null() {
                    return Err(DisplayError::RenderFailed);
                }
                // SAFETY: `next_ov` es nueva; se habilita blend alfa para superponer sobre la escena.
                unsafe {
                    let _ = SDL_SetTextureBlendMode(next_ov, SDL_BLENDMODE_BLEND);
                    let _ = SDL_SetTextureScaleMode(next_ov, SDL_SCALEMODE_NEAREST);
                    if !self.overlay_texture.is_null() {
                        SDL_DestroyTexture(self.overlay_texture);
                    }
                }
                self.overlay_texture = next_ov;
                self.overlay_w = ow;
                self.overlay_h = oh;
            }
            let ov_pitch = (ow * 4) as c_int;
            // SAFETY: `self.overlay_texture` corresponde a `(ow, oh)` y `orgba.len()` está validado.
            if !unsafe {
                SDL_UpdateTexture(
                    self.overlay_texture,
                    ptr::null(),
                    orgba.as_ptr().cast::<c_void>(),
                    ov_pitch,
                )
            } {
                return Err(DisplayError::RenderFailed);
            }
            Some(SdlFRect {
                x: odst.0 as f32,
                y: odst.1 as f32,
                w: odst.2 as f32,
                h: odst.3 as f32,
            })
        } else {
            None
        };

        let dst_rect = SdlFRect {
            x: scene_dst.0 as f32,
            y: scene_dst.1 as f32,
            w: scene_dst.2 as f32,
            h: scene_dst.3 as f32,
        };
        // SAFETY: `self.renderer` y texturas activas son válidas. La barra confiable se dibuja al final.
        let rendered = unsafe {
            let mut ok = SDL_SetRenderDrawColor(self.renderer, 18, 22, 28, 255);
            ok &= SDL_RenderClear(self.renderer);
            ok &= SDL_RenderTexture(self.renderer, self.texture, ptr::null(), &dst_rect);
            if let Some(ref ov_rect) = overlay_rect {
                ok &= SDL_RenderTexture(self.renderer, self.overlay_texture, ptr::null(), ov_rect);
            }
            ok &= self.render_chrome(win_w_u32, tabs, bar);
            ok &= self.render_modal_overlay(win_w_u32, win_h_u32);
            ok &= self.render_isolation_border(win_w_u32, win_h_u32, bar.egress_mode);
            ok &= self.present_frame();
            ok
        };

        if rendered {
            Ok(())
        } else {
            Err(DisplayError::RenderFailed)
        }
    }

    fn destroy_dmabuf_resources(&mut self) {
        if !self.dmabuf_egl_image.is_null() {
            unsafe {
                let dpy = SDL_EGL_GetCurrentDisplay();
                let destroy_ptr = SDL_EGL_GetProcAddress(c"eglDestroyImageKHR".as_ptr());
                if !dpy.is_null() && !destroy_ptr.is_null() {
                    let egl_destroy: unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32 =
                        std::mem::transmute(destroy_ptr);
                    let _ = egl_destroy(dpy, self.dmabuf_egl_image);
                }
            }
            self.dmabuf_egl_image = ptr::null_mut();
        }
        if !self.dmabuf_texture.is_null() {
            unsafe {
                SDL_DestroyTexture(self.dmabuf_texture);
            }
            self.dmabuf_texture = ptr::null_mut();
        }
        self.dmabuf_gen = 0;
        self.dmabuf_size = (0, 0);
    }

    fn parse_drm_hex_u32(text: &str) -> Option<u32> {
        let trimmed = text.trim();
        let hex = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed);
        let value = u32::from_str_radix(hex, 16).ok()?;
        (value != 0).then_some(value)
    }

    fn read_drm_sysfs_ids(dev_path: &str) -> Option<(u32, u32)> {
        let node = dev_path.strip_prefix("/dev/dri/")?;
        if node.is_empty()
            || node.contains('/')
            || node.contains("..")
            || !node.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return None;
        }
        let base = format!("/sys/class/drm/{node}/device");
        let vendor = std::fs::read_to_string(format!("{base}/vendor")).ok()?;
        let device = std::fs::read_to_string(format!("{base}/device")).ok()?;
        Some((
            Self::parse_drm_hex_u32(&vendor)?,
            Self::parse_drm_hex_u32(&device)?,
        ))
    }

    unsafe fn query_egl_drm_id(&mut self, dpy: *mut c_void) -> Option<(u32, u32)> {
        if let Some(cached) = self.egl_drm_id {
            return cached;
        }
        const EGL_DEVICE_EXT: i32 = 0x322C;
        const EGL_DRM_RENDER_NODE_FILE_EXT: i32 = 0x3377;
        const EGL_DRM_DEVICE_FILE_EXT: i32 = 0x3233;

        let res = unsafe {
            let query_dpy_ptr = SDL_EGL_GetProcAddress(c"eglQueryDisplayAttribEXT".as_ptr());
            let query_dev_str_ptr = SDL_EGL_GetProcAddress(c"eglQueryDeviceStringEXT".as_ptr());
            if query_dpy_ptr.is_null() || query_dev_str_ptr.is_null() {
                None
            } else {
                let query_dpy: unsafe extern "C" fn(*mut c_void, i32, *mut isize) -> u32 =
                    std::mem::transmute(query_dpy_ptr);
                let query_dev_str: unsafe extern "C" fn(*mut c_void, i32) -> *const c_char =
                    std::mem::transmute(query_dev_str_ptr);
                let mut egl_dev: isize = 0;
                if query_dpy(dpy, EGL_DEVICE_EXT, &mut egl_dev) == 0 || egl_dev == 0 {
                    None
                } else {
                    let dev_ptr = egl_dev as *mut c_void;
                    let mut path_ptr = query_dev_str(dev_ptr, EGL_DRM_RENDER_NODE_FILE_EXT);
                    if path_ptr.is_null() {
                        path_ptr = query_dev_str(dev_ptr, EGL_DRM_DEVICE_FILE_EXT);
                    }
                    if path_ptr.is_null() {
                        None
                    } else {
                        std::ffi::CStr::from_ptr(path_ptr)
                            .to_str()
                            .ok()
                            .and_then(Self::read_drm_sysfs_ids)
                    }
                }
            }
        };
        self.egl_drm_id = Some(res);
        res
    }

    fn ensure_dmabuf_texture(
        &mut self,
        fd: i32,
        generation: u64,
        desc: wasos_protocol::GpuSharedSurfaceDesc,
    ) -> Result<(), DisplayError> {
        if self.dmabuf_gen == generation
            && self.dmabuf_size == (desc.width, desc.height)
            && !self.dmabuf_texture.is_null()
        {
            return Ok(());
        }
        if fd < 0
            || desc.width == 0
            || desc.height == 0
            || desc.width > 4096
            || desc.height > 4096
            || desc.stride < desc.width.saturating_mul(4)
            || desc.drm_vendor_id == 0
            || desc.drm_device_id == 0
        {
            return Err(DisplayError::InvalidConfig);
        }

        self.destroy_dmabuf_resources();

        const EGL_LINUX_DMA_BUF_EXT: u32 = 0x3270;
        const EGL_WIDTH: i32 = 0x3057;
        const EGL_HEIGHT: i32 = 0x3056;
        const EGL_LINUX_DRM_FOURCC_EXT: i32 = 0x3271;
        const EGL_DMA_BUF_PLANE0_FD_EXT: i32 = 0x3272;
        const EGL_DMA_BUF_PLANE0_OFFSET_EXT: i32 = 0x3273;
        const EGL_DMA_BUF_PLANE0_PITCH_EXT: i32 = 0x3274;
        const EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT: i32 = 0x3443;
        const EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT: i32 = 0x3444;
        const EGL_NONE: i32 = 0x3038;
        const GL_TEXTURE_2D: u32 = 0x0DE1;

        unsafe {
            let dpy = SDL_EGL_GetCurrentDisplay();
            if dpy.is_null() {
                return Err(DisplayError::Unavailable);
            }
            let Some((egl_vendor, egl_device)) = self.query_egl_drm_id(dpy) else {
                return Err(DisplayError::Unavailable);
            };
            if (egl_vendor, egl_device) != (desc.drm_vendor_id, desc.drm_device_id) {
                return Err(DisplayError::Unavailable);
            }
            let create_ptr = SDL_EGL_GetProcAddress(c"eglCreateImageKHR".as_ptr());
            let bind_ptr = SDL_GL_GetProcAddress(c"glBindTexture".as_ptr());
            let target_ptr = SDL_GL_GetProcAddress(c"glEGLImageTargetTexture2DOES".as_ptr());
            if create_ptr.is_null() || bind_ptr.is_null() || target_ptr.is_null() {
                return Err(DisplayError::Unavailable);
            }

            let tex = SDL_CreateTexture(
                self.renderer,
                SDL_PIXELFORMAT_RGBA32,
                SDL_TEXTUREACCESS_STATIC,
                desc.width as c_int,
                desc.height as c_int,
            );
            if tex.is_null() {
                return Err(DisplayError::RenderFailed);
            }
            let _ = SDL_SetTextureScaleMode(tex, SDL_SCALEMODE_NEAREST);
            let props = SDL_GetTextureProperties(tex);
            let mut gl_tex =
                SDL_GetNumberProperty(props, c"SDL.texture.opengl.texture".as_ptr(), 0);
            if gl_tex == 0 {
                gl_tex = SDL_GetNumberProperty(props, c"SDL.texture.opengles2.texture".as_ptr(), 0);
            }
            if gl_tex <= 0 {
                SDL_DestroyTexture(tex);
                return Err(DisplayError::Unavailable);
            }

            let mut attribs = vec![
                EGL_WIDTH,
                desc.width as i32,
                EGL_HEIGHT,
                desc.height as i32,
                EGL_LINUX_DRM_FOURCC_EXT,
                desc.drm_fourcc as i32,
                EGL_DMA_BUF_PLANE0_FD_EXT,
                fd,
                EGL_DMA_BUF_PLANE0_OFFSET_EXT,
                desc.offset as i32,
                EGL_DMA_BUF_PLANE0_PITCH_EXT,
                desc.stride as i32,
            ];
            if desc.modifier != wasos_protocol::DRM_FORMAT_MOD_INVALID {
                attribs.push(EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT);
                attribs.push((desc.modifier & 0xffff_ffff) as u32 as i32);
                attribs.push(EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT);
                attribs.push((desc.modifier >> 32) as u32 as i32);
            }
            attribs.push(EGL_NONE);

            let egl_create: unsafe extern "C" fn(
                *mut c_void,
                *mut c_void,
                u32,
                *mut c_void,
                *const i32,
            ) -> *mut c_void = std::mem::transmute(create_ptr);
            let mut egl_img = egl_create(
                dpy,
                ptr::null_mut(),
                EGL_LINUX_DMA_BUF_EXT,
                ptr::null_mut(),
                attribs.as_ptr(),
            );
            if egl_img.is_null() && desc.modifier == wasos_protocol::DRM_FORMAT_MOD_LINEAR {
                // Algunos drivers rechazan modifier=0 explícito en eglCreateImageKHR; reintentar sin modificador.
                let plain_attribs = [
                    EGL_WIDTH,
                    desc.width as i32,
                    EGL_HEIGHT,
                    desc.height as i32,
                    EGL_LINUX_DRM_FOURCC_EXT,
                    desc.drm_fourcc as i32,
                    EGL_DMA_BUF_PLANE0_FD_EXT,
                    fd,
                    EGL_DMA_BUF_PLANE0_OFFSET_EXT,
                    desc.offset as i32,
                    EGL_DMA_BUF_PLANE0_PITCH_EXT,
                    desc.stride as i32,
                    EGL_NONE,
                ];
                egl_img = egl_create(
                    dpy,
                    ptr::null_mut(),
                    EGL_LINUX_DMA_BUF_EXT,
                    ptr::null_mut(),
                    plain_attribs.as_ptr(),
                );
            }
            if egl_img.is_null() {
                SDL_DestroyTexture(tex);
                return Err(DisplayError::Unavailable);
            }

            let gl_bind: unsafe extern "C" fn(u32, u32) = std::mem::transmute(bind_ptr);
            let gl_egl_target: unsafe extern "C" fn(u32, *mut c_void) =
                std::mem::transmute(target_ptr);
            let get_err_ptr = SDL_GL_GetProcAddress(c"glGetError".as_ptr());
            let gl_get_error: Option<unsafe extern "C" fn() -> u32> = if get_err_ptr.is_null() {
                None
            } else {
                Some(std::mem::transmute(get_err_ptr))
            };
            if let Some(get_err) = gl_get_error {
                while get_err() != 0 {}
            }
            gl_bind(GL_TEXTURE_2D, gl_tex as u32);
            gl_egl_target(GL_TEXTURE_2D, egl_img);
            gl_bind(GL_TEXTURE_2D, 0);
            if let Some(get_err) = gl_get_error {
                let gl_err = get_err();
                if gl_err != 0 {
                    let destroy_ptr = SDL_EGL_GetProcAddress(c"eglDestroyImageKHR".as_ptr());
                    if !destroy_ptr.is_null() {
                        let egl_destroy: unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32 =
                            std::mem::transmute(destroy_ptr);
                        let _ = egl_destroy(dpy, egl_img);
                    }
                    SDL_DestroyTexture(tex);
                    return Err(DisplayError::Unavailable);
                }
            }

            self.dmabuf_texture = tex;
            self.dmabuf_egl_image = egl_img;
            self.dmabuf_gen = generation;
            self.dmabuf_size = (desc.width, desc.height);
        }
        Ok(())
    }

    /// Compone una escena compartida en VRAM (DMA-BUF) sin ninguna copia CPU (`SDL_UpdateTexture`)
    /// debajo del overlay opcional y la barra confiable del host.
    #[allow(clippy::too_many_arguments)]
    pub fn present_browser_dmabuf(
        &mut self,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
        fd: i32,
        generation: u64,
        desc: wasos_protocol::GpuSharedSurfaceDesc,
        scene_dst: (u32, u32, u32, u32),
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), DisplayError> {
        if self.renderer.is_null() {
            return Err(DisplayError::RenderFailed);
        }
        let (win_w_u32, win_h_u32) = self.current_window_size();
        validate_content_rect(win_w_u32, win_h_u32, self.cfg.chrome_height, scene_dst)?;
        if let Some((ow, oh, orgba, odst)) = overlay {
            validate_sized_buffer(ow, oh, orgba.len())?;
            validate_content_rect(win_w_u32, win_h_u32, self.cfg.chrome_height, odst)?;
        }

        self.ensure_dmabuf_texture(fd, generation, desc)?;

        let overlay_rect = if let Some((ow, oh, orgba, odst)) = overlay {
            if (ow, oh) != (self.overlay_w, self.overlay_h) || self.overlay_texture.is_null() {
                let next_ov = unsafe {
                    SDL_CreateTexture(
                        self.renderer,
                        SDL_PIXELFORMAT_RGBA32,
                        SDL_TEXTUREACCESS_STREAMING,
                        ow as c_int,
                        oh as c_int,
                    )
                };
                if next_ov.is_null() {
                    return Err(DisplayError::RenderFailed);
                }
                unsafe {
                    let _ = SDL_SetTextureBlendMode(next_ov, SDL_BLENDMODE_BLEND);
                    let _ = SDL_SetTextureScaleMode(next_ov, SDL_SCALEMODE_NEAREST);
                    if !self.overlay_texture.is_null() {
                        SDL_DestroyTexture(self.overlay_texture);
                    }
                }
                self.overlay_texture = next_ov;
                self.overlay_w = ow;
                self.overlay_h = oh;
            }
            let ov_pitch = (ow * 4) as c_int;
            if !unsafe {
                SDL_UpdateTexture(
                    self.overlay_texture,
                    ptr::null(),
                    orgba.as_ptr().cast::<c_void>(),
                    ov_pitch,
                )
            } {
                return Err(DisplayError::RenderFailed);
            }
            Some(SdlFRect {
                x: odst.0 as f32,
                y: odst.1 as f32,
                w: odst.2 as f32,
                h: odst.3 as f32,
            })
        } else {
            None
        };

        let dst_rect = SdlFRect {
            x: scene_dst.0 as f32,
            y: scene_dst.1 as f32,
            w: scene_dst.2 as f32,
            h: scene_dst.3 as f32,
        };
        let rendered = unsafe {
            let mut ok = SDL_SetRenderDrawColor(self.renderer, 18, 22, 28, 255);
            ok &= SDL_RenderClear(self.renderer);
            ok &= SDL_RenderTexture(self.renderer, self.dmabuf_texture, ptr::null(), &dst_rect);
            if let Some(ref ov_rect) = overlay_rect {
                ok &= SDL_RenderTexture(self.renderer, self.overlay_texture, ptr::null(), ov_rect);
            }
            ok &= self.render_chrome(win_w_u32, tabs, bar);
            ok &= self.render_modal_overlay(win_w_u32, win_h_u32);
            ok &= self.render_isolation_border(win_w_u32, win_h_u32, bar.egress_mode);
            ok &= self.present_frame();
            ok
        };

        if rendered {
            Ok(())
        } else {
            Err(DisplayError::RenderFailed)
        }
    }

    pub fn present_empty_browser(
        &mut self,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
        title: &str,
        lines: &[&str],
    ) -> Result<(), DisplayError> {
        let (win_w_u32, win_h_u32) = self.current_window_size();
        let content_h_u32 = win_h_u32.saturating_sub(self.cfg.chrome_height).max(1);
        let rgba = render_empty_content_rgba_with_state(
            win_w_u32.max(1),
            content_h_u32,
            title,
            lines,
            self.error_card_mode.0,
            self.error_card_mode.1,
            self.hover_error_card,
        );
        if (win_w_u32, content_h_u32) != self.empty_tex_size || self.empty_texture.is_null() {
            // SAFETY: `self.renderer` es válido y se recrea la textura de pantalla vacía.
            let next_tex = unsafe {
                SDL_CreateTexture(
                    self.renderer,
                    SDL_PIXELFORMAT_RGBA32,
                    SDL_TEXTUREACCESS_STREAMING,
                    win_w_u32.max(1) as c_int,
                    content_h_u32 as c_int,
                )
            };
            if next_tex.is_null() {
                return Err(DisplayError::RenderFailed);
            }
            unsafe {
                if !self.empty_texture.is_null() {
                    SDL_DestroyTexture(self.empty_texture);
                }
            }
            self.empty_texture = next_tex;
            self.empty_tex_size = (win_w_u32.max(1), content_h_u32);
        }
        let pitch = (win_w_u32.max(1) * 4) as c_int;
        let dst = SdlFRect {
            x: 0.0,
            y: self.cfg.chrome_height as f32,
            w: win_w_u32.max(1) as f32,
            h: content_h_u32 as f32,
        };

        // SAFETY: `self.renderer` y `self.empty_texture` están vivos durante `&mut self`.
        let rendered = unsafe {
            let mut ok = SDL_UpdateTexture(
                self.empty_texture,
                ptr::null(),
                rgba.as_ptr().cast::<c_void>(),
                pitch,
            );
            ok &= SDL_SetRenderDrawColor(self.renderer, 11, 14, 20, 255);
            ok &= SDL_RenderClear(self.renderer);
            ok &= SDL_RenderTexture(self.renderer, self.empty_texture, ptr::null(), &dst);
            ok &= self.render_chrome(win_w_u32, tabs, bar);
            ok &= self.render_modal_overlay(win_w_u32, win_h_u32);
            ok &= self.render_isolation_border(win_w_u32, win_h_u32, bar.egress_mode);
            ok &= self.present_frame();
            ok
        };

        if rendered {
            Ok(())
        } else {
            Err(DisplayError::RenderFailed)
        }
    }

    unsafe fn render_isolation_border(
        &mut self,
        win_w_u32: u32,
        win_h_u32: u32,
        egress_mode: wasos_protocol::EgressMode,
    ) -> bool {
        if egress_mode != wasos_protocol::EgressMode::Airgap {
            return true;
        }
        let chrome_h = self.cfg.chrome_height as f32;
        let w = win_w_u32 as f32;
        let h = win_h_u32 as f32;
        let content_h = (h - chrome_h).max(0.0);
        if w < 6.0 || content_h < 6.0 {
            return true;
        }
        let col = crate::theme::DARK_THEME.palette.danger_bg;
        let t = 2.5_f32;
        let rects = [
            SdlFRect {
                x: 0.0,
                y: chrome_h,
                w,
                h: t,
            },
            SdlFRect {
                x: 0.0,
                y: h - t,
                w,
                h: t,
            },
            SdlFRect {
                x: 0.0,
                y: chrome_h,
                w: t,
                h: content_h,
            },
            SdlFRect {
                x: w - t,
                y: chrome_h,
                w: t,
                h: content_h,
            },
        ];
        // SAFETY: `self.renderer` es válido durante `&mut self`.
        unsafe {
            let mut ok = SDL_SetRenderDrawColor(self.renderer, col[0], col[1], col[2], col[3]);
            for r in &rects {
                ok &= SDL_RenderFillRect(self.renderer, r);
            }
            ok
        }
    }

    unsafe fn render_chrome(
        &mut self,
        win_w_u32: u32,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
    ) -> bool {
        let w = win_w_u32.max(1);
        let h = self.cfg.chrome_height.max(1);
        let ui = self.current_chrome_ui_state();
        let next_key = ChromeRenderKey::from_state(w, h, tabs, bar, &ui);
        let need_upload = (w, h) != self.chrome_tex_size
            || self.chrome_texture.is_null()
            || self.chrome_key.as_ref() != Some(&next_key);
        if need_upload {
            let rgba = render_chrome_rgba_with_ui(w, h, tabs, bar, &ui);
            if (w, h) != self.chrome_tex_size || self.chrome_texture.is_null() {
                // SAFETY: `self.renderer` es válido y se recrea la textura del cromo al nuevo tamaño.
                let next_tex = unsafe {
                    SDL_CreateTexture(
                        self.renderer,
                        SDL_PIXELFORMAT_RGBA32,
                        SDL_TEXTUREACCESS_STREAMING,
                        w as c_int,
                        h as c_int,
                    )
                };
                if next_tex.is_null() {
                    return false;
                }
                unsafe {
                    let _ = SDL_SetTextureScaleMode(next_tex, SDL_SCALEMODE_NEAREST);
                    if !self.chrome_texture.is_null() {
                        SDL_DestroyTexture(self.chrome_texture);
                    }
                }
                self.chrome_texture = next_tex;
                self.chrome_tex_size = (w, h);
            }
            let pitch = (w * 4) as c_int;
            // SAFETY: `self.chrome_texture` coincide con `(w, h)` y `rgba.len() == w * h * 4`.
            if !unsafe {
                SDL_UpdateTexture(
                    self.chrome_texture,
                    ptr::null(),
                    rgba.as_ptr().cast::<c_void>(),
                    pitch,
                )
            } {
                return false;
            }
            self.chrome_key = Some(next_key);
        }
        let dst = SdlFRect {
            x: 0.0,
            y: 0.0,
            w: w as f32,
            h: h as f32,
        };
        // SAFETY: `self.chrome_texture` coincide con `(w, h)` y ya contiene el último estado válido.
        unsafe { SDL_RenderTexture(self.renderer, self.chrome_texture, ptr::null(), &dst) }
    }

    unsafe fn render_modal_overlay(&mut self, win_w_u32: u32, win_h_u32: u32) -> bool {
        let w = win_w_u32.max(1);
        let content_h = win_h_u32.saturating_sub(self.cfg.chrome_height).max(1);
        let rgba = if let Some(ref spec) = self.modal_spec {
            let now = self.ticks_ms();
            let ui = self.current_modal_ui_state(now);
            render_confirm_modal_rgba_focused(w, content_h, spec, &ui, self.focused_modal)
        } else if let Some(ref spec) = self.loading_spec {
            render_loading_modal_rgba(
                w,
                content_h,
                spec,
                self.hover_modal == Some(ModalHit::Deny),
                self.pressed_modal == Some(ModalHit::Deny),
            )
        } else {
            return unsafe { self.render_popover_and_toast(win_w_u32, win_h_u32) };
        };
        if (w, content_h) != self.modal_tex_size || self.modal_texture.is_null() {
            // SAFETY: `self.renderer` es válido y se recrea la textura del overlay modal con alfa.
            let next_tex = unsafe {
                SDL_CreateTexture(
                    self.renderer,
                    SDL_PIXELFORMAT_RGBA32,
                    SDL_TEXTUREACCESS_STREAMING,
                    w as c_int,
                    content_h as c_int,
                )
            };
            if next_tex.is_null() {
                return false;
            }
            unsafe {
                let _ = SDL_SetTextureBlendMode(next_tex, SDL_BLENDMODE_BLEND);
                if !self.modal_texture.is_null() {
                    SDL_DestroyTexture(self.modal_texture);
                }
            }
            self.modal_texture = next_tex;
            self.modal_tex_size = (w, content_h);
        }
        let pitch = (w * 4) as c_int;
        let dst = SdlFRect {
            x: 0.0,
            y: self.cfg.chrome_height as f32,
            w: w as f32,
            h: content_h as f32,
        };
        // SAFETY: `self.modal_texture` coincide con `(w, content_h)` y `rgba.len() == w * content_h * 4`.
        unsafe {
            let mut ok = SDL_UpdateTexture(
                self.modal_texture,
                ptr::null(),
                rgba.as_ptr().cast::<c_void>(),
                pitch,
            );
            ok &= SDL_RenderTexture(self.renderer, self.modal_texture, ptr::null(), &dst);
            ok
        }
    }

    unsafe fn render_popover_and_toast(&mut self, win_w_u32: u32, win_h_u32: u32) -> bool {
        let mut ok = true;
        if let Some(ref spec) = self.popover_spec
            && let Some(layout) =
                security_popover_layout(win_w_u32, win_h_u32, self.cfg.chrome_height)
        {
            let pw = layout.rect.w.round().max(1.0) as u32;
            let ph = layout.rect.h.round().max(1.0) as u32;
            let key = (spec.clone(), self.hover_popover);
            let need_upload = (pw, ph) != self.popover_tex_size
                || self.popover_texture.is_null()
                || self.popover_key.as_ref() != Some(&key);
            if need_upload {
                let rgba = render_security_popover_rgba_default(&layout, spec, self.hover_popover);
                if (pw, ph) != self.popover_tex_size || self.popover_texture.is_null() {
                    let next = unsafe {
                        SDL_CreateTexture(
                            self.renderer,
                            SDL_PIXELFORMAT_RGBA32,
                            SDL_TEXTUREACCESS_STREAMING,
                            pw as c_int,
                            ph as c_int,
                        )
                    };
                    if next.is_null() {
                        return false;
                    }
                    unsafe {
                        let _ = SDL_SetTextureBlendMode(next, SDL_BLENDMODE_BLEND);
                        if !self.popover_texture.is_null() {
                            SDL_DestroyTexture(self.popover_texture);
                        }
                    }
                    self.popover_texture = next;
                    self.popover_tex_size = (pw, ph);
                }
                let updated = unsafe {
                    SDL_UpdateTexture(
                        self.popover_texture,
                        ptr::null(),
                        rgba.as_ptr().cast::<c_void>(),
                        (pw * 4) as c_int,
                    )
                };
                if !updated {
                    return false;
                }
                self.popover_key = Some(key);
            }
            let dst = SdlFRect {
                x: layout.rect.x,
                y: layout.rect.y,
                w: layout.rect.w,
                h: layout.rect.h,
            };
            ok &= unsafe {
                SDL_RenderTexture(self.renderer, self.popover_texture, ptr::null(), &dst)
            };
            return ok;
        }
        if let Some(ref spec) = self.toast_spec
            && let Some(layout) = toast_layout(
                win_w_u32,
                win_h_u32,
                self.cfg.chrome_height,
                spec.action_label.is_some(),
            )
        {
            let tw = layout.rect.w.round().max(1.0) as u32;
            let th = layout.rect.h.round().max(1.0) as u32;
            let key = (spec.clone(), self.hover_toast);
            let need_upload = (tw, th) != self.toast_tex_size
                || self.toast_texture.is_null()
                || self.toast_key.as_ref() != Some(&key);
            if need_upload {
                let rgba = render_toast_rgba_default(tw, th, spec, self.hover_toast);
                if (tw, th) != self.toast_tex_size || self.toast_texture.is_null() {
                    let next = unsafe {
                        SDL_CreateTexture(
                            self.renderer,
                            SDL_PIXELFORMAT_RGBA32,
                            SDL_TEXTUREACCESS_STREAMING,
                            tw as c_int,
                            th as c_int,
                        )
                    };
                    if next.is_null() {
                        return false;
                    }
                    unsafe {
                        let _ = SDL_SetTextureBlendMode(next, SDL_BLENDMODE_BLEND);
                        if !self.toast_texture.is_null() {
                            SDL_DestroyTexture(self.toast_texture);
                        }
                    }
                    self.toast_texture = next;
                    self.toast_tex_size = (tw, th);
                }
                let updated = unsafe {
                    SDL_UpdateTexture(
                        self.toast_texture,
                        ptr::null(),
                        rgba.as_ptr().cast::<c_void>(),
                        (tw * 4) as c_int,
                    )
                };
                if !updated {
                    return false;
                }
                self.toast_key = Some(key);
            }
            let dst = SdlFRect {
                x: layout.rect.x,
                y: layout.rect.y,
                w: layout.rect.w,
                h: layout.rect.h,
            };
            ok &=
                unsafe { SDL_RenderTexture(self.renderer, self.toast_texture, ptr::null(), &dst) };
        }
        ok
    }

    pub fn show_open_file_dialog(&self) -> NativeFileDialogHandle {
        let result = Arc::new(Mutex::new(None));
        let raw = Arc::into_raw(Arc::clone(&result))
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `raw` transfiere la propiedad del clon de `Arc` al callback único de SDL3;
        // `self.window` es válido durante la llamada.
        unsafe {
            SDL_ShowOpenFileDialog(
                Some(native_file_dialog_callback),
                raw,
                self.window,
                ptr::null(),
                0,
                ptr::null(),
                false,
            );
        }
        NativeFileDialogHandle { result }
    }

    pub fn show_save_file_dialog(&self) -> NativeFileDialogHandle {
        let result = Arc::new(Mutex::new(None));
        let raw = Arc::into_raw(Arc::clone(&result))
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `raw` transfiere la propiedad del clon de `Arc` al callback único de SDL3;
        // `self.window` es válido durante la llamada.
        unsafe {
            SDL_ShowSaveFileDialog(
                Some(native_file_dialog_callback),
                raw,
                self.window,
                ptr::null(),
                0,
                ptr::null(),
            );
        }
        NativeFileDialogHandle { result }
    }

    pub fn show_open_folder_dialog(&self) -> NativeFileDialogHandle {
        let result = Arc::new(Mutex::new(None));
        let raw = Arc::into_raw(Arc::clone(&result))
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `raw` transfiere la propiedad del clon de `Arc` al callback único de SDL3;
        // `self.window` es válido durante la llamada.
        unsafe {
            SDL_ShowOpenFolderDialog(
                Some(native_file_dialog_callback),
                raw,
                self.window,
                ptr::null(),
                false,
            );
        }
        NativeFileDialogHandle { result }
    }

    /// Devuelve el intervalo confirmado por SDL.
    pub fn configure_vsync(&mut self, enabled: bool, measure: bool) -> Option<i32> {
        if self.renderer.is_null() {
            return None;
        }
        self.present_us = measure.then_some(0);
        let mut actual = 0;
        // SAFETY: renderer vivo y salida de tipo int en el hilo propietario.
        unsafe {
            let set = SDL_SetRenderVSync(self.renderer, i32::from(enabled));
            (SDL_GetRenderVSync(self.renderer, &mut actual) && set).then_some(actual)
        }
    }

    fn present_frame(&mut self) -> bool {
        let start = self.present_us.map(|_| std::time::Instant::now());
        // SAFETY: el renderer pertenece a la ventana viva.
        let ok = unsafe { SDL_RenderPresent(self.renderer) };
        self.present_us = start.map(|t| t.elapsed().as_micros() as u64);
        ok
    }

    /// Duración de la última presentación si se está midiendo.
    pub fn present_us(&self) -> Option<u64> {
        self.present_us
    }

    /// Frecuencia del monitor actual, o cero si SDL no la conoce.
    pub fn refresh_hz(&self) -> f32 {
        // SAFETY: ventana viva en el hilo de vídeo. Copiar el dato sin retener el modo.
        unsafe {
            let display = SDL_GetDisplayForWindow(self.window);
            if display == 0 {
                return 0.0;
            }
            SDL_GetCurrentDisplayMode(display)
                .as_ref()
                .map_or(0.0, |mode| mode.refresh_rate)
        }
    }

    pub fn ticks_ms(&self) -> u64 {
        // SAFETY: Consulta monotónica sin efectos secundarios en SDL3.
        unsafe { SDL_GetTicks() }
    }

    pub fn delay_ms(&self, ms: u32) {
        // SAFETY: Espera acotada proporcionada por SDL3.
        unsafe { SDL_Delay(ms) };
    }
}

impl Drop for SdlWindow {
    fn drop(&mut self) {
        // SAFETY: Destruye los punteros no nulos en orden inverso a su creación exactamente una vez.
        unsafe {
            for slot in &mut self.gamepads {
                if let Some((_, ptr)) = slot.take() {
                    SDL_CloseGamepad(ptr);
                }
            }
            if !self.overlay_texture.is_null() {
                SDL_DestroyTexture(self.overlay_texture);
            }
            if !self.chrome_texture.is_null() {
                SDL_DestroyTexture(self.chrome_texture);
            }
            if !self.modal_texture.is_null() {
                SDL_DestroyTexture(self.modal_texture);
            }
            if !self.toast_texture.is_null() {
                SDL_DestroyTexture(self.toast_texture);
            }
            if !self.popover_texture.is_null() {
                SDL_DestroyTexture(self.popover_texture);
            }
            if !self.empty_texture.is_null() {
                SDL_DestroyTexture(self.empty_texture);
            }
            if !self.cursor_default.is_null() {
                SDL_DestroyCursor(self.cursor_default);
            }
            if !self.cursor_text.is_null() {
                SDL_DestroyCursor(self.cursor_text);
            }
            if !self.cursor_pointer.is_null() {
                SDL_DestroyCursor(self.cursor_pointer);
            }
            self.destroy_dmabuf_resources();
            if !self.texture.is_null() {
                SDL_DestroyTexture(self.texture);
            }
            if !self.renderer.is_null() {
                SDL_DestroyRenderer(self.renderer);
            }
            SDL_DestroyWindow(self.window);
            SDL_Quit();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn relative_motion_accumulates_fractions() {
        let mut remainder = 0.0;
        let sum: i32 = (0..10)
            .map(|_| super::relative_delta(0.4, &mut remainder))
            .sum();
        assert_eq!(sum, 4);
    }

    #[test]
    fn relative_motion_reversal_and_capture_reset() {
        let mut remainder = 0.0;
        assert_eq!(super::relative_delta(-0.4, &mut remainder), 0);
        assert_eq!(super::relative_delta(0.4, &mut remainder), 0);
        assert_eq!(super::relative_delta(-0.4, &mut remainder), 0);
        remainder = 0.0;
        assert_eq!(super::relative_delta(-0.4, &mut remainder), 0);
        assert_eq!(super::relative_delta(-0.4, &mut remainder), -1);
    }

    use super::*;

    #[test]
    fn gpu_menu_sdl_clicks() {
        if std::env::var_os("WASOS_GPU_MENU_TEST").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "sdl::tests::gpu_menu_sdl_clicks"])
                .env("WASOS_GPU_MENU_TEST", "1")
                .env("SDL_VIDEO_DRIVER", "dummy")
                .env("SDL_RENDER_DRIVER", "software")
                .env("SDL_JOYSTICK_DISABLED", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let cfg = DisplayConfig::new(800, 532, 68, 1).unwrap();
        let mut window = SdlWindow::open("GPU", cfg).unwrap();
        window.poll_events(1);
        let mut spec = SecurityPopoverSpec {
            origin_display: String::new(),
            connection_label: String::new(),
            hash_short: String::new(),
            egress_mode: wasos_protocol::EgressMode::Standard,
            background_pinned: false,
            local_ports: vec![],
            fs_grants: 0,
            wasi_lite_enabled: false,
            compute_gpu_enabled: false,
            aot_cache_enabled: false,
            gpu_available: true,
            gpu_rows: None,
        };
        let click = |window: &mut SdlWindow, x, y| {
            let mut ev = SdlEvent { padding: [0; 128] };
            ev.button = SdlMouseButtonEvent {
                kind: SDL_EVENT_MOUSE_BUTTON_DOWN,
                reserved: 0,
                timestamp: 0,
                window_id: 0,
                which: 0,
                button: SDL_BUTTON_LEFT,
                down: true,
                clicks: 1,
                padding: 0,
                x,
                y,
            };
            window.collect_events(1, Some(ev))
        };
        window.set_security_popover(Some(spec.clone()));
        assert_eq!(click(&mut window, 240.0, 95.0), [DisplayEvent::OpenGpuMenu]);
        spec.gpu_rows = Some(vec!["Automática".into(), "Rendimiento".into()]);
        window.set_security_popover(Some(spec));
        assert_eq!(
            click(&mut window, 120.0, 189.0),
            [DisplayEvent::SelectGpuRow(1)]
        );
        assert_eq!(
            click(&mut window, 720.0, 300.0),
            [DisplayEvent::CloseSecurityPopover]
        );
    }

    #[test]
    fn clipboard_update_coalesces_attack() {
        if std::env::var_os("WASOS_PERF05_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "sdl::tests::clipboard_update_coalesces_attack"])
                .env("WASOS_PERF05_CHILD", "1")
                .env("SDL_VIDEO_DRIVER", "dummy")
                .env("SDL_RENDER_DRIVER", "software")
                .env("SDL_JOYSTICK_DISABLED", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        unsafe extern "C" {
            fn SDL_PushEvent(event: *mut SdlEvent) -> bool;
        }
        let cfg = DisplayConfig::new(320, 200, 56, 1).unwrap();
        let mut window = SdlWindow::open("PERF05", cfg).unwrap();
        window.poll_events(1);
        assert!(window.take_clipboard_update());
        for _ in 0..120 {
            window.poll_events(1);
            assert!(!window.take_clipboard_update());
        }
        for kind in [0x900, 0x20f] {
            for _ in 0..64 {
                let mut ev = SdlEvent { padding: [0; 128] };
                ev.kind = kind;
                // SAFETY: SDL copia el evento inicializado, sin punteros de datos.
                assert!(unsafe { SDL_PushEvent(&mut ev) });
            }
            window.poll_events(1);
            assert!(window.take_clipboard_update());
            assert!(!window.take_clipboard_update());
        }
    }

    #[test]
    fn idle_preserves_quit() {
        // Aislar el subsistema global de SDL y no abrir una ventana física en CI.
        if std::env::var_os("WASOS_PERF01_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "sdl::tests::idle_preserves_quit"])
                .env("WASOS_PERF01_CHILD", "1")
                .env("SDL_VIDEO_DRIVER", "dummy")
                .env("SDL_RENDER_DRIVER", "software")
                .env("SDL_JOYSTICK_DISABLED", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        unsafe extern "C" {
            fn SDL_PushEvent(event: *mut SdlEvent) -> bool;
        }
        let cfg = DisplayConfig::new(320, 200, 56, 1).unwrap();
        let mut window = SdlWindow::open("PERF01", cfg).unwrap();
        window.poll_events(1);
        assert_eq!(window.wait_events(1, 10), None);
        let mut quit = SdlEvent { padding: [0; 128] };
        quit.kind = SDL_EVENT_QUIT;
        // SAFETY: SDL copia el evento de cierre inicializado durante esta llamada.
        assert!(unsafe { SDL_PushEvent(&mut quit) });
        assert_eq!(window.wait_events(1, 250), Some(vec![DisplayEvent::Quit]));
        assert!(window.poll_events(1).is_empty());
    }

    #[test]
    fn set_content_size_recreates_texture_on_resize() {
        if std::env::var_os("WASOS_RESIZE_TEX_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "sdl::tests::set_content_size_recreates_texture_on_resize",
                ])
                .env("WASOS_RESIZE_TEX_CHILD", "1")
                .env("SDL_VIDEO_DRIVER", "dummy")
                .env("SDL_RENDER_DRIVER", "software")
                .env("SDL_JOYSTICK_DISABLED", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let cfg = DisplayConfig::new(320, 200, 56, 1).unwrap();
        let mut window = SdlWindow::open("RESIZE", cfg).unwrap();
        let old_tex = window.texture;
        window.set_content_size(240, 160);
        assert_eq!(window.tex_w, 320);
        assert_eq!(window.tex_h, 200);
        assert_eq!(window.content_w, 240);
        assert_eq!(window.content_h, 160);
        let tabs = [ChromeTabBarItem {
            label: "T".to_owned(),
            active: true,
        }];
        let bar = ChromeBarState {
            address_text: "local:test".to_owned(),
            address_editing: false,
            address_cursor: 0,
            host_dialog: false,
            egress_mode: wasos_protocol::EgressMode::Standard,
            background_pinned: false,
            badge: String::new(),
            alert: None,
            confirm_prompt: None,
        };
        let scene = vec![0u8; 240 * 160 * 4];
        window
            .present_browser_composited(&tabs, &bar, 240, 160, &scene, (0, 56, 240, 160), None)
            .unwrap();
        assert_eq!(window.tex_w, 240);
        assert_eq!(window.tex_h, 160);
        assert_ne!(window.texture, old_tex);
    }
}
