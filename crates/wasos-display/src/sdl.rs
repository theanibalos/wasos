use crate::layout::{
    CHROME_NEW_TAB_WIDTH, CHROME_TAB_CLOSE_MIN_TAB_WIDTH, CHROME_TAB_CLOSE_WIDTH,
    CHROME_TABS_START_X, ChromeHit, chrome_tab_slot_width, content_viewport,
    format_address_with_cursor, hit_test_chrome, map_address_scancode, map_confirm_scancode,
    map_pointer_in_window, map_shortcut_scancode, map_wheel, new_tab_button_x,
    sanitize_address_text, sanitize_ime_commit, sanitize_ime_preedit, validate_sized_buffer,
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
const SDL_TEXTUREACCESS_STREAMING: c_int = 1;
const SDL_SCALEMODE_NEAREST: c_int = 0;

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
const SDL_BUTTON_LEFT: u8 = 1;
const SDL_KMOD_CTRL: u16 = 0x00C0;

enum SdlWindowRaw {}
enum SdlRendererRaw {}
enum SdlTextureRaw {}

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
    padding: [u8; 128],
}

#[link(name = "SDL3")]
unsafe extern "C" {
    fn SDL_Init(flags: u32) -> bool;
    fn SDL_InitSubSystem(flags: u32) -> bool;
    fn SDL_Quit();
    fn SDL_OpenGamepad(instance_id: u32) -> *mut SdlGamepadRaw;
    fn SDL_CloseGamepad(gamepad: *mut SdlGamepadRaw);
    fn SDL_CreateWindow(title: *const c_char, w: c_int, h: c_int, flags: u64) -> *mut SdlWindowRaw;
    fn SDL_CreateWindowAndRenderer(
        title: *const c_char,
        width: c_int,
        height: c_int,
        window_flags: u64,
        window: *mut *mut SdlWindowRaw,
        renderer: *mut *mut SdlRendererRaw,
    ) -> bool;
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
    fn SDL_SetRenderVSync(renderer: *mut SdlRendererRaw, vsync: c_int) -> bool;
    fn SDL_CreateTexture(
        renderer: *mut SdlRendererRaw,
        format: u32,
        access: c_int,
        w: c_int,
        h: c_int,
    ) -> *mut SdlTextureRaw;
    fn SDL_SetTextureScaleMode(texture: *mut SdlTextureRaw, scale_mode: c_int) -> bool;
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
    fn SDL_RenderDebugText(
        renderer: *mut SdlRendererRaw,
        x: f32,
        y: f32,
        text: *const c_char,
    ) -> bool;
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
    fn SDL_GetTicks() -> u64;
    fn SDL_Delay(ms: u32);
}

fn c_text(raw: &str) -> CString {
    let clean: Vec<u8> = raw.bytes().map(|b| if b == 0 { b' ' } else { b }).collect();
    CString::new(clean).unwrap_or_else(|_| CString::new("").unwrap())
}

/// Ventana nativa SDL3 GPU con cromo confiable del host y textura streaming RGBA.
pub struct SdlWindow {
    cfg: DisplayConfig,
    window: *mut SdlWindowRaw,
    renderer: *mut SdlRendererRaw,
    texture: *mut SdlTextureRaw,
    tex_w: u32,
    tex_h: u32,
    last_win_size: (u32, u32),
    address_editing: bool,
    confirm_pending: bool,
    fullscreen: bool,
    gamepads: [Option<(u32, *mut SdlGamepadRaw)>; 4],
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

