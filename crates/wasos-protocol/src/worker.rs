use crate::kernel::{Frame, MAX_FRAME};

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
