//! Trama de control v1: versión u8, tipo u8, longitud de carga u16 big-endian y carga.

pub const MAX_FRAME: usize = 4096;
const HEADER: usize = 4;
const VERSION: u8 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    UnsupportedVersion,
    InvalidLength,
    TooLarge,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub kind: u8,
    pub payload: &'a [u8],
}

impl<'a> Frame<'a> {
    pub fn decode(bytes: &'a [u8]) -> Result<Self, FrameError> {
        let [version, kind, hi, lo, payload @ ..] = bytes else {
            return Err(FrameError::InvalidLength);
        };
        if *version != VERSION {
            return Err(FrameError::UnsupportedVersion);
        }
        let len = u16::from_be_bytes([*hi, *lo]) as usize;
        if len > MAX_FRAME - HEADER || bytes.len() > MAX_FRAME {
            return Err(FrameError::TooLarge);
        }
        if len != payload.len() {
            return Err(FrameError::InvalidLength);
        }
        Ok(Self {
            kind: *kind,
            payload,
        })
    }

    pub fn encode<'b>(&self, out: &'b mut [u8; MAX_FRAME]) -> Result<&'b [u8], FrameError> {
        let len = self.payload.len();
        if len > MAX_FRAME - HEADER {
            return Err(FrameError::TooLarge);
        }
        let [hi, lo] = (len as u16).to_be_bytes();
        out[..HEADER].copy_from_slice(&[VERSION, self.kind, hi, lo]);
        out[HEADER..HEADER + len].copy_from_slice(self.payload);
        Ok(&out[..HEADER + len])
    }
}

/// Identificador público de una sesión. Por sí solo no concede autoridad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub provider: u64,
    pub operation: u16,
    pub resource: u64,
}

/// Referencia opaca recibida del guest. Solo la tabla del puerto le da validez.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Token(pub u64);

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    Unavailable,
    Denied,
    InvalidFrame(FrameError),
    Full,
}

/// Correlación asignada por el núcleo, independiente de la carga del guest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestId(pub u64);

pub trait Provider {
    fn id(&self) -> u64;
    fn stop(&mut self) {}
}

#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateProvider(pub u64);

#[derive(Debug, PartialEq, Eq)]
pub enum WorkerError {
    Unavailable,
    InvalidModule,
    Cancelled,
    OutOfFuel,
    ExecutionFailed,
}

/// Entrada local del host. Los bytes del módulo no viajan por el bus.
pub trait Executor: Send + Sync {
    fn execute(&self, bytes: &[u8]) -> Result<i32, WorkerError>;
}

/// Única trama v1 admitida en la tubería de respuesta de una ejecución.
#[derive(Debug, PartialEq, Eq)]
pub struct WorkerReply(pub Result<i32, WorkerError>);

impl WorkerReply {
    pub fn encode<'a>(&self, out: &'a mut [u8; MAX_FRAME]) -> &'a [u8] {
        use WorkerError::*;
        let value;
        let (kind, payload): (u8, &[u8]) = match self.0 {
            Ok(n) => {
                value = n.to_be_bytes();
                (0, &value)
            }
            Err(Unavailable) => (1, &[]),
            Err(InvalidModule) => (2, &[]),
            Err(Cancelled) => (3, &[]),
            Err(OutOfFuel) => (4, &[]),
            Err(ExecutionFailed) => (5, &[]),
        };
        Frame { kind, payload }
            .encode(out)
            .expect("respuesta de hasta 8 bytes")
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        use WorkerError::*;
        let frame = Frame::decode(bytes).ok()?;
        Some(Self(match (frame.kind, frame.payload) {
            (0, data) => Ok(i32::from_be_bytes(data.try_into().ok()?)),
            (1, []) => Err(Unavailable),
            (2, []) => Err(InvalidModule),
            (3, []) => Err(Cancelled),
            (4, []) => Err(OutOfFuel),
            (5, []) => Err(ExecutionFailed),
            _ => return None,
        }))
    }
}