        let mut window = ptr::null_mut();
        let mut renderer = ptr::null_mut();
        // SAFETY: `window` y `renderer` son punteros de salida válidos; en fallo se llama a `SDL_Quit`.
        let created = unsafe {
            SDL_CreateWindowAndRenderer(
                c_title.as_ptr(),
                cfg.window_width() as c_int,
                cfg.window_height() as c_int,
                SDL_WINDOW_RESIZABLE,
                &mut window,
                &mut renderer,
            )
        };
        if !created || window.is_null() || renderer.is_null() {
            // SAFETY: Limpia recursos SDL tras fallo parcial.
            unsafe {
                if !renderer.is_null() {
                    SDL_DestroyRenderer(renderer);
                }
                if !window.is_null() {
                    SDL_DestroyWindow(window);
                }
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

        // SAFETY: Escalado nearest-neighbor sobre `texture` válida.
        unsafe {
            let _ = SDL_SetTextureScaleMode(texture, SDL_SCALEMODE_NEAREST);
            let _ = SDL_StartTextInput(window);
        }

        Ok(Self {
            cfg,
            window,
            renderer,
            texture,
            tex_w: cfg.width,
            tex_h: cfg.height,
            last_win_size: (cfg.window_width(), cfg.window_height()),
            address_editing: false,
            confirm_pending: false,
            fullscreen: false,
            gamepads: [None; 4],
        })
    }

    pub fn open_gpu_window(title: &str, cfg: DisplayConfig) -> Result<Self, DisplayError> {
        let cfg = DisplayConfig::new(cfg.width, cfg.height, cfg.chrome_height, cfg.scale)?;
        let c_title = c_text(title);

        // SAFETY: Llamada FFI directa a SDL3 inicializando vídeo en el hilo principal.
        if !unsafe { SDL_Init(SDL_INIT_VIDEO) } {
            return Err(DisplayError::InitFailed);
        }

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
        unsafe {
            let _ = SDL_SetWindowMinimumSize(window, 320, (cfg.chrome_height + 200) as c_int);
            let _ = SDL_StartTextInput(window);
        }

        Ok(Self {
            cfg,
            window,
            renderer: ptr::null_mut(),
            texture: ptr::null_mut(),
            tex_w: cfg.width,
            tex_h: cfg.height,
            last_win_size: (cfg.window_width(), cfg.window_height()),
            address_editing: false,
            confirm_pending: false,
            fullscreen: false,
            gamepads: [None; 4],
        })
    }

    pub fn set_content_size(&mut self, width: u32, height: u32) {
        self.tex_w = width.max(1);
        self.tex_h = height.max(1);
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
        self.confirm_pending = pending;
    }

    pub fn content_size(&self) -> (u32, u32) {
        let (win_w, win_h) = self.current_window_size();
        (win_w, win_h.saturating_sub(self.cfg.chrome_height).max(1))
    }

    pub fn set_address_editing(&mut self, editing: bool) {
        self.address_editing = editing;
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
            width: self.tex_w,
            height: self.tex_h,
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
                SDL_EVENT_QUIT => out.push(DisplayEvent::Quit),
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
                    if self.confirm_pending {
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
                    if self.confirm_pending {
                        if let Some(mapped) = map_confirm_scancode(k.scancode, k.down) {
                            out.push(mapped);
                        }
                    } else if self.address_editing {
                        if let Some(mapped) = map_address_scancode(k.scancode, k.down) {
                            out.push(mapped);
                        }
                    } else if (!k.repeat
                        || matches!(
                            k.scancode,
                            crate::SCANCODE_BACKSPACE | crate::SCANCODE_RETURN
                        ))
                        && let Some(mapped) = map_shortcut_scancode(
                            k.scancode,
                            k.down,
                            (k.r#mod & SDL_KMOD_CTRL) != 0,
                        )
                    {
                        out.push(mapped);
                    }
                }
                SDL_EVENT_MOUSE_MOTION => {
                    if self.confirm_pending || self.address_editing {
                        continue;
                    }
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_MOUSE_MOTION`.
                    let m = unsafe { ev.motion };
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
                    if b.button != SDL_BUTTON_LEFT {
                        continue;
                    }
                    if self.confirm_pending {
                        continue;
                    }
                    if b.down
                        && let Some(hit) = hit_test_chrome(self.cfg, win_w, tab_count, b.x, b.y)
                    {
                        out.push(match hit {
                            ChromeHit::Tab(idx) => DisplayEvent::SwitchTab(idx),
                            ChromeHit::CloseTab(idx) => DisplayEvent::CloseTab(idx),
                            ChromeHit::NewTab => DisplayEvent::NewTab,
                            ChromeHit::Back => DisplayEvent::NavBack,
                            ChromeHit::Forward => DisplayEvent::NavForward,
                            ChromeHit::Reload => DisplayEvent::NavReload,
                            ChromeHit::AddressBar => DisplayEvent::FocusAddressBar,
                        });
                        continue;
                    }
                    if self.address_editing {
                        if b.down {
                            out.push(DisplayEvent::AddressCancel);
                        }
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
                    if map_pointer_in_window(active_cfg, win_w, win_h, w.mouse_x, w.mouse_y)
                        .is_some()
                        && let Some(input_ev) = map_wheel(w.y, w.direction)
                    {
                        out.push(DisplayEvent::Input(input_ev));
                    }
                }
                SDL_EVENT_GAMEPAD_ADDED => {
                    // SAFETY: Variante activa comprobada por `SDL_EVENT_GAMEPAD_ADDED`.
                    let dev = unsafe { ev.gamepad_device };
                    if let Some(slot) = self.gamepads.iter().position(|g| g.is_none()) {
                        let ptr = unsafe { SDL_OpenGamepad(dev.which) };
                        if !ptr.is_null() {
                            self.gamepads[slot] = Some((dev.which, ptr));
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
                    if let Some(slot) = self
                        .gamepads
                        .iter()
                        .position(|g| g.is_some_and(|(id, _)| id == ga.which))
                        && let Ok(input_ev) =
                            wasos_protocol::InputEvent::gamepad_axis(slot as u8, ga.axis, value)
                    {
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

        if (fb_w, fb_h) != (self.tex_w, self.tex_h) {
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
                SDL_DestroyTexture(self.texture);
            }
            self.texture = next_tex;
            self.tex_w = fb_w;
            self.tex_h = fb_h;
        }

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
            ok &= SDL_RenderPresent(self.renderer);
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
        let win_w = win_w_u32 as f32;
        let chrome_h = self.cfg.chrome_height as f32;
        let content_h = (win_h_u32.saturating_sub(self.cfg.chrome_height)) as f32;
        let box_w = (win_w - 64.0).clamp(240.0, 620.0);
        let box_h = (content_h - 48.0).clamp(140.0, 260.0);
        let box_x = ((win_w - box_w) / 2.0).max(8.0);
        let box_y = chrome_h + ((content_h - box_h) / 2.0).max(8.0);
        let border_rect = SdlFRect {
            x: box_x,
            y: box_y,
            w: box_w,
            h: box_h,
        };
        let card_rect = SdlFRect {
            x: box_x + 2.0,
            y: box_y + 2.0,
            w: (box_w - 4.0).max(8.0),
            h: (box_h - 4.0).max(8.0),
        };

        // SAFETY: `self.renderer` está vivo durante `&mut self`.
        let rendered = unsafe {
            let mut ok = SDL_SetRenderDrawColor(self.renderer, 18, 22, 28, 255);
            ok &= SDL_RenderClear(self.renderer);
            ok &= SDL_SetRenderDrawColor(self.renderer, 58, 74, 102, 255);
            ok &= SDL_RenderFillRect(self.renderer, &border_rect);
            ok &= SDL_SetRenderDrawColor(self.renderer, 26, 33, 46, 255);
            ok &= SDL_RenderFillRect(self.renderer, &card_rect);

            ok &= SDL_SetRenderDrawColor(self.renderer, 240, 246, 255, 255);
            let title_c = c_text(title);
            ok &= SDL_RenderDebugText(self.renderer, box_x + 22.0, box_y + 24.0, title_c.as_ptr());

            let div_rect = SdlFRect {
                x: box_x + 22.0,
                y: box_y + 42.0,
                w: (box_w - 44.0).max(16.0),
                h: 1.0,
            };
            ok &= SDL_SetRenderDrawColor(self.renderer, 58, 74, 102, 255);
            ok &= SDL_RenderFillRect(self.renderer, &div_rect);

            ok &= SDL_SetRenderDrawColor(self.renderer, 178, 202, 228, 255);
            for (idx, line) in lines.iter().enumerate() {
                let y = box_y + 58.0 + (idx as f32) * 20.0;
                if y + 12.0 >= box_y + box_h {
                    break;
                }
                let line_c = c_text(line);
                ok &= SDL_RenderDebugText(self.renderer, box_x + 22.0, y, line_c.as_ptr());
            }

            ok &= self.render_chrome(win_w_u32, tabs, bar);
            ok &= SDL_RenderPresent(self.renderer);
            ok
        };

        if rendered {
            Ok(())
        } else {
            Err(DisplayError::RenderFailed)
        }
    }

    unsafe fn render_chrome(
        &self,
        win_w_u32: u32,
        tabs: &[ChromeTabBarItem],
        bar: &ChromeBarState,
    ) -> bool {
        let win_w = win_w_u32 as f32;
        let chrome_h = self.cfg.chrome_height as f32;
        let chrome_rect = SdlFRect {
            x: 0.0,
            y: 0.0,
            w: win_w,
            h: chrome_h,
        };
        // SAFETY: Todos los punteros SDL y `c_text` viven hasta el retorno de la función.
        unsafe {
            let mut ok = SDL_SetRenderDrawColor(self.renderer, 24, 30, 40, 255);
            ok &= SDL_RenderFillRect(self.renderer, &chrome_rect);

            for (x, label) in [(4.0, "<"), (32.0, ">"), (60.0, "R")] {
                let btn = SdlFRect {
                    x,
                    y: 4.0,
                    w: 24.0,
                    h: 20.0,
                };
                ok &= SDL_SetRenderDrawColor(self.renderer, 44, 54, 68, 255);
                ok &= SDL_RenderFillRect(self.renderer, &btn);
                ok &= SDL_SetRenderDrawColor(self.renderer, 225, 236, 248, 255);
                let lbl = c_text(label);
                ok &= SDL_RenderDebugText(self.renderer, x + 8.0, 10.0, lbl.as_ptr());
            }

            let slot_w = chrome_tab_slot_width(win_w_u32, tabs.len()) as f32;
            for (idx, item) in tabs.iter().enumerate() {
                let tw = (slot_w - 4.0).max(8.0);
                let tab_rect = SdlFRect {
                    x: CHROME_TABS_START_X as f32 + idx as f32 * slot_w,
                    y: 4.0,
                    w: tw,
                    h: 20.0,
                };
                if item.active {
                    ok &= SDL_SetRenderDrawColor(self.renderer, 54, 108, 168, 255);
                } else {
                    ok &= SDL_SetRenderDrawColor(self.renderer, 40, 48, 60, 255);
                }
                ok &= SDL_RenderFillRect(self.renderer, &tab_rect);
                let show_close = tw >= CHROME_TAB_CLOSE_MIN_TAB_WIDTH as f32;
                let label_avail = if show_close {
                    (tw - CHROME_TAB_CLOSE_WIDTH as f32 - 8.0).max(0.0)
                } else {
                    (tw - 8.0).max(0.0)
                };
                let max_chars = (label_avail / 8.0).max(0.0) as usize;
                if max_chars > 0 {
                    let clipped: String = item.label.chars().take(max_chars).collect();
                    ok &= SDL_SetRenderDrawColor(self.renderer, 238, 244, 250, 255);
                    let lbl = c_text(&clipped);
                    ok &= SDL_RenderDebugText(self.renderer, tab_rect.x + 6.0, 10.0, lbl.as_ptr());
                }
                if show_close {
                    let close_rect = SdlFRect {
                        x: tab_rect.x + tw - CHROME_TAB_CLOSE_WIDTH as f32,
                        y: 6.0,
                        w: CHROME_TAB_CLOSE_WIDTH as f32 - 2.0,
                        h: 16.0,
                    };
                    if item.active {
                        ok &= SDL_SetRenderDrawColor(self.renderer, 76, 128, 186, 255);
                    } else {
                        ok &= SDL_SetRenderDrawColor(self.renderer, 56, 66, 80, 255);
                    }
                    ok &= SDL_RenderFillRect(self.renderer, &close_rect);
                    ok &= SDL_SetRenderDrawColor(self.renderer, 240, 246, 252, 255);
                    let x_txt = c_text("x");
                    ok &= SDL_RenderDebugText(
                        self.renderer,
                        close_rect.x + 4.0,
                        10.0,
                        x_txt.as_ptr(),
                    );
                }
            }
            if let Some(plus_x) = new_tab_button_x(win_w_u32, tabs.len()) {
                let plus_rect = SdlFRect {
                    x: plus_x as f32,
                    y: 4.0,
                    w: CHROME_NEW_TAB_WIDTH as f32,
                    h: 20.0,
                };
                ok &= SDL_SetRenderDrawColor(self.renderer, 44, 54, 68, 255);
                ok &= SDL_RenderFillRect(self.renderer, &plus_rect);
                ok &= SDL_SetRenderDrawColor(self.renderer, 225, 236, 248, 255);
                let plus_txt = c_text("+");
                ok &=
                    SDL_RenderDebugText(self.renderer, plus_rect.x + 8.0, 10.0, plus_txt.as_ptr());
            }

            let addr_box = SdlFRect {
                x: 4.0,
                y: 26.0,
                w: (win_w - 8.0).max(8.0),
                h: (chrome_h - 30.0).max(18.0),
            };
            let text_y = addr_box.y + ((addr_box.h - 8.0) / 2.0).max(2.0);
            if let Some(prompt) = &bar.confirm_prompt {
                ok &= SDL_SetRenderDrawColor(self.renderer, 214, 152, 24, 255);
                ok &= SDL_RenderFillRect(self.renderer, &addr_box);
                ok &= SDL_SetRenderDrawColor(self.renderer, 16, 18, 22, 255);
                let line = c_text(prompt);
                ok &= SDL_RenderDebugText(self.renderer, 10.0, text_y, line.as_ptr());
            } else if bar.address_editing {
                ok &= SDL_SetRenderDrawColor(self.renderer, 30, 74, 128, 255);
                ok &= SDL_RenderFillRect(self.renderer, &addr_box);
                ok &= SDL_SetRenderDrawColor(self.renderer, 255, 255, 255, 255);
                let with_cursor = format_address_with_cursor(&bar.address_text, bar.address_cursor);
                let line = c_text(&format!("URL> {with_cursor}"));
                ok &= SDL_RenderDebugText(self.renderer, 10.0, text_y, line.as_ptr());
            } else if let Some(alert) = &bar.alert {
                ok &= SDL_SetRenderDrawColor(self.renderer, 196, 118, 24, 255);
                ok &= SDL_RenderFillRect(self.renderer, &addr_box);
                ok &= SDL_SetRenderDrawColor(self.renderer, 16, 18, 22, 255);
                let line = c_text(alert);
                ok &= SDL_RenderDebugText(self.renderer, 10.0, text_y, line.as_ptr());
            } else if bar.host_dialog {
                ok &= SDL_SetRenderDrawColor(self.renderer, 196, 132, 24, 255);
                ok &= SDL_RenderFillRect(self.renderer, &addr_box);
                ok &= SDL_SetRenderDrawColor(self.renderer, 16, 18, 22, 255);
                let notice = c_text("HOST DIALOG ACTIVO (teclado bloqueado para app) [H] cerrar");
                ok &= SDL_RenderDebugText(self.renderer, 10.0, text_y, notice.as_ptr());
            } else {
                ok &= SDL_SetRenderDrawColor(self.renderer, 14, 18, 26, 255);
                ok &= SDL_RenderFillRect(self.renderer, &addr_box);
                ok &= SDL_SetRenderDrawColor(self.renderer, 185, 214, 240, 255);
                let status = c_text(&format!("{}  [L] URL [H] host", bar.address_text));
                ok &= SDL_RenderDebugText(self.renderer, 10.0, text_y, status.as_ptr());

                if !bar.badge.is_empty() {
                    let badge_w = (bar.badge.len() as f32) * 8.0 + 12.0;
                    if win_w > badge_w + 16.0 {
                        let badge_rect = SdlFRect {
                            x: win_w - badge_w - 6.0,
                            y: addr_box.y + 2.0,
                            w: badge_w,
                            h: (addr_box.h - 4.0).max(12.0),
                        };
                        let is_hit = bar.badge.contains("HIT");
                        if is_hit {
                            ok &= SDL_SetRenderDrawColor(self.renderer, 34, 118, 72, 255);
                        } else {
                            ok &= SDL_SetRenderDrawColor(self.renderer, 46, 90, 140, 255);
                        }
                        ok &= SDL_RenderFillRect(self.renderer, &badge_rect);
                        ok &= SDL_SetRenderDrawColor(self.renderer, 240, 248, 255, 255);
                        let badge_txt = c_text(&bar.badge);
                        ok &= SDL_RenderDebugText(
                            self.renderer,
                            badge_rect.x + 6.0,
                            text_y,
                            badge_txt.as_ptr(),
                        );
                    }
                }
            }
            ok
        }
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
    use super::*;

    #[test]
    fn idle_preserves_quit() {
        // Aislar el subsistema global de SDL y no abrir una ventana física en CI.
        if std::env::var_os("WASOS_PERF01_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "sdl::tests::idle_preserves_quit"])
                .env("WASOS_PERF01_CHILD", "1")
                .env("SDL_VIDEO_DRIVER", "dummy")
                .env("SDL_RENDER_DRIVER", "software")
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
}
