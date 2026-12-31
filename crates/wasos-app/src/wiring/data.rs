use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_data_plane(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_data::DataPlane::default());
        self.install_data_backend(Box::new(DataAdapter { inner }), provider)
    }

    pub fn install_data_plane_with_limits(
        &self,
        limits: wasos_protocol::DataPlaneLimits,
    ) -> Result<(), wasos_protocol::BufferError> {
        let (inner, provider) = SharedProvider::new(wasos_data::DataPlane::with_limits(limits)?);
        self.install_data_backend(Box::new(DataAdapter { inner }), provider)
            .map_err(|_| wasos_protocol::BufferError::Unavailable)
    }
}

struct DataAdapter {
    inner: Rc<RefCell<wasos_data::DataPlane>>,
}

impl crate::DataBackend for DataAdapter {
    fn allocate(
        &mut self,
        owner: wasos_protocol::SessionId,
        size: usize,
        rights: wasos_protocol::BufferRights,
    ) -> Result<wasos_protocol::BufferHandle, wasos_protocol::BufferError> {
        self.inner.borrow_mut().allocate(owner, size, rights)
    }

    fn write(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.borrow_mut().write(caller, handle, offset, src)
    }

    fn read(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        range: wasos_protocol::BufferRange,
    ) -> Result<Vec<u8>, wasos_protocol::BufferError> {
        self.inner
            .borrow()
            .read(caller, handle, range)
            .map(|slice| slice.to_vec())
    }

    fn seal(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.borrow_mut().seal(caller, handle)
    }

    fn lease(
        &mut self,
        owner: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
        borrower: wasos_protocol::SessionId,
    ) -> Result<wasos_protocol::LeaseId, wasos_protocol::BufferError> {
        self.inner.borrow_mut().lease(owner, handle, borrower)
    }

    fn read_lease(
        &self,
        borrower: wasos_protocol::SessionId,
        lease: wasos_protocol::LeaseId,
        range: wasos_protocol::BufferRange,
    ) -> Result<Vec<u8>, wasos_protocol::BufferError> {
        self.inner
            .borrow()
            .read_lease(borrower, lease, range)
            .map(|slice| slice.to_vec())
    }

    fn return_lease(
        &mut self,
        borrower: wasos_protocol::SessionId,
        lease: wasos_protocol::LeaseId,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.borrow_mut().return_lease(borrower, lease)
    }

    fn free(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::BufferHandle,
    ) -> Result<(), wasos_protocol::BufferError> {
        self.inner.borrow_mut().free(caller, handle)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.borrow_mut().clear_all();
    }

    fn stats(&self) -> crate::DataPlaneStats {
        let inner = self.inner.borrow();
        crate::DataPlaneStats {
            active_buffers: inner.active_buffers(),
            active_leases: inner.active_leases(),
            total_bytes: inner.total_bytes(),
        }
    }

    fn session_bytes(&self, owner: wasos_protocol::SessionId) -> usize {
        self.inner.borrow().session_bytes(owner)
    }
}
