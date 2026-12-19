use super::Host;
use wasos_protocol::{
    BufferError, BufferHandle, BufferRange, BufferRights, DuplicateProvider, LeaseId, Provider,
    SessionId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataPlaneStats {
    pub active_buffers: usize,
    pub active_leases: usize,
    pub total_bytes: usize,
}

#[allow(dead_code)]
pub(crate) trait DataBackend {
    fn allocate(
        &mut self,
        owner: SessionId,
        size: usize,
        rights: BufferRights,
    ) -> Result<BufferHandle, BufferError>;
    fn write(
        &mut self,
        caller: SessionId,
        handle: BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), BufferError>;
    fn read(
        &self,
        caller: SessionId,
        handle: BufferHandle,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError>;
    fn seal(&mut self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError>;
    fn lease(
        &mut self,
        owner: SessionId,
        handle: BufferHandle,
        borrower: SessionId,
    ) -> Result<LeaseId, BufferError>;
    fn read_lease(
        &self,
        borrower: SessionId,
        lease: LeaseId,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError>;
    fn return_lease(&mut self, borrower: SessionId, lease: LeaseId) -> Result<(), BufferError>;
    fn free(&mut self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
    fn stats(&self) -> DataPlaneStats;
    fn session_bytes(&self, owner: SessionId) -> usize;
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_data_backend(
        &self,
        backend: Box<dyn DataBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.data_plane.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.data_plane.replace(Some((id, backend)));
        Ok(())
    }

    pub fn data_plane_stats(&self) -> Result<DataPlaneStats, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        Ok(backend.stats())
    }

    pub fn session_buffer_bytes(&self, owner: SessionId) -> Result<usize, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        Ok(backend.session_bytes(owner))
    }

    pub fn allocate_buffer(
        &self,
        owner: SessionId,
        size: usize,
        rights: BufferRights,
    ) -> Result<BufferHandle, BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(BufferError::WrongOwner);
        }
        backend.allocate(owner, size, rights)
    }

    pub fn write_buffer(
        &self,
        caller: SessionId,
        handle: BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.write(caller, handle, offset, src)
    }

    pub fn read_buffer(
        &self,
        caller: SessionId,
        handle: BufferHandle,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        backend.read(caller, handle, range)
    }

    pub fn seal_buffer(&self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.seal(caller, handle)
    }

    pub fn lease_buffer(
        &self,
        owner: SessionId,
        handle: BufferHandle,
        borrower: SessionId,
    ) -> Result<LeaseId, BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        let sessions = self.sessions.borrow();
        if !sessions.contains_key(&owner.0) || !sessions.contains_key(&borrower.0) {
            return Err(BufferError::WrongOwner);
        }
        backend.lease(owner, handle, borrower)
    }

    pub fn read_lease(
        &self,
        borrower: SessionId,
        lease: LeaseId,
        range: BufferRange,
    ) -> Result<Vec<u8>, BufferError> {
        let data = self.data_plane.borrow();
        let (_, backend) = data.as_ref().ok_or(BufferError::Unavailable)?;
        backend.read_lease(borrower, lease, range)
    }

    pub fn return_lease(&self, borrower: SessionId, lease: LeaseId) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.return_lease(borrower, lease)
    }

    pub fn free_buffer(&self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError> {
        let mut data = self.data_plane.borrow_mut();
        let (_, backend) = data.as_mut().ok_or(BufferError::Unavailable)?;
        backend.free(caller, handle)
    }

    pub fn remove_data_plane(&self) -> bool {
        let Some((id, mut backend)) = self.data_plane.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
