/// Cuotas por defecto para acceso confinado a carpetas elegidas por el usuario.
pub const MAX_DIR_GRANTS: usize = 8;
pub const MAX_DIR_LIST_ENTRIES: usize = 256;
pub const MAX_DIR_REL_PATH_BYTES: usize = 512;
pub const MAX_DIR_DEPTH: usize = 16;
pub const MAX_DIR_LIST_BYTES: usize = 64 * 1024;

/// Referencia opaca a un archivo regular concedido por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileHandle {
    pub id: u64,
    pub generation: u64,
}

/// Referencia opaca a una carpeta confinada concedida por el host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DirHandle {
    pub id: u64,
    pub generation: u64,
}

/// Tipo de selector nativo solicitado al host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePickKind {
    File,
    Dir,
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
    pub kind: FilePickKind,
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

/// Estado no bloqueante de una solicitud asíncrona del selector de carpetas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirPickPoll {
    /// La elección de carpeta aún no ha terminado.
    Pending,
    /// El host concedió exactamente una carpeta confinada para esta solicitud.
    Ready(DirHandle),
    /// El usuario o el host cancelaron la solicitud; no se concede acceso.
    Cancelled,
}

/// Tipo seguro de entrada devuelta al listar una carpeta confinada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirEntryKind {
    File,
    Dir,
}

impl DirEntryKind {
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::File => 1,
            Self::Dir => 2,
        }
    }

    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            1 => Some(Self::File),
            2 => Some(Self::Dir),
            _ => None,
        }
    }
}

/// Entrada devuelta por el listado acotado de una carpeta confinada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub kind: DirEntryKind,
    pub size: u64,
}

/// Codifica una lista de entradas de directorio en formato binario de ancho fijo (LE).
///
/// Formato: `count: u32 LE`, seguido por cada entrada:
/// `kind: u8`, `reserved: u8 (0)`, `name_len: u16 LE`, `size: u64 LE`, `name: [u8; name_len]`.
pub fn encode_dir_entries(entries: &[DirEntry], max_bytes: usize) -> Result<Vec<u8>, FileError> {
    if entries.len() > MAX_DIR_LIST_ENTRIES {
        return Err(FileError::SizeExceeded);
    }
    let mut total = 4usize;
    for entry in entries {
        if entry.name.len() > u16::MAX as usize {
            return Err(FileError::SizeExceeded);
        }
        total = total
            .checked_add(12)
            .and_then(|n| n.checked_add(entry.name.len()))
            .ok_or(FileError::SizeExceeded)?;
        if total > max_bytes {
            return Err(FileError::SizeExceeded);
        }
    }
    if total > max_bytes {
        return Err(FileError::SizeExceeded);
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for entry in entries {
        out.push(entry.kind.as_u8());
        out.push(0);
        out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&entry.size.to_le_bytes());
        out.extend_from_slice(entry.name.as_bytes());
    }
    Ok(out)
}

/// Decodifica y valida estrictamente una lista binaria de entradas de directorio.
pub fn decode_dir_entries(bytes: &[u8]) -> Result<Vec<DirEntry>, FileError> {
    if bytes.len() < 4 || bytes.len() > MAX_DIR_LIST_BYTES {
        return Err(FileError::InvalidLimits);
    }
    let count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if count > MAX_DIR_LIST_ENTRIES {
        return Err(FileError::SizeExceeded);
    }
    let mut offset = 4usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let header_end = offset.checked_add(12).ok_or(FileError::InvalidLimits)?;
        if header_end > bytes.len() {
            return Err(FileError::InvalidLimits);
        }
        let kind = DirEntryKind::from_u8(bytes[offset]).ok_or(FileError::InvalidLimits)?;
        if bytes[offset + 1] != 0 {
            return Err(FileError::InvalidLimits);
        }
        let name_len = u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]]) as usize;
        let size = u64::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
            bytes[offset + 8],
            bytes[offset + 9],
            bytes[offset + 10],
            bytes[offset + 11],
        ]);
        let name_end = header_end
            .checked_add(name_len)
            .ok_or(FileError::InvalidLimits)?;
        if name_end > bytes.len() {
            return Err(FileError::InvalidLimits);
        }
        let name = std::str::from_utf8(&bytes[header_end..name_end])
            .map_err(|_| FileError::InvalidLimits)?
            .to_owned();
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\0')
        {
            return Err(FileError::InvalidLimits);
        }
        out.push(DirEntry { name, kind, size });
        offset = name_end;
    }
    if offset != bytes.len() {
        return Err(FileError::InvalidLimits);
    }
    Ok(out)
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
    /// Inicia una solicitud asíncrona del selector de carpetas confinadas.
    fn start_pick_dir(
        &mut self,
        _session: crate::SessionId,
        _rights: FileRights,
    ) -> Result<DirPickPoll, FileError> {
        Err(FileError::Unavailable)
    }
    /// Sondea sin bloquear la solicitud pendiente de selector de carpetas.
    fn poll_pick_dir(&mut self, _session: crate::SessionId) -> Result<DirPickPoll, FileError> {
        Err(FileError::NotFound)
    }
    /// Cancela la solicitud pendiente de selector de carpetas.
    fn cancel_pick_dir(&mut self, _session: crate::SessionId) -> Result<bool, FileError> {
        Ok(false)
    }
    /// Lista de forma acotada una carpeta o subcarpeta dentro de un `DirHandle`.
    fn list_dir(
        &self,
        _session: crate::SessionId,
        _dir: DirHandle,
        _subpath: &str,
    ) -> Result<Vec<DirEntry>, FileError> {
        Err(FileError::Unavailable)
    }
    /// Abre un archivo regular relativo a una carpeta confinada con atenuación de derechos.
    fn open_dir_file(
        &mut self,
        _session: crate::SessionId,
        _dir: DirHandle,
        _rel_path: &str,
        _rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        Err(FileError::Unavailable)
    }
    /// Revoca una carpeta confinada y en cascada todos los archivos abiertos desde ella.
    fn revoke_dir(&mut self, _session: crate::SessionId, _dir: DirHandle) -> Result<(), FileError> {
        Err(FileError::Unavailable)
    }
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
