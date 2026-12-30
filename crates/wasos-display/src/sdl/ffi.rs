use std::ffi::{CString, c_char, c_int, c_void};

pub(super) type SdlDialogFileCallback =
    Option<unsafe extern "C" fn(*mut c_void, *const *const c_char, c_int)>;

pub(super) const SDL_INIT_VIDEO: u32 = 0x0000_0020;
pub(super) const SDL_INIT_GAMEPAD: u32 = 0x0000_2000;
pub(super) const SDL_WINDOW_RESIZABLE: u64 = 0x0000_0000_0000_0020;
pub(super) const SDL_WINDOW_VULKAN: u64 = 0x0000_0000_1000_0000;
pub(super) const SDL_PIXELFORMAT_RGBA32: u32 = 0x1676_2004; // SDL_PIXELFORMAT_ABGR8888 en little-endian
pub(super) const SDL_TEXTUREACCESS_STATIC: c_int = 0;
pub(super) const SDL_TEXTUREACCESS_STREAMING: c_int = 1;
pub(super) const SDL_SCALEMODE_NEAREST: c_int = 0;
pub(super) const SDL_BLENDMODE_BLEND: u32 = 0x0000_0001;

pub(super) const SDL_EVENT_CLIPBOARD_UPDATE: u32 = 0x900;
pub(super) const SDL_EVENT_WINDOW_FOCUS_GAINED: u32 = 0x20f;
pub(super) const SDL_EVENT_WINDOW_FOCUS_LOST: u32 = 0x210;
pub(super) const SDL_EVENT_QUIT: u32 = 0x100;
pub(super) const SDL_EVENT_KEY_DOWN: u32 = 0x300;
pub(super) const SDL_EVENT_KEY_UP: u32 = 0x301;
pub(super) const SDL_EVENT_TEXT_EDITING: u32 = 0x302;
pub(super) const SDL_EVENT_TEXT_INPUT: u32 = 0x303;
pub(super) const SDL_EVENT_MOUSE_MOTION: u32 = 0x400;
pub(super) const SDL_EVENT_MOUSE_BUTTON_DOWN: u32 = 0x401;
pub(super) const SDL_EVENT_MOUSE_BUTTON_UP: u32 = 0x402;
pub(super) const SDL_EVENT_MOUSE_WHEEL: u32 = 0x403;
pub(super) const SDL_EVENT_GAMEPAD_AXIS_MOTION: u32 = 0x650;
pub(super) const SDL_EVENT_GAMEPAD_BUTTON_DOWN: u32 = 0x651;
pub(super) const SDL_EVENT_GAMEPAD_BUTTON_UP: u32 = 0x652;
pub(super) const SDL_EVENT_GAMEPAD_ADDED: u32 = 0x653;
pub(super) const SDL_EVENT_GAMEPAD_REMOVED: u32 = 0x654;
pub(super) const SDL_EVENT_DROP_FILE: u32 = 0x1000;
pub(super) const SDL_BUTTON_LEFT: u8 = 1;
pub(super) const SDL_BUTTON_MIDDLE: u8 = 2;
pub(super) const SDL_KMOD_SHIFT: u16 = 0x0003;
pub(super) const SDL_KMOD_CTRL: u16 = 0x00C0;
pub(super) const SDL_KMOD_ALT: u16 = 0x0300;
pub(super) const SDL_SYSTEM_CURSOR_DEFAULT: c_int = 0;
pub(super) const SDL_SYSTEM_CURSOR_TEXT: c_int = 1;
pub(super) const SDL_SYSTEM_CURSOR_POINTER: c_int = 11;

pub(super) enum SdlWindowRaw {}
pub(super) enum SdlRendererRaw {}
pub(super) enum SdlTextureRaw {}
pub(super) enum SdlCursorRaw {}

#[repr(C)]
pub(super) struct SdlFRect {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlKeyboardEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) window_id: u32,
    pub(super) which: u32,
    pub(super) scancode: u32,
    pub(super) key: u32,
    pub(super) r#mod: u16,
    pub(super) raw: u16,
    pub(super) down: bool,
    pub(super) repeat: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlMouseMotionEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) window_id: u32,
    pub(super) which: u32,
    pub(super) state: u32,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) xrel: f32,
    pub(super) yrel: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlMouseButtonEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) window_id: u32,
    pub(super) which: u32,
    pub(super) button: u8,
    pub(super) down: bool,
    pub(super) clicks: u8,
    pub(super) padding: u8,
    pub(super) x: f32,
    pub(super) y: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlMouseWheelEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) window_id: u32,
    pub(super) which: u32,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) direction: u32,
    pub(super) mouse_x: f32,
    pub(super) mouse_y: f32,
    pub(super) integer_x: i32,
    pub(super) integer_y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlTextEditingEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) window_id: u32,
    pub(super) text: *const c_char,
    pub(super) start: c_int,
    pub(super) length: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlTextInputEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) window_id: u32,
    pub(super) text: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlGamepadDeviceEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) which: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlGamepadButtonEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) which: u32,
    pub(super) button: u8,
    pub(super) down: bool,
    pub(super) padding1: u8,
    pub(super) padding2: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlGamepadAxisEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) which: u32,
    pub(super) axis: u8,
    pub(super) padding1: u8,
    pub(super) padding2: u8,
    pub(super) padding3: u8,
    pub(super) value: i16,
    pub(super) padding4: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SdlDropEvent {
    pub(super) kind: u32,
    pub(super) reserved: u32,
    pub(super) timestamp: u64,
    pub(super) window_id: u32,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) source: *const c_char,
    pub(super) data: *const c_char,
}

