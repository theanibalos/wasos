use super::codec::invalid_data;
use crate::abi_ipc::{
    ABI_IPC_HEADER_BYTES, AbiIpcError, AbiRpcClass, AbiRpcFrame, AbiRpcHeader, AbiRpcKind,
    OP_BRIDGE_GPU_SUBMIT, OP_BRIDGE_GPU_SUBMIT_TRACKED, OP_DESTROY, OP_REP_DESTROY_OK, OP_REP_ERR,
};
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
use std::process::{ChildStdin, ChildStdout};
use std::{
    io::{self, Read, Write},
    time::Instant,
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(super) type ChildPipeIn = std::fs::File;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(super) type ChildPipeOut = std::fs::File;
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(super) type ChildPipeIn = ChildStdin;
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(super) type ChildPipeOut = ChildStdout;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameTransportMode {
    InlinePipe,
    SharedMemfd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameTransportStats {
    pub inline_frames: u64,
    pub inline_rgba_bytes: u64,
    pub shared_frames: u64,
    pub shared_rgba_bytes: u64,
}

pub(super) fn make_frame(
    kind: AbiRpcKind,
    op: u16,
    correlation_id: u64,
    payload: Vec<u8>,
) -> io::Result<AbiRpcFrame> {
    let class = match (kind, op) {
        (AbiRpcKind::HostCommand, OP_DESTROY)
        | (AbiRpcKind::HostReply, OP_REP_DESTROY_OK | OP_REP_ERR) => AbiRpcClass::Control,
        _ => AbiRpcClass::for_payload_len(payload.len()),
    };
    AbiRpcFrame::new(class, kind, op, correlation_id, payload)
        .map_err(|_| invalid_data("trama IPC ABI inválida"))
}

pub(super) fn write_frame(
    out: &mut impl Write,
    kind: AbiRpcKind,
    op: u16,
    correlation_id: u64,
    payload: Vec<u8>,
) -> io::Result<()> {
    let frame = make_frame(kind, op, correlation_id, payload)?;
    frame
        .write_to(out)
        .map_err(|_| invalid_data("fallo escribiendo trama IPC ABI"))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(super) fn set_nonblocking(fd_owner: &impl std::os::unix::io::AsRawFd) -> io::Result<()> {
    let fd = fd_owner.as_raw_fd();
    // SAFETY: `fd` pertenece al extremo de tubería vivo pasado por referencia.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn set_nonblocking(_fd_owner: &impl std::any::Any) -> io::Result<()> {
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn poll_fd(
    fd_owner: &impl std::os::unix::io::AsRawFd,
    events: libc::c_short,
    deadline: Instant,
) -> Result<(), AbiIpcError> {
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(AbiIpcError::Io(io::ErrorKind::TimedOut));
        };
        let timeout_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: fd_owner.as_raw_fd(),
            events,
            revents: 0,
        };
        // SAFETY: `pfd` es una estructura válida en la pila con longitud 1.
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 {
            if pfd.revents & libc::POLLNVAL != 0 {
                return Err(AbiIpcError::Io(io::ErrorKind::BrokenPipe));
            }
            if events == libc::POLLOUT && pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                return Err(AbiIpcError::Io(io::ErrorKind::BrokenPipe));
            }
            return Ok(());
        }
        if rc == 0 {
            return Err(AbiIpcError::Io(io::ErrorKind::TimedOut));
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(AbiIpcError::Io(err.kind()));
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn write_all_deadline(
    stdin: &mut ChildPipeIn,
    mut buf: &[u8],
    deadline: Instant,
) -> Result<(), AbiIpcError> {
    while !buf.is_empty() {
        if Instant::now() >= deadline {
            return Err(AbiIpcError::Io(io::ErrorKind::TimedOut));
        }
        match stdin.write(buf) {
            Ok(0) => return Err(AbiIpcError::Io(io::ErrorKind::WriteZero)),
            Ok(n) => buf = &buf[n..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                poll_fd(stdin, libc::POLLOUT, deadline)?;
            }
            Err(err) => return Err(AbiIpcError::Io(err.kind())),
        }
    }
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn read_exact_deadline(
    stdout: &mut ChildPipeOut,
    mut buf: &mut [u8],
    deadline: Instant,
) -> Result<(), AbiIpcError> {
    while !buf.is_empty() {
        if Instant::now() >= deadline {
            return Err(AbiIpcError::Io(io::ErrorKind::TimedOut));
        }
        match stdout.read(buf) {
            Ok(0) => return Err(AbiIpcError::Truncated),
            Ok(n) => buf = &mut buf[n..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                poll_fd(stdout, libc::POLLIN, deadline)?;
            }
            Err(err) => return Err(AbiIpcError::Io(err.kind())),
        }
    }
    Ok(())
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn write_all_deadline(
    stdin: &mut ChildPipeIn,
    buf: &[u8],
    deadline: Instant,
) -> Result<(), AbiIpcError> {
    if Instant::now() >= deadline {
        return Err(AbiIpcError::Io(io::ErrorKind::TimedOut));
    }
    stdin
        .write_all(buf)
        .map_err(|err| AbiIpcError::Io(err.kind()))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn read_exact_deadline(
    stdout: &mut ChildPipeOut,
    buf: &mut [u8],
    deadline: Instant,
) -> Result<(), AbiIpcError> {
    if Instant::now() >= deadline {
        return Err(AbiIpcError::Io(io::ErrorKind::TimedOut));
    }
    stdout.read_exact(buf).map_err(|err| {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            AbiIpcError::Truncated
        } else {
            AbiIpcError::Io(err.kind())
        }
    })
}

pub(super) fn write_frame_deadline(
    stdin: &mut ChildPipeIn,
    frame: &AbiRpcFrame,
    deadline: Instant,
) -> Result<(), AbiIpcError> {
    frame.header.validate()?;
    if frame.header.payload_len as usize != frame.payload.len() {
        return Err(AbiIpcError::Truncated);
    }
    write_all_deadline(stdin, &frame.header.encode(), deadline)?;
    if !frame.payload.is_empty() {
        write_all_deadline(stdin, &frame.payload, deadline)?;
    }
    Ok(())
}

pub(super) fn read_frame_deadline(
    stdout: &mut ChildPipeOut,
    deadline: Instant,
) -> Result<AbiRpcFrame, AbiIpcError> {
    read_limited_frame(stdout, deadline, || 0)
}
pub(super) fn read_limited_frame(
    stdout: &mut ChildPipeOut,
    deadline: Instant,
    limit: impl FnOnce() -> usize,
) -> Result<AbiRpcFrame, AbiIpcError> {
    let mut raw_header = [0u8; ABI_IPC_HEADER_BYTES];
    read_exact_deadline(stdout, &mut raw_header, deadline)?;
    let header = AbiRpcHeader::decode(&raw_header)?;
    let len = header.payload_len as usize;
    if header.kind == AbiRpcKind::BridgeCall
        && matches!(
            header.op,
            OP_BRIDGE_GPU_SUBMIT | OP_BRIDGE_GPU_SUBMIT_TRACKED
        )
    {
        let max = limit();
        if max != 0 && len > max {
            let mut scratch = [0u8; 1024];
            let mut left = len;
            while left != 0 {
                let n = left.min(scratch.len());
                read_exact_deadline(stdout, &mut scratch[..n], deadline)?;
                left -= n;
            }
            return Ok(AbiRpcFrame {
                header,
                payload: Vec::new(),
            });
        }
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        read_exact_deadline(stdout, &mut payload, deadline)?;
    }
    Ok(AbiRpcFrame { header, payload })
}

pub(super) fn read_frame(input: &mut impl Read) -> io::Result<Option<AbiRpcFrame>> {
    AbiRpcFrame::read_from(input).map_err(|_| invalid_data("trama IPC ABI inválida"))
}
