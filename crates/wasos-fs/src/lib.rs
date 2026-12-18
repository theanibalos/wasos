//! Servicio de archivos locales concedidos de WasOS.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use wasos_protocol::{FileError, FileHandle, FileLimits, FileRights, Provider, SessionId};

pub const FS_PROVIDER_ID: u64 = 9;

struct GrantSlot {
    owner: SessionId,
    rights: FileRights,
    root: PathBuf,
    rel: PathBuf,
    canonical: PathBuf,
}

struct GrantEntry {
    generation: u64,
    slot: Option<GrantSlot>,
}

/// Gestor de concesiones de archivos locales elegidos por el host sin escape posible.
pub struct FileService {
    limits: FileLimits,
    entries: Vec<GrantEntry>,
    active_grants: usize,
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
        })
    }

    pub fn limits(&self) -> FileLimits {
        self.limits
    }

    pub fn active_grants(&self) -> usize {
        self.active_grants
    }

    pub fn grant_chosen(
        &mut self,
        owner: SessionId,
        root: &Path,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        if self.active_grants >= self.limits.max_grants {
            return Err(FileError::SizeExceeded);
        }
        let (canonical_root, rel, canonical) = resolve_safe_file(root, rel_path)?;
        let (index, generation) = self.acquire_entry()?;
        self.entries[index].slot = Some(GrantSlot {
            owner,
            rights,
            root: canonical_root,
            rel,
            canonical,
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
        let path = revalidate_slot(slot)?;
        let file = File::open(&path).map_err(map_io_err)?;
        let max_plus_one = (self.limits.max_read_bytes as u64).saturating_add(1);
        let mut out = Vec::new();
        file.take(max_plus_one)
            .read_to_end(&mut out)
            .map_err(map_io_err)?;
        if out.len() > self.limits.max_read_bytes {
            return Err(FileError::SizeExceeded);
        }
        Ok(out)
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
    }

    pub fn clear_all(&mut self) {
        for entry in &mut self.entries {
            clear_entry(entry, &mut self.active_grants);
        }
        self.active_grants = 0;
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
        let path = revalidate_slot(slot)?;
        fs::write(&path, data).map_err(map_io_err)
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

fn map_io_err(err: std::io::Error) -> FileError {
    match err.kind() {
        ErrorKind::NotFound => FileError::NotFound,
        ErrorKind::PermissionDenied => FileError::PermissionDenied,
        _ => FileError::IoError,
    }
}

fn resolve_safe_file(root: &Path, rel_str: &str) -> Result<(PathBuf, PathBuf, PathBuf), FileError> {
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
    let canonical = verify_components(&canonical_root, rel_path)?;
    Ok((canonical_root, rel_path.to_path_buf(), canonical))
}

fn verify_components(canonical_root: &Path, rel_path: &Path) -> Result<PathBuf, FileError> {
    let mut cur = canonical_root.to_path_buf();
    let mut count = 0usize;
    let mut last_is_file = false;
    for comp in rel_path.components() {
        let Component::Normal(seg) = comp else {
            return Err(FileError::EscapeDenied);
        };
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur).map_err(map_io_err)?;
        if meta.file_type().is_symlink() {
            return Err(FileError::EscapeDenied);
        }
        last_is_file = meta.is_file();
        count += 1;
    }
    if count == 0 || !last_is_file {
        return Err(FileError::EscapeDenied);
    }
    let canonical = fs::canonicalize(&cur).map_err(map_io_err)?;
    if !canonical.starts_with(canonical_root) {
        return Err(FileError::EscapeDenied);
    }
    Ok(canonical)
}

fn revalidate_slot(slot: &GrantSlot) -> Result<PathBuf, FileError> {
    let canonical = verify_components(&slot.root, &slot.rel)?;
    if canonical != slot.canonical {
        return Err(FileError::EscapeDenied);
    }
    Ok(canonical)
}
