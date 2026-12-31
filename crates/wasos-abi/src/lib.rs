#![no_std]
#![forbid(unsafe_code)]

//! Contrato ABI compartido para `wasos_v1`.
//!
//! Cero dependencias y cero `unsafe`: compilable tanto en el host como en
//! `wasm32-unknown-unknown` dentro de `wasos-sdk` para evitar *drift* entre
//! layouts, opcodes y códigos de estado.

/// Nombre del módulo de imports WebAssembly para la ABI v1.
pub const ABI_V1_MODULE: &str = "wasos_v1";

/// Número de imports estándar de `wasos_v1` (sin contar los 2 opcionales de hilos).
pub const STANDARD_V1_IMPORT_COUNT: usize = 20;

/// Cuota por defecto de operaciones asíncronas en vuelo simultáneas por sesión.
pub const MAX_IO_IN_FLIGHT: usize = 64;

/// Máximo de entradas aceptadas por llamada a `io_submit`.
pub const MAX_IO_BATCH: usize = 32;

/// Tamaño exacto en bytes de un descriptor de entrada en la cola de envío (SQ).
pub const SQ_ENTRY_BYTES: usize = 64;

/// Tamaño exacto en bytes de un descriptor de resultado en la cola de completación (CQ).
pub const CQ_ENTRY_BYTES: usize = 32;

/// Handle opaco unificado para todos los recursos del host en `wasos_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle(pub i64);

impl Handle {
    /// Valor nulo / ausente.
    pub const NONE: Self = Self(0);

    /// Indica si el identificador tiene forma válida (estrictamente positivo).
    pub const fn is_valid(self) -> bool {
        self.0 > 0
    }
}

/// Códigos de estado unificados devueltos por funciones y `CqEntry`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AbiStatus {
    Ok = 0,
    InvalidArg = -1,
    PermissionDenied = -2,
    NotFound = -3,
    QuotaExceeded = -4,
    Busy = -5,
    Canceled = -6,
    Timeout = -7,
    Unavailable = -8,
    Unsupported = -9,
    MemoryFault = -10,
    IoError = -11,
    Closed = -12,
    StaleGeneration = -13,
    ProtocolError = -14,
}

impl AbiStatus {
    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Ok),
            -1 => Some(Self::InvalidArg),
            -2 => Some(Self::PermissionDenied),
            -3 => Some(Self::NotFound),
            -4 => Some(Self::QuotaExceeded),
            -5 => Some(Self::Busy),
            -6 => Some(Self::Canceled),
            -7 => Some(Self::Timeout),
            -8 => Some(Self::Unavailable),
            -9 => Some(Self::Unsupported),
            -10 => Some(Self::MemoryFault),
            -11 => Some(Self::IoError),
            -12 => Some(Self::Closed),
            -13 => Some(Self::StaleGeneration),
            -14 => Some(Self::ProtocolError),
            _ => None,
        }
    }
}

/// Operaciones asíncronas o lentas cursadas por `io_submit` / `io_poll` / `io_cancel`.
#[repr(u16)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IoOp {
    // Archivos
    FsPickFile = 1,
    FsPickDir = 2,
    FsRead = 3,
    FsWrite = 4,
    FsDirList = 5,
    FsDirOpenFile = 6,

    // Recursos empaquetados (.wasman)
    ResourceInfo = 10,
    ResourceRead = 11,

    // Red (HTTPS + WebSocket)
    Fetch = 20,
    WsOpen = 21,
    WsSend = 22,
    WsRecv = 23,

    // Audio
    AudioOpen = 30,

    // Media
    MediaOpenFile = 40,
    MediaOpenUrl = 41,
    MediaDecodeImage = 42,
    MediaSeek = 43,

    // GPU (lectura / subida / sincronización asíncronas)
    GpuReadBuffer = 50,
    GpuReadTexture = 51,
    GpuUploadFromFile = 52,
    GpuWaitTicket = 53,

    // Almacenamiento clave-valor por origen
    StorageGet = 60,
    StorageSet = 61,
    StorageDelete = 62,

    // Portapapeles
    ClipboardRead = 70,
    ClipboardWrite = 71,

    // Servidor local loopback
    LocalListen = 80,
    LocalAccept = 81,
    LocalRecv = 82,
    LocalSend = 83,
}

impl IoOp {
    pub const fn as_u16(self) -> u16 {
        self as u16
    }

