//! Servicio de archivos locales concedidos de WasOS.

#[cfg(unix)]
mod unix_dir;

use std::fs::{self, File};
use std::io::ErrorKind;
#[cfg(not(unix))]
use std::io::{Read, Seek, SeekFrom};
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use wasos_protocol::{
    DirEntry, DirHandle, FileError, FileHandle, FileLimits, FileRights, MAX_DIR_DEPTH,
    MAX_DIR_GRANTS, MAX_DIR_LIST_ENTRIES, MAX_DIR_REL_PATH_BYTES, Provider, SessionId,
};

pub const FS_PROVIDER_ID: u64 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FileIdentity {
    fn from_metadata(_meta: &fs::Metadata) -> Self {
        Self {
            #[cfg(unix)]
            dev: _meta.dev(),
            #[cfg(unix)]
            ino: _meta.ino(),
        }
    }

    fn as_pair(&self) -> Option<(u64, u64)> {
        #[cfg(unix)]
        {
            Some((self.dev, self.ino))
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}

struct GrantSlot {
    owner: SessionId,
    rights: FileRights,
    root: PathBuf,
    rel: PathBuf,
    canonical: PathBuf,
    identity: FileIdentity,
    pinned_read: Option<File>,
    pinned_write: Option<File>,
    parent_dir: Option<DirHandle>,
}

struct GrantEntry {
    generation: u64,
    slot: Option<GrantSlot>,
}

struct DirGrantSlot {
    owner: SessionId,
    rights: FileRights,
    #[cfg_attr(unix, allow(dead_code))]
    canonical_root: PathBuf,
    #[cfg(unix)]
    dir_fd: OwnedFd,
}

struct DirGrantEntry {
    generation: u64,
    slot: Option<DirGrantSlot>,
}

/// Gestor de concesiones de archivos y carpetas locales elegidos por el host sin escape posible.
pub struct FileService {
    limits: FileLimits,
    entries: Vec<GrantEntry>,
    active_grants: usize,
    dir_entries: Vec<DirGrantEntry>,
    active_dir_grants: usize,
}

impl Default for FileService {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for FileService {
    fn id(&self) -> u64 {
        FS_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl FileService {
    pub fn new() -> Self {
        Self {
            limits: FileLimits::default(),
            entries: Vec::new(),
            active_grants: 0,
            dir_entries: Vec::new(),
            active_dir_grants: 0,
        }
    }

    pub fn with_limits(limits: FileLimits) -> Result<Self, FileError> {
        let validated = FileLimits::new(
            limits.max_grants,
            limits.max_read_bytes,
            limits.max_write_bytes,
        )?;
        Ok(Self {
            limits: validated,
            entries: Vec::new(),
            active_grants: 0,
            dir_entries: Vec::new(),
            active_dir_grants: 0,
        })
    }

    pub fn limits(&self) -> FileLimits {
        self.limits
    }

    pub fn active_grants(&self) -> usize {
        self.active_grants
    }

    pub fn active_dir_grants(&self) -> usize {
        self.active_dir_grants
    }

    /// Valida una ruta absoluta de carpeta devuelta por el diálogo nativo sin seguir
    /// enlaces simbólicos en la carpeta ni en su padre y captura su identidad `(dev, ino)`.
    pub fn inspect_native_dir_choice(
        &self,
        selected: &Path,
    ) -> Result<(PathBuf, Option<(u64, u64)>), FileError> {
        let raw = selected.to_str().ok_or(FileError::EscapeDenied)?;
        if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || !selected.is_absolute() {
            return Err(FileError::EscapeDenied);
        }
        if raw
            .split('/')
            .skip(1)
            .any(|seg| matches!(seg, "" | "." | ".."))
        {
            return Err(FileError::EscapeDenied);
        }
        for comp in selected.components() {
            if matches!(comp, Component::ParentDir | Component::CurDir) {
                return Err(FileError::EscapeDenied);
            }
        }
        if let Some(parent) = selected.parent() {
            let parent_meta = fs::symlink_metadata(parent).map_err(map_io_err)?;
            if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
                return Err(FileError::EscapeDenied);
            }
        }
        let meta = fs::symlink_metadata(selected).map_err(map_io_err)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(FileError::EscapeDenied);
        }
        let canonical = fs::canonicalize(selected).map_err(map_io_err)?;
        let identity = FileIdentity::from_metadata(&meta);
        Ok((canonical, identity.as_pair()))
    }

    pub fn grant_dir(
        &mut self,
        owner: SessionId,
        root: &Path,
        rights: FileRights,
    ) -> Result<DirHandle, FileError> {
        self.grant_dir_verified(owner, root, rights, None)
    }

    pub fn grant_dir_verified(
        &mut self,
        owner: SessionId,
        root: &Path,
        rights: FileRights,
        expected_identity: Option<(u64, u64)>,
    ) -> Result<DirHandle, FileError> {
        if rights == FileRights::Export {
            return Err(FileError::PermissionDenied);
        }
        let dir_limit = self.limits.max_grants.min(MAX_DIR_GRANTS);
        if self.active_dir_grants >= dir_limit {
            return Err(FileError::SizeExceeded);
        }
        let root_meta = fs::symlink_metadata(root).map_err(map_io_err)?;
        if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
            return Err(FileError::EscapeDenied);
        }
        let canonical_root = fs::canonicalize(root).map_err(map_io_err)?;
        #[cfg(unix)]
        let (dir_fd, identity) = {
            let (fd, pair) = unix_dir::open_dir_root_nofollow(&canonical_root)?;
            let id = FileIdentity {
                dev: pair.0,
                ino: pair.1,
            };
            (fd, id)
        };
        #[cfg(not(unix))]
        let identity = FileIdentity::from_metadata(&root_meta);

        if let Some(expected) = expected_identity
            && identity.as_pair() != Some(expected)
        {
            return Err(FileError::EscapeDenied);
        }
        let (index, generation) = self.acquire_dir_entry()?;
        self.dir_entries[index].slot = Some(DirGrantSlot {
            owner,
            rights,
            canonical_root,
            #[cfg(unix)]
            dir_fd,
        });
        self.active_dir_grants += 1;
        Ok(DirHandle {
            id: (index as u64) + 1,
            generation,
        })
    }

    pub fn list_dir(
        &self,
        caller: SessionId,
        handle: DirHandle,
        subpath: &str,
    ) -> Result<Vec<DirEntry>, FileError> {
        let slot = self.dir_slot_for_owner(caller, handle)?;
        let segments = validate_dir_rel_path(subpath, true)?;
        #[cfg(unix)]
        {
            let target_fd = unix_dir::open_subdir_nofollow(&slot.dir_fd, &segments)?;
            unix_dir::list_dir_confined(&target_fd, MAX_DIR_LIST_ENTRIES)
        }
        #[cfg(not(unix))]
        {
            let mut dir = slot.canonical_root.clone();
            for seg in segments {
                dir.push(seg);
            }
            let meta = fs::symlink_metadata(&dir).map_err(map_io_err)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(FileError::EscapeDenied);
            }
            let mut entries = Vec::new();
            for item in fs::read_dir(&dir).map_err(map_io_err)? {
                let Ok(item) = item else { continue };
                let Ok(name) = item.file_name().into_string() else {
                    continue;
                };
                if name.is_empty() || name == "." || name == ".." {
                    continue;
                }
                let Ok(m) = fs::symlink_metadata(item.path()) else {
                    continue;
                };
                if m.file_type().is_symlink() {
                    continue;
                }
                if m.is_file() {
                    entries.push(DirEntry {
                        name,
                        kind: wasos_protocol::DirEntryKind::File,
                        size: m.len(),
                    });
                } else if m.is_dir() {
                    entries.push(DirEntry {
                        name,
                        kind: wasos_protocol::DirEntryKind::Dir,
                        size: 0,
                    });
                }
            }
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            entries.truncate(MAX_DIR_LIST_ENTRIES);
            Ok(entries)
        }
    }

    pub fn open_file_in_dir(
        &mut self,
        caller: SessionId,
        dir_handle: DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        if rights == FileRights::Export {
            return Err(FileError::PermissionDenied);
        }
        if self.active_grants >= self.limits.max_grants {
            return Err(FileError::SizeExceeded);
        }
        let segments = validate_dir_rel_path(rel_path, false)?;
        let (file_name, parent_segs) = segments.split_last().ok_or(FileError::EscapeDenied)?;
        let (canonical_root, canonical, identity, pinned_read, pinned_write) = {
            let dir_slot = self.dir_slot_for_owner(caller, dir_handle)?;
            // Atenuación de derechos: nunca escalar de Read a Write.
            if rights == FileRights::Write && dir_slot.rights != FileRights::Write {
                return Err(FileError::PermissionDenied);
            }
            let mut canonical = dir_slot.canonical_root.clone();
            for seg in &segments {
                canonical.push(seg);
            }
            #[cfg(unix)]
            {
                let (file, pair) = unix_dir::open_file_in_dir_confined(
                    &dir_slot.dir_fd,
                    parent_segs,
                    file_name,
                    rights,
                )?;
                let id = FileIdentity {
                    dev: pair.0,
                    ino: pair.1,
                };
                let (pr, pw) = if rights == FileRights::Read {
                    (Some(file), None)
                } else {
                    (None, Some(file))
                };
                (dir_slot.canonical_root.clone(), canonical, id, pr, pw)
            }
            #[cfg(not(unix))]
            {
                let _ = (parent_segs, file_name);
                let meta = fs::symlink_metadata(&canonical).map_err(map_io_err)?;
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(FileError::EscapeDenied);
                }
                let file = if rights == FileRights::Read {
                    File::open(&canonical).map_err(map_io_err)?
                } else {
                    fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .create(true)
                        .open(&canonical)
                        .map_err(map_io_err)?
                };
                let id = FileIdentity::from_metadata(&file.metadata().map_err(map_io_err)?);
                let (pr, pw) = if rights == FileRights::Read {
                    (Some(file), None)
                } else {
                    (None, Some(file))
                };
                (dir_slot.canonical_root.clone(), canonical, id, pr, pw)
            }
        };
        let (index, generation) = self.acquire_entry()?;
        self.entries[index].slot = Some(GrantSlot {
            owner: caller,
            rights,
            root: canonical_root,
            rel: PathBuf::from(rel_path),
            canonical,
            identity,
            pinned_read,
            pinned_write,
            parent_dir: Some(dir_handle),
        });
        self.active_grants += 1;
        Ok(FileHandle {
            id: (index as u64) + 1,
            generation,
        })
    }

    pub fn revoke_dir(&mut self, handle: DirHandle) -> Result<Vec<FileHandle>, FileError> {
        let index = self
            .active_dir_slot_index(handle)
            .ok_or(FileError::Revoked)?;
        clear_dir_entry(&mut self.dir_entries[index], &mut self.active_dir_grants);
        let mut revoked_files = Vec::new();
        for (idx, entry) in self.entries.iter_mut().enumerate() {
            if entry
                .slot
                .as_ref()
                .is_some_and(|s| s.parent_dir == Some(handle))
            {
                let file_handle = FileHandle {
                    id: (idx as u64) + 1,
                    generation: entry.generation,
                };
                clear_entry(entry, &mut self.active_grants);
                revoked_files.push(file_handle);
            }
        }
        Ok(revoked_files)
    }

    /// Valida una ruta absoluta devuelta por el diálogo nativo del SO sin seguir
    /// enlaces simbólicos en el archivo ni en su directorio padre y devuelve
    /// `(canonical_root, file_name, identity)`.
    pub fn inspect_native_choice(
        &self,
        selected: &Path,
    ) -> Result<(PathBuf, String, Option<(u64, u64)>), FileError> {
        let raw = selected.to_str().ok_or(FileError::EscapeDenied)?;
        if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || !selected.is_absolute() {
            return Err(FileError::EscapeDenied);
        }
        if raw
            .split('/')
            .skip(1)
            .any(|seg| matches!(seg, "" | "." | ".."))
        {
            return Err(FileError::EscapeDenied);
        }
        for comp in selected.components() {
            if matches!(comp, Component::ParentDir | Component::CurDir) {
                return Err(FileError::EscapeDenied);
            }
        }
        let parent = selected.parent().ok_or(FileError::EscapeDenied)?;
        let file_name = selected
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
        let parent_meta = fs::symlink_metadata(parent).map_err(map_io_err)?;
        if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
            return Err(FileError::EscapeDenied);
        }
        let canonical_root = fs::canonicalize(parent).map_err(map_io_err)?;
        let (_, identity) = verify_components(&canonical_root, Path::new(file_name))?;
        Ok((canonical_root, file_name.to_owned(), identity.as_pair()))
    }

    pub fn grant_chosen(
        &mut self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        self.grant_chosen_verified(owner, root, rel_path, rights, None)
    }

    pub fn grant_chosen_verified(
        &mut self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
        expected_identity: Option<(u64, u64)>,
    ) -> Result<FileHandle, FileError> {
        if self.active_grants >= self.limits.max_grants {
            return Err(FileError::SizeExceeded);
        }
        let (canonical_root, rel, canonical, identity) = resolve_safe_file(root, rel_path)?;
        if let Some(expected) = expected_identity
            && identity.as_pair() != Some(expected)
        {
            return Err(FileError::EscapeDenied);
        }
        // Fijar también el descriptor de escritura/exportación, sin truncar ni crear
        // nada antes de verificar la identidad del archivo elegido por el host.
        let mut options = fs::OpenOptions::new();
        options.read(rights.can_read()).write(!rights.can_read());
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
        }
        let file = options.open(&canonical).map_err(map_io_err)?;
        let meta = file.metadata().map_err(map_io_err)?;
        if !meta.is_file() || FileIdentity::from_metadata(&meta) != identity {
            return Err(FileError::EscapeDenied);
        }
        #[cfg(unix)]
        if identity.as_pair() != Some(unix_dir::fstat_file_safe(&file)?) {
            return Err(FileError::EscapeDenied);
        }
        let (pinned_read, pinned_write) = if rights.can_read() {
            (Some(file), None)
        } else {
            (None, Some(file))
        };
        let (index, generation) = self.acquire_entry()?;
        self.entries[index].slot = Some(GrantSlot {
            owner,
            rights,
            root: canonical_root,
            rel,
            canonical,
            identity,
            pinned_read,
            pinned_write,
            parent_dir: None,
        });
        self.active_grants += 1;
        Ok(FileHandle {
            id: (index as u64) + 1,
            generation,
        })
    }

    pub fn read(&self, caller: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        let slot = self.slot_for_owner(caller, handle)?;
        if !slot.rights.can_read() {
            return Err(FileError::PermissionDenied);
        }
        self.revalidate_slot_checked(slot)?;
        let file = slot.pinned_read.as_ref().ok_or(FileError::IoError)?;
        let max_plus_one = self.limits.max_read_bytes.saturating_add(1);
        let out = read_at_bounded(file, 0, max_plus_one)?;
        if out.len() > self.limits.max_read_bytes {
            return Err(FileError::SizeExceeded);
        }
        Ok(out)
    }

    pub fn read_range(
        &self,
        caller: SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, FileError> {
        let slot = self.slot_for_owner(caller, handle)?;
        if !slot.rights.can_read() {
            return Err(FileError::PermissionDenied);
        }
        if len > self.limits.max_read_bytes {
            return Err(FileError::SizeExceeded);
        }
        let len_u64 = u64::try_from(len).map_err(|_| FileError::SizeExceeded)?;
        if offset.checked_add(len_u64).is_none() {
            return Err(FileError::InvalidLimits);
        }
        self.revalidate_slot_checked(slot)?;
        if len == 0 {
            return Ok(Vec::new());
        }
        let file = slot.pinned_read.as_ref().ok_or(FileError::IoError)?;
        read_at_bounded(file, offset, len)
    }

    pub fn open_pinned_read(
        &self,
        caller: SessionId,
        handle: FileHandle,
    ) -> Result<(File, u64), FileError> {
        let slot = self.slot_for_owner(caller, handle)?;
        if !slot.rights.can_read() {
            return Err(FileError::PermissionDenied);
        }
        self.revalidate_slot_checked(slot)?;
        let file = slot
            .pinned_read
            .as_ref()
            .ok_or(FileError::IoError)?
            .try_clone()
            .map_err(map_io_err)?;
        let len = file.metadata().map_err(map_io_err)?.len();
        Ok((file, len))
    }

    pub fn write(
        &mut self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        self.write_checked(caller, handle, FileRights::Write, data)
    }

    pub fn export(
        &mut self,
        caller: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        self.write_checked(caller, handle, FileRights::Export, data)
    }

    pub fn revoke(&mut self, handle: FileHandle) -> Result<(), FileError> {
        let index = self.active_slot_index(handle).ok_or(FileError::Revoked)?;
        clear_entry(&mut self.entries[index], &mut self.active_grants);
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        for entry in &mut self.entries {
            if entry.slot.as_ref().is_some_and(|s| s.owner == session) {
                clear_entry(entry, &mut self.active_grants);
            }
        }
        for entry in &mut self.dir_entries {
            if entry.slot.as_ref().is_some_and(|s| s.owner == session) {
                clear_dir_entry(entry, &mut self.active_dir_grants);
            }
        }
    }

    pub fn clear_all(&mut self) {
        for entry in &mut self.entries {
            clear_entry(entry, &mut self.active_grants);
        }
        self.active_grants = 0;
        for entry in &mut self.dir_entries {
            clear_dir_entry(entry, &mut self.active_dir_grants);
        }
        self.active_dir_grants = 0;
    }

    fn write_checked(
        &mut self,
        caller: SessionId,
        handle: FileHandle,
        required: FileRights,
        data: &[u8],
    ) -> Result<(), FileError> {
        let slot = self.slot_for_owner(caller, handle)?;
        if slot.rights != required {
            return Err(FileError::PermissionDenied);
        }
        if data.len() > self.limits.max_write_bytes {
            return Err(FileError::SizeExceeded);
        }
        let file = slot.pinned_write.as_ref().ok_or(FileError::IoError)?;
        self.revalidate_slot_checked(slot)?;
        #[cfg(unix)]
        {
            unix_dir::write_pinned_file(file, data)
        }
        #[cfg(not(unix))]
        {
            use std::io::Write;
            let mut cloned = file.try_clone().map_err(map_io_err)?;
            cloned.set_len(0).map_err(map_io_err)?;
            cloned.seek(SeekFrom::Start(0)).map_err(map_io_err)?;
            cloned.write_all(data).map_err(map_io_err)
        }
    }

    fn revalidate_slot_checked(&self, slot: &GrantSlot) -> Result<PathBuf, FileError> {
        if let Some(parent_handle) = slot.parent_dir {
            let dir_slot = self.dir_slot_for_owner(slot.owner, parent_handle)?;
            if dir_slot.owner != slot.owner {
                return Err(FileError::WrongOwner);
            }
            let file = slot
                .pinned_read
                .as_ref()
                .or(slot.pinned_write.as_ref())
                .ok_or(FileError::IoError)?;
            #[cfg(unix)]
            {
                let pair = unix_dir::fstat_file_safe(file)?;
                if slot.identity.as_pair() != Some(pair) {
                    return Err(FileError::EscapeDenied);
                }
            }
            #[cfg(not(unix))]
            {
                let meta = file.metadata().map_err(map_io_err)?;
                if !meta.is_file() || FileIdentity::from_metadata(&meta) != slot.identity {
                    return Err(FileError::EscapeDenied);
                }
            }
            return Ok(slot.canonical.clone());
        }
        revalidate_slot(slot)
    }

    fn acquire_dir_entry(&mut self) -> Result<(usize, u64), FileError> {
        let dir_limit = self.limits.max_grants.min(MAX_DIR_GRANTS);
        if let Some((index, entry)) = self
            .dir_entries
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.slot.is_none() && entry.generation < u64::MAX)
        {
            return Ok((index, entry.generation));
        }
        if self.dir_entries.len() >= dir_limit {
            return Err(FileError::SizeExceeded);
        }
        let index = self.dir_entries.len();
        self.dir_entries.push(DirGrantEntry {
            generation: 1,
            slot: None,
        });
        Ok((index, 1))
    }

    fn active_dir_slot_index(&self, handle: DirHandle) -> Option<usize> {
        let raw_index = handle.id.checked_sub(1)?;
        let index = usize::try_from(raw_index).ok()?;
        let entry = self.dir_entries.get(index)?;
        if entry.generation != handle.generation || entry.slot.is_none() {
            return None;
        }
        Some(index)
    }

    fn dir_slot_for_owner(
        &self,
        caller: SessionId,
        handle: DirHandle,
    ) -> Result<&DirGrantSlot, FileError> {
        let index = self
            .active_dir_slot_index(handle)
            .ok_or(FileError::Revoked)?;
        let slot = self.dir_entries[index]
            .slot
            .as_ref()
            .ok_or(FileError::Revoked)?;
        if slot.owner != caller {
            return Err(FileError::WrongOwner);
        }
        Ok(slot)
    }

    fn acquire_entry(&mut self) -> Result<(usize, u64), FileError> {
        if let Some((index, entry)) = self
            .entries
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.slot.is_none() && entry.generation < u64::MAX)
        {
            return Ok((index, entry.generation));
        }
        if self.entries.len() >= self.limits.max_grants {
            return Err(FileError::SizeExceeded);
        }
        let index = self.entries.len();
        self.entries.push(GrantEntry {
            generation: 1,
            slot: None,
        });
        Ok((index, 1))
    }

    fn active_slot_index(&self, handle: FileHandle) -> Option<usize> {
        let raw_index = handle.id.checked_sub(1)?;
        let index = usize::try_from(raw_index).ok()?;
        let entry = self.entries.get(index)?;
        if entry.generation != handle.generation || entry.slot.is_none() {
            return None;
        }
        Some(index)
    }

    fn slot_for_owner(
        &self,
        caller: SessionId,
        handle: FileHandle,
    ) -> Result<&GrantSlot, FileError> {
        let index = self.active_slot_index(handle).ok_or(FileError::Revoked)?;
        let slot = self.entries[index]
            .slot
            .as_ref()
            .ok_or(FileError::Revoked)?;
        if slot.owner != caller {
            return Err(FileError::WrongOwner);
        }
        Ok(slot)
    }
}

