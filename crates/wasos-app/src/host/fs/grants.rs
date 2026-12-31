use super::super::Host;
use super::picker::AsyncPickStatus;
use super::{FsBackend, FsStats};
use std::path::Path;
use wasos_protocol::{
    DirEntry, DirHandle, DuplicateProvider, FileError, FileHandle, FileRights, NavGeneration,
    Provider, SessionId,
};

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

    pub fn fs_active_dir_grants(&self) -> Result<usize, FileError> {
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        Ok(backend.active_dir_grants())
    }

    pub fn grant_dir(
        &self,
        owner: SessionId,
        root: &Path,
        rights: FileRights,
    ) -> Result<DirHandle, FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        backend.grant_dir_verified(owner, root, rights, None)
    }

    pub fn list_dir(
        &self,
        caller: SessionId,
        handle: DirHandle,
        subpath: &str,
    ) -> Result<Vec<DirEntry>, FileError> {
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        backend.list_dir(caller, handle, subpath)
    }

    pub fn open_dir_file(
        &self,
        caller: SessionId,
        dir: DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        backend.open_file_in_dir(caller, dir, rel_path, rights)
    }

    pub fn revoke_dir(&self, handle: DirHandle) -> Result<(), FileError> {
        let mut fs = self.fs.borrow_mut();
        let (_, backend) = fs.as_mut().ok_or(FileError::Unavailable)?;
        let revoked_files = backend.revoke_dir(handle)?;
        drop(fs);
        for fh in revoked_files {
            self.revoke_media_for_file(fh);
        }
        Ok(())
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

    pub fn read_file_range(
        &self,
        caller: SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, FileError> {
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        backend.read_range(caller, handle, offset, len)
    }

    pub(in crate::host) fn open_fs_pinned_read_for_nav(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        handle: FileHandle,
    ) -> Result<(std::fs::File, u64), FileError> {
        {
            let picker = self.fs_picker.borrow();
            let Some(entries) = picker.guest_grants.get(&session.0) else {
                return Err(FileError::Revoked);
            };
            let Some(&(stored_gen, _)) = entries.iter().find(|(_, h)| *h == handle) else {
                return Err(FileError::Revoked);
            };
            if let Some(expected_gen) = stored_gen
                && nav_gen.0 != 0
                && expected_gen != nav_gen
            {
                return Err(FileError::Revoked);
            }
        }
        let fs = self.fs.borrow();
        let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
        backend.open_pinned_read(session, handle)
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
        let res = backend.revoke(handle);
        drop(fs);
        if res.is_ok() {
            self.revoke_media_for_file(handle);
        }
        res
    }

    pub(in crate::host) fn invalidate_fs_generation(
        &self,
        session: SessionId,
        current: NavGeneration,
    ) {
        let (stale_dirs, mut stale): (Vec<DirHandle>, Vec<FileHandle>) = {
            let mut picker = self.fs_picker.borrow_mut();
            for ((sid, _), entry) in picker.pending_picks.iter_mut() {
                if *sid == session.0
                    && let Some(expected_gen) = entry.nav_gen
                    && expected_gen != current
                {
                    entry.status = AsyncPickStatus::Stale;
                }
            }
            let mut revoked_dirs = Vec::new();
            if let Some(entries) = picker.guest_dir_grants.get_mut(&session.0) {
                entries.retain(|(stored_gen, handle)| {
                    if let Some(g) = stored_gen
                        && *g != current
                    {
                        revoked_dirs.push(*handle);
                        false
                    } else {
                        true
                    }
                });
            }
            let mut revoked = Vec::new();
            if let Some(entries) = picker.guest_grants.get_mut(&session.0) {
                entries.retain(|(stored_gen, handle)| {
                    if let Some(g) = stored_gen
                        && *g != current
                    {
                        revoked.push(*handle);
                        false
                    } else {
                        true
                    }
                });
            }
            (revoked_dirs, revoked)
        };
        if stale_dirs.is_empty() && stale.is_empty() {
            return;
        }
        if let Some((_, backend)) = self.fs.borrow_mut().as_mut() {
            for dir in stale_dirs {
                if let Ok(cascaded) = backend.revoke_dir(dir) {
                    stale.extend(cascaded);
                }
            }
            for handle in stale {
                let _ = backend.revoke(handle);
            }
        }
    }

    pub fn remove_fs(&self) -> bool {
        let Some((id, mut backend)) = self.fs.take() else {
            return false;
        };
        self.fs_picker.borrow_mut().clear_all();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
