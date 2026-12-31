mod bridge;
mod grants;
mod picker;

pub(super) use bridge::HostFsBridge;
pub(super) use picker::FsPickerState;

use std::path::{Path, PathBuf};
use wasos_protocol::{DirEntry, DirHandle, FileError, FileHandle, FileRights, SessionId};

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