fn clear_entry(entry: &mut GrantEntry, active_grants: &mut usize) {
    if entry.slot.take().is_some() {
        entry.generation = entry.generation.saturating_add(1);
        *active_grants = active_grants.saturating_sub(1);
    }
}

fn clear_dir_entry(entry: &mut DirGrantEntry, active_dir_grants: &mut usize) {
    if entry.slot.take().is_some() {
        entry.generation = entry.generation.saturating_add(1);
        *active_dir_grants = active_dir_grants.saturating_sub(1);
    }
}

fn validate_dir_rel_path(rel: &str, allow_empty: bool) -> Result<Vec<&str>, FileError> {
    if rel.is_empty() {
        return if allow_empty {
            Ok(Vec::new())
        } else {
            Err(FileError::EscapeDenied)
        };
    }
    if rel.len() > MAX_DIR_REL_PATH_BYTES
        || rel.contains('\0')
        || rel.contains('\\')
        || rel.starts_with('/')
        || rel.ends_with('/')
    {
        return Err(FileError::EscapeDenied);
    }
    let mut segments = Vec::new();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(FileError::EscapeDenied);
        }
        segments.push(seg);
        if segments.len() > MAX_DIR_DEPTH {
            return Err(FileError::EscapeDenied);
        }
    }
    Ok(segments)
}

