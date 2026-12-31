use super::SharedProvider;
use crate::Host;
use std::cell::RefCell;
use std::rc::Rc;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_fs(&self) -> Result<(), DuplicateProvider> {
        let (inner, provider) = SharedProvider::new(wasos_fs::FileService::default());
        self.install_fs_backend(Box::new(FsAdapter { inner }), provider)
    }

    pub fn install_fs_with_limits(
        &self,
        limits: wasos_protocol::FileLimits,
    ) -> Result<(), wasos_protocol::FileError> {
        let (inner, provider) = SharedProvider::new(wasos_fs::FileService::with_limits(limits)?);
        self.install_fs_backend(Box::new(FsAdapter { inner }), provider)
            .map_err(|_| wasos_protocol::FileError::Unavailable)
    }
}

struct FsAdapter {
    inner: Rc<RefCell<wasos_fs::FileService>>,
}

impl crate::FsBackend for FsAdapter {
    fn inspect_native_choice(
        &self,
        selected: &std::path::Path,
    ) -> Result<(std::path::PathBuf, String, Option<(u64, u64)>), wasos_protocol::FileError> {
        self.inner.borrow().inspect_native_choice(selected)
    }

    fn inspect_native_dir_choice(
        &self,
        selected: &std::path::Path,
    ) -> Result<(std::path::PathBuf, Option<(u64, u64)>), wasos_protocol::FileError> {
        self.inner.borrow().inspect_native_dir_choice(selected)
    }

    fn grant_dir_verified(
        &mut self,
        owner: wasos_protocol::SessionId,
        root: &std::path::Path,
        rights: wasos_protocol::FileRights,
        expected_identity: Option<(u64, u64)>,
    ) -> Result<wasos_protocol::DirHandle, wasos_protocol::FileError> {
        self.inner
            .borrow_mut()
            .grant_dir_verified(owner, root, rights, expected_identity)
    }

    fn list_dir(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::DirHandle,
        subpath: &str,
    ) -> Result<Vec<wasos_protocol::DirEntry>, wasos_protocol::FileError> {
        self.inner.borrow().list_dir(caller, handle, subpath)
    }

    fn open_file_in_dir(
        &mut self,
        caller: wasos_protocol::SessionId,
        dir: wasos_protocol::DirHandle,
        rel_path: &str,
        rights: wasos_protocol::FileRights,
    ) -> Result<wasos_protocol::FileHandle, wasos_protocol::FileError> {
        self.inner
            .borrow_mut()
            .open_file_in_dir(caller, dir, rel_path, rights)
    }

    fn revoke_dir(
        &mut self,
        handle: wasos_protocol::DirHandle,
    ) -> Result<Vec<wasos_protocol::FileHandle>, wasos_protocol::FileError> {
        self.inner.borrow_mut().revoke_dir(handle)
    }

    fn active_dir_grants(&self) -> usize {
        self.inner.borrow().active_dir_grants()
    }

    fn grant_chosen(
        &mut self,
        owner: wasos_protocol::SessionId,
        root: &std::path::Path,
        rel_path: &str,
        rights: wasos_protocol::FileRights,
    ) -> Result<wasos_protocol::FileHandle, wasos_protocol::FileError> {
        self.inner
            .borrow_mut()
            .grant_chosen(owner, root, rel_path, rights)
    }

    fn grant_chosen_verified(
        &mut self,
        owner: wasos_protocol::SessionId,
        root: &std::path::Path,
        rel_path: &str,
        rights: wasos_protocol::FileRights,
        expected_identity: Option<(u64, u64)>,
    ) -> Result<wasos_protocol::FileHandle, wasos_protocol::FileError> {
        self.inner.borrow_mut().grant_chosen_verified(
            owner,
            root,
            rel_path,
            rights,
            expected_identity,
        )
    }

    fn read(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
    ) -> Result<Vec<u8>, wasos_protocol::FileError> {
        self.inner.borrow().read(caller, handle)
    }

    fn read_range(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, wasos_protocol::FileError> {
        self.inner.borrow().read_range(caller, handle, offset, len)
    }

    fn open_pinned_read(
        &self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
    ) -> Result<(std::fs::File, u64), wasos_protocol::FileError> {
        self.inner.borrow().open_pinned_read(caller, handle)
    }

    fn write(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
        data: &[u8],
    ) -> Result<(), wasos_protocol::FileError> {
        self.inner.borrow_mut().write(caller, handle, data)
    }

    fn export(
        &mut self,
        caller: wasos_protocol::SessionId,
        handle: wasos_protocol::FileHandle,
        data: &[u8],
    ) -> Result<(), wasos_protocol::FileError> {
        self.inner.borrow_mut().export(caller, handle, data)
    }

    fn revoke(
        &mut self,
        handle: wasos_protocol::FileHandle,
    ) -> Result<(), wasos_protocol::FileError> {
        self.inner.borrow_mut().revoke(handle)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.borrow_mut().close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.borrow_mut().clear_all();
    }

    fn active_grants(&self) -> usize {
        self.inner.borrow().active_grants()
    }
}