    pub const fn from_u16(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::FsPickFile),
            2 => Some(Self::FsPickDir),
            3 => Some(Self::FsRead),
            4 => Some(Self::FsWrite),
            5 => Some(Self::FsDirList),
            6 => Some(Self::FsDirOpenFile),
            10 => Some(Self::ResourceInfo),
            11 => Some(Self::ResourceRead),
            20 => Some(Self::Fetch),
            21 => Some(Self::WsOpen),
            22 => Some(Self::WsSend),
            23 => Some(Self::WsRecv),
            30 => Some(Self::AudioOpen),
            40 => Some(Self::MediaOpenFile),
            41 => Some(Self::MediaOpenUrl),
            42 => Some(Self::MediaDecodeImage),
            43 => Some(Self::MediaSeek),
            50 => Some(Self::GpuReadBuffer),
            51 => Some(Self::GpuReadTexture),
            52 => Some(Self::GpuUploadFromFile),
            53 => Some(Self::GpuWaitTicket),
            60 => Some(Self::StorageGet),
            61 => Some(Self::StorageSet),
            62 => Some(Self::StorageDelete),
            70 => Some(Self::ClipboardRead),
            71 => Some(Self::ClipboardWrite),
            80 => Some(Self::LocalListen),
            81 => Some(Self::LocalAccept),
            82 => Some(Self::LocalRecv),
            83 => Some(Self::LocalSend),
            _ => None,
        }
    }
}

/// Tipo de objeto GPU creado mediante `gpu_create(kind, desc_ptr, desc_len)`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuCreateKind {
    Buffer = 1,
    Texture = 2,
    RenderTarget = 3,
    BindGroup = 4,
    Shader = 5,
    RenderPipeline = 6,
    TexturePipeline = 7,
    BindGroupPipeline = 8,
    ComputePipeline = 9,
}

impl GpuCreateKind {
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Buffer),
            2 => Some(Self::Texture),
            3 => Some(Self::RenderTarget),
            4 => Some(Self::BindGroup),
            5 => Some(Self::Shader),
            6 => Some(Self::RenderPipeline),
            7 => Some(Self::TexturePipeline),
            8 => Some(Self::BindGroupPipeline),
            9 => Some(Self::ComputePipeline),
            _ => None,
        }
    }
}

/// Operación de control rápido sobre una reproducción mediante `media_ctrl`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaCtrlOp {
    Info = 1,
    SetPaused = 2,
    SetVolume = 3,
    VideoPlanes = 4,
    PollFrame = 5,
    ReleaseFrame = 6,
}

impl MediaCtrlOp {
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Info),
            2 => Some(Self::SetPaused),
            3 => Some(Self::SetVolume),
            4 => Some(Self::VideoPlanes),
            5 => Some(Self::PollFrame),
            6 => Some(Self::ReleaseFrame),
            _ => None,
        }
    }
}

/// Descriptor de entrada en la cola de envío (64 bytes, little-endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqEntry {
    pub req_id: u64,
    pub op: u16,
    pub flags: u16,
    pub reserved: u32,
    pub handle: i64,
    pub offset: i64,
    pub arg0: u64,
    pub arg1: u64,
    pub ptr: u32,
    pub len: u32,
    pub out_ptr: u32,
    pub out_cap: u32,
}

impl SqEntry {
    /// Serializa el descriptor a exactamente [`SQ_ENTRY_BYTES`] bytes little-endian.
    pub fn to_le_bytes(self) -> [u8; SQ_ENTRY_BYTES] {
        let mut out = [0u8; SQ_ENTRY_BYTES];
        out[0..8].copy_from_slice(&self.req_id.to_le_bytes());
        out[8..10].copy_from_slice(&self.op.to_le_bytes());
        out[10..12].copy_from_slice(&self.flags.to_le_bytes());
        out[12..16].copy_from_slice(&self.reserved.to_le_bytes());
        out[16..24].copy_from_slice(&self.handle.to_le_bytes());
        out[24..32].copy_from_slice(&self.offset.to_le_bytes());
        out[32..40].copy_from_slice(&self.arg0.to_le_bytes());
        out[40..48].copy_from_slice(&self.arg1.to_le_bytes());
        out[48..52].copy_from_slice(&self.ptr.to_le_bytes());
        out[52..56].copy_from_slice(&self.len.to_le_bytes());
        out[56..60].copy_from_slice(&self.out_ptr.to_le_bytes());
        out[60..64].copy_from_slice(&self.out_cap.to_le_bytes());
        out
    }

