/// Referencia opaca a un archivo regular concedido por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileHandle {
    pub id: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRights {
    Read,
    Write,
    Export,
}

impl FileRights {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Read),
            1 => Some(Self::Write),
            2 => Some(Self::Export),
            _ => None,
        }
    }

    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Read => 0,
            Self::Write => 1,
            Self::Export => 2,
        }
    }

    pub const fn can_read(self) -> bool {
        matches!(self, Self::Read)
    }

    pub const fn can_write(self) -> bool {
        matches!(self, Self::Write)
    }

    pub const fn can_export(self) -> bool {
        matches!(self, Self::Export)
    }
}

/// Puente acotado para exponer concesiones de archivos elegidos por el host al ABI.
pub trait FsBridge {
    fn pick_file(
        &mut self,
        session: crate::SessionId,
        rights: FileRights,
    ) -> Result<FileHandle, FileError>;
    fn read_file(
        &self,
        session: crate::SessionId,
        handle: FileHandle,
    ) -> Result<Vec<u8>, FileError>;
    fn write_file(
        &mut self,
        session: crate::SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError>;
    fn export_file(
        &mut self,
        session: crate::SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError>;
    fn revoke_file(
        &mut self,
        session: crate::SessionId,
        handle: FileHandle,
    ) -> Result<(), FileError>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileError {
    InvalidLimits,
    EscapeDenied,
    PermissionDenied,
    WrongOwner,
    SizeExceeded,
    Revoked,
    NotFound,
    IoError,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileLimits {
    pub max_grants: usize,
    pub max_read_bytes: usize,
    pub max_write_bytes: usize,
}

impl FileLimits {
    pub const fn new(
        max_grants: usize,
        max_read_bytes: usize,
        max_write_bytes: usize,
    ) -> Result<Self, FileError> {
        if max_grants == 0 || max_read_bytes == 0 || max_write_bytes == 0 {
            return Err(FileError::InvalidLimits);
        }
        Ok(Self {
            max_grants,
            max_read_bytes,
            max_write_bytes,
        })
    }
}

impl Default for FileLimits {
    fn default() -> Self {
        Self {
            max_grants: 32,
            max_read_bytes: 1024 * 1024,
            max_write_bytes: 1024 * 1024,
        }
    }
}
