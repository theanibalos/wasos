use super::Host;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use wasos_protocol::{
    BlockError, DuplicateProvider, FileError, FileHandle, FileRights, FsBridge, NavGeneration,
    Provider, SessionId, VerifiedOrigin,
};

const MAX_QUEUED_PICKED_FILES_PER_SESSION: usize = 8;

#[derive(Clone, Debug)]
struct PickedFileChoice {
    root: PathBuf,
    rel_path: String,
    rights: FileRights,
}

#[derive(Default)]
pub(super) struct FsPickerState {
    pending_choices: BTreeMap<u64, VecDeque<PickedFileChoice>>,
    guest_grants: BTreeMap<u64, Vec<(Option<NavGeneration>, FileHandle)>>,
}

impl FsPickerState {
    pub(super) fn close_session(&mut self, session: SessionId) {
        self.pending_choices.remove(&session.0);
        self.guest_grants.remove(&session.0);
    }

    pub(super) fn clear_all(&mut self) {
        self.pending_choices.clear();
        self.guest_grants.clear();
    }
}

pub(super) struct HostFsBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) fs: &'a mut dyn FsBackend,
    pub(super) picker: &'a RefCell<FsPickerState>,
}

impl HostFsBridge<'_> {
    fn check_binding_for_grant(
        &self,
        session: SessionId,
        handle: FileHandle,
    ) -> Result<(), FileError> {
        let picker = self.picker.borrow();
        let Some(entries) = picker.guest_grants.get(&session.0) else {
            return Err(FileError::Revoked);
        };
        let Some(&(stored_gen, _)) = entries.iter().find(|(_, h)| *h == handle) else {
            return Err(FileError::Revoked);
        };
        if let Some(expected_gen) = stored_gen {
            let Ok((_, cur_gen)) = self.binding.as_ref() else {
                return Err(FileError::Revoked);
            };
            if *cur_gen != expected_gen {
                return Err(FileError::Revoked);
            }
        }
        Ok(())
    }
}

impl FsBridge for HostFsBridge<'_> {
    fn pick_file(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let nav_gen = match self.binding.as_ref() {
            Ok((_, current_gen)) => Some(*current_gen),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let choice = self
            .picker
            .borrow_mut()
            .pending_choices
            .get_mut(&session.0)
            .and_then(VecDeque::pop_front)
            .ok_or(FileError::NotFound)?;
        if choice.rights != rights {
            return Err(FileError::PermissionDenied);
        }
        let handle =
            self.fs
                .grant_chosen(session, &choice.root, &choice.rel_path, choice.rights)?;
        self.picker
            .borrow_mut()
            .guest_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(handle)
    }

    fn read_file(&self, session: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.read(session, handle)
    }

    fn write_file(
        &mut self,
        session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.write(session, handle, data)
    }

    fn export_file(
        &mut self,
        session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.export(session, handle, data)
    }

    fn revoke_file(&mut self, session: SessionId, handle: FileHandle) -> Result<(), FileError> {
        let removed = {
            let mut picker = self.picker.borrow_mut();
            let Some(entries) = picker.guest_grants.get_mut(&session.0) else {
                return Err(FileError::Revoked);
            };
            let Some(pos) = entries.iter().position(|(_, h)| *h == handle) else {
                return Err(FileError::Revoked);
            };
            entries.remove(pos);
            true
        };
        if removed {
            self.fs.revoke(handle)
        } else {
            Err(FileError::Revoked)
        }
    }
}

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

    pub fn queue_picked_file(
        &self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<(), FileError> {
        if self.fs.borrow().is_none() {
            return Err(FileError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        let mut picker = self.fs_picker.borrow_mut();
        let queue = picker.pending_choices.entry(owner.0).or_default();
        if queue.len() >= MAX_QUEUED_PICKED_FILES_PER_SESSION {
            return Err(FileError::SizeExceeded);
        }
        queue.push_back(PickedFileChoice {
            root: root.to_path_buf(),
            rel_path: rel_path.to_owned(),
            rights,
        });
        Ok(())
    }

    pub fn clear_picked_files(&self, owner: SessionId) {
        self.fs_picker.borrow_mut().pending_choices.remove(&owner.0);
    }

    pub fn pending_picked_files(&self, owner: SessionId) -> usize {
        self.fs_picker
            .borrow()
            .pending_choices
            .get(&owner.0)
            .map_or(0, VecDeque::len)
    }

    pub(super) fn invalidate_fs_generation(&self, session: SessionId, current: NavGeneration) {
        let stale: Vec<FileHandle> = {
            let mut picker = self.fs_picker.borrow_mut();
            let Some(entries) = picker.guest_grants.get_mut(&session.0) else {
                return;
            };
            let mut revoked = Vec::new();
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
            revoked
        };
        if stale.is_empty() {
            return;
        }
        if let Some((_, backend)) = self.fs.borrow_mut().as_mut() {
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