fn map_io_err(err: std::io::Error) -> FileError {
    match err.kind() {
        ErrorKind::NotFound => FileError::NotFound,
        ErrorKind::PermissionDenied => FileError::PermissionDenied,
        _ => FileError::IoError,
    }
}

fn resolve_safe_file(
    root: &Path,
    rel_str: &str,
) -> Result<(PathBuf, PathBuf, PathBuf, FileIdentity), FileError> {
    if rel_str.is_empty() || rel_str.contains('\0') || rel_str.contains('\\') {
        return Err(FileError::EscapeDenied);
    }
    let rel_path = Path::new(rel_str);
    if rel_path.is_absolute() {
        return Err(FileError::EscapeDenied);
    }

    let root_meta = fs::symlink_metadata(root).map_err(map_io_err)?;
    if !root_meta.is_dir() {
        return Err(FileError::EscapeDenied);
    }
    let canonical_root = fs::canonicalize(root).map_err(map_io_err)?;
    let (canonical, identity) = verify_components(&canonical_root, rel_path)?;
    Ok((canonical_root, rel_path.to_path_buf(), canonical, identity))
}

fn verify_components(
    canonical_root: &Path,
    rel_path: &Path,
) -> Result<(PathBuf, FileIdentity), FileError> {
    let mut cur = canonical_root.to_path_buf();
    let mut count = 0usize;
    let mut last_meta: Option<fs::Metadata> = None;
    for comp in rel_path.components() {
        let Component::Normal(seg) = comp else {
            return Err(FileError::EscapeDenied);
        };
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur).map_err(map_io_err)?;
        if meta.file_type().is_symlink() {
            return Err(FileError::EscapeDenied);
        }
        last_meta = Some(meta);
        count += 1;
    }
    let Some(meta) = last_meta else {
        return Err(FileError::EscapeDenied);
    };
    if count == 0 || !meta.is_file() {
        return Err(FileError::EscapeDenied);
    }
    let canonical = fs::canonicalize(&cur).map_err(map_io_err)?;
    if !canonical.starts_with(canonical_root) {
        return Err(FileError::EscapeDenied);
    }
    Ok((canonical, FileIdentity::from_metadata(&meta)))
}

