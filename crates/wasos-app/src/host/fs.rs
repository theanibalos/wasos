use super::Host;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use wasos_protocol::{
    AbiInstanceId, BlockError, DirEntry, DirHandle, DirPickPoll, DuplicateProvider, FileError,
    FileHandle, FilePickKind, FilePickPoll, FilePickRequest, FilePickRequestId, FileRights,
    FsBridge, NavGeneration, Provider, SessionId, VerifiedOrigin,
};

const MAX_QUEUED_PICKED_FILES_PER_SESSION: usize = 8;

#[derive(Clone, Debug)]
struct PickedFileChoice {
    root: PathBuf,
    rel_path: String,
    rights: FileRights,
    expected_identity: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
struct PickedDirChoice {
    root: PathBuf,
    rights: FileRights,
    expected_identity: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
enum AsyncPickStatus {
    Waiting,
    Chosen(PickedFileChoice),
    ChosenDir(PickedDirChoice),
    Stale,
}

#[derive(Clone, Debug)]
struct PendingPickEntry {
    request_id: FilePickRequestId,
    session: SessionId,
    instance: AbiInstanceId,
    nav_gen: Option<NavGeneration>,
    rights: FileRights,
    kind: FilePickKind,
    status: AsyncPickStatus,
}

#[derive(Default)]
pub(super) struct FsPickerState {
    pending_choices: BTreeMap<u64, VecDeque<PickedFileChoice>>,
    pending_dir_choices: BTreeMap<u64, VecDeque<PickedDirChoice>>,
    async_enabled: BTreeSet<u64>,
    pending_picks: BTreeMap<(u64, u64), PendingPickEntry>,
    next_request_id: u64,
    guest_grants: BTreeMap<u64, Vec<(Option<NavGeneration>, FileHandle)>>,
    guest_dir_grants: BTreeMap<u64, Vec<(Option<NavGeneration>, DirHandle)>>,
    pub(super) revoked_files: Vec<FileHandle>,
}

impl FsPickerState {
    pub(super) fn cancel_instance_pick(&mut self, session: SessionId, instance: AbiInstanceId) {
        self.pending_picks.remove(&(session.0, instance.0));
    }

    pub(super) fn close_session(&mut self, session: SessionId) {
        self.pending_choices.remove(&session.0);
        self.pending_dir_choices.remove(&session.0);
        self.async_enabled.remove(&session.0);
        self.pending_picks.retain(|(sid, _), _| *sid != session.0);
        self.guest_dir_grants.remove(&session.0);
        if let Some(entries) = self.guest_grants.remove(&session.0) {
            self.revoked_files
                .extend(entries.into_iter().map(|(_, h)| h));
        }
    }

    pub(super) fn clear_all(&mut self) {
        self.pending_choices.clear();
        self.pending_dir_choices.clear();
        self.async_enabled.clear();
        self.pending_picks.clear();
        self.guest_dir_grants.clear();
        for (_, entries) in std::mem::take(&mut self.guest_grants) {
            self.revoked_files
                .extend(entries.into_iter().map(|(_, h)| h));
        }
    }

    fn alloc_request_id(&mut self) -> Result<FilePickRequestId, FileError> {
        let next = self
            .next_request_id
            .checked_add(1)
            .ok_or(FileError::SizeExceeded)?;
        self.next_request_id = next;
        Ok(FilePickRequestId(next))
    }
}

pub(super) struct HostFsBridge<'a> {
    pub(super) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(super) instance: Option<AbiInstanceId>,
    pub(super) fs: &'a mut dyn FsBackend,
    pub(super) picker: &'a RefCell<FsPickerState>,
    pub(super) activation: &'a RefCell<super::TurnActivation>,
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

