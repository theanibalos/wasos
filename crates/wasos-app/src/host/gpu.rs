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

#[allow(dead_code)]
pub(crate) trait GpuBackend: GpuBridge {
    fn as_bridge_mut(&mut self) -> &mut dyn GpuBridge;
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
    fn close_session(&mut self, session: SessionId);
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

    pub fn gpu_stats(&self) -> Result<GpuStats, GpuError> {
        let gpu = self.gpu.borrow();
        let (_, backend) = gpu.as_ref().ok_or(GpuError::Unavailable)?;
        Ok(backend.stats())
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
