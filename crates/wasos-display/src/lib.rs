//! Ventana nativa de escritorio de WasOS sobre SDL3 GPU y barra de cromo del host.

mod address;
mod chrome_rgba;
mod font;
mod layout;
mod overlay;
mod sdl;
mod theme;

pub use address::AddressEditor;
pub use chrome_rgba::{
    ChromeRenderKey, ChromeUiState, ConfirmModalLayout, ConfirmModalSpec, ErrorCardHit,
    ErrorCardLayout, LoadingModalSpec, ModalAccent, ModalHit, ModalUiState, RectF, TabMeta,
    compose_rgba_over, confirm_modal_layout, error_card_layout, hit_test_confirm_modal,
    hit_test_error_card, hit_test_loading_modal, render_chrome_rgba, render_chrome_rgba_with_theme,
    render_chrome_rgba_with_ui, render_confirm_modal_rgba, render_confirm_modal_rgba_focused,
    render_empty_content_rgba, render_empty_content_rgba_with_state, render_loading_modal_rgba,
    sanitize_tab_label, split_url_for_display,
};
pub use font::{
    FontWeight, MAX_GLYPH_CACHE_BYTES, MAX_TEXT_CHARS, char_advance, char_advance_weighted,
    clear_glyph_cache, draw_text_aa, draw_text_weighted_aa, glyph_cache_bytes, hit_test_text_char,
    measure_text, measure_text_weighted,
};
pub use overlay::{
    SECURITY_POPOVER_H, SECURITY_POPOVER_W, SecurityPopoverHit, SecurityPopoverLayout,
    SecurityPopoverSpec, ToastHit, ToastLayout, ToastSeverity, ToastSpec,
    format_compute_vram_bytes, hit_test_security_popover, hit_test_toast,
    render_security_popover_rgba, render_security_popover_rgba_default, render_toast_rgba,
    render_toast_rgba_default, security_popover_layout, toast_layout,
};
pub use theme::{
    DARK_THEME, LIGHT_THEME, Palette, Radii, Rgba, Spacing, Theme, UI_SCALE_MAX, UI_SCALE_MIN,
    clamp_ui_scale, compute_ui_scale, contrast_ratio, relative_luminance, with_alpha,
};

pub use layout::{
    ADDRESS_MAX_BYTES, CHROME_AIRGAP_WIDTH, CHROME_BG_PIN_WIDTH, CHROME_DISMISS_ALERT_WIDTH,
    CHROME_NEW_TAB_WIDTH, CHROME_SECURITY_PILL_WIDTH, CHROME_TAB_CLOSE_MIN_TAB_WIDTH,
    CHROME_TAB_CLOSE_WIDTH, CHROME_TAB_MAX_SLOT_WIDTH, CHROME_TABS_START_X, ChromeHit, SCANCODE_0,
    SCANCODE_1, SCANCODE_2, SCANCODE_3, SCANCODE_4, SCANCODE_5, SCANCODE_6, SCANCODE_7, SCANCODE_8,
    SCANCODE_9, SCANCODE_A, SCANCODE_APOSTROPHE, SCANCODE_B, SCANCODE_BACKSLASH,
    SCANCODE_BACKSPACE, SCANCODE_C, SCANCODE_COMMA, SCANCODE_D, SCANCODE_DELETE, SCANCODE_DOWN,
    SCANCODE_E, SCANCODE_END, SCANCODE_EQUALS, SCANCODE_ESCAPE, SCANCODE_F, SCANCODE_F1,
    SCANCODE_F2, SCANCODE_F3, SCANCODE_F4, SCANCODE_F5, SCANCODE_F6, SCANCODE_F7, SCANCODE_F8,
    SCANCODE_F9, SCANCODE_F10, SCANCODE_F11, SCANCODE_F12, SCANCODE_G, SCANCODE_GRAVE, SCANCODE_H,
    SCANCODE_HOME, SCANCODE_I, SCANCODE_INSERT, SCANCODE_J, SCANCODE_K, SCANCODE_L, SCANCODE_LALT,
    SCANCODE_LCTRL, SCANCODE_LEFT, SCANCODE_LEFTBRACKET, SCANCODE_LSHIFT, SCANCODE_M,
    SCANCODE_MINUS, SCANCODE_N, SCANCODE_O, SCANCODE_P, SCANCODE_PAGEDOWN, SCANCODE_PAGEUP,
    SCANCODE_PERIOD, SCANCODE_Q, SCANCODE_R, SCANCODE_RALT, SCANCODE_RCTRL, SCANCODE_RETURN,
    SCANCODE_RIGHT, SCANCODE_RIGHTBRACKET, SCANCODE_RSHIFT, SCANCODE_S, SCANCODE_SEMICOLON,
    SCANCODE_SLASH, SCANCODE_SPACE, SCANCODE_T, SCANCODE_TAB, SCANCODE_U, SCANCODE_UP, SCANCODE_V,
    SCANCODE_W, SCANCODE_X, SCANCODE_Y, SCANCODE_Z, TAB_MAX_SLOT_WIDTH, TabCloseBatch,
    ViewportRect, address_text_origin_x, airgap_button_x, bg_pin_button_x, chrome_addr_rect,
    chrome_tab_slot_width, chrome_top_row_height, compose_cpu_frame, content_viewport,
    dismiss_alert_button_x, format_address_with_cursor, hit_test_chrome,
    hit_test_chrome_with_alert, hit_test_tab, hit_test_tab_in_window, map_address_scancode,
    map_address_scancode_full, map_address_scancode_with_mods, map_confirm_scancode,
    map_confirm_scancode_with_mods, map_mouse_button, map_pointer, map_pointer_in_window,
    map_scancode, map_scancode_with_meta, map_shortcut_scancode, map_shortcut_scancode_with_mods,
    map_wheel, new_tab_button_x, normalize_gamepad_axis, sanitize_address_paste,
    sanitize_address_text, sanitize_ime_commit, sanitize_ime_preedit, security_pill_rect,
    tab_slot_width, tab_slot_width_in_window, validate_content_rect, validate_content_scissor,
    validate_dropped_wasm_path, validate_present_buffer, validate_sized_buffer,
};
pub use sdl::{NativeDialogOutcome, NativeFileDialogHandle, SdlWindow};
use wasos_protocol::Provider;

pub const DISPLAY_PROVIDER_ID: u64 = 16;

/// Proveedor del servicio de ventana nativa (ID `16`).
#[derive(Default)]
pub struct DisplayProvider;

impl Provider for DisplayProvider {
    fn id(&self) -> u64 {
        DISPLAY_PROVIDER_ID
    }
}
