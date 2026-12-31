use super::SdlWindow;
use super::ffi::{
    SDL_BLENDMODE_BLEND, SDL_CreateTexture, SDL_DestroyTexture, SDL_PIXELFORMAT_RGBA32,
    SDL_RenderFillRect, SDL_RenderTexture, SDL_SCALEMODE_NEAREST, SDL_SetRenderDrawColor,
    SDL_SetTextureBlendMode, SDL_SetTextureScaleMode, SDL_TEXTUREACCESS_STREAMING,
    SDL_UpdateTexture, SdlFRect,
};
use crate::chrome_rgba::{
    ChromeRenderKey, ModalHit, render_chrome_rgba_with_ui, render_confirm_modal_rgba_focused,
    render_loading_modal_rgba,
};
use crate::overlay::{
    render_security_popover_rgba_default, render_toast_rgba_default, security_popover_layout,
    toast_layout,
};
use std::ffi::{c_int, c_void};
use std::ptr;
use wasos_protocol::{ChromeBarState, ChromeTabBarItem};

impl SdlWindow {
    pub(super) unsafe fn render_isolation_border(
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

    pub(super) unsafe fn render_chrome(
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

    pub(super) unsafe fn render_modal_overlay(&mut self, win_w_u32: u32, win_h_u32: u32) -> bool {
        let w = win_w_u32.max(1);
        let content_h = win_h_u32.saturating_sub(self.cfg.chrome_height).max(1);
        // El aviso se ancla abajo a la derecha. Solo rasterizar la tarjeta y sus márgenes.
        let (w, content_h) = if self.modal_spec.is_none() && self.loading_spec.is_some() {
            (w.min(340 + 2 * 14), content_h.min(64 + 2 * 14))
        } else {
            (w, content_h)
        };
        let next_key = if let Some(ref spec) = self.modal_spec {
            let now = self.ticks_ms();
            let ui = self.current_modal_ui_state(now);
            super::ModalRenderKey::Confirm {
                size: (w, content_h),
                spec: spec.clone(),
                ui,
                focused: self.focused_modal,
            }
        } else if let Some(ref spec) = self.loading_spec {
            super::ModalRenderKey::Loading {
                size: (w, content_h),
                spec: spec.clone(),
                hover_deny: self.hover_modal == Some(ModalHit::Deny),
                pressed_deny: self.pressed_modal == Some(ModalHit::Deny),
            }
        } else {
            return unsafe { self.render_popover_and_toast(win_w_u32, win_h_u32) };
        };
        let need_upload = (w, content_h) != self.modal_tex_size
            || self.modal_texture.is_null()
            || self.modal_key.as_ref() != Some(&next_key);
        if need_upload {
            let rgba = match &next_key {
                super::ModalRenderKey::Confirm {
                    spec, ui, focused, ..
                } => render_confirm_modal_rgba_focused(w, content_h, spec, ui, *focused),
                super::ModalRenderKey::Loading {
                    spec,
                    hover_deny,
                    pressed_deny,
                    ..
                } => render_loading_modal_rgba(w, content_h, spec, *hover_deny, *pressed_deny),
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
            // SAFETY: `self.modal_texture` coincide con `(w, content_h)` y `rgba.len() == w * content_h * 4`.
            let updated = unsafe {
                SDL_UpdateTexture(
                    self.modal_texture,
                    ptr::null(),
                    rgba.as_ptr().cast::<c_void>(),
                    pitch,
                )
            };
            if !updated {
                return false;
            }
            self.modal_key = Some(next_key);
        }
        let dst = SdlFRect {
            x: win_w_u32.saturating_sub(w) as f32,
            y: win_h_u32.saturating_sub(content_h) as f32,
            w: w as f32,
            h: content_h as f32,
        };
        // SAFETY: `self.modal_texture` es válido tras `need_upload`.
        unsafe { SDL_RenderTexture(self.renderer, self.modal_texture, ptr::null(), &dst) }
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
}