    /// Deserializa y valida una copia *snapshot* de [`SQ_ENTRY_BYTES`] bytes.
    ///
    /// Rechaza opcodes desconocidos y campos `reserved` distintos de cero.
    pub fn from_le_bytes(bytes: &[u8; SQ_ENTRY_BYTES]) -> Result<Self, AbiStatus> {
        let op = u16::from_le_bytes([bytes[8], bytes[9]]);
        if IoOp::from_u16(op).is_none() {
            return Err(AbiStatus::Unsupported);
        }
        let reserved = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        if reserved != 0 {
            return Err(AbiStatus::InvalidArg);
        }
        Ok(Self {
            req_id: u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ]),
            op,
            flags: u16::from_le_bytes([bytes[10], bytes[11]]),
            reserved,
            handle: i64::from_le_bytes([
                bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22],
                bytes[23],
            ]),
            offset: i64::from_le_bytes([
                bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30],
                bytes[31],
            ]),
            arg0: u64::from_le_bytes([
                bytes[32], bytes[33], bytes[34], bytes[35], bytes[36], bytes[37], bytes[38],
                bytes[39],
            ]),
            arg1: u64::from_le_bytes([
                bytes[40], bytes[41], bytes[42], bytes[43], bytes[44], bytes[45], bytes[46],
                bytes[47],
            ]),
            ptr: u32::from_le_bytes([bytes[48], bytes[49], bytes[50], bytes[51]]),
            len: u32::from_le_bytes([bytes[52], bytes[53], bytes[54], bytes[55]]),
            out_ptr: u32::from_le_bytes([bytes[56], bytes[57], bytes[58], bytes[59]]),
            out_cap: u32::from_le_bytes([bytes[60], bytes[61], bytes[62], bytes[63]]),
        })
    }
}

/// Valida la cantidad de entradas solicitadas en un lote `io_submit`.
pub const fn validate_batch_count(count: i32) -> Result<usize, AbiStatus> {
    if count <= 0 || count > MAX_IO_BATCH as i32 {
        return Err(AbiStatus::InvalidArg);
    }
    Ok(count as usize)
}

/// Descriptor de resultado en la cola de completación (32 bytes, little-endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CqEntry {
    pub req_id: u64,
    pub status: i32,
    pub flags: u32,
    pub value: i64,
    pub aux: u64,
}

impl CqEntry {
    /// Serializa el resultado a exactamente [`CQ_ENTRY_BYTES`] bytes little-endian.
    pub fn to_le_bytes(self) -> [u8; CQ_ENTRY_BYTES] {
        let mut out = [0u8; CQ_ENTRY_BYTES];
        out[0..8].copy_from_slice(&self.req_id.to_le_bytes());
        out[8..12].copy_from_slice(&self.status.to_le_bytes());
        out[12..16].copy_from_slice(&self.flags.to_le_bytes());
        out[16..24].copy_from_slice(&self.value.to_le_bytes());
        out[24..32].copy_from_slice(&self.aux.to_le_bytes());
        out
    }