    fn check_binding_for_dir_grant(
        &self,
        session: SessionId,
        handle: DirHandle,
    ) -> Result<Option<NavGeneration>, FileError> {
        let picker = self.picker.borrow();
        let Some(entries) = picker.guest_dir_grants.get(&session.0) else {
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
        Ok(stored_gen)
    }
}

impl FsBridge for HostFsBridge<'_> {
    fn pick_file(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        if !self.activation.borrow_mut().consume(session) {
            return Err(FileError::PermissionDenied);
        }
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
        let handle = self.fs.grant_chosen_verified(
            session,
            &choice.root,
            &choice.rel_path,
            choice.rights,
            choice.expected_identity,
        )?;
        self.picker
            .borrow_mut()
            .guest_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(handle)
    }

    fn start_pick_file(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<FilePickPoll, FileError> {
        if !self.activation.borrow_mut().consume(session) {
            return Err(FileError::PermissionDenied);
        }
        let nav_gen = match self.binding.as_ref() {
            Ok((_, current_gen)) => Some(*current_gen),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let queued = self
            .picker
            .borrow_mut()
            .pending_choices
            .get_mut(&session.0)
            .and_then(VecDeque::pop_front);
        if let Some(choice) = queued {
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
            return Ok(FilePickPoll::Ready(handle));
        }

        let mut picker = self.picker.borrow_mut();
        if !picker.async_enabled.contains(&session.0) {
            return Err(FileError::NotFound);
        }
        let instance = self.instance.ok_or(FileError::Unavailable)?;
        let key = (session.0, instance.0);
        if let Some(existing) = picker.pending_picks.get(&key)
            && !matches!(existing.status, AsyncPickStatus::Stale)
        {
            return Err(FileError::Pending);
        }
        let request_id = picker.alloc_request_id()?;
        picker.pending_picks.insert(
            key,
            PendingPickEntry {
                request_id,
                session,
                instance,
                nav_gen,
                rights,
                kind: FilePickKind::File,
                status: AsyncPickStatus::Waiting,
            },
        );
        Ok(FilePickPoll::Pending)
    }

    fn poll_pick_file(&mut self, session: SessionId) -> Result<FilePickPoll, FileError> {
        let instance = self.instance.ok_or(FileError::NotFound)?;
        let key = (session.0, instance.0);
        let action = {
            let mut picker = self.picker.borrow_mut();
            let Some(entry) = picker.pending_picks.get(&key) else {
                return Err(FileError::NotFound);
            };
            match &entry.status {
                AsyncPickStatus::Waiting if entry.kind == FilePickKind::File => {
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        }
                    }
                    return Ok(FilePickPoll::Pending);
                }
                AsyncPickStatus::Stale => {
                    picker.pending_picks.remove(&key);
                    return Err(FileError::Revoked);
                }
                AsyncPickStatus::Chosen(_) => {
                    let entry = picker.pending_picks.remove(&key).expect("entrada presente");
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            return Err(FileError::Revoked);
                        }
                    }
                    let AsyncPickStatus::Chosen(choice) = entry.status else {
                        unreachable!();
                    };
                    (entry.nav_gen, entry.rights, choice)
                }
                AsyncPickStatus::Waiting | AsyncPickStatus::ChosenDir(_) => {
                    return Err(FileError::NotFound);
                }
            }
        };
        let (nav_gen, expected_rights, choice) = action;
        if choice.rights != expected_rights {
            return Err(FileError::PermissionDenied);
        }
        let handle = self.fs.grant_chosen_verified(
            session,
            &choice.root,
            &choice.rel_path,
            choice.rights,
            choice.expected_identity,
        )?;
        self.picker
            .borrow_mut()
            .guest_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(FilePickPoll::Ready(handle))
    }

    fn cancel_pick_file(&mut self, session: SessionId) -> Result<bool, FileError> {
        let Some(instance) = self.instance else {
            return Ok(false);
        };
        let mut picker = self.picker.borrow_mut();
        let key = (session.0, instance.0);
        if picker
            .pending_picks
            .get(&key)
            .is_some_and(|e| e.kind == FilePickKind::File)
        {
            Ok(picker.pending_picks.remove(&key).is_some())
        } else {
            Ok(false)
        }
    }

    fn start_pick_dir(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<DirPickPoll, FileError> {
        if rights == FileRights::Export {
            return Err(FileError::PermissionDenied);
        }
        if !self.activation.borrow_mut().consume(session) {
            return Err(FileError::PermissionDenied);
        }
        let nav_gen = match self.binding.as_ref() {
            Ok((_, current_gen)) => Some(*current_gen),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let queued = self
            .picker
            .borrow_mut()
            .pending_dir_choices
            .get_mut(&session.0)
            .and_then(VecDeque::pop_front);
        if let Some(choice) = queued {
            if choice.rights != rights {
                return Err(FileError::PermissionDenied);
            }
            let handle = self.fs.grant_dir_verified(
                session,
                &choice.root,
                choice.rights,
                choice.expected_identity,
            )?;
            self.picker
                .borrow_mut()
                .guest_dir_grants
                .entry(session.0)
                .or_default()
                .push((nav_gen, handle));
            return Ok(DirPickPoll::Ready(handle));
        }

        let mut picker = self.picker.borrow_mut();
        if !picker.async_enabled.contains(&session.0) {
            return Err(FileError::NotFound);
        }
        let instance = self.instance.ok_or(FileError::Unavailable)?;
        let key = (session.0, instance.0);
        if let Some(existing) = picker.pending_picks.get(&key)
            && !matches!(existing.status, AsyncPickStatus::Stale)
        {
            return Err(FileError::Pending);
        }
        let request_id = picker.alloc_request_id()?;
        picker.pending_picks.insert(
            key,
            PendingPickEntry {
                request_id,
                session,
                instance,
                nav_gen,
                rights,
                kind: FilePickKind::Dir,
                status: AsyncPickStatus::Waiting,
            },
        );
        Ok(DirPickPoll::Pending)
    }

    fn poll_pick_dir(&mut self, session: SessionId) -> Result<DirPickPoll, FileError> {
        let instance = self.instance.ok_or(FileError::NotFound)?;
        let key = (session.0, instance.0);
        let action = {
            let mut picker = self.picker.borrow_mut();
            let Some(entry) = picker.pending_picks.get(&key) else {
                return Err(FileError::NotFound);
            };
            match &entry.status {
                AsyncPickStatus::Waiting if entry.kind == FilePickKind::Dir => {
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            picker.pending_picks.remove(&key);
                            return Err(FileError::Revoked);
                        }
                    }
                    return Ok(DirPickPoll::Pending);
                }
                AsyncPickStatus::Stale => {
                    picker.pending_picks.remove(&key);
                    return Err(FileError::Revoked);
                }
                AsyncPickStatus::ChosenDir(_) => {
                    let entry = picker.pending_picks.remove(&key).expect("entrada presente");
                    if let Some(expected_gen) = entry.nav_gen {
                        let Ok((_, cur_gen)) = self.binding.as_ref() else {
                            return Err(FileError::Revoked);
                        };
                        if *cur_gen != expected_gen {
                            return Err(FileError::Revoked);
                        }
                    }
                    let AsyncPickStatus::ChosenDir(choice) = entry.status else {
                        unreachable!();
                    };
                    (entry.nav_gen, entry.rights, choice)
                }
                AsyncPickStatus::Waiting | AsyncPickStatus::Chosen(_) => {
                    return Err(FileError::NotFound);
                }
            }
        };
        let (nav_gen, expected_rights, choice) = action;
        if choice.rights != expected_rights {
            return Err(FileError::PermissionDenied);
        }
        let handle = self.fs.grant_dir_verified(
            session,
            &choice.root,
            choice.rights,
            choice.expected_identity,
        )?;
        self.picker
            .borrow_mut()
            .guest_dir_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(DirPickPoll::Ready(handle))
    }

    fn cancel_pick_dir(&mut self, session: SessionId) -> Result<bool, FileError> {
        let Some(instance) = self.instance else {
            return Ok(false);
        };
        let mut picker = self.picker.borrow_mut();
        let key = (session.0, instance.0);
        if picker
            .pending_picks
            .get(&key)
            .is_some_and(|e| e.kind == FilePickKind::Dir)
        {
            Ok(picker.pending_picks.remove(&key).is_some())
        } else {
            Ok(false)
        }
    }

    fn list_dir(
        &self,
        session: SessionId,
        dir: DirHandle,
        subpath: &str,
    ) -> Result<Vec<DirEntry>, FileError> {
        self.check_binding_for_dir_grant(session, dir)?;
        self.fs.list_dir(session, dir, subpath)
    }

    fn open_dir_file(
        &mut self,
        session: SessionId,
        dir: DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let nav_gen = self.check_binding_for_dir_grant(session, dir)?;
        let handle = self.fs.open_file_in_dir(session, dir, rel_path, rights)?;
        self.picker
            .borrow_mut()
            .guest_grants
            .entry(session.0)
            .or_default()
            .push((nav_gen, handle));
        Ok(handle)
    }

    fn revoke_dir(&mut self, session: SessionId, dir: DirHandle) -> Result<(), FileError> {
        {
            let mut picker = self.picker.borrow_mut();
            let Some(entries) = picker.guest_dir_grants.get_mut(&session.0) else {
                return Err(FileError::Revoked);
            };
            let Some(pos) = entries.iter().position(|(_, h)| *h == dir) else {
                return Err(FileError::Revoked);
            };
            entries.remove(pos);
        }
        let revoked_files = self.fs.revoke_dir(dir)?;
        if !revoked_files.is_empty() {
            let mut picker = self.picker.borrow_mut();
            if let Some(entries) = picker.guest_grants.get_mut(&session.0) {
                entries.retain(|(_, h)| !revoked_files.contains(h));
            }
            picker.revoked_files.extend(revoked_files);
        }
        Ok(())
    }

    fn read_file(&self, session: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.read(session, handle)
    }

    fn read_file_range(
        &self,
        session: SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, FileError> {
        self.check_binding_for_grant(session, handle)?;
        self.fs.read_range(session, handle, offset, len)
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
            self.picker.borrow_mut().revoked_files.push(handle);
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
    fn inspect_native_choice(
        &self,
        selected: &Path,
    ) -> Result<(PathBuf, String, Option<(u64, u64)>), FileError>;
    fn inspect_native_dir_choice(
        &self,
        selected: &Path,
    ) -> Result<(PathBuf, Option<(u64, u64)>), FileError>;
    fn grant_dir_verified(
        &mut self,
        owner: SessionId,
        root: &Path,
        rights: FileRights,
        expected_identity: Option<(u64, u64)>,
    ) -> Result<DirHandle, FileError>;
    fn list_dir(
        &self,
        caller: SessionId,
        handle: DirHandle,
        subpath: &str,
    ) -> Result<Vec<DirEntry>, FileError>;
    fn open_file_in_dir(
        &mut self,
        caller: SessionId,
        dir: DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError>;
    fn revoke_dir(&mut self, handle: DirHandle) -> Result<Vec<FileHandle>, FileError>;
    fn active_dir_grants(&self) -> usize;
    fn grant_chosen(
        &mut self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError>;
    fn grant_chosen_verified(
        &mut self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
        expected_identity: Option<(u64, u64)>,
    ) -> Result<FileHandle, FileError>;
    fn read(&self, caller: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError>;
    fn read_range(
        &self,
        caller: SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, FileError>;
    fn open_pinned_read(
        &self,
        caller: SessionId,
        handle: FileHandle,
    ) -> Result<(std::fs::File, u64), FileError>;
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

    pub fn queue_picked_dir(
        &self,
        owner: SessionId,
        root: &Path,
        rights: FileRights,
    ) -> Result<(), FileError> {
        if rights == FileRights::Export {
            return Err(FileError::PermissionDenied);
        }
        if self.fs.borrow().is_none() {
            return Err(FileError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        let mut picker = self.fs_picker.borrow_mut();
        let queue = picker.pending_dir_choices.entry(owner.0).or_default();
        if queue.len() >= MAX_QUEUED_PICKED_FILES_PER_SESSION {
            return Err(FileError::SizeExceeded);
        }
        queue.push_back(PickedDirChoice {
            root: root.to_path_buf(),
            rights,
            expected_identity: None,
        });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_picked_dir(
        &self,
        request_id: FilePickRequestId,
        owner: SessionId,
        instance: AbiInstanceId,
        nav_gen: NavGeneration,
        root: &Path,
        rights: FileRights,
    ) -> Result<(), FileError> {
        if rights == FileRights::Export {
            return Err(FileError::PermissionDenied);
        }
        if self.fs.borrow().is_none() {
            return Err(FileError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        let current_gen = match self.current_nav_binding(owner) {
            Ok((_, g)) => Some(g),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let mut picker = self.fs_picker.borrow_mut();
        let Some(entry) = picker.pending_picks.get_mut(&(owner.0, instance.0)) else {
            return Err(FileError::Revoked);
        };
        if entry.request_id != request_id
            || entry.session != owner
            || entry.instance != instance
            || entry.kind != FilePickKind::Dir
            || !matches!(entry.status, AsyncPickStatus::Waiting)
        {
            return Err(FileError::Revoked);
        }
        if let Some(expected_gen) = entry.nav_gen
            && (expected_gen != nav_gen || current_gen != Some(expected_gen))
        {
            entry.status = AsyncPickStatus::Stale;
            return Err(FileError::Revoked);
        }
        if entry.rights != rights {
            return Err(FileError::PermissionDenied);
        }
        entry.status = AsyncPickStatus::ChosenDir(PickedDirChoice {
            root: root.to_path_buf(),
            rights,
            expected_identity: None,
        });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_native_picked_dir(
        &self,
        request_id: FilePickRequestId,
        owner: SessionId,
        instance: AbiInstanceId,
        nav_gen: NavGeneration,
        selected_path: &Path,
        rights: FileRights,
    ) -> Result<(), FileError> {
        if rights == FileRights::Export {
            return Err(FileError::PermissionDenied);
        }
        if self.fs.borrow().is_none() {
            return Err(FileError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        let current_gen = match self.current_nav_binding(owner) {
            Ok((_, g)) => Some(g),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        {
            let mut picker = self.fs_picker.borrow_mut();
            let Some(entry) = picker.pending_picks.get_mut(&(owner.0, instance.0)) else {
                return Err(FileError::Revoked);
            };
            if entry.request_id != request_id
                || entry.session != owner
                || entry.instance != instance
                || entry.kind != FilePickKind::Dir
                || !matches!(entry.status, AsyncPickStatus::Waiting)
            {
                return Err(FileError::Revoked);
            }
            if let Some(expected_gen) = entry.nav_gen
                && (expected_gen != nav_gen || current_gen != Some(expected_gen))
            {
                entry.status = AsyncPickStatus::Stale;
                return Err(FileError::Revoked);
            }
            if entry.rights != rights {
                return Err(FileError::PermissionDenied);
            }
        }
        let (canonical_root, expected_identity) = {
            let fs = self.fs.borrow();
            let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
            backend.inspect_native_dir_choice(selected_path)?
        };
        let mut picker = self.fs_picker.borrow_mut();
        let Some(entry) = picker.pending_picks.get_mut(&(owner.0, instance.0)) else {
            return Err(FileError::Revoked);
        };
        if entry.request_id != request_id
            || entry.session != owner
            || entry.instance != instance
            || entry.kind != FilePickKind::Dir
            || !matches!(entry.status, AsyncPickStatus::Waiting)
        {
            return Err(FileError::Revoked);
        }
        if let Some(expected_gen) = entry.nav_gen
            && (expected_gen != nav_gen || current_gen != Some(expected_gen))
        {
            entry.status = AsyncPickStatus::Stale;
            return Err(FileError::Revoked);
        }
        if entry.rights != rights {
            return Err(FileError::PermissionDenied);
        }
        entry.status = AsyncPickStatus::ChosenDir(PickedDirChoice {
            root: canonical_root,
            rights,
            expected_identity,
        });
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

    pub(super) fn open_fs_pinned_read_for_nav(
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
            expected_identity: None,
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

    pub fn enable_async_picker(&self, owner: SessionId, enabled: bool) -> Result<(), FileError> {
        if self.fs.borrow().is_none() {
            return Err(FileError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        let mut picker = self.fs_picker.borrow_mut();
        if enabled {
            picker.async_enabled.insert(owner.0);
        } else {
            picker.async_enabled.remove(&owner.0);
            picker.pending_picks.retain(|(sid, _), _| *sid != owner.0);
        }
        Ok(())
    }

    pub fn pending_pick_request(
        &self,
        owner: SessionId,
        instance: AbiInstanceId,
    ) -> Option<FilePickRequest> {
        let picker = self.fs_picker.borrow();
        let entry = picker.pending_picks.get(&(owner.0, instance.0))?;
        if matches!(entry.status, AsyncPickStatus::Stale) {
            return None;
        }
        Some(FilePickRequest {
            request_id: entry.request_id,
            session: entry.session,
            instance: entry.instance,
            nav_gen: entry.nav_gen,
            rights: entry.rights,
            kind: entry.kind,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_picked_file(
        &self,
        request_id: FilePickRequestId,
        owner: SessionId,
        instance: AbiInstanceId,
        nav_gen: NavGeneration,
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
        let current_gen = match self.current_nav_binding(owner) {
            Ok((_, g)) => Some(g),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        let mut picker = self.fs_picker.borrow_mut();
        let Some(entry) = picker.pending_picks.get_mut(&(owner.0, instance.0)) else {
            return Err(FileError::Revoked);
        };
        if entry.request_id != request_id
            || entry.session != owner
            || entry.instance != instance
            || entry.kind != FilePickKind::File
            || !matches!(entry.status, AsyncPickStatus::Waiting)
        {
            return Err(FileError::Revoked);
        }
        if let Some(expected_gen) = entry.nav_gen
            && (expected_gen != nav_gen || current_gen != Some(expected_gen))
        {
            entry.status = AsyncPickStatus::Stale;
            return Err(FileError::Revoked);
        }
        if entry.rights != rights {
            return Err(FileError::PermissionDenied);
        }
        entry.status = AsyncPickStatus::Chosen(PickedFileChoice {
            root: root.to_path_buf(),
            rel_path: rel_path.to_owned(),
            rights,
            expected_identity: None,
        });
        Ok(())
    }

    /// Valida una ruta absoluta elegida en el diálogo nativo del SO y la asocia
    /// a la solicitud pendiente capturando su identidad `(dev, ino)` en Unix.
    /// Si el archivo cambia o es sustituido antes del `fs_pick_poll`, la concesión
    /// se rechaza con `FileError::EscapeDenied`.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_native_picked_file(
        &self,
        request_id: FilePickRequestId,
        owner: SessionId,
        instance: AbiInstanceId,
        nav_gen: NavGeneration,
        selected_path: &Path,
        rights: FileRights,
    ) -> Result<(), FileError> {
        if self.fs.borrow().is_none() {
            return Err(FileError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(FileError::WrongOwner);
        }
        let current_gen = match self.current_nav_binding(owner) {
            Ok((_, g)) => Some(g),
            Err(BlockError::Unavailable) => None,
            Err(_) => return Err(FileError::Revoked),
        };
        // Validar correlación, generación y derechos antes de tocar el sistema de archivos.
        {
            let mut picker = self.fs_picker.borrow_mut();
            let Some(entry) = picker.pending_picks.get_mut(&(owner.0, instance.0)) else {
                return Err(FileError::Revoked);
            };
            if entry.request_id != request_id
                || entry.session != owner
                || entry.instance != instance
                || !matches!(entry.status, AsyncPickStatus::Waiting)
            {
                return Err(FileError::Revoked);
            }
            if let Some(expected_gen) = entry.nav_gen
                && (expected_gen != nav_gen || current_gen != Some(expected_gen))
            {
                entry.status = AsyncPickStatus::Stale;
                return Err(FileError::Revoked);
            }
            if entry.rights != rights {
                return Err(FileError::PermissionDenied);
            }
        }
        let (canonical_root, rel_path, expected_identity) = {
            let fs = self.fs.borrow();
            let (_, backend) = fs.as_ref().ok_or(FileError::Unavailable)?;
            match backend.inspect_native_choice(selected_path) {
                Ok(info) => info,
                Err(FileError::NotFound)
                    if matches!(rights, FileRights::Write | FileRights::Export) =>
                {
                    // Permitir crear un archivo nuevo únicamente en el destino explícito
                    // elegido en el diálogo de guardar, sin seguir enlaces simbólicos.
                    let raw = selected_path.to_str().ok_or(FileError::EscapeDenied)?;
                    if raw.is_empty()
                        || raw.contains('\0')
                        || raw.contains('\\')
                        || !selected_path.is_absolute()
                    {
                        return Err(FileError::EscapeDenied);
                    }
                    let parent = selected_path.parent().ok_or(FileError::EscapeDenied)?;
                    let file_name = selected_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .ok_or(FileError::EscapeDenied)?;
                    if file_name.is_empty()
                        || file_name.contains('/')
                        || file_name.contains('\\')
                        || file_name.contains('\0')
                        || matches!(file_name, "." | "..")
                    {
                        return Err(FileError::EscapeDenied);
                    }
                    let pmeta =
                        std::fs::symlink_metadata(parent).map_err(|_| FileError::EscapeDenied)?;
                    if pmeta.file_type().is_symlink() || !pmeta.is_dir() {
                        return Err(FileError::EscapeDenied);
                    }
                    let cparent =
                        std::fs::canonicalize(parent).map_err(|_| FileError::EscapeDenied)?;
                    let target = cparent.join(file_name);
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&target)
                        .map_err(|_| FileError::PermissionDenied)?;
                    backend.inspect_native_choice(&target)?
                }
                Err(err) => return Err(err),
            }
        };
        // Revalidar solicitud tras inspeccionar el disco.
        let mut picker = self.fs_picker.borrow_mut();
        let Some(entry) = picker.pending_picks.get_mut(&(owner.0, instance.0)) else {
            return Err(FileError::Revoked);
        };
        if entry.request_id != request_id
            || entry.session != owner
            || entry.instance != instance
            || entry.kind != FilePickKind::File
            || !matches!(entry.status, AsyncPickStatus::Waiting)
        {
            return Err(FileError::Revoked);
        }
        if let Some(expected_gen) = entry.nav_gen
            && (expected_gen != nav_gen || current_gen != Some(expected_gen))
        {
            entry.status = AsyncPickStatus::Stale;
            return Err(FileError::Revoked);
        }
        if entry.rights != rights {
            return Err(FileError::PermissionDenied);
        }
        entry.status = AsyncPickStatus::Chosen(PickedFileChoice {
            root: canonical_root,
            rel_path,
            rights,
            expected_identity,
        });
        Ok(())
    }

    pub fn cancel_picked_file(
        &self,
        request_id: FilePickRequestId,
        owner: SessionId,
        instance: AbiInstanceId,
    ) -> bool {
        let mut picker = self.fs_picker.borrow_mut();
        let key = (owner.0, instance.0);
        let matches_active = picker.pending_picks.get(&key).is_some_and(|entry| {
            entry.request_id == request_id && !matches!(entry.status, AsyncPickStatus::Stale)
        });
        if matches_active {
            picker.pending_picks.remove(&key);
            true
        } else {
            false
        }
    }

    pub(super) fn invalidate_fs_generation(&self, session: SessionId, current: NavGeneration) {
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
