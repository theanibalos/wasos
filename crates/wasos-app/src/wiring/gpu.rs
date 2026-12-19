use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_gpu(&self) -> Result<(), DuplicateProvider> {
        self.install_gpu_backend(
            Box::new(GpuAdapter {
                inner: wasos_gpu::GpuService::default(),
            }),
            wasos_gpu::GpuService::default(),
        )
    }

    pub fn install_gpu_with_limits(
        &self,
        limits: wasos_protocol::GpuLimits,
    ) -> Result<(), wasos_protocol::GpuError> {
        let svc = wasos_gpu::GpuService::with_limits(limits)?;
        let provider = wasos_gpu::GpuService::with_limits(limits)?;
        self.install_gpu_backend(Box::new(GpuAdapter { inner: svc }), provider)
            .map_err(|_| wasos_protocol::GpuError::Unavailable)
    }
}

struct GpuAdapter {
    inner: wasos_gpu::GpuService,
}

impl wasos_protocol::GpuBridge for GpuAdapter {
    fn create_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        usage: wasos_protocol::GpuBufferUsage,
        size: usize,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_buffer(session, usage, size)
    }

    fn write_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.write_buffer(session, handle, offset, data)
    }

    fn create_shader(
        &mut self,
        session: wasos_protocol::SessionId,
        wgsl: &str,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_shader(session, wgsl)
    }

    fn create_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuPipelineDesc,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_pipeline(session, desc)
    }

    fn submit_commands(
        &mut self,
        session: wasos_protocol::SessionId,
        cmd_bytes: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.submit_commands(session, cmd_bytes)
    }

    fn destroy_handle(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.destroy_handle(session, handle)
    }
}

impl crate::GpuBackend for GpuAdapter {
    fn as_bridge_mut(&mut self) -> &mut dyn wasos_protocol::GpuBridge {
        &mut self.inner
    }

    fn attach_window(
        &mut self,
        handle: wasos_protocol::NativeWindowHandle,
        width: u32,
        height: u32,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.attach_window(handle, width, height)
    }

    fn detach_window(&mut self) {
        self.inner.detach_window();
    }

    fn render_offscreen(
        &mut self,
        session: wasos_protocol::SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, wasos_protocol::GpuError> {
        self.inner.render_session_offscreen(session, width, height)
    }

    fn present_window_3d(
        &mut self,
        session: wasos_protocol::SessionId,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner
            .present_window_3d(session, win_w, win_h, chrome_h, chrome_rgba)
    }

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
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.present_window_2d(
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

    fn stats(&self) -> crate::GpuStats {
        crate::GpuStats {
            active_buffers: self.inner.active_buffers(),
            active_shaders: self.inner.active_shaders(),
            active_pipelines: self.inner.active_pipelines(),
            total_vram_bytes: self.inner.total_vram_bytes(),
        }
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}
