use super::Host;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use wasos_protocol::{
    AbiInstanceId, BlockError, DuplicateProvider, FileError, FileHandle, FilePickPoll,
    FilePickRequest, FilePickRequestId, FileRights, FsBridge, NavGeneration, Provider, SessionId,
    VerifiedOrigin,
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
enum AsyncPickStatus {
    Waiting,
    Chosen(PickedFileChoice),
    Stale,
}

#[derive(Clone, Debug)]
struct PendingPickEntry {
    request_id: FilePickRequestId,
    session: SessionId,
    instance: AbiInstanceId,
    nav_gen: Option<NavGeneration>,
    rights: FileRights,
    status: AsyncPickStatus,
}

#[derive(Default)]
pub(super) struct FsPickerState {
    pending_choices: BTreeMap<u64, VecDeque<PickedFileChoice>>,
    async_enabled: BTreeSet<u64>,
    pending_picks: BTreeMap<(u64, u64), PendingPickEntry>,
    next_request_id: u64,
    guest_grants: BTreeMap<u64, Vec<(Option<NavGeneration>, FileHandle)>>,
    pub(super) revoked_files: Vec<FileHandle>,
}

impl FsPickerState {
    pub(super) fn cancel_instance_pick(&mut self, session: SessionId, instance: AbiInstanceId) {
        self.pending_picks.remove(&(session.0, instance.0));
    }

    pub(super) fn close_session(&mut self, session: SessionId) {
        self.pending_choices.remove(&session.0);
        self.async_enabled.remove(&session.0);
        self.pending_picks.retain(|(sid, _), _| *sid != session.0);
        if let Some(entries) = self.guest_grants.remove(&session.0) {
            self.revoked_files
                .extend(entries.into_iter().map(|(_, h)| h));
        }
    }

    pub(super) fn clear_all(&mut self) {
        self.pending_choices.clear();
        self.async_enabled.clear();
        self.pending_picks.clear();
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
                AsyncPickStatus::Waiting => {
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
        Ok(self
            .picker
            .borrow_mut()
            .pending_picks
            .remove(&(session.0, instance.0))
            .is_some())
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
        let stale: Vec<FileHandle> = {
            let mut picker = self.fs_picker.borrow_mut();
            for ((sid, _), entry) in picker.pending_picks.iter_mut() {
                if *sid == session.0
                    && let Some(expected_gen) = entry.nav_gen
                    && expected_gen != current
                {
                    entry.status = AsyncPickStatus::Stale;
                }
            }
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
