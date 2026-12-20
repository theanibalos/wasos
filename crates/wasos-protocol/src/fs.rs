/// Referencia opaca a un archivo regular concedido por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileHandle {
    pub id: u64,
    pub generation: u64,
}

/// Identificador monotónico asignado por el host a una solicitud asíncrona del selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FilePickRequestId(pub u64);

/// Instantánea de una solicitud pendiente del selector correlacionada por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilePickRequest {
    pub request_id: FilePickRequestId,
    pub session: crate::SessionId,
    pub instance: crate::AbiInstanceId,
    pub nav_gen: Option<crate::NavGeneration>,
    pub rights: FileRights,
}

/// Estado no bloqueante de una solicitud asíncrona del selector de archivos.
///
/// Compatibilidad de `fs_pick_open(rights: i32) -> i64` (ST02 -> OS01):
/// - Cuando el host tiene una elección pre-encolada (flujo síncrono ST02),
///   `fs_pick_open` la resuelve en el acto y devuelve el token (`> 0`) o error (`< 0`).
/// - Cuando el host activa el modo de selector asíncrono (sin bloquear el hilo SDL ni
///   extender indefinidamente el plazo del frame), `fs_pick_open` consume un único gesto
///   de usuario, registra la solicitud ligada a `(sesión, instancia, generación)` y
///   devuelve `0` (pendiente).
/// - El guest sondea con `fs_pick_poll() -> i64` sin exigir un gesto nuevo:
///   `0` = sigue pendiente, `> 0` = token único otorgado (consume la solicitud),
///   `-8` = cancelado o sin solicitud pendiente, `-7` = revocado por navegación o cierre,
///   `-5` = discrepancia de derechos o propietario, `< 0` = otro error.
/// - El guest puede cancelar con `fs_pick_cancel() -> i32` sin exigir un gesto nuevo:
///   `1` = cancelada una vez, `0` = no había solicitud pendiente (idempotente),
///   `-6` = proveedor no disponible.
/// - Llamar `fs_pick_open` con otra solicitud ya activa devuelve `-11` (`Pending`).
/// - Una cola síncrona vacía sin modo asíncrono activo mantiene `-8` (`NotFound`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePickPoll {
    /// La elección del usuario aún no ha terminado.
    Pending,
    /// El host concedió exactamente un archivo para esta solicitud.
    Ready(FileHandle),
    /// El usuario o el host cancelaron la solicitud; no se concede acceso.
    Cancelled,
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
    /// Inicia una solicitud de selector que puede completarse de forma síncrona (ST02)
    /// o devolver `FilePickPoll::Pending` (OS01) sin bloquear el frame.
    fn start_pick_file(
        &mut self,
        session: crate::SessionId,
        rights: FileRights,
    ) -> Result<FilePickPoll, FileError> {
        self.pick_file(session, rights).map(FilePickPoll::Ready)
    }
    /// Sondea sin bloquear la solicitud pendiente de la instancia actual.
    /// Completar, revocar o cancelar consume la solicitud exactamente una vez.
    fn poll_pick_file(&mut self, _session: crate::SessionId) -> Result<FilePickPoll, FileError> {
        Err(FileError::NotFound)
    }
    /// Cancela la solicitud pendiente de la instancia actual.
    /// Devuelve `Ok(true)` si se canceló una solicitud activa o `Ok(false)` si no existía.
    fn cancel_pick_file(&mut self, _session: crate::SessionId) -> Result<bool, FileError> {
        Ok(false)
    }
    fn read_file(
        &self,
        session: crate::SessionId,
        handle: FileHandle,
    ) -> Result<Vec<u8>, FileError>;
    /// Lectura acotada por desplazamiento `u64` y longitud máxima.
    ///
    /// - Si `offset` está en o más allá de EOF (sin desbordamiento), devuelve `Ok(vec![])`.
    /// - Si quedan menos de `len` bytes, devuelve una lectura corta con el resto del archivo.
    /// - Comprueba límites y suma `offset + len` antes de realizar E/S.
    fn read_file_range(
        &self,
        session: crate::SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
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
    Pending,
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
