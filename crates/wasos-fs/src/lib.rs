//! Servicio de archivos locales concedidos de WasOS.

use std::fs::{self, File};
use std::io::ErrorKind;
#[cfg(not(unix))]
use std::io::{Read, Seek, SeekFrom};
#[cfg(unix)]
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use wasos_protocol::{FileError, FileHandle, FileLimits, FileRights, Provider, SessionId};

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
        let pinned_read = if rights.can_read() {
            let file = File::open(&canonical).map_err(map_io_err)?;
            let meta = file.metadata().map_err(map_io_err)?;
            if !meta.is_file() || FileIdentity::from_metadata(&meta) != identity {
                return Err(FileError::EscapeDenied);
            }
            Some(file)
        } else {
            None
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
        revalidate_slot(slot)?;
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
        revalidate_slot(slot)?;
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
        revalidate_slot(slot)?;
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
    if let Some(ref file) = slot.pinned_read {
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
