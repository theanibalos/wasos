use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_surface(&self) -> Result<(), DuplicateProvider> {
        self.install_surface_backend(
            Box::new(SurfaceAdapter {
                inner: wasos_surface::SurfaceManager::default(),
            }),
            wasos_surface::SurfaceManager::default(),
        )
    }

    pub fn install_surface_with_limits(
        &self,
        limits: wasos_protocol::SurfaceLimits,
    ) -> Result<(), wasos_protocol::SurfaceError> {
        let mgr = wasos_surface::SurfaceManager::with_limits(limits)?;
        let provider = wasos_surface::SurfaceManager::with_limits(limits)?;
        self.install_surface_backend(Box::new(SurfaceAdapter { inner: mgr }), provider)
            .map_err(|_| wasos_protocol::SurfaceError::Unavailable)
    }
}

struct SurfaceAdapter {
    inner: wasos_surface::SurfaceManager,
}

impl crate::SurfaceBackend for SurfaceAdapter {
    fn create(
        &mut self,
        owner: wasos_protocol::SessionId,
        width: u32,
        height: u32,
    ) -> Result<wasos_protocol::SurfaceId, wasos_protocol::SurfaceError> {
        self.inner.create(owner, width, height)
    }

    fn is_initialized(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<bool, wasos_protocol::SurfaceError> {
        Ok(self.inner.state(caller, id)? == wasos_surface::SurfaceState::Ready)
    }

    fn frame_seq(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<u64, wasos_protocol::SurfaceError> {
        self.inner.frame_seq(caller, id)
    }

    fn present(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        commands: &[wasos_protocol::DrawCommand],
    ) -> Result<u64, wasos_protocol::SurfaceError> {
        self.inner.present(caller, id, commands)
    }

    fn present_rgba(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<u64, wasos_protocol::SurfaceError> {
        self.inner.present_rgba(caller, id, width, height, rgba)
    }

    fn resize(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), wasos_protocol::SurfaceError> {
        self.inner.resize(caller, id, width, height)
    }

    fn dimensions(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<(u32, u32), wasos_protocol::SurfaceError> {
        self.inner.dimensions(caller, id)
    }

    fn pixel(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        x: u32,
        y: u32,
    ) -> Result<Option<wasos_protocol::ColorRgba>, wasos_protocol::SurfaceError> {
        self.inner.pixel(caller, id, x, y)
    }

    fn framebuffer(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<Option<Vec<u8>>, wasos_protocol::SurfaceError> {
        Ok(self.inner.framebuffer(caller, id)?.map(|b| b.to_vec()))
    }

    fn with_framebuffer(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
        f: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<(), wasos_protocol::SurfaceError> {
        let fb = self.inner.framebuffer(caller, id)?;
        f(fb);
        Ok(())
    }

    fn destroy(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::SurfaceId,
    ) -> Result<(), wasos_protocol::SurfaceError> {
        self.inner.destroy(caller, id)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }

    fn stats(&self) -> crate::SurfaceStats {
        crate::SurfaceStats {
            active_surfaces: self.inner.active_surfaces(),
            allocated_bytes: self.inner.allocated_bytes(),
        }
    }
}
