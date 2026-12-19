use super::Host;
use std::path::Path;
use wasos_protocol::{DuplicateProvider, FileError, FileHandle, FileRights, Provider, SessionId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsStats {
    pub active_grants: usize,
}

#[allow(dead_code)]
pub(crate) trait FsBackend {
    fn grant_chosen(
        &mut self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError>;
    fn read(&self, caller: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError>;
    fn write(
        &mut self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError>;
    fn export(
        &mut self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError>;
    fn revoke(&mut self, handle: FileHandle) -> Result<(), FileError>;
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
    fn active_grants(&self) -> usize;
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_fs_backend(
        &self,
        backend: Box<dyn FsBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.fs.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.fs.replace(Some((id, backend)));
        Ok(())
    }

    pub fn fs_stats(&self) -> Result<FsStats, FileError> {
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        Ok(FsStats {
            active_grants: backend.active_grants(),
        })
    }

    pub fn grant_file(
        &self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        backend.grant_chosen(owner, root, rel_path, rights)
    }

    pub fn read_file(&self, caller: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        backend.read(caller, handle)
    }

    pub fn write_file(
        &self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        backend.write(caller, handle, data)
    }

    pub fn export_file(
        &self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        backend.export(caller, handle, data)
    }

    pub fn revoke_file(&self, handle: FileHandle) -> Result<(), FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        backend.revoke(handle)
    }

    pub fn remove_fs(&self) -> bool {
        let Some((id, mut backend)) = self.fs.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
