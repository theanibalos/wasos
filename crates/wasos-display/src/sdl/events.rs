use super::SdlWindow;
use super::ffi::{
    SDL_BUTTON_LEFT, SDL_BUTTON_MIDDLE, SDL_CloseGamepad, SDL_EVENT_CLIPBOARD_UPDATE,
    SDL_EVENT_DROP_FILE, SDL_EVENT_GAMEPAD_ADDED, SDL_EVENT_GAMEPAD_AXIS_MOTION,
    SDL_EVENT_GAMEPAD_BUTTON_DOWN, SDL_EVENT_GAMEPAD_BUTTON_UP, SDL_EVENT_GAMEPAD_REMOVED,
    SDL_EVENT_KEY_DOWN, SDL_EVENT_KEY_UP, SDL_EVENT_MOUSE_BUTTON_DOWN, SDL_EVENT_MOUSE_BUTTON_UP,
    SDL_EVENT_MOUSE_MOTION, SDL_EVENT_MOUSE_WHEEL, SDL_EVENT_QUIT, SDL_EVENT_TEXT_EDITING,
    SDL_EVENT_TEXT_INPUT, SDL_EVENT_WINDOW_FOCUS_GAINED, SDL_EVENT_WINDOW_FOCUS_LOST, SDL_KMOD_ALT,
    SDL_KMOD_CTRL, SDL_KMOD_SHIFT, SDL_OpenGamepad, SDL_PollEvent, SDL_WaitEventTimeout, SdlEvent,
};
use crate::chrome_rgba::{
    ErrorCardHit, ModalHit, hit_test_confirm_modal, hit_test_error_card, hit_test_loading_modal,
};
use crate::layout::{
    ChromeHit, hit_test_chrome_with_alert, map_address_scancode_full,
    map_confirm_scancode_with_mods, map_mouse_button, map_pointer_in_window,
    map_shortcut_scancode_with_mods, map_wheel, sanitize_address_text, sanitize_ime_commit,
    sanitize_ime_preedit,
};
use crate::overlay::{SecurityPopoverHit, ToastHit, hit_test_toast};
use std::ffi::CStr;
use wasos_protocol::{DisplayConfig, DisplayEvent, InputEvent, PointerAction};

pub(super) fn relative_delta(delta: f32, remainder: &mut f32) -> i32 {
    let total = delta + *remainder;
    let whole = total.round() as i32;
    *remainder = total - whole as f32;
    whole
}

impl SdlWindow {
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

    pub(super) fn collect_events(
        &mut self,
        tab_count: usize,
        first: Option<SdlEvent>,
    ) -> Vec<DisplayEvent> {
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
                    } else if (self.loading_spec.is_some()
                        || self.chrome_ui.loading_progress.is_some())
                        && k.down
                        && k.scancode == crate::SCANCODE_ESCAPE
                    {
                        out.push(DisplayEvent::HostDeny);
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
                        if mhit.is_some() {
                            let cursor = if mhit == Some(ModalHit::Deny) || hit_ch.is_some() {
                                2
                            } else {
                                0
                            };
                            self.apply_cursor(cursor);
                            continue;
                        }
                    } else {
                        self.hover_modal = None;
                    }

                    if self.loading_spec.is_none()
                        && let Some(spec) = &self.popover_spec
                    {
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
                        if self.loading_spec.is_some() && self.pressed_modal.is_some() {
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
                        let mhit =
                            hit_test_loading_modal(win_w, win_h, self.cfg.chrome_height, b.x, b.y);
                        if mhit.is_some() {
                            if b.down {
                                self.pressed_modal = mhit;
                            }
                            continue;
                        }
                    }
                    if self.loading_spec.is_none()
                        && let Some(spec) = &self.popover_spec
                    {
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
                                SecurityPopoverHit::PurgeOriginCache => {
                                    out.push(DisplayEvent::PurgeOriginCache);
                                }
                                SecurityPopoverHit::OpenNetworkMenu => {
                                    out.push(DisplayEvent::OpenNetworkMenu)
                                }
                                SecurityPopoverHit::NetworkRow(i) => {
                                    out.push(DisplayEvent::SelectNetworkRow(i))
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
}
