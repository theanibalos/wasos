use super::SdlWindow;
use super::ffi::{
    SDL_BLENDMODE_BLEND, SDL_CreateTexture, SDL_DestroyTexture, SDL_EGL_GetCurrentDisplay,
    SDL_EGL_GetProcAddress, SDL_GL_GetProcAddress, SDL_GetNumberProperty, SDL_GetRenderVSync,
    SDL_GetTextureProperties, SDL_PIXELFORMAT_RGBA32, SDL_RenderClear, SDL_RenderPresent,
    SDL_RenderTexture, SDL_SCALEMODE_NEAREST, SDL_SetRenderDrawColor, SDL_SetRenderVSync,
    SDL_SetTextureBlendMode, SDL_SetTextureScaleMode, SDL_TEXTUREACCESS_STATIC,
    SDL_TEXTUREACCESS_STREAMING, SDL_UpdateTexture, SdlFRect,
};
use crate::chrome_rgba::render_empty_content_rgba_with_state;
use crate::layout::{content_viewport, validate_sized_buffer};
use std::ffi::{c_char, c_int, c_void};
use std::ptr;
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayConfig, DisplayError};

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

impl SdlWindow {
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

    pub(super) fn destroy_dmabuf_resources(&mut self) {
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
}