    /// Deserializa y valida una entrada de [`CQ_ENTRY_BYTES`] bytes.
    ///
    /// Rechaza códigos `status` desconocidos.
    pub fn from_le_bytes(bytes: &[u8; CQ_ENTRY_BYTES]) -> Result<Self, AbiStatus> {
        let status = i32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if AbiStatus::from_i32(status).is_none() {
            return Err(AbiStatus::ProtocolError);
        }
        Ok(Self {
            req_id: u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ]),
            status,
            flags: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            value: i64::from_le_bytes([
                bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22],
                bytes[23],
            ]),
            aux: u64::from_le_bytes([
                bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30],
                bytes[31],
            ]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_v1_valid_roundtrips() {
        assert_eq!(ABI_V1_MODULE, "wasos_v1");
        assert_eq!(STANDARD_V1_IMPORT_COUNT, 20);

        assert!(!Handle::NONE.is_valid());
        assert!(Handle(42).is_valid());

        for status in [
            AbiStatus::Ok,
            AbiStatus::InvalidArg,
            AbiStatus::PermissionDenied,
            AbiStatus::NotFound,
            AbiStatus::QuotaExceeded,
            AbiStatus::Busy,
            AbiStatus::Canceled,
            AbiStatus::Timeout,
            AbiStatus::Unavailable,
            AbiStatus::Unsupported,
            AbiStatus::MemoryFault,
            AbiStatus::IoError,
            AbiStatus::Closed,
            AbiStatus::StaleGeneration,
            AbiStatus::ProtocolError,
        ] {
            assert_eq!(AbiStatus::from_i32(status.as_i32()), Some(status));
        }

        for op in [
            IoOp::FsPickFile,
            IoOp::FsPickDir,
            IoOp::FsRead,
            IoOp::FsWrite,
            IoOp::FsDirList,
            IoOp::FsDirOpenFile,
            IoOp::ResourceInfo,
            IoOp::ResourceRead,
            IoOp::Fetch,
            IoOp::WsOpen,
            IoOp::WsSend,
            IoOp::WsRecv,
            IoOp::AudioOpen,
            IoOp::MediaOpenFile,
            IoOp::MediaOpenUrl,
            IoOp::MediaDecodeImage,
            IoOp::MediaSeek,
            IoOp::GpuReadBuffer,
            IoOp::GpuReadTexture,
            IoOp::GpuUploadFromFile,
            IoOp::GpuWaitTicket,
            IoOp::StorageGet,
            IoOp::StorageSet,
            IoOp::StorageDelete,
            IoOp::ClipboardRead,
            IoOp::ClipboardWrite,
            IoOp::LocalListen,
            IoOp::LocalAccept,
            IoOp::LocalRecv,
            IoOp::LocalSend,
        ] {
            assert_eq!(IoOp::from_u16(op.as_u16()), Some(op));
        }

        for kind in 1..=9 {
            assert!(GpuCreateKind::from_i32(kind).is_some());
        }
        for op in 1..=6 {
            assert!(MediaCtrlOp::from_i32(op).is_some());
        }

        let sq = SqEntry {
            req_id: 99,
            op: IoOp::MediaOpenUrl.as_u16(),
            flags: 3,
            reserved: 0,
            handle: 7,
            offset: 128,
            arg0: 1024,
            arg1: 2048,
            ptr: 0x1000,
            len: 64,
            out_ptr: 0x2000,
            out_cap: 512,
        };
        let raw_sq = sq.to_le_bytes();
        assert_eq!(raw_sq.len(), SQ_ENTRY_BYTES);
        assert_eq!(SqEntry::from_le_bytes(&raw_sq), Ok(sq));

        let cq = CqEntry {
            req_id: 99,
            status: AbiStatus::Ok.as_i32(),
            flags: 1,
            value: 512,
            aux: 0xABCD,
        };
        let raw_cq = cq.to_le_bytes();
        assert_eq!(raw_cq.len(), CQ_ENTRY_BYTES);
        assert_eq!(CqEntry::from_le_bytes(&raw_cq), Ok(cq));

        assert_eq!(validate_batch_count(1), Ok(1));
        assert_eq!(validate_batch_count(MAX_IO_BATCH as i32), Ok(MAX_IO_BATCH));
    }

    #[test]
    fn abi_v1_rejects_invalid_inputs() {
        assert!(!Handle(0).is_valid());
        assert!(!Handle(-5).is_valid());
        assert_eq!(AbiStatus::from_i32(-999), None);
        assert_eq!(GpuCreateKind::from_i32(0), None);
        assert_eq!(GpuCreateKind::from_i32(10), None);
        assert_eq!(MediaCtrlOp::from_i32(0), None);
        assert_eq!(MediaCtrlOp::from_i32(7), None);

        assert_eq!(validate_batch_count(0), Err(AbiStatus::InvalidArg));
        assert_eq!(validate_batch_count(-1), Err(AbiStatus::InvalidArg));
        assert_eq!(
            validate_batch_count((MAX_IO_BATCH + 1) as i32),
            Err(AbiStatus::InvalidArg)
        );

        let mut bad_op = SqEntry {
            req_id: 1,
            op: IoOp::FsRead.as_u16(),
            flags: 0,
            reserved: 0,
            handle: 1,
            offset: 0,
            arg0: 0,
            arg1: 0,
            ptr: 0,
            len: 0,
            out_ptr: 0,
            out_cap: 0,
        }
        .to_le_bytes();
        bad_op[8..10].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(SqEntry::from_le_bytes(&bad_op), Err(AbiStatus::Unsupported));
        bad_op[8..10].copy_from_slice(&0xFFFFu16.to_le_bytes());
        assert_eq!(SqEntry::from_le_bytes(&bad_op), Err(AbiStatus::Unsupported));

        let mut bad_reserved = SqEntry {
            req_id: 1,
            op: IoOp::Fetch.as_u16(),
            flags: 0,
            reserved: 0,
            handle: 0,
            offset: 0,
            arg0: 0,
            arg1: 0,
            ptr: 0,
            len: 0,
            out_ptr: 0,
            out_cap: 0,
        }
        .to_le_bytes();
        bad_reserved[12..16].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            SqEntry::from_le_bytes(&bad_reserved),
            Err(AbiStatus::InvalidArg)
        );

        let bad_cq = CqEntry {
            req_id: 1,
            status: -77,
            flags: 0,
            value: 0,
            aux: 0,
        }
        .to_le_bytes();
        assert_eq!(
            CqEntry::from_le_bytes(&bad_cq),
            Err(AbiStatus::ProtocolError)
        );
    }
}
