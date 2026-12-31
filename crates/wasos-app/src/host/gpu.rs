use super::Host;
use wasos_protocol::{
    DuplicateProvider, GpuBridge, GpuError, NativeWindowHandle, Provider, SessionId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuStats {
    pub active_buffers: usize,
    pub active_shaders: usize,
    pub active_pipelines: usize,
    pub total_vram_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuBudgetStats {
    pub shader_compiles: usize,
    pub command_submissions: usize,
    pub inflight_work: usize,
    pub total_vram_bytes: usize,
    pub child_pid: Option<u32>,
    pub host_vulkan_initialized: bool,
}

#[allow(dead_code)]
pub(crate) trait GpuBackend: GpuBridge {
    fn as_bridge_mut(&mut self) -> &mut dyn GpuBridge;
    /// Un único préstamo para toda la llamada del host a la instancia.
    fn begin_gpu_turn(
        &mut self,
        media_handles: Vec<wasos_protocol::GpuHandle>,
    ) -> &mut dyn GpuBridge;
    fn attach_window(
        &mut self,
        handle: NativeWindowHandle,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError>;
    fn detach_window(&mut self);
    fn render_offscreen(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError>;
    fn render_dmabuf(
        &mut self,
        _session: SessionId,
        _width: u32,
        _height: u32,
    ) -> Result<Option<(i32, u64, wasos_protocol::GpuSharedSurfaceDesc)>, GpuError> {
        Ok(None)
    }
    fn submission_id(&self, session: SessionId) -> Option<u64>;
    fn invalidate_frame(&mut self, session: SessionId);
    fn complete_session_inflight(&mut self, session: SessionId) -> Result<(), GpuError>;
    #[allow(clippy::too_many_arguments)]
    fn present_window_3d(
        &mut self,
        session: SessionId,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        scene_dst: Option<(u32, u32, u32, u32)>,
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), GpuError>;
    #[allow(clippy::too_many_arguments)]
    fn present_window_2d(
        &mut self,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        fb_w: u32,
        fb_h: u32,
        fb_rgba: &[u8],
        dst_rect: (u32, u32, u32, u32),
    ) -> Result<(), GpuError>;
    fn stats(&self) -> GpuStats;
    fn budget_stats(&self) -> GpuBudgetStats;
    fn kill_gpu_child(&mut self) -> bool {
        false
    }
    fn recover_gpu_child(&mut self) {}
    fn is_out_of_process(&self) -> bool {
        false
    }
    fn close_session(&mut self, session: SessionId);
    fn session_vram_bytes(&self, _session: SessionId) -> usize {
        0
    }
    fn session_has_handles(&self, _session: SessionId) -> bool {
        false
    }
    fn session_limits(&self, _session: SessionId) -> wasos_protocol::GpuLimits {
        wasos_protocol::GpuLimits::default()
    }
    fn set_session_limits(
        &mut self,
        _session: SessionId,
        _limits: wasos_protocol::GpuLimits,
    ) -> Result<(), GpuError> {
        Err(GpuError::Unavailable)
    }
    fn clear_session_limits(&mut self, _session: SessionId) {}
    fn physical_vram_bytes(&self) -> u64 {
        0
    }
    fn create_media_preview_pipeline(
        &mut self,
        session: SessionId,
        planes: [wasos_protocol::GpuHandle; 3],
    ) -> Result<[wasos_protocol::GpuHandle; 3], GpuError>;
    fn submit_media_preview(
        &mut self,
        session: SessionId,
        pipeline: wasos_protocol::GpuHandle,
        vbuf: wasos_protocol::GpuHandle,
    ) -> Result<(), GpuError>;
    fn clear_all(&mut self);
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_gpu_backend(
        &self,
        backend: Box<dyn GpuBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.gpu.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.gpu.replace(Some((id, backend)));
        Ok(())
    }

    pub fn has_gpu_backend(&self) -> bool {
        self.gpu.borrow().is_some()
    }

    pub fn is_gpu_process(&self) -> bool {
        self.gpu
            .borrow()
            .as_ref()
            .is_some_and(|(_, backend)| backend.is_out_of_process())
    }

    pub fn gpu_stats(&self) -> Result<GpuStats, GpuError> {
        let gpu = self.gpu.borrow();
        let (_, backend) = gpu.as_ref().ok_or(GpuError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn gpu_budget_stats(&self) -> Result<GpuBudgetStats, GpuError> {
        let gpu = self.gpu.borrow();
        let (_, backend) = gpu.as_ref().ok_or(GpuError::Unavailable)?;
        Ok(backend.budget_stats())
    }

    pub fn gpu_child_pid(&self) -> Option<u32> {
        self.gpu
            .borrow()
            .as_ref()
            .and_then(|(_, backend)| backend.budget_stats().child_pid)
    }

    pub fn kill_gpu_child(&self) -> bool {
        self.gpu
            .borrow_mut()
            .as_mut()
            .is_some_and(|(_, backend)| backend.kill_gpu_child())
    }

    pub fn recover_gpu_child(&self) {
        if let Some((_, backend)) = self.gpu.borrow_mut().as_mut() {
            backend.recover_gpu_child();
        }
    }

    pub fn close_gpu_session(&self, session: SessionId) {
        if let Some((_, backend)) = self.gpu.borrow_mut().as_mut() {
            backend.close_session(session);
        }
    }

    pub fn gpu_session_vram_bytes(&self, session: SessionId) -> Result<usize, GpuError> {
        let gpu = self.gpu.borrow();
        let (_, backend) = gpu.as_ref().ok_or(GpuError::Unavailable)?;
        Ok(backend.session_vram_bytes(session))
    }

    pub fn gpu_session_limits(
        &self,
        session: SessionId,
    ) -> Result<wasos_protocol::GpuLimits, GpuError> {
        let gpu = self.gpu.borrow();
        let (_, backend) = gpu.as_ref().ok_or(GpuError::Unavailable)?;
        Ok(backend.session_limits(session))
    }

    pub fn gpu_session_profile(
        &self,
        session: SessionId,
        required: u32,
        optional: u32,
        min_buffer: u32,
    ) -> Result<wasos_protocol::GpuProfile, GpuError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(GpuError::PermissionDenied);
        }
        let mut profile = self
            .gpu
            .borrow()
            .as_ref()
            .ok_or(GpuError::Unavailable)?
            .1
            .profile(session);
        if self.has_media_backend() {
            profile.features |= wasos_protocol::GpuProfile::VIDEO;
        }
        profile.negotiate(required, optional, min_buffer)
    }

    /// Capacidades efectivas por sesión (GQ06): intersección de operación, dispositivo, perfil y permiso.
    pub fn gpu_effective_caps(
        &self,
        session: SessionId,
    ) -> Result<wasos_protocol::GpuEffectiveCaps, GpuError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(GpuError::PermissionDenied);
        }
        let mut caps = self
            .gpu
            .borrow_mut()
            .as_mut()
            .ok_or(GpuError::Unavailable)?
            .1
            .refresh_effective_caps(session);
        if caps.operations != 0 {
            if self.has_media_backend() {
                caps.operations |= wasos_protocol::GpuEffectiveCaps::OP_VIDEO;
            }
            if self.fs.borrow().is_some() {
                caps.operations |= wasos_protocol::GpuEffectiveCaps::OP_FILE_UPLOAD;
                caps.max_file_upload_bytes = wasos_protocol::GPU_MAX_FILE_UPLOAD_BYTES as u32;
            }
        }
        Ok(caps)
    }

    /// Consulta sin bloquear el estado de un envío GPU rastreado (GQ07).
    pub fn gpu_poll_ticket(
        &self,
        session: SessionId,
        ticket: wasos_protocol::GpuTicket,
    ) -> Result<wasos_protocol::GpuCompletionStatus, GpuError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(GpuError::PermissionDenied);
        }
        self.gpu
            .borrow_mut()
            .as_mut()
            .ok_or(GpuError::Unavailable)?
            .1
            .poll_ticket(session, ticket)
    }

    /// Cancela una lectura asíncrona de `Storage` de una sesión (GQ08).
    pub fn gpu_read_buffer_cancel(
        &self,
        session: SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<(), GpuError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(GpuError::PermissionDenied);
        }
        self.gpu
            .borrow_mut()
            .as_mut()
            .ok_or(GpuError::Unavailable)?
            .1
            .read_buffer_cancel(session, read_id)
    }

    pub fn grant_session_gpu_limits(
        &self,
        session: SessionId,
        limits: wasos_protocol::GpuLimits,
    ) -> Result<wasos_protocol::GpuLimits, GpuError> {
        if self.gpu.borrow().is_none() {
            return Err(GpuError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(GpuError::PermissionDenied);
        }
        let validated = limits.validate()?;
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(GpuError::Unavailable)?;
        backend.set_session_limits(session, validated)?;
        Ok(validated)
    }

    /// VRAM física detectada en el adaptador Vulkan (solo host, nunca expuesta al guest).
    pub fn gpu_physical_vram_bytes(&self) -> u64 {
        self.gpu
            .borrow()
            .as_ref()
            .map_or(0, |(_, backend)| backend.physical_vram_bytes())
    }

    /// Techo de VRAM por sesión del perfil GPU Compute para la GPU actual (CMP04).
    pub fn compute_gpu_session_vram_bytes(&self) -> u64 {
        wasos_protocol::GpuLimits::compute_profile_for_vram(self.gpu_physical_vram_bytes())
            .max_session_vram_bytes as u64
    }

    /// Aplica el perfil de cómputo WGSL consentido (`CMP01`/`CMP04`) a una sesión.
    pub fn enable_session_compute_gpu_profile(
        &self,
        session: SessionId,
    ) -> Result<wasos_protocol::GpuLimits, GpuError> {
        let profile =
            wasos_protocol::GpuLimits::compute_profile_for_vram(self.gpu_physical_vram_bytes());
        self.grant_session_gpu_limits(session, profile)
    }

    pub fn revoke_session_gpu_limits(&self, session: SessionId) {
        if let Some((_, backend)) = self.gpu.borrow_mut().as_mut() {
            backend.clear_session_limits(session);
        }
    }

    pub(super) fn invalidate_gpu_frame(&self, session: SessionId) {
        if let Some((_, backend)) = self.gpu.borrow_mut().as_mut() {
            backend.invalidate_frame(session);
        }
    }

    /// Solo para el host. Capturar al programar una entrega o finalización diferida.
    pub fn gpu_submission_id(&self, session: SessionId) -> Option<u64> {
        self.gpu.borrow().as_ref()?.1.submission_id(session)
    }

    pub fn complete_gpu_submission(&self, session: SessionId, id: u64) -> bool {
        self.gpu.borrow_mut().as_mut().is_some_and(|(_, backend)| {
            backend.submission_id(session) == Some(id)
                && backend.complete_session_inflight(session).is_ok()
        })
    }

    pub fn complete_gpu_session_inflight(&self, session: SessionId) {
        if let Some(id) = self.gpu_submission_id(session) {
            self.complete_gpu_submission(session, id);
        }
    }

    pub fn render_gpu_submission(
        &self,
        session: SessionId,
        id: u64,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(GpuError::Unavailable)?;
        if backend.submission_id(session) != Some(id) {
            return Err(GpuError::PermissionDenied);
        }
        backend.render_offscreen(session, width, height)
    }

    pub fn attach_gpu_window(
        &self,
        handle: NativeWindowHandle,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(GpuError::Unavailable)?;
        backend.attach_window(handle, width, height)
    }

    pub fn detach_gpu_window(&self) {
        if let Some((_, backend)) = self.gpu.borrow_mut().as_mut() {
            backend.detach_window();
        }
    }

    pub fn render_gpu_offscreen(
        &self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(GpuError::Unavailable)?;
        backend.render_offscreen(session, width, height)
    }

    pub fn render_gpu_dmabuf(
        &self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Option<(i32, u64, wasos_protocol::GpuSharedSurfaceDesc)>, GpuError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(GpuError::Unavailable)?;
        backend.render_dmabuf(session, width, height)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present_gpu_3d(
        &self,
        session: SessionId,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        scene_dst: Option<(u32, u32, u32, u32)>,
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), GpuError> {
        if let Some(rect) = scene_dst {
            validate_present_rect(win_w, win_h, chrome_h, rect)?;
        }
        if let Some((_, _, _, rect)) = overlay {
            validate_present_rect(win_w, win_h, chrome_h, rect)?;
        }
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(GpuError::Unavailable)?;
        backend.present_window_3d(
            session,
            win_w,
            win_h,
            chrome_h,
            chrome_rgba,
            scene_dst,
            overlay,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present_gpu_2d(
        &self,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        fb_w: u32,
        fb_h: u32,
        fb_rgba: &[u8],
        dst_rect: (u32, u32, u32, u32),
    ) -> Result<(), GpuError> {
        validate_present_rect(win_w, win_h, chrome_h, dst_rect)?;
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(GpuError::Unavailable)?;
        backend.present_window_2d(
            win_w,
            win_h,
            chrome_h,
            chrome_rgba,
            fb_w,
            fb_h,
            fb_rgba,
            dst_rect,
        )
    }

    pub fn remove_gpu(&self) -> bool {
        let Some((id, mut backend)) = self.gpu.take() else {
            return false;
        };
        self.detach_media_gpu();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}

fn validate_present_rect(
    win_w: u32,
    win_h: u32,
    chrome_h: u32,
    rect: (u32, u32, u32, u32),
) -> Result<(), GpuError> {
    let (x, y, w, h) = rect;
    if win_w == 0 || win_h < 2 || chrome_h == 0 || chrome_h >= win_h {
        return Err(GpuError::InvalidArgument);
    }
    if w == 0 || h == 0 || y < chrome_h {
        return Err(GpuError::InvalidArgument);
    }
    if x.checked_add(w).is_none_or(|r| r > win_w) || y.checked_add(h).is_none_or(|b| b > win_h) {
        return Err(GpuError::InvalidArgument);
    }
    Ok(())
}
