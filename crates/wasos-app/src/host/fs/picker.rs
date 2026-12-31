use super::super::Host;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use wasos_protocol::{
    AbiInstanceId, BlockError, DirHandle, FileError, FileHandle, FilePickKind, FilePickRequest,
    FilePickRequestId, FileRights, NavGeneration, SessionId,
};

const MAX_QUEUED_PICKED_FILES_PER_SESSION: usize = 8;

#[derive(Clone, Debug)]
pub(super) struct PickedFileChoice {
    pub(super) root: PathBuf,
    pub(super) rel_path: String,
    pub(super) rights: FileRights,
    pub(super) expected_identity: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
pub(super) struct PickedDirChoice {
    pub(super) root: PathBuf,
    pub(super) rights: FileRights,
    pub(super) expected_identity: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
pub(super) enum AsyncPickStatus {
    Waiting,
    Chosen(PickedFileChoice),
    ChosenDir(PickedDirChoice),
    Stale,
}

#[derive(Clone, Debug)]
pub(super) struct PendingPickEntry {
    pub(super) request_id: FilePickRequestId,
    pub(super) session: SessionId,
    pub(super) instance: AbiInstanceId,
    pub(super) nav_gen: Option<NavGeneration>,
    pub(super) rights: FileRights,
    pub(super) kind: FilePickKind,
    pub(super) status: AsyncPickStatus,
}

#[derive(Default)]
pub(in crate::host) struct FsPickerState {
    pub(super) pending_choices: BTreeMap<u64, VecDeque<PickedFileChoice>>,
    pub(super) pending_dir_choices: BTreeMap<u64, VecDeque<PickedDirChoice>>,
    pub(super) async_enabled: BTreeSet<u64>,
    pub(super) pending_picks: BTreeMap<(u64, u64), PendingPickEntry>,
    next_request_id: u64,
    pub(super) guest_grants: BTreeMap<u64, Vec<(Option<NavGeneration>, FileHandle)>>,
    pub(super) guest_dir_grants: BTreeMap<u64, Vec<(Option<NavGeneration>, DirHandle)>>,
    pub(in crate::host) revoked_files: Vec<FileHandle>,
}

impl FsPickerState {
    pub(in crate::host) fn cancel_instance_pick(
        &mut self,
        session: SessionId,
        instance: AbiInstanceId,
    ) {
        self.pending_picks.remove(&(session.0, instance.0));
    }

    pub(in crate::host) fn close_session(&mut self, session: SessionId) {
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

    pub(in crate::host) fn clear_all(&mut self) {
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

    pub(super) fn alloc_request_id(&mut self) -> Result<FilePickRequestId, FileError> {
        let next = self
            .next_request_id
            .checked_add(1)
            .ok_or(FileError::SizeExceeded)?;
        self.next_request_id = next;
        Ok(FilePickRequestId(next))
    }
}

impl Host {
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
}