#[repr(C)]
pub(super) struct SdlGamepadRaw {
    _private: [u8; 0],
}

#[repr(C)]
pub(super) union SdlEvent {
    pub(super) kind: u32,
    pub(super) key: SdlKeyboardEvent,
    pub(super) editing: SdlTextEditingEvent,
    pub(super) text: SdlTextInputEvent,
    pub(super) motion: SdlMouseMotionEvent,
    pub(super) button: SdlMouseButtonEvent,
    pub(super) wheel: SdlMouseWheelEvent,
    pub(super) gamepad_device: SdlGamepadDeviceEvent,
    pub(super) gamepad_button: SdlGamepadButtonEvent,
    pub(super) gamepad_axis: SdlGamepadAxisEvent,
    pub(super) drop: SdlDropEvent,
    pub(super) padding: [u8; 128],
}

// SDL3 SDL_DisplayMode. El modo pertenece a SDL y solo se consulta en el hilo de vídeo.
#[repr(C)]
pub(super) struct SdlDisplayMode {
    pub(super) display_id: u32,
    pub(super) format: u32,
    pub(super) w: c_int,
    pub(super) h: c_int,
    pub(super) pixel_density: f32,
    pub(super) refresh_rate: f32,
    pub(super) refresh_rate_numerator: c_int,
    pub(super) refresh_rate_denominator: c_int,
    pub(super) internal: *mut c_void,
}