fn revalidate_slot(slot: &GrantSlot) -> Result<PathBuf, FileError> {
    let (canonical, identity) = verify_components(&slot.root, &slot.rel)?;
    if canonical != slot.canonical || identity != slot.identity {
        return Err(FileError::EscapeDenied);
    }
    let file = slot
        .pinned_read
        .as_ref()
        .or(slot.pinned_write.as_ref())
        .ok_or(FileError::IoError)?;
    #[cfg(unix)]
    if slot.identity.as_pair() != Some(unix_dir::fstat_file_safe(file)?) {
        return Err(FileError::EscapeDenied);
    }
    #[cfg(not(unix))]
    {
        let meta = file.metadata().map_err(map_io_err)?;
        if !meta.is_file() || FileIdentity::from_metadata(&meta) != slot.identity {
            return Err(FileError::EscapeDenied);
        }
    }
    Ok(canonical)
}

#[cfg(unix)]
fn read_at_bounded(file: &File, offset: u64, len: usize) -> Result<Vec<u8>, FileError> {
    let mut buf = vec![0u8; len];
    let mut filled = 0usize;
    while filled < len {
        let pos = offset
            .checked_add(filled as u64)
            .ok_or(FileError::InvalidLimits)?;
        match file.read_at(&mut buf[filled..], pos) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return Err(map_io_err(err)),
        }
    }
    buf.truncate(filled);
    Ok(buf)
}

#[cfg(not(unix))]
fn read_at_bounded(file: &File, offset: u64, len: usize) -> Result<Vec<u8>, FileError> {
    let mut cloned = file.try_clone().map_err(map_io_err)?;
    cloned.seek(SeekFrom::Start(offset)).map_err(map_io_err)?;
    let mut buf = vec![0u8; len];
    let mut filled = 0usize;
    while filled < len {
        match cloned.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return Err(map_io_err(err)),
        }
    }
    buf.truncate(filled);
    Ok(buf)
}
