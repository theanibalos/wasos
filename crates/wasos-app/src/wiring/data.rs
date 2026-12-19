use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_data_plane(&self) -> Result<(), DuplicateProvider> {
        self.install_data_backend(
            Box::new(DataAdapter {
                inner: wasos_data::DataPlane::default(),
            }),
            wasos_data::DataPlane::default(),
        )
    }

    pub fn install_data_plane_with_limits(
        &self,
        limits: wasos_protocol::DataPlaneLimits,
    ) -> Result<(), wasos_protocol::BufferError> {
        let plane = wasos_data::DataPlane::with_limits(limits)?;
        let provider = wasos_data::DataPlane::with_limits(limits)?;
        self.install_data_backend(Box::new(DataAdapter { inner: plane }), provider)
            .map_err(|_| wasos_protocol::BufferError::Unavailable)
    }
}

struct DataAdapter {
    inner: wasos_data::DataPlane,
}

impl crate::DataBackend for DataAdapter {
    fn allocate(
        &mut self,
        owner: wasos_protocol::SessionId,
        size: usize,
        rights: wasos_protocol::BufferRights,
    ) -> Result<wasos_protocol::BufferHandle, wasos_protocol::BufferError> {
        self.inner.allocate(owner, size, rights)
    }

    fn write(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.write(caller, handle, offset, src)
    }

    fn read(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        range: wasos_protocol::BufferRange,
    ) -> Result<Vec<u8>, wasos_protocol::BufferError> {
        self.inner
            .read(caller, handle, range)
            .map(|slice| slice.to_vec())
    }

    fn seal(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.seal(caller, handle)
    }

    fn lease(
        &mut self,
        owner: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        borrower: wasos_protocol::SessionId,
    ) -> Result<wasos_protocol::LeaseId, wasos_protocol::BufferError> {
        self.inner.lease(owner, handle, borrower)
    }

    fn read_lease(
        &self,
        borrower: wasos_protocol::SessionId,
        lease: wasos_protocol::LeaseId,
        range: wasos_protocol::BufferRange,
    ) -> Result<Vec<u8>, wasos_protocol::BufferError> {
        self.inner
            .read_lease(borrower, lease, range)
            .map(|slice| slice.to_vec())
    }

    fn return_lease(
        &mut self,
        borrower: wasos_protocol::SessionId,
        lease: wasos_protocol::LeaseId,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.return_lease(borrower, lease)
    }

    fn free(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.free(caller, handle)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }

    fn stats(&self) -> crate::DataPlaneStats {
        crate::DataPlaneStats {
            active_buffers: self.inner.active_buffers(),
            active_leases: self.inner.active_leases(),
            total_bytes: self.inner.total_bytes(),
        }
    }

    fn session_bytes(&self, owner: wasos_protocol::SessionId) -> usize {
        self.inner.session_bytes(owner)
    }
}
