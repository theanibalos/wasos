mod chrome;
mod dialog;
mod events;
mod ffi;
mod gamepad;
mod present;

pub use dialog::{NativeDialogOutcome, NativeFileDialogHandle};

use crate::chrome_rgba::{
    ChromeRenderKey, ChromeUiState, ConfirmModalSpec, ErrorCardHit, LoadingModalSpec, ModalHit,
    ModalUiState,
};
use crate::layout::ChromeHit;
use crate::overlay::{SecurityPopoverHit, SecurityPopoverSpec, ToastHit, ToastSpec};
#[cfg(test)]
use events::relative_delta;
#[cfg(test)]
use ffi::{SDL_BUTTON_LEFT, SDL_EVENT_MOUSE_BUTTON_DOWN, SDL_EVENT_QUIT, SdlMouseButtonEvent};
use ffi::{
    SDL_CloseGamepad, SDL_CreateRenderer, SDL_CreateSystemCursor, SDL_CreateTexture,
    SDL_CreateWindow, SDL_Delay, SDL_DestroyCursor, SDL_DestroyRenderer, SDL_DestroyTexture,
    SDL_DestroyWindow, SDL_GetClipboardText, SDL_GetCurrentDisplayMode, SDL_GetDisplayForWindow,
    SDL_GetNumberProperty, SDL_GetPointerProperty, SDL_GetTicks, SDL_GetWindowProperties,
    SDL_GetWindowSize, SDL_GetWindowSizeInPixels, SDL_HasClipboardText, SDL_INIT_GAMEPAD,
    SDL_INIT_VIDEO, SDL_Init, SDL_InitSubSystem, SDL_PIXELFORMAT_RGBA32, SDL_Quit,
    SDL_SCALEMODE_NEAREST, SDL_SYSTEM_CURSOR_DEFAULT, SDL_SYSTEM_CURSOR_POINTER,
    SDL_SYSTEM_CURSOR_TEXT, SDL_SetClipboardText, SDL_SetCursor, SDL_SetRenderVSync,
    SDL_SetTextureScaleMode, SDL_SetWindowFullscreen, SDL_SetWindowMinimumSize,
    SDL_SetWindowRelativeMouseMode, SDL_StartTextInput, SDL_TEXTUREACCESS_STREAMING,
    SDL_WINDOW_RESIZABLE, SDL_WINDOW_VULKAN, SDL_free, SdlCursorRaw, SdlEvent, SdlGamepadRaw,
    SdlRendererRaw, SdlTextureRaw, SdlWindowRaw, c_text, preferred_render_driver,
};
use gamepad::open_existing_gamepads;
use std::ffi::{CStr, CString, c_int, c_void};
use std::ptr;
#[cfg(test)]
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayEvent};
use wasos_protocol::{DisplayConfig, DisplayError, NativeWindowHandle};

/// Ventana nativa SDL3 GPU con cromo confiable del host y textura streaming RGBA.
#[derive(Clone, PartialEq)]
enum ModalRenderKey {
    Confirm {
        size: (u32, u32),
        spec: ConfirmModalSpec,
        ui: ModalUiState,
        focused: Option<ModalHit>,
    },
    Loading {
        size: (u32, u32),
        spec: LoadingModalSpec,
        hover_deny: bool,
        pressed_deny: bool,
    },
}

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
    modal_key: Option<ModalRenderKey>,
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
            modal_key: None,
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
            modal_key: None,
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

    pub(super) fn apply_cursor(&mut self, kind: u8) {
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

    pub(super) fn current_window_size(&self) -> (u32, u32) {
        let mut w: c_int = 0;
        let mut h: c_int = 0;
        // SAFETY: `self.window` está viva durante `&self`; `w` y `h` son punteros válidos.
        if unsafe { SDL_GetWindowSize(self.window, &mut w, &mut h) } && w > 0 && h > 0 {
            (w as u32, h as u32)
        } else {
            (self.cfg.window_width(), self.cfg.window_height())
        }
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
            compute_gpu_vram_bytes: 0,
            aot_cache_enabled: false,
            block_cache_enabled: false,
            tab_ram_used_bytes: 0,
            tab_ram_bytes: 64 * 1024 * 1024,
            tab_vram_bytes: 0,
            origin_cache_bytes: 0,
            gpu_available: true,
            network_available: false,
            network_rows: None,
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
        window.set_loading_modal(Some(LoadingModalSpec {
            badge: String::new(),
            title: "test".into(),
            subtitle: String::new(),
            status: String::new(),
            elapsed_ms: 100,
            progress: None,
        }));
        assert!(!click(&mut window, 240.0, 95.0).contains(&DisplayEvent::OpenGpuMenu));
        // SAFETY: el renderer de la ventana dummy sigue activo en el hilo de SDL.
        assert!(unsafe { window.render_modal_overlay(1920, 1080) });
        assert_eq!(window.modal_tex_size, (368, 92));
        window.set_loading_modal(None);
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