#[link(name = "SDL3")]
unsafe extern "C" {
    pub(super) fn SDL_Init(flags: u32) -> bool;
    pub(super) fn SDL_InitSubSystem(flags: u32) -> bool;
    pub(super) fn SDL_Quit();
    pub(super) fn SDL_GetGamepads(count: *mut c_int) -> *mut u32;
    pub(super) fn SDL_OpenGamepad(instance_id: u32) -> *mut SdlGamepadRaw;
    pub(super) fn SDL_CloseGamepad(gamepad: *mut SdlGamepadRaw);
    pub(super) fn SDL_GetGamepadButton(gamepad: *mut SdlGamepadRaw, button: c_int) -> bool;
    pub(super) fn SDL_GetGamepadAxis(gamepad: *mut SdlGamepadRaw, axis: c_int) -> i16;
    pub(super) fn SDL_CreateWindow(
        title: *const c_char,
        w: c_int,
        h: c_int,
        flags: u64,
    ) -> *mut SdlWindowRaw;
    pub(super) fn SDL_CreateRenderer(
        window: *mut SdlWindowRaw,
        name: *const c_char,
    ) -> *mut SdlRendererRaw;
    pub(super) fn SDL_GetDisplayForWindow(window: *mut SdlWindowRaw) -> u32;
    pub(super) fn SDL_GetCurrentDisplayMode(display_id: u32) -> *const SdlDisplayMode;
    pub(super) fn SDL_GetWindowSize(
        window: *mut SdlWindowRaw,
        w: *mut c_int,
        h: *mut c_int,
    ) -> bool;
    pub(super) fn SDL_GetWindowSizeInPixels(
        window: *mut SdlWindowRaw,
        w: *mut c_int,
        h: *mut c_int,
    ) -> bool;
    pub(super) fn SDL_GetWindowProperties(window: *mut SdlWindowRaw) -> u32;
    pub(super) fn SDL_GetPointerProperty(
        props: u32,
        name: *const c_char,
        default_value: *mut c_void,
    ) -> *mut c_void;
    pub(super) fn SDL_GetNumberProperty(props: u32, name: *const c_char, default_value: i64)
    -> i64;
    pub(super) fn SDL_SetWindowMinimumSize(
        window: *mut SdlWindowRaw,
        min_w: c_int,
        min_h: c_int,
    ) -> bool;
    pub(super) fn SDL_SetWindowFullscreen(window: *mut SdlWindowRaw, fullscreen: bool) -> bool;
    pub(super) fn SDL_SetWindowRelativeMouseMode(window: *mut SdlWindowRaw, enabled: bool) -> bool;
    pub(super) fn SDL_GetRenderVSync(renderer: *mut SdlRendererRaw, vsync: *mut c_int) -> bool;
    pub(super) fn SDL_SetRenderVSync(renderer: *mut SdlRendererRaw, vsync: c_int) -> bool;
    pub(super) fn SDL_CreateTexture(
        renderer: *mut SdlRendererRaw,
        format: u32,
        access: c_int,
        w: c_int,
        h: c_int,
    ) -> *mut SdlTextureRaw;
    pub(super) fn SDL_SetTextureScaleMode(texture: *mut SdlTextureRaw, scale_mode: c_int) -> bool;
    pub(super) fn SDL_SetTextureBlendMode(texture: *mut SdlTextureRaw, blend_mode: u32) -> bool;
    pub(super) fn SDL_GetTextureProperties(texture: *mut SdlTextureRaw) -> u32;
    pub(super) fn SDL_EGL_GetCurrentDisplay() -> *mut c_void;
    pub(super) fn SDL_EGL_GetProcAddress(proc_name: *const c_char) -> *mut c_void;
    pub(super) fn SDL_GL_GetProcAddress(proc_name: *const c_char) -> *mut c_void;
    pub(super) fn SDL_UpdateTexture(
        texture: *mut SdlTextureRaw,
        rect: *const c_void,
        pixels: *const c_void,
        pitch: c_int,
    ) -> bool;
    pub(super) fn SDL_SetRenderDrawColor(
        renderer: *mut SdlRendererRaw,
        r: u8,
        g: u8,
        b: u8,
        a: u8,
    ) -> bool;
    pub(super) fn SDL_RenderClear(renderer: *mut SdlRendererRaw) -> bool;
    pub(super) fn SDL_RenderFillRect(renderer: *mut SdlRendererRaw, rect: *const SdlFRect) -> bool;
    pub(super) fn SDL_RenderTexture(
        renderer: *mut SdlRendererRaw,
        texture: *mut SdlTextureRaw,
        srcrect: *const SdlFRect,
        dstrect: *const SdlFRect,
    ) -> bool;
    pub(super) fn SDL_CreateSystemCursor(id: c_int) -> *mut SdlCursorRaw;
    pub(super) fn SDL_SetCursor(cursor: *mut SdlCursorRaw) -> bool;
    pub(super) fn SDL_DestroyCursor(cursor: *mut SdlCursorRaw);
    pub(super) fn SDL_RenderPresent(renderer: *mut SdlRendererRaw) -> bool;
    pub(super) fn SDL_PollEvent(event: *mut SdlEvent) -> bool;
    pub(super) fn SDL_WaitEventTimeout(event: *mut SdlEvent, timeout_ms: i32) -> bool;
    pub(super) fn SDL_StartTextInput(window: *mut SdlWindowRaw) -> bool;
    pub(super) fn SDL_HasClipboardText() -> bool;
    pub(super) fn SDL_GetClipboardText() -> *mut c_char;
    pub(super) fn SDL_SetClipboardText(text: *const c_char) -> bool;
    pub(super) fn SDL_free(mem: *mut c_void);
    pub(super) fn SDL_DestroyTexture(texture: *mut SdlTextureRaw);
    pub(super) fn SDL_DestroyRenderer(renderer: *mut SdlRendererRaw);
    pub(super) fn SDL_DestroyWindow(window: *mut SdlWindowRaw);
    pub(super) fn SDL_ShowOpenFileDialog(
        callback: SdlDialogFileCallback,
        userdata: *mut c_void,
        window: *mut SdlWindowRaw,
        filters: *const c_void,
        nfilters: c_int,
        default_location: *const c_char,
        allow_many: bool,
    );
    pub(super) fn SDL_ShowSaveFileDialog(
        callback: SdlDialogFileCallback,
        userdata: *mut c_void,
        window: *mut SdlWindowRaw,
        filters: *const c_void,
        nfilters: c_int,
        default_location: *const c_char,
    );
    pub(super) fn SDL_ShowOpenFolderDialog(
        callback: SdlDialogFileCallback,
        userdata: *mut c_void,
        window: *mut SdlWindowRaw,
        default_location: *const c_char,
        allow_many: bool,
    );
    pub(super) fn SDL_GetTicks() -> u64;
    pub(super) fn SDL_Delay(ms: u32);
}

pub(super) fn preferred_render_driver() -> Option<CString> {
    match std::env::var("SDL_RENDER_DRIVER").ok() {
        Some(val) if !val.is_empty() && !val.eq_ignore_ascii_case("auto") => CString::new(val).ok(),
        _ => None,
    }
}

pub(super) fn c_text(raw: &str) -> CString {
    let clean: Vec<u8> = raw.bytes().map(|b| if b == 0 { b' ' } else { b }).collect();
    CString::new(clean).unwrap_or_else(|_| CString::new("").unwrap())
}
