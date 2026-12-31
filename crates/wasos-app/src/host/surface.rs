use super::Host;
use wasos_protocol::{
    ColorRgba, DrawCommand, DuplicateProvider, Provider, Rect, SessionId, ShellError, SurfaceError,
    SurfaceId, TabId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceStats {
    pub active_surfaces: usize,
    pub allocated_bytes: usize,
}

#[allow(dead_code)]
pub(crate) trait SurfaceBackend {
    fn create(
        &mut self,
        owner: SessionId,
        width: u32,
        height: u32,
    ) -> Result<SurfaceId, SurfaceError>;
    fn is_initialized(&self, caller: SessionId, id: SurfaceId) -> Result<bool, SurfaceError>;
    fn frame_seq(&self, caller: SessionId, id: SurfaceId) -> Result<u64, SurfaceError>;
    fn present(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        commands: &[DrawCommand],
    ) -> Result<u64, SurfaceError>;
    fn present_rgba(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<u64, SurfaceError>;
    fn resize(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), SurfaceError>;
    fn dimensions(&self, caller: SessionId, id: SurfaceId) -> Result<(u32, u32), SurfaceError>;
    fn pixel(
        &self,
        caller: SessionId,
        id: SurfaceId,
        x: u32,
        y: u32,
    ) -> Result<Option<ColorRgba>, SurfaceError>;
    fn framebuffer(
        &self,
        caller: SessionId,
        id: SurfaceId,
    ) -> Result<Option<Vec<u8>>, SurfaceError>;
    fn with_framebuffer(
        &self,
        caller: SessionId,
        id: SurfaceId,
        f: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<(), SurfaceError>;
    fn destroy(&mut self, caller: SessionId, id: SurfaceId) -> Result<(), SurfaceError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
    fn stats(&self) -> SurfaceStats;
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_surface_backend(
        &self,
        backend: Box<dyn SurfaceBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.surface.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.surface.replace(Some((id, backend)));
        Ok(())
    }

    pub fn surface_stats(&self) -> Result<SurfaceStats, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn create_surface(
        &self,
        owner: SessionId,
        width: u32,
        height: u32,
    ) -> Result<SurfaceId, SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(SurfaceError::WrongOwner);
        }
        backend.create(owner, width, height)
    }

    pub fn create_tab_surface(&self, tab: TabId, bounds: Rect) -> Result<SurfaceId, SurfaceError> {
        if self.surface.borrow().is_none() {
            return Err(SurfaceError::Unavailable);
        }
        let sid = {
            let shell = self.shell.borrow();
            let (_, backend) = shell.as_ref().ok_or(SurfaceError::Unavailable)?;
            let map_err = |err: ShellError| match err {
                ShellError::ChromeOverlap => SurfaceError::ChromeOverlap,
                ShellError::InvalidGeometry => SurfaceError::InvalidDimensions,
                ShellError::TabNotFound | ShellError::TabClosed => SurfaceError::SurfaceNotFound,
                ShellError::Unavailable
                | ShellError::TabLimitReached
                | ShellError::InvalidOrigin
                | ShellError::InvalidPolicy => SurfaceError::Unavailable,
            };
            backend.request_surface(tab, bounds).map_err(map_err)?;
            backend.session_of(tab).map_err(map_err)?
        };
        self.create_surface(sid, bounds.width, bounds.height)
    }

    pub fn surface_initialized(
        &self,
        caller: SessionId,
        id: SurfaceId,
    ) -> Result<bool, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.is_initialized(caller, id)
    }

    pub fn surface_frame_seq(&self, caller: SessionId, id: SurfaceId) -> Result<u64, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.frame_seq(caller, id)
    }

    pub fn present_surface(
        &self,
        caller: SessionId,
        id: SurfaceId,
        commands: &[DrawCommand],
    ) -> Result<u64, SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        backend.present(caller, id, commands)
    }

    pub fn present_surface_rgba(
        &self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<u64, SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        backend.present_rgba(caller, id, width, height, rgba)
    }

    pub fn resize_surface(
        &self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        backend.resize(caller, id, width, height)
    }

    pub fn surface_dimensions(
        &self,
        caller: SessionId,
        id: SurfaceId,
    ) -> Result<(u32, u32), SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.dimensions(caller, id)
    }

    pub fn surface_pixel(
        &self,
        caller: SessionId,
        id: SurfaceId,
        x: u32,
        y: u32,
    ) -> Result<Option<ColorRgba>, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.pixel(caller, id, x, y)
    }

    pub fn surface_framebuffer(
        &self,
        caller: SessionId,
        id: SurfaceId,
    ) -> Result<Option<Vec<u8>>, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        backend.framebuffer(caller, id)
    }

    pub fn with_surface_framebuffer<R>(
        &self,
        caller: SessionId,
        id: SurfaceId,
        f: impl FnOnce(Option<&[u8]>) -> R,
    ) -> Result<R, SurfaceError> {
        let surface = self.surface.borrow();
        let (_, backend) = surface.as_ref().ok_or(SurfaceError::Unavailable)?;
        let mut cb = Some(f);
        let mut out = None;
        backend.with_framebuffer(caller, id, &mut |bytes| {
            if let Some(cb) = cb.take() {
                out = Some(cb(bytes));
            }
        })?;
        out.ok_or(SurfaceError::Unavailable)
    }

    pub fn destroy_surface(&self, caller: SessionId, id: SurfaceId) -> Result<(), SurfaceError> {
        let mut surface = self.surface.borrow_mut();
        let (_, backend) = surface.as_mut().ok_or(SurfaceError::Unavailable)?;
        backend.destroy(caller, id)
    }

    pub fn remove_surface(&self) -> bool {
        let Some((id, mut backend)) = self.surface.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
