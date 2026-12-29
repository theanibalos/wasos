use crate::abi_shm::{
    ABI_AOT_FD, ABI_SHM_FORMAT_RGBA8, ABI_SHM_SLOT0_FD, ABI_SHM_SLOT1_FD, ChildSharedSlots,
    DEFAULT_SHM_SLOT_BYTES, MappedAotArtifact, ParentSharedSlots, SHARED_FRAME_DESC_BYTES,
    SealedAotArtifact, SharedFrameDesc,
};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use crate::sandbox::{NamespacedChild, spawn_isolated_process};
use crate::{
    ABI_CPU_LIMIT_SECS, EpochTicker, GuestThreadPool, SandboxConfig, ValidatedAbiModule,
    abi::AbiInstance,
    abi_ipc::{
        ABI_IPC_HEADER_BYTES, AbiBridgeOutcome, AbiIpcError, AbiRpcClass, AbiRpcDispatcher,
        AbiRpcFrame, AbiRpcHeader, AbiRpcKind, AbiRpcTurnLimits, AbiTurnActivation,
        MAX_ABI_IPC_BYTES, OP_BRIDGE_AUDIO_CLOCK, OP_BRIDGE_AUDIO_CLOSE, OP_BRIDGE_AUDIO_OPEN,
        OP_BRIDGE_AUDIO_WRITE, OP_BRIDGE_CLIPBOARD_READ, OP_BRIDGE_CLIPBOARD_WRITE,
        OP_BRIDGE_FETCH_CANCEL, OP_BRIDGE_FETCH_POLL, OP_BRIDGE_FETCH_RESOLVE_URL,
        OP_BRIDGE_FETCH_START, OP_BRIDGE_FS_DIR_LIST, OP_BRIDGE_FS_DIR_OPEN_FILE,
        OP_BRIDGE_FS_DIR_PICK_CANCEL, OP_BRIDGE_FS_DIR_PICK_POLL, OP_BRIDGE_FS_DIR_PICK_START,
        OP_BRIDGE_FS_DIR_REVOKE, OP_BRIDGE_FS_EXPORT, OP_BRIDGE_FS_PICK_CANCEL,
        OP_BRIDGE_FS_PICK_POLL, OP_BRIDGE_FS_PICK_START, OP_BRIDGE_FS_READ_RANGE,
        OP_BRIDGE_FS_REVOKE, OP_BRIDGE_FS_WRITE, OP_BRIDGE_GPU_CREATE_BIND_GROUP,
        OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE, OP_BRIDGE_GPU_CREATE_BUFFER,
        OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE, OP_BRIDGE_GPU_CREATE_PIPELINE,
        OP_BRIDGE_GPU_CREATE_RENDER_TARGET, OP_BRIDGE_GPU_CREATE_SHADER,
        OP_BRIDGE_GPU_CREATE_TEXTURE, OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE, OP_BRIDGE_GPU_DESTROY,
        OP_BRIDGE_GPU_READ_BUFFER, OP_BRIDGE_GPU_SUBMIT, OP_BRIDGE_GPU_UPLOAD_FROM_FILE,
        OP_BRIDGE_GPU_WRITE_BUFFER, OP_BRIDGE_GPU_WRITE_TEXTURE, OP_BRIDGE_LOCAL_ACCEPT,
        OP_BRIDGE_LOCAL_CLOSE_CONN, OP_BRIDGE_LOCAL_CLOSE_LISTENER, OP_BRIDGE_LOCAL_LISTEN,
        OP_BRIDGE_LOCAL_RECV, OP_BRIDGE_LOCAL_SEND, OP_BRIDGE_MEDIA_CLOSE, OP_BRIDGE_MEDIA_INFO,
        OP_BRIDGE_MEDIA_OPEN, OP_BRIDGE_MEDIA_OPEN_FILE, OP_BRIDGE_MEDIA_POLL_FRAME,
        OP_BRIDGE_MEDIA_RELEASE_FRAME, OP_BRIDGE_MEDIA_SEEK, OP_BRIDGE_MEDIA_SET_PAUSED,
        OP_BRIDGE_MEDIA_SET_VOLUME, OP_BRIDGE_MEDIA_VIDEO_PLANES, OP_BRIDGE_RESOURCE_INFO,
        OP_BRIDGE_RESOURCE_READ_CANCEL, OP_BRIDGE_RESOURCE_READ_POLL,
        OP_BRIDGE_RESOURCE_READ_START, OP_BRIDGE_STORAGE_DELETE, OP_BRIDGE_STORAGE_GET,
        OP_BRIDGE_STORAGE_SET, OP_BRIDGE_WS_CLOSE, OP_BRIDGE_WS_OPEN, OP_BRIDGE_WS_RECV,
        OP_BRIDGE_WS_RESOLVE_URL, OP_BRIDGE_WS_SEND, OP_DESTROY, OP_PRECOMPILE_AOT,
        OP_REP_DESTROY_OK, OP_REP_ERR, OP_REP_FRAME_OK, OP_REP_PRECOMPILE_OK, OP_REP_SPAWN_OK,
        OP_SPAWN, OP_STEP, decode_audio_error, decode_block_error, decode_fetch_error,
        decode_file_error, decode_gpu_error, decode_input_error, decode_local_server_error,
        decode_media_error, decode_storage_error, decode_ws_error,
    },
    apply_sandbox_with_config_and_hook,
};
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::OsString,
    io::{self, Read, Write},
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
type ChildPipeIn = std::fs::File;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
type ChildPipeOut = std::fs::File;
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
type ChildPipeIn = ChildStdin;
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
type ChildPipeOut = ChildStdout;
use wasos_protocol::{
    ABI_EVENT_BYTES, ABI_MAX_NAV_BYTES, ABI_RESOURCE_INFO_BYTES, AbiError, AbiEvent,
    AbiFrameReport, AbiInstanceId, AbiLimits, AbiNavRequest, AbiResourceInfo, AudioBridge,
    AudioError, AudioFormat, AudioStreamId, BlockError, ByteRange, ClipboardBridge, FetchBridge,
    FetchError, FetchMethod, FetchPoll, FetchRequest, FetchRequestId, FileError, FileHandle,
    FilePickPoll, FileRights, FsBridge, GpuBindGroupEntry, GpuBridge, GpuBufferUsage, GpuError,
    GpuHandle, GpuPipelineDesc, GpuTextureDesc, InputError, MEDIA_ABI_FRAME_META_BYTES,
    MEDIA_ABI_INFO_BYTES, MEDIA_ABI_VIDEO_PLANES_BYTES, MediaAbiBridge, MediaAbiFrameMeta,
    MediaAbiInfo, MediaAbiVideoPlanes, MediaError, MediaFrameLeaseId, MediaGeneration, NavMode,
    NetUrl, Provider, ReadPoll, ReadRequestId, ResourceBridge, ResourceId, SessionId,
    StorageAbiBridge, StorageError, WsBridge, WsChannelId, WsError, WsMessage, WsMessageKind,
    WsPoll, WsUrl,
};

pub const ABI_PROCESS_PROVIDER_ID: u64 = 20;
const DEFAULT_SPAWN_TIMEOUT: Duration = Duration::from_secs(5);
const HEAVY_SPAWN_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_MAX_AGGREGATE_SURFACE_BYTES: usize = 128 * 1024 * 1024;
const MAX_EVENTS_PER_STEP: usize = 4096;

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

fn encode_error(err: AbiError) -> u8 {
    match err {
        AbiError::InvalidLimits => 1,
        AbiError::InvalidEvent => 2,
        AbiError::InvalidModule => 3,
        AbiError::ForbiddenImport => 4,
        AbiError::MissingExport => 5,
        AbiError::MemoryOutOfBounds => 6,
        AbiError::OutOfFuel => 7,
        AbiError::Timeout => 17,
        AbiError::InvalidSurfaceDimensions => 8,
        AbiError::InvalidLog => 9,
        AbiError::InvalidNavTarget => 10,
        AbiError::UserActivationRequired => 11,
        AbiError::InstanceLimitExceeded => 12,
        AbiError::InstanceNotFound => 13,
        AbiError::WrongOwner => 14,
        AbiError::ExecutionFailed => 15,
        AbiError::Exited(_) => 18,
        AbiError::Unavailable => 16,
    }
}

fn encode_error_payload(err: AbiError) -> Vec<u8> {
    match err {
        AbiError::Exited(code) => {
            let b = code.to_le_bytes();
            vec![18, b[0], b[1], b[2], b[3]]
        }
        other => vec![encode_error(other)],
    }
}

fn decode_error_payload(payload: &[u8]) -> Result<AbiError, io::Error> {
    match payload {
        [18, b0, b1, b2, b3] => Ok(AbiError::Exited(i32::from_le_bytes([*b0, *b1, *b2, *b3]))),
        [code] => decode_error(*code),
        _ => Err(invalid_data("payload de error ABI inválido")),
    }
}

fn decode_error(code: u8) -> Result<AbiError, io::Error> {
    match code {
        1 => Ok(AbiError::InvalidLimits),
        2 => Ok(AbiError::InvalidEvent),
        3 => Ok(AbiError::InvalidModule),
        4 => Ok(AbiError::ForbiddenImport),
        5 => Ok(AbiError::MissingExport),
        6 => Ok(AbiError::MemoryOutOfBounds),
        7 => Ok(AbiError::OutOfFuel),
        17 => Ok(AbiError::Timeout),
        8 => Ok(AbiError::InvalidSurfaceDimensions),
        9 => Ok(AbiError::InvalidLog),
        10 => Ok(AbiError::InvalidNavTarget),
        11 => Ok(AbiError::UserActivationRequired),
        12 => Ok(AbiError::InstanceLimitExceeded),
        13 => Ok(AbiError::InstanceNotFound),
        14 => Ok(AbiError::WrongOwner),
        15 => Ok(AbiError::ExecutionFailed),
        18 => Ok(AbiError::Exited(0)),
        16 => Ok(AbiError::Unavailable),
        _ => Err(invalid_data("código de error ABI desconocido")),
    }
}

fn invalid_data(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn make_frame(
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

fn write_frame(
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
fn set_nonblocking(fd_owner: &impl std::os::unix::io::AsRawFd) -> io::Result<()> {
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
fn set_nonblocking(_fd_owner: &impl std::any::Any) -> io::Result<()> {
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

fn write_frame_deadline(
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

fn read_frame_deadline(
    stdout: &mut ChildPipeOut,
    deadline: Instant,
) -> Result<AbiRpcFrame, AbiIpcError> {
    read_limited_frame(stdout, deadline, || 0)
}
fn read_limited_frame(
    stdout: &mut ChildPipeOut,
    deadline: Instant,
    limit: impl FnOnce() -> usize,
) -> Result<AbiRpcFrame, AbiIpcError> {
    let mut raw_header = [0u8; ABI_IPC_HEADER_BYTES];
    read_exact_deadline(stdout, &mut raw_header, deadline)?;
    let header = AbiRpcHeader::decode(&raw_header)?;
    let len = header.payload_len as usize;
    if header.kind == AbiRpcKind::BridgeCall && header.op == OP_BRIDGE_GPU_SUBMIT {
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

fn read_frame(input: &mut impl Read) -> io::Result<Option<AbiRpcFrame>> {
    AbiRpcFrame::read_from(input).map_err(|_| invalid_data("trama IPC ABI inválida"))
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn take(&mut self, len: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| invalid_data("desbordamiento de cursor IPC"))?;
        if end > self.buf.len() {
            return Err(invalid_data("trama IPC truncada"));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn read_u32(&mut self) -> io::Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> io::Result<u64> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_bytes(&mut self, max_len: usize) -> io::Result<&'a [u8]> {
        let len = self.read_u32()? as usize;
        if len > max_len {
            return Err(invalid_data("campo IPC excede cuota"));
        }
        self.take(len)
    }

    fn finish(&self) -> io::Result<()> {
        if self.pos == self.buf.len() {
            Ok(())
        } else {
            Err(invalid_data("bytes sobrantes en trama IPC"))
        }
    }
}

fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| invalid_data("campo IPC > u32"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

const SPAWN_AOT_FLAG_CAPTURE: u8 = 0x01;
const SPAWN_AOT_FLAG_PRECOMPILED: u8 = 0x02;
const SPAWN_FLAG_WASI_LITE: u8 = 0x04;

#[allow(clippy::too_many_arguments)]
fn encode_spawn(
    profile: wasos_protocol::GpuProfile,
    owner: SessionId,
    width: u32,
    height: u32,
    limits: AbiLimits,
    wasm: &[u8],
    precompiled: Option<&[u8]>,
    capture_aot: bool,
) -> io::Result<Vec<u8>> {
    if wasm.len() > limits.max_module_bytes || wasm.len() > wasos_protocol::ABI_MAX_MODULE_BYTES {
        return Err(invalid_data("módulo Wasm excede límite"));
    }
    let pre_len = precompiled.map_or(0, <[u8]>::len);
    if pre_len > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES {
        return Err(invalid_data("artefacto AOT excede límite"));
    }
    let mut flags = 0u8;
    if capture_aot {
        flags |= SPAWN_AOT_FLAG_CAPTURE;
    }
    if precompiled.is_some() {
        flags |= SPAWN_AOT_FLAG_PRECOMPILED;
    }
    if limits.wasi_lite_enabled() {
        flags |= SPAWN_FLAG_WASI_LITE;
    }
    let mut out = Vec::with_capacity(
        117 + wasm.len()
            + if precompiled.is_some() {
                4 + pre_len
            } else {
                0
            },
    );
    out.extend_from_slice(&owner.0.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&(limits.max_instances as u32).to_le_bytes());
    out.extend_from_slice(&(limits.max_memory_bytes as u64).to_le_bytes());
    out.extend_from_slice(&(limits.max_module_bytes as u64).to_le_bytes());
    out.extend_from_slice(&limits.max_fuel_per_init.to_le_bytes());
    out.extend_from_slice(&limits.max_fuel_per_frame.to_le_bytes());
    out.extend_from_slice(&limits.max_init_ms.to_le_bytes());
    out.extend_from_slice(&limits.max_frame_ms.to_le_bytes());
    out.extend_from_slice(&limits.max_surface_width.to_le_bytes());
    out.extend_from_slice(&limits.max_surface_height.to_le_bytes());
    out.extend_from_slice(&(limits.max_log_bytes as u32).to_le_bytes());
    out.extend_from_slice(&(limits.max_logs_per_frame as u32).to_le_bytes());
    out.extend_from_slice(&limits.max_guest_threads.to_le_bytes());
    out.extend_from_slice(&profile.encode());
    push_bytes(&mut out, wasm)?;
    out.push(flags);
    if let Some(cwasm) = precompiled {
        push_bytes(&mut out, cwasm)?;
    }
    Ok(out)
}

#[allow(clippy::type_complexity)]
fn decode_spawn(
    payload: &[u8],
) -> io::Result<(
    SessionId,
    u32,
    u32,
    AbiLimits,
    wasos_protocol::GpuProfile,
    Vec<u8>,
    Option<Vec<u8>>,
    bool,
)> {
    let mut c = Cursor::new(payload);
    let owner = SessionId(c.read_u64()?);
    let width = c.read_u32()?;
    let height = c.read_u32()?;
    let max_instances = c.read_u32()? as usize;
    let max_memory_bytes =
        usize::try_from(c.read_u64()?).map_err(|_| invalid_data("max_memory_bytes inválido"))?;
    let max_module_bytes =
        usize::try_from(c.read_u64()?).map_err(|_| invalid_data("max_module_bytes inválido"))?;
    let max_fuel_per_init = c.read_u64()?;
    let max_fuel_per_frame = c.read_u64()?;
    let max_init_ms = c.read_u32()?;
    let max_frame_ms = c.read_u32()?;
    let max_surface_width = c.read_u32()?;
    let max_surface_height = c.read_u32()?;
    let max_log_bytes = c.read_u32()? as usize;
    let max_logs_per_frame = c.read_u32()? as usize;
    let max_guest_threads = c.read_u32()?;
    let profile = wasos_protocol::GpuProfile {
        features: c.read_u32()?,
        buffer_bytes: c.read_u32()?,
        command_bytes: c.read_u32()?,
        draws: c.read_u32()?,
        vertices: c.read_u32()?,
    };
    let wasm = c
        .read_bytes(max_module_bytes.min(wasos_protocol::ABI_MAX_MODULE_BYTES))?
        .to_vec();
    let aot_flags = c.read_u8()?;
    if aot_flags & !(SPAWN_AOT_FLAG_CAPTURE | SPAWN_AOT_FLAG_PRECOMPILED | SPAWN_FLAG_WASI_LITE)
        != 0
    {
        return Err(invalid_data("flags AOT inválidos"));
    }
    let capture_aot = aot_flags & SPAWN_AOT_FLAG_CAPTURE != 0;
    let wasi_lite = aot_flags & SPAWN_FLAG_WASI_LITE != 0;
    let precompiled = if aot_flags & SPAWN_AOT_FLAG_PRECOMPILED != 0 {
        Some(
            c.read_bytes(wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES)?
                .to_vec(),
        )
    } else {
        None
    };
    c.finish()?;
    let limits = AbiLimits::new(
        max_instances,
        max_memory_bytes,
        max_fuel_per_init,
        max_fuel_per_frame,
        max_surface_width,
        max_surface_height,
        max_log_bytes,
        max_logs_per_frame,
    )
    .and_then(|l| l.with_max_module_bytes(max_module_bytes))
    .and_then(|l| l.with_timeouts(max_init_ms, max_frame_ms))
    .and_then(|l| l.with_max_guest_threads(max_guest_threads))
    .map(|l| l.with_wasi_lite(wasi_lite))
    .map_err(|_| invalid_data("límites ABI inválidos"))?;
    Ok((
        owner,
        width,
        height,
        limits,
        profile,
        wasm,
        precompiled,
        capture_aot,
    ))
}

fn encode_spawn_ok(aot_used: bool, artifact: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let art_len = artifact.map_or(0, <[u8]>::len);
    if art_len > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES {
        return Err(invalid_data("artefacto AOT excede límite"));
    }
    let mut out = Vec::with_capacity(5 + art_len);
    out.push(u8::from(aot_used));
    out.extend_from_slice(&(art_len as u32).to_le_bytes());
    if let Some(bytes) = artifact {
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

fn decode_spawn_ok(payload: &[u8]) -> io::Result<(bool, Option<Vec<u8>>)> {
    let mut c = Cursor::new(payload);
    let used_byte = c.read_u8()?;
    let aot_used = match used_byte {
        0 => false,
        1 => true,
        _ => return Err(invalid_data("flag aot_used inválido")),
    };
    let art_len = c.read_u32()? as usize;
    if art_len > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES {
        return Err(invalid_data("artefacto AOT excede límite"));
    }
    let artifact = if art_len > 0 {
        Some(c.take(art_len)?.to_vec())
    } else {
        None
    };
    c.finish()?;
    Ok((aot_used, artifact))
}

#[cfg(test)]
fn encode_step(dt_ms: u32, now_ms: u64, events: &[AbiEvent]) -> io::Result<Vec<u8>> {
    encode_step_with_shm(dt_ms, now_ms, events, None)
}

#[cfg(test)]
fn encode_step_with_shm(
    dt_ms: u32,
    now_ms: u64,
    events: &[AbiEvent],
    shm_meta: Option<(u32, u8, u64)>,
) -> io::Result<Vec<u8>> {
    encode_step_with_gamepads_and_shm(
        dt_ms,
        now_ms,
        events,
        [wasos_protocol::GamepadSnapshot::empty(); 4],
        shm_meta,
    )
}

fn encode_step_with_gamepads_and_shm(
    dt_ms: u32,
    now_ms: u64,
    events: &[AbiEvent],
    gamepads: [wasos_protocol::GamepadSnapshot; 4],
    shm_meta: Option<(u32, u8, u64)>,
) -> io::Result<Vec<u8>> {
    if events.len() > MAX_EVENTS_PER_STEP {
        return Err(invalid_data("demasiados eventos en un frame"));
    }
    let extra = if shm_meta.is_some() { 13 } else { 0 };
    let mut out = Vec::with_capacity(
        16 + events.len() * ABI_EVENT_BYTES + wasos_protocol::GAMEPAD_TABLE_BYTES + extra,
    );
    out.extend_from_slice(&dt_ms.to_le_bytes());
    out.extend_from_slice(&now_ms.to_le_bytes());
    out.extend_from_slice(&(events.len() as u32).to_le_bytes());
    for ev in events {
        out.extend_from_slice(&ev.encode());
    }
    for snap in gamepads {
        out.extend_from_slice(&snap.encode());
    }
    if let Some((generation, slot, seq)) = shm_meta {
        out.extend_from_slice(&generation.to_le_bytes());
        out.push(slot);
        out.extend_from_slice(&seq.to_le_bytes());
    }
    Ok(out)
}

fn decode_step_with_shm(
    payload: &[u8],
) -> io::Result<(
    u32,
    u64,
    Vec<AbiEvent>,
    [wasos_protocol::GamepadSnapshot; 4],
    Option<(u32, u8, u64)>,
)> {
    let mut c = Cursor::new(payload);
    let dt_ms = c.read_u32()?;
    let now_ms = c.read_u64()?;
    let count = c.read_u32()? as usize;
    if count > MAX_EVENTS_PER_STEP {
        return Err(invalid_data("demasiados eventos en trama IPC"));
    }
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let slice = c.take(ABI_EVENT_BYTES)?;
        let raw: &[u8; ABI_EVENT_BYTES] = slice
            .try_into()
            .map_err(|_| invalid_data("evento ABI truncado"))?;
        events.push(AbiEvent::decode(raw).map_err(|_| invalid_data("evento ABI inválido"))?);
    }
    let mut gamepads = [wasos_protocol::GamepadSnapshot::empty(); 4];
    for slot in &mut gamepads {
        let slice = c.take(wasos_protocol::GAMEPAD_STATE_BYTES)?;
        let raw: &[u8; wasos_protocol::GAMEPAD_STATE_BYTES] = slice
            .try_into()
            .map_err(|_| invalid_data("estado gamepad truncado"))?;
        *slot = wasos_protocol::GamepadSnapshot::decode(raw)
            .map_err(|_| invalid_data("estado gamepad inválido"))?;
    }
    let remaining = c.buf.len().saturating_sub(c.pos);
    let shm_meta = if remaining == 0 {
        None
    } else if remaining == 13 {
        let generation = c.read_u32()?;
        let slot = c.read_u8()?;
        let seq = c.read_u64()?;
        if slot > 1 || generation == 0 {
            return Err(invalid_data("metadatos shm de step inválidos"));
        }
        Some((generation, slot, seq))
    } else {
        return Err(invalid_data("bytes sobrantes en trama OP_STEP"));
    };
    c.finish()?;
    Ok((dt_ms, now_ms, events, gamepads, shm_meta))
}

fn format_net_url(url: &wasos_protocol::NetUrl) -> String {
    let scheme = if url.is_plain_loopback() {
        "http"
    } else {
        "https"
    };
    let default_port = if url.is_plain_loopback() { 80 } else { 443 };
    let host = if url.host().contains(':') {
        format!("[{}]", url.host())
    } else {
        url.host().to_owned()
    };
    if url.port() == default_port {
        format!("{scheme}://{host}{}", url.path_and_query())
    } else {
        format!("{scheme}://{host}:{}{}", url.port(), url.path_and_query())
    }
}

fn encode_frame_report(report: &AbiFrameReport) -> io::Result<Vec<u8>> {
    encode_frame_report_with_shm(report, None)
}

fn encode_frame_report_with_shm(
    report: &AbiFrameReport,
    shm: Option<(&mut ChildSharedSlots, (u32, u8, u64))>,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&(report.events_consumed as u32).to_le_bytes());
    out.push(u8::from(report.gpu_submitted));
    match (&report.presented, shm) {
        (None, _) => out.push(0),
        (Some((w, h, rgba)), Some((slots, (generation, slot, seq)))) => {
            let stride = w
                .checked_mul(4)
                .ok_or_else(|| invalid_data("overflow en stride RGBA"))?;
            slots
                .write_slot(slot as usize, rgba)
                .map_err(|_| invalid_data("frame excede capacidad de slot compartido"))?;
            let desc = SharedFrameDesc {
                slot,
                format: ABI_SHM_FORMAT_RGBA8,
                width: *w,
                height: *h,
                stride,
                offset: 0,
                seq,
                generation,
            };
            out.push(2);
            out.extend_from_slice(&desc.encode());
        }
        (Some((w, h, rgba)), None) => {
            out.push(1);
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            push_bytes(&mut out, rgba)?;
        }
    }
    out.extend_from_slice(&(report.logs.len() as u32).to_le_bytes());
    for log in &report.logs {
        push_bytes(&mut out, log.as_bytes())?;
    }
    match &report.nav_request {
        None => out.push(0),
        Some(AbiNavRequest::SameOrigin { route, mode }) => {
            out.push(1);
            out.push(match mode {
                NavMode::Push => 0,
                NavMode::Replace => 1,
            });
            push_bytes(&mut out, route.as_relative_url().as_bytes())?;
        }
        Some(AbiNavRequest::CrossOrigin { url }) => {
            out.push(2);
            push_bytes(&mut out, format_net_url(url).as_bytes())?;
        }
    }
    out.push(match report.pointer_capture {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    });
    if out.len() > MAX_ABI_IPC_BYTES {
        return Err(invalid_data("reporte de frame excede límite IPC"));
    }
    Ok(out)
}

#[cfg(test)]
fn decode_frame_report(
    payload: &[u8],
    limits: &AbiLimits,
    max_events: usize,
    on_demand: bool,
) -> io::Result<AbiFrameReport> {
    let mut stats = FrameTransportStats::default();
    decode_frame_report_with_shm(payload, limits, max_events, on_demand, None, &mut stats)
}

fn decode_frame_report_with_shm(
    payload: &[u8],
    limits: &AbiLimits,
    max_events: usize,
    on_demand: bool,
    shm: Option<(&ParentSharedSlots, u8, u64, u32)>,
    stats: &mut FrameTransportStats,
) -> io::Result<AbiFrameReport> {
    let mut c = Cursor::new(payload);
    let events_consumed = c.read_u32()? as usize;
    if events_consumed > max_events {
        return Err(invalid_data("events_consumed excede eventos enviados"));
    }
    let gpu_submitted = match c.read_u8()? {
        0 => false,
        1 => true,
        _ => return Err(invalid_data("bandera gpu_submitted inválida")),
    };
    let presented = match c.read_u8()? {
        0 => None,
        1 => {
            if shm.is_some() {
                return Err(invalid_data(
                    "se recibió frame inline cuando el modo activo es SharedMemfd",
                ));
            }
            let w = c.read_u32()?;
            let h = c.read_u32()?;
            let expected = limits
                .validate_surface_bytes(w, h)
                .map_err(|_| invalid_data("dimensiones de superficie inválidas"))?;
            let rgba = c.read_bytes(expected)?;
            if rgba.len() != expected {
                return Err(invalid_data("tamaño RGBA no coincide con dimensiones"));
            }
            stats.inline_frames = stats.inline_frames.saturating_add(1);
            stats.inline_rgba_bytes = stats.inline_rgba_bytes.saturating_add(expected as u64);
            Some((w, h, rgba.to_vec()))
        }
        2 => {
            let Some((slots, expected_slot, expected_seq, expected_gen)) = shm else {
                return Err(invalid_data(
                    "frame compartido inesperado en modo InlinePipe",
                ));
            };
            let raw_desc = c.take(SHARED_FRAME_DESC_BYTES)?;
            let desc = SharedFrameDesc::decode(raw_desc)
                .ok_or_else(|| invalid_data("descriptor compartido truncado"))?;
            let (offset, stride, row_bytes) = desc
                .validate_against(
                    expected_slot,
                    expected_seq,
                    expected_gen,
                    slots.slot_bytes(),
                )
                .map_err(invalid_data)?;
            let expected = limits
                .validate_surface_bytes(desc.width, desc.height)
                .map_err(|_| invalid_data("dimensiones de superficie compartida inválidas"))?;
            let rgba = slots
                .read_frame_copy(
                    desc.slot as usize,
                    offset,
                    desc.height as usize,
                    stride,
                    row_bytes,
                )
                .map_err(|_| invalid_data("fallo leyendo slot compartido"))?;
            if rgba.len() != expected {
                return Err(invalid_data("tamaño RGBA compartido inconsistente"));
            }
            stats.shared_frames = stats.shared_frames.saturating_add(1);
            stats.shared_rgba_bytes = stats.shared_rgba_bytes.saturating_add(expected as u64);
            Some((desc.width, desc.height, rgba))
        }
        _ => return Err(invalid_data("bandera presented inválida")),
    };
    let log_count = c.read_u32()? as usize;
    if log_count > limits.max_logs_per_frame {
        return Err(invalid_data("exceso de logs por frame"));
    }
    let mut logs = Vec::with_capacity(log_count);
    for _ in 0..log_count {
        let raw = c.read_bytes(limits.max_log_bytes)?;
        let text = std::str::from_utf8(raw).map_err(|_| invalid_data("log UTF-8 inválido"))?;
        logs.push(text.to_owned());
    }
    let nav_request = match c.read_u8()? {
        0 => None,
        1 => {
            let mode = match c.read_u8()? {
                0 => NavMode::Push,
                1 => NavMode::Replace,
                _ => return Err(invalid_data("NavMode inválido")),
            };
            let raw = c.read_bytes(ABI_MAX_NAV_BYTES)?;
            let text = std::str::from_utf8(raw).map_err(|_| invalid_data("ruta nav inválida"))?;
            Some(
                AbiNavRequest::parse(text, mode)
                    .map_err(|_| invalid_data("solicitud nav same-origin inválida"))?,
            )
        }
        2 => {
            let raw = c.read_bytes(ABI_MAX_NAV_BYTES)?;
            let text = std::str::from_utf8(raw).map_err(|_| invalid_data("url nav inválida"))?;
            Some(
                AbiNavRequest::parse(text, NavMode::Push)
                    .map_err(|_| invalid_data("solicitud nav cross-origin inválida"))?,
            )
        }
        _ => return Err(invalid_data("bandera nav_request inválida")),
    };
    let pointer_capture = match c.read_u8()? {
        0 => None,
        1 => Some(false),
        2 => Some(true),
        _ => return Err(invalid_data("bandera pointer_capture inválida")),
    };
    c.finish()?;
    Ok(AbiFrameReport {
        presented,
        events_consumed,
        logs,
        nav_request,
        gpu_submitted,
        pointer_capture,
        on_demand,
    })
}

/// Parser estricto de argumentos extra tras `--abi-child`.
/// Acepta opcionalmente `--shm-slots` (máx. 1 vez), `--aot-fd` (máx. 1 vez)
/// y `--threads=<N>` (máx. 1 vez, con `1 <= N <= ABI_MAX_GUEST_THREADS`).
pub fn parse_abi_child_args_ext(args: &[OsString]) -> Result<(bool, bool, u32), ()> {
    let mut shm = false;
    let mut aot_fd = false;
    let mut threads: Option<u32> = None;
    for arg in args {
        let Some(text) = arg.to_str() else {
            return Err(());
        };
        if text == "--shm-slots" {
            if shm {
                return Err(());
            }
            shm = true;
        } else if text == "--aot-fd" {
            if aot_fd {
                return Err(());
            }
            aot_fd = true;
        } else if let Some(val) = text.strip_prefix("--threads=") {
            if threads.is_some() || val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                return Err(());
            }
            let parsed = val.parse::<u32>().map_err(|_| ())?;
            if parsed == 0 || parsed > wasos_protocol::ABI_MAX_GUEST_THREADS {
                return Err(());
            }
            threads = Some(parsed);
        } else {
            return Err(());
        }
    }
    Ok((shm, aot_fd, threads.unwrap_or(0)))
}

/// Parser de compatibilidad que devuelve `(shm_slots, max_threads)`.
pub fn parse_abi_child_args(args: &[OsString]) -> Result<(bool, u32), ()> {
    let (shm, aot_fd, max_threads) = parse_abi_child_args_ext(args)?;
    if aot_fd {
        return Err(());
    }
    Ok((shm, max_threads))
}

/// Punto de entrada unificado para `--abi-child [--protocol-version | --shm-slots | --aot-fd | --threads=N]`.
pub fn run_abi_child_from_args(args: &[OsString]) -> ExitCode {
    if args.len() == 1 && args[0] == "--protocol-version" {
        use std::io::Write;
        let _ = writeln!(io::stdout(), "abi_ipc={}", crate::abi_ipc::ABI_IPC_VERSION);
        return ExitCode::SUCCESS;
    }
    let Ok((shm, has_aot_fd, max_threads)) = parse_abi_child_args_ext(args) else {
        return ExitCode::FAILURE;
    };
    run_abi_child_inner(shm, has_aot_fd, max_threads)
}

/// Comprueba que el binario auxiliar `wasos-abi-child` existe y habla la misma
/// versión `ABI_IPC_VERSION` antes de entregar bytes del guest (REL04).
pub fn check_abi_child_protocol_version(program: &std::path::Path) -> Result<u16, AbiError> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    if !program.is_file() {
        return Err(AbiError::Unavailable);
    }
    let mut child = Command::new(program)
        .args(["--abi-child", "--protocol-version"])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| AbiError::Unavailable)?;

    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AbiError::Timeout);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AbiError::Unavailable);
            }
        }
    };
    if !status.success() {
        return Err(AbiError::Unavailable);
    }
    let mut stdout = child.stdout.take().ok_or(AbiError::Unavailable)?;
    let mut buf = [0u8; 64];
    let mut total = 0usize;
    loop {
        match stdout.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                if total == buf.len() {
                    return Err(AbiError::ExecutionFailed);
                }
            }
            Err(_) => return Err(AbiError::Unavailable),
        }
    }
    let expected = format!("abi_ipc={}\n", crate::abi_ipc::ABI_IPC_VERSION);
    if &buf[..total] == expected.as_bytes() {
        Ok(crate::abi_ipc::ABI_IPC_VERSION)
    } else {
        Err(AbiError::ExecutionFailed)
    }
}

/// Bucle principal del subproceso aislado de una instancia `wasos_v0` (`--abi-child`).
pub fn run_abi_child_stdio() -> ExitCode {
    run_abi_child_inner(false, false, 0)
}

/// Bucle principal del subproceso aislado con pool opcional de hilos guest pre-creados.
pub fn run_abi_child_stdio_with_threads(max_threads: u32) -> ExitCode {
    run_abi_child_inner(false, false, max_threads)
}

/// Bucle principal del subproceso aislado con dos slots `memfd` (`--abi-child --shm-slots`).
pub fn run_abi_child_shm_stdio() -> ExitCode {
    run_abi_child_inner(true, false, 0)
}

/// Bucle principal del subproceso aislado con `memfd` y pool opcional de hilos guest.
pub fn run_abi_child_shm_stdio_with_threads(max_threads: u32) -> ExitCode {
    run_abi_child_inner(true, false, max_threads)
}

fn run_abi_child_inner(shm: bool, has_aot_fd: bool, max_threads: u32) -> ExitCode {
    const SHM_FDS: &[i32] = &[ABI_SHM_SLOT0_FD, ABI_SHM_SLOT1_FD];
    // Mapear y validar sellos del memfd AOT antes de seccomp; `map_inherited_ro` cierra el FD.
    let inherited_aot = if has_aot_fd {
        let Ok(mapped) = MappedAotArtifact::map_inherited_ro(ABI_AOT_FD) else {
            return ExitCode::FAILURE;
        };
        Some(mapped)
    } else {
        None
    };
    // Mapear y validar sellos de los memfd de frames antes de activar seccomp (que bloquea `fcntl`).
    let mut slots = if shm {
        let Ok(s) = ChildSharedSlots::from_inherited_fds() else {
            return ExitCode::FAILURE;
        };
        Some(s)
    } else {
        None
    };
    let cfg = SandboxConfig {
        cpu_limit_secs: Some(ABI_CPU_LIMIT_SECS),
        allowed_extra_fds: if shm { SHM_FDS } else { &[] },
        setup_mount_isolation: true,
    };
    let Ok((ticker, pool)) = apply_sandbox_with_config_and_hook(cfg, || {
        let ticker = EpochTicker::new()?;
        let pool = GuestThreadPool::new(max_threads)?;
        Ok((ticker, pool))
    }) else {
        return ExitCode::FAILURE;
    };
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    if serve_abi_stdio_with_shm_and_threads(
        &mut stdin,
        &mut stdout,
        slots.as_mut(),
        inherited_aot,
        &ticker,
        pool,
    )
    .is_ok()
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn format_ws_url(url: &WsUrl) -> String {
    let scheme = if url.is_plain_loopback() { "ws" } else { "wss" };
    let default_port = if url.is_plain_loopback() { 80 } else { 443 };
    let host = if url.host().contains(':') {
        format!("[{}]", url.host())
    } else {
        url.host().to_owned()
    };
    if url.port() == default_port {
        format!("{scheme}://{host}{}", url.path_and_query())
    } else {
        format!("{scheme}://{host}:{}{}", url.port(), url.path_and_query())
    }
}

struct ChildIpcBus<'a, R: Read, W: Write> {
    io: RefCell<(&'a mut R, &'a mut W, &'a mut u64)>,
}

impl<'a, R: Read, W: Write> ChildIpcBus<'a, R, W> {
    fn new(input: &'a mut R, output: &'a mut W, next_corr: &'a mut u64) -> Self {
        Self {
            io: RefCell::new((input, output, next_corr)),
        }
    }

    fn rpc_call(&self, op: u16, payload: Vec<u8>) -> Result<AbiBridgeOutcome, ()> {
        self.rpc_slice(op, &payload)
    }

    fn rpc_slice(&self, op: u16, payload: &[u8]) -> Result<AbiBridgeOutcome, ()> {
        let mut guard = self.io.try_borrow_mut().map_err(|_| ())?;
        let (input, output, next_corr) = &mut *guard;
        let corr = **next_corr;
        **next_corr = corr.checked_add(1).ok_or(())?;
        let header = AbiRpcHeader::new(
            AbiRpcClass::for_payload_len(payload.len()),
            AbiRpcKind::BridgeCall,
            op,
            corr,
            payload.len(),
        )
        .map_err(|_| ())?;
        output
            .write_all(&header.encode())
            .and_then(|_| output.write_all(payload))
            .and_then(|_| output.flush())
            .map_err(|_| ())?;
        let reply = read_frame(*input).map_err(|_| ())?.ok_or(())?;
        if reply.header.kind != AbiRpcKind::BridgeReply
            || reply.header.op != op
            || reply.header.correlation_id != corr
        {
            return Err(());
        }
        AbiBridgeOutcome::decode_reply_payload(&reply.payload).map_err(|_| ())
    }
}

struct ChildResourceBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> ResourceBridge for ChildResourceBridge<'_, R, W> {
    fn resource_info(
        &self,
        _session: SessionId,
        index: usize,
    ) -> Result<Option<AbiResourceInfo>, BlockError> {
        let idx = u32::try_from(index).map_err(|_| BlockError::InvalidRange)?;
        match self
            .0
            .rpc_call(OP_BRIDGE_RESOURCE_INFO, idx.to_le_bytes().to_vec())
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(None),
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + ABI_RESOURCE_INFO_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; ABI_RESOURCE_INFO_BYTES] = data[1..]
                    .try_into()
                    .map_err(|_| BlockError::TransportFailed)?;
                AbiResourceInfo::decode(raw)
                    .map(Some)
                    .map_err(|_| BlockError::TransportFailed)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }

    fn start_read(
        &mut self,
        _session: SessionId,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError> {
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&resource.0.to_le_bytes());
        payload.extend_from_slice(&range.start.to_le_bytes());
        payload.extend_from_slice(&range.end.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_RESOURCE_READ_START, payload)
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let id = u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| BlockError::TransportFailed)?,
                );
                Ok(ReadRequestId(id))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }

    fn poll_read(
        &mut self,
        _session: SessionId,
        request: ReadRequestId,
        max_len: usize,
    ) -> Result<ReadPoll, BlockError> {
        let cap = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&request.0.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_RESOURCE_READ_POLL, payload)
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(ReadPoll::Pending),
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                let bytes = data[1..].to_vec();
                if bytes.len() > max_len {
                    return Err(BlockError::SizeMismatch);
                }
                Ok(ReadPoll::Ready(bytes))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }

    fn cancel_read(
        &mut self,
        _session: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError> {
        match self
            .0
            .rpc_call(
                OP_BRIDGE_RESOURCE_READ_CANCEL,
                request.0.to_le_bytes().to_vec(),
            )
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(BlockError::TransportFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }
}

struct ChildAudioBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> AudioBridge for ChildAudioBridge<'_, R, W> {
    fn open_stream(
        &mut self,
        _session: SessionId,
        format: AudioFormat,
        ring_buffer_bytes: usize,
    ) -> Result<AudioStreamId, AudioError> {
        let ring = u32::try_from(ring_buffer_bytes).map_err(|_| AudioError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(10);
        payload.extend_from_slice(&format.sample_rate_hz.to_le_bytes());
        payload.push(format.channels);
        payload.push(format.sample_format.to_u32() as u8);
        payload.extend_from_slice(&ring.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_OPEN, payload)
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(AudioStreamId(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }

    fn write_pcm(
        &mut self,
        _session: SessionId,
        stream: AudioStreamId,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        let mut payload = Vec::with_capacity(4 + pcm_bytes.len());
        payload.extend_from_slice(&stream.0.to_le_bytes());
        payload.extend_from_slice(pcm_bytes);
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_WRITE, payload)
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(u32::from_le_bytes([data[1], data[2], data[3], data[4]]) as usize)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }

    fn clock_ms(&self, _session: SessionId, stream: AudioStreamId) -> Result<u64, AudioError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_CLOCK, stream.0.to_le_bytes().to_vec())
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                Ok(u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| AudioError::OutputFailed)?,
                ))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }

    fn close_stream(
        &mut self,
        _session: SessionId,
        stream: AudioStreamId,
    ) -> Result<(), AudioError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_CLOSE, stream.0.to_le_bytes().to_vec())
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }
}

struct ChildFetchBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> FetchBridge for ChildFetchBridge<'_, R, W> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<NetUrl, FetchError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_RESOLVE_URL, raw.as_bytes().to_vec())
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                let text =
                    std::str::from_utf8(&data[1..]).map_err(|_| FetchError::TransportFailed)?;
                NetUrl::parse_https_or_loopback_http(text).map_err(|_| FetchError::InvalidUrl)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }

    fn start_fetch(
        &mut self,
        _session: SessionId,
        req: FetchRequest,
    ) -> Result<FetchRequestId, FetchError> {
        let method_u8 = match req.method {
            FetchMethod::Get => 1u8,
            FetchMethod::Head => 2u8,
            FetchMethod::Post => 3u8,
            FetchMethod::Put => 4u8,
            FetchMethod::Delete => 5u8,
        };
        let url_str = format_net_url(&req.url);
        let url_bytes = url_str.as_bytes();
        let mut payload = Vec::with_capacity(5 + url_bytes.len() + req.body.len());
        payload.push(method_u8);
        let url_len = u32::try_from(url_bytes.len()).map_err(|_| FetchError::InvalidUrl)?;
        payload.extend_from_slice(&url_len.to_le_bytes());
        payload.extend_from_slice(url_bytes);
        payload.extend_from_slice(&req.body);
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_START, payload)
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let id = u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| FetchError::TransportFailed)?,
                );
                Ok(FetchRequestId(id))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }

    fn poll_fetch(
        &mut self,
        _session: SessionId,
        request: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError> {
        let cap = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&request.0.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_POLL, payload)
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(FetchPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.len() >= 5 && data[0] == 1 => {
                let status = u16::from_le_bytes([data[1], data[2]]);
                let ct_len = u16::from_le_bytes([data[3], data[4]]) as usize;
                let ct_end = 5usize
                    .checked_add(ct_len)
                    .ok_or(FetchError::TransportFailed)?;
                if ct_end > data.len() {
                    return Err(FetchError::TransportFailed);
                }
                let content_type = if ct_len == 0 {
                    None
                } else {
                    Some(
                        std::str::from_utf8(&data[5..ct_end])
                            .map_err(|_| FetchError::TransportFailed)?
                            .to_owned(),
                    )
                };
                let body = data[ct_end..].to_vec();
                Ok(FetchPoll::Ready {
                    status,
                    content_type,
                    body,
                })
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 3 => Ok(FetchPoll::Failed(
                decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed),
            )),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }

    fn cancel_fetch(
        &mut self,
        _session: SessionId,
        request: FetchRequestId,
    ) -> Result<bool, FetchError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_CANCEL, request.0.to_le_bytes().to_vec())
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(FetchError::TransportFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }
}

struct ChildWsBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> WsBridge for ChildWsBridge<'_, R, W> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<WsUrl, WsError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_RESOLVE_URL, raw.as_bytes().to_vec())
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                let text = std::str::from_utf8(&data[1..]).map_err(|_| WsError::TransportFailed)?;
                WsUrl::parse(text)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidUrl),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn open_ws(&mut self, _session: SessionId, url: WsUrl) -> Result<WsChannelId, WsError> {
        let url_str = format_ws_url(&url);
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_OPEN, url_str.into_bytes())
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let id = u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| WsError::TransportFailed)?,
                );
                Ok(WsChannelId(id))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidUrl),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn send_ws(
        &mut self,
        _session: SessionId,
        channel: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError> {
        let mut payload = Vec::with_capacity(9 + msg.payload.len());
        payload.extend_from_slice(&channel.0.to_le_bytes());
        payload.push(msg.kind.as_u8());
        payload.extend_from_slice(&msg.payload);
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_SEND, payload)
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidMessage),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn recv_ws(
        &mut self,
        _session: SessionId,
        channel: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError> {
        let cap = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&channel.0.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_RECV, payload)
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(WsPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(WsPoll::Closed),
            AbiBridgeOutcome::Ok(data) if data.len() >= 2 && data[0] == 1 => {
                let kind = WsMessageKind::from_u8(data[1])?;
                let bytes = data[2..].to_vec();
                Ok(WsPoll::Message(WsMessage {
                    kind,
                    payload: bytes,
                }))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidMessage),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn close_ws(&mut self, _session: SessionId, channel: WsChannelId) -> Result<bool, WsError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_CLOSE, channel.0.to_le_bytes().to_vec())
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(WsError::TransportFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidMessage),
            _ => Err(WsError::TransportFailed),
        }
    }
}

struct ChildFsBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> FsBridge for ChildFsBridge<'_, R, W> {
    fn pick_file(
        &mut self,
        session: SessionId,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        match self.start_pick_file(session, rights)? {
            FilePickPoll::Ready(h) => Ok(h),
            FilePickPoll::Pending => Err(FileError::Pending),
            FilePickPoll::Cancelled => Err(FileError::NotFound),
        }
    }

    fn start_pick_file(
        &mut self,
        _session: SessionId,
        rights: FileRights,
    ) -> Result<FilePickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_PICK_START, vec![rights.as_u32() as u8])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(FilePickPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(FilePickPoll::Cancelled),
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(FilePickPoll::Ready(FileHandle { id, generation }))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn poll_pick_file(&mut self, _session: SessionId) -> Result<FilePickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_PICK_POLL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(FilePickPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(FilePickPoll::Cancelled),
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(FilePickPoll::Ready(FileHandle { id, generation }))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn cancel_pick_file(&mut self, _session: SessionId) -> Result<bool, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_PICK_CANCEL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(FileError::IoError),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn read_file(&self, session: SessionId, handle: FileHandle) -> Result<Vec<u8>, FileError> {
        self.read_file_range(session, handle, 0, 1024 * 1024)
    }

    fn read_file_range(
        &self,
        _session: SessionId,
        handle: FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, FileError> {
        let cap = u32::try_from(len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(28);
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        payload.extend_from_slice(&offset.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_READ_RANGE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                Ok(data[1..].to_vec())
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn write_file(
        &mut self,
        _session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16 + data.len());
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_WRITE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn export_file(
        &mut self,
        _session: SessionId,
        handle: FileHandle,
        data: &[u8],
    ) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16 + data.len());
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_EXPORT, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn revoke_file(&mut self, _session: SessionId, handle: FileHandle) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&handle.id.to_le_bytes());
        payload.extend_from_slice(&handle.generation.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_REVOKE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn start_pick_dir(
        &mut self,
        _session: SessionId,
        rights: FileRights,
    ) -> Result<wasos_protocol::DirPickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_PICK_START, vec![rights.as_u32() as u8])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => {
                Ok(wasos_protocol::DirPickPoll::Pending)
            }
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => {
                Ok(wasos_protocol::DirPickPoll::Cancelled)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(wasos_protocol::DirPickPoll::Ready(
                    wasos_protocol::DirHandle { id, generation },
                ))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn poll_pick_dir(
        &mut self,
        _session: SessionId,
    ) -> Result<wasos_protocol::DirPickPoll, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_PICK_POLL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => {
                Ok(wasos_protocol::DirPickPoll::Pending)
            }
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => {
                Ok(wasos_protocol::DirPickPoll::Cancelled)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(wasos_protocol::DirPickPoll::Ready(
                    wasos_protocol::DirHandle { id, generation },
                ))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn cancel_pick_dir(&mut self, _session: SessionId) -> Result<bool, FileError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_PICK_CANCEL, vec![])
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(FileError::IoError),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }

    fn list_dir(
        &self,
        _session: SessionId,
        dir: wasos_protocol::DirHandle,
        subpath: &str,
    ) -> Result<Vec<wasos_protocol::DirEntry>, FileError> {
        let mut payload = Vec::with_capacity(16 + subpath.len());
        payload.extend_from_slice(&dir.id.to_le_bytes());
        payload.extend_from_slice(&dir.generation.to_le_bytes());
        payload.extend_from_slice(subpath.as_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_LIST, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                wasos_protocol::decode_dir_entries(&data[1..])
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn open_dir_file(
        &mut self,
        _session: SessionId,
        dir: wasos_protocol::DirHandle,
        rel_path: &str,
        rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        let mut payload = Vec::with_capacity(17 + rel_path.len());
        payload.extend_from_slice(&dir.id.to_le_bytes());
        payload.extend_from_slice(&dir.generation.to_le_bytes());
        payload.push(rights.as_u32() as u8);
        payload.extend_from_slice(rel_path.as_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_OPEN_FILE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 17 && data[0] == 1 => {
                let id = u64::from_le_bytes(data[1..9].try_into().map_err(|_| FileError::IoError)?);
                let generation =
                    u64::from_le_bytes(data[9..17].try_into().map_err(|_| FileError::IoError)?);
                Ok(FileHandle { id, generation })
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_file_error(data[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(FileError::InvalidLimits),
            _ => Err(FileError::IoError),
        }
    }

    fn revoke_dir(
        &mut self,
        _session: SessionId,
        dir: wasos_protocol::DirHandle,
    ) -> Result<(), FileError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&dir.id.to_le_bytes());
        payload.extend_from_slice(&dir.generation.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FS_DIR_REVOKE, payload)
            .map_err(|_| FileError::IoError)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_file_error(d[1]).unwrap_or(FileError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(FileError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FileError::PermissionDenied),
            _ => Err(FileError::IoError),
        }
    }
}

struct ChildClipboardBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> ClipboardBridge for ChildClipboardBridge<'_, R, W> {
    fn read_text(&self, _session: SessionId) -> Result<String, InputError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_CLIPBOARD_READ, vec![])
            .map_err(|_| InputError::Unavailable)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                String::from_utf8(data[1..].to_vec()).map_err(|_| InputError::InvalidEvent)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_input_error(data[1]).unwrap_or(InputError::Unavailable))
            }
            AbiBridgeOutcome::Unavailable => Err(InputError::Unavailable),
            AbiBridgeOutcome::Denied => Err(InputError::NotFocused),
            AbiBridgeOutcome::InvalidInput => Err(InputError::InvalidEvent),
            _ => Err(InputError::Unavailable),
        }
    }

    fn write_text(&mut self, _session: SessionId, text: &str) -> Result<(), InputError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_CLIPBOARD_WRITE, text.as_bytes().to_vec())
            .map_err(|_| InputError::Unavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_input_error(data[1]).unwrap_or(InputError::Unavailable))
            }
            AbiBridgeOutcome::Unavailable => Err(InputError::Unavailable),
            AbiBridgeOutcome::Denied => Err(InputError::NotFocused),
            AbiBridgeOutcome::InvalidInput => Err(InputError::InvalidEvent),
            _ => Err(InputError::Unavailable),
        }
    }
}

struct ChildLocalServerBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> wasos_protocol::LocalServerBridge for ChildLocalServerBridge<'_, R, W> {
    fn listen(
        &mut self,
        _session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<wasos_protocol::LocalListenerId, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let hbytes = host.as_bytes();
        let hlen = u16::try_from(hbytes.len()).map_err(|_| LocalServerError::ForbiddenBindHost)?;
        let mut payload = Vec::with_capacity(4 + hbytes.len());
        payload.extend_from_slice(&port.to_le_bytes());
        payload.extend_from_slice(&hlen.to_le_bytes());
        payload.extend_from_slice(hbytes);
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_LISTEN, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                Ok(wasos_protocol::LocalListenerId(u64::from_le_bytes([
                    data[1], data[2], data[3], data[4], data[5], data[6], data[7], data[8],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            AbiBridgeOutcome::InvalidInput => Err(LocalServerError::ForbiddenBindHost),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn accept(
        &mut self,
        _session: SessionId,
        listener: wasos_protocol::LocalListenerId,
    ) -> Result<wasos_protocol::LocalServerAcceptPoll, wasos_protocol::LocalServerError> {
        use wasos_protocol::{LocalConnId, LocalServerAcceptPoll, LocalServerError};
        let payload = listener.0.to_le_bytes().to_vec();
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_ACCEPT, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(LocalServerAcceptPoll::None),
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => Ok(
                LocalServerAcceptPoll::Accepted(LocalConnId(u64::from_le_bytes([
                    data[1], data[2], data[3], data[4], data[5], data[6], data[7], data[8],
                ]))),
            ),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn recv(
        &mut self,
        _session: SessionId,
        conn: wasos_protocol::LocalConnId,
        max_len: usize,
    ) -> Result<wasos_protocol::LocalServerRecvPoll, wasos_protocol::LocalServerError> {
        use wasos_protocol::{LocalServerError, LocalServerRecvPoll};
        let max_u32 = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&conn.0.to_le_bytes());
        payload.extend_from_slice(&max_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_RECV, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(LocalServerRecvPoll::Empty),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(LocalServerRecvPoll::Closed),
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                Ok(LocalServerRecvPoll::Data(data[1..].to_vec()))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn send(
        &mut self,
        _session: SessionId,
        conn: wasos_protocol::LocalConnId,
        data: &[u8],
    ) -> Result<usize, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let len_u32 = u32::try_from(data.len()).map_err(|_| LocalServerError::ChunkTooLarge)?;
        let mut payload = Vec::with_capacity(12 + data.len());
        payload.extend_from_slice(&conn.0.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_SEND, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(resp) if resp.len() == 5 && resp[0] == 1 => {
                Ok(u32::from_le_bytes([resp[1], resp[2], resp[3], resp[4]]) as usize)
            }
            AbiBridgeOutcome::Ok(resp) if resp.len() == 2 && resp[0] == 2 => {
                Err(decode_local_server_error(resp[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn close_conn(
        &mut self,
        _session: SessionId,
        conn: wasos_protocol::LocalConnId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let payload = conn.0.to_le_bytes().to_vec();
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_CLOSE_CONN, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(LocalServerError::IoFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn close_listener(
        &mut self,
        _session: SessionId,
        listener: wasos_protocol::LocalListenerId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let payload = listener.0.to_le_bytes().to_vec();
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_CLOSE_LISTENER, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(LocalServerError::IoFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            _ => Err(LocalServerError::IoFailed),
        }
    }
}

struct ChildStorageBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> StorageAbiBridge for ChildStorageBridge<'_, R, W> {
    fn get(&self, _session: SessionId, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_STORAGE_GET, key.as_bytes().to_vec())
            .map_err(|_| StorageError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(None),
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                Ok(Some(data[1..].to_vec()))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_storage_error(data[1]).unwrap_or(StorageError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(StorageError::Unavailable),
            AbiBridgeOutcome::Denied => Err(StorageError::InvalidOrigin),
            AbiBridgeOutcome::InvalidInput => Err(StorageError::InvalidKey),
            _ => Err(StorageError::IoError),
        }
    }

    fn set(&mut self, _session: SessionId, key: &str, value: &[u8]) -> Result<(), StorageError> {
        let kbytes = key.as_bytes();
        let klen = u32::try_from(kbytes.len()).map_err(|_| StorageError::InvalidKey)?;
        let mut payload = Vec::with_capacity(4 + kbytes.len() + value.len());
        payload.extend_from_slice(&klen.to_le_bytes());
        payload.extend_from_slice(kbytes);
        payload.extend_from_slice(value);
        match self
            .0
            .rpc_call(OP_BRIDGE_STORAGE_SET, payload)
            .map_err(|_| StorageError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_storage_error(data[1]).unwrap_or(StorageError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(StorageError::Unavailable),
            AbiBridgeOutcome::Denied => Err(StorageError::InvalidOrigin),
            AbiBridgeOutcome::InvalidInput => Err(StorageError::InvalidKey),
            _ => Err(StorageError::IoError),
        }
    }

    fn delete(&mut self, _session: SessionId, key: &str) -> Result<bool, StorageError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_STORAGE_DELETE, key.as_bytes().to_vec())
            .map_err(|_| StorageError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(StorageError::IoError),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_storage_error(data[1]).unwrap_or(StorageError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(StorageError::Unavailable),
            AbiBridgeOutcome::Denied => Err(StorageError::InvalidOrigin),
            AbiBridgeOutcome::InvalidInput => Err(StorageError::InvalidKey),
            _ => Err(StorageError::IoError),
        }
    }
}

struct ChildGpuBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>, wasos_protocol::GpuProfile);

impl<R: Read, W: Write> GpuBridge for ChildGpuBridge<'_, R, W> {
    fn profile(&self, _: SessionId) -> wasos_protocol::GpuProfile {
        self.1
    }
    fn create_buffer(
        &mut self,
        _session: SessionId,
        usage: GpuBufferUsage,
        size: usize,
    ) -> Result<GpuHandle, GpuError> {
        let size_u32 = u32::try_from(size).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(5);
        payload.push(usage as u8);
        payload.extend_from_slice(&size_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_BUFFER, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn write_buffer(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), GpuError> {
        let offset_u32 = u32::try_from(offset).map_err(|_| GpuError::InvalidArgument)?;
        let mut payload = Vec::with_capacity(8 + data.len());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&offset_u32.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_WRITE_BUFFER, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn read_buffer(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        let offset_u32 = u32::try_from(offset).map_err(|_| GpuError::InvalidArgument)?;
        let len_u32 = u32::try_from(len).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&offset_u32.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_READ_BUFFER, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.len() == 1 + len && d[0] == 1 => Ok(d[1..].to_vec()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn upload_from_file(
        &mut self,
        _session: SessionId,
        file: wasos_protocol::FileHandle,
        file_offset: u64,
        gpu_buffer: GpuHandle,
        gpu_offset: usize,
        len: usize,
    ) -> Result<(), wasos_protocol::GpuFileUploadError> {
        use wasos_protocol::GpuFileUploadError;
        let gpu_offset_u32 = u32::try_from(gpu_offset)
            .map_err(|_| GpuFileUploadError::Gpu(GpuError::InvalidArgument))?;
        let len_u32 =
            u32::try_from(len).map_err(|_| GpuFileUploadError::Gpu(GpuError::QuotaExceeded))?;
        let mut payload = Vec::with_capacity(36);
        payload.extend_from_slice(&file.id.to_le_bytes());
        payload.extend_from_slice(&file.generation.to_le_bytes());
        payload.extend_from_slice(&file_offset.to_le_bytes());
        payload.extend_from_slice(&gpu_buffer.0.to_le_bytes());
        payload.extend_from_slice(&gpu_offset_u32.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_UPLOAD_FROM_FILE, payload)
            .map_err(|_| GpuFileUploadError::Gpu(GpuError::DeviceUnavailable))?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => Err(GpuFileUploadError::Gpu(
                decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed),
            )),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 3 => Err(GpuFileUploadError::File(
                decode_file_error(d[1]).unwrap_or(wasos_protocol::FileError::IoError),
            )),
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [4] => Err(GpuFileUploadError::ShortRead),
            AbiBridgeOutcome::Unavailable => Err(GpuFileUploadError::Gpu(GpuError::Unavailable)),
            AbiBridgeOutcome::Denied => Err(GpuFileUploadError::Gpu(GpuError::PermissionDenied)),
            AbiBridgeOutcome::InvalidInput => {
                Err(GpuFileUploadError::Gpu(GpuError::InvalidArgument))
            }
            _ => Err(GpuFileUploadError::Gpu(GpuError::RenderFailed)),
        }
    }

    fn create_texture(
        &mut self,
        _session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_TEXTURE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn write_texture(
        &mut self,
        _session: SessionId,
        handle: GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        let mut payload = Vec::with_capacity(8 + data.len());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&bytes_per_row.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_WRITE_TEXTURE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_texture_pipeline(
        &mut self,
        _session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        let flags = u8::from(desc.depth_test)
            | (u8::from(desc.cull_back) << 1)
            | (u8::from(desc.alpha_blend) << 2)
            | (u8::from(desc.line_list) << 3);
        let mut payload = Vec::with_capacity(10 + planes.len() * 4);
        payload.extend_from_slice(&desc.shader.0.to_le_bytes());
        payload.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
        payload.push(flags);
        payload.push(planes.len() as u8);
        for p in planes {
            payload.extend_from_slice(&p.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_render_target(
        &mut self,
        _session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_RENDER_TARGET, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_bind_group(
        &mut self,
        _session: SessionId,
        entries: &[GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError> {
        let mut payload = Vec::with_capacity(1 + entries.len() * 12);
        payload.push(entries.len() as u8);
        for e in entries {
            payload.extend_from_slice(&e.binding.to_le_bytes());
            payload.extend_from_slice(&(e.kind as u32).to_le_bytes());
            payload.extend_from_slice(&e.handle.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_BIND_GROUP, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_bind_group_pipeline(
        &mut self,
        _session: SessionId,
        desc: GpuPipelineDesc,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        let flags = u8::from(desc.depth_test)
            | (u8::from(desc.cull_back) << 1)
            | (u8::from(desc.alpha_blend) << 2)
            | (u8::from(desc.line_list) << 3);
        let mut payload = Vec::with_capacity(10 + bind_groups.len() * 4);
        payload.extend_from_slice(&desc.shader.0.to_le_bytes());
        payload.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
        payload.push(flags);
        payload.push(bind_groups.len() as u8);
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_compute_pipeline(
        &mut self,
        _session: SessionId,
        shader: GpuHandle,
        entry_point: &str,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        let entry_bytes = entry_point.as_bytes();
        let mut payload = Vec::with_capacity(6 + entry_bytes.len() + bind_groups.len() * 4);
        payload.extend_from_slice(&shader.0.to_le_bytes());
        payload.push(entry_bytes.len() as u8);
        payload.extend_from_slice(entry_bytes);
        payload.push(bind_groups.len() as u8);
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_shader(&mut self, _session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_SHADER, wgsl.as_bytes().to_vec())
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::ShaderInvalid))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::ShaderInvalid),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn create_pipeline(
        &mut self,
        _session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError> {
        let flags = u8::from(desc.depth_test)
            | (u8::from(desc.cull_back) << 1)
            | (u8::from(desc.alpha_blend) << 2)
            | (u8::from(desc.line_list) << 3);
        let mut payload = Vec::with_capacity(9);
        payload.extend_from_slice(&desc.shader.0.to_le_bytes());
        payload.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
        payload.push(flags);
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_CREATE_PIPELINE, payload)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(GpuHandle(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_gpu_error(data[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidArgument),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn submit_commands(&mut self, _session: SessionId, cmd_bytes: &[u8]) -> Result<(), GpuError> {
        match self
            .0
            .rpc_slice(OP_BRIDGE_GPU_SUBMIT, cmd_bytes)
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::MalformedCommandStream),
            _ => Err(GpuError::RenderFailed),
        }
    }

    fn destroy_handle(&mut self, _session: SessionId, handle: GpuHandle) -> Result<(), GpuError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_GPU_DESTROY, handle.0.to_le_bytes().to_vec())
            .map_err(|_| GpuError::DeviceUnavailable)?
        {
            AbiBridgeOutcome::Ok(d) if d.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(d) if d.len() == 2 && d[0] == 2 => {
                Err(decode_gpu_error(d[1]).unwrap_or(GpuError::RenderFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(GpuError::Unavailable),
            AbiBridgeOutcome::Denied => Err(GpuError::PermissionDenied),
            AbiBridgeOutcome::InvalidInput => Err(GpuError::InvalidHandle),
            _ => Err(GpuError::RenderFailed),
        }
    }
}

struct ChildMediaBridge<'a, R: Read, W: Write>(&'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> MediaAbiBridge for ChildMediaBridge<'_, R, W> {
    fn open(&mut self, _session: SessionId, source_handle: u64) -> Result<u64, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_OPEN, source_handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => Ok(
                u64::from_le_bytes(data[1..9].try_into().map_err(|_| MediaError::Crashed)?),
            ),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn open_file(&mut self, _session: SessionId, file: FileHandle) -> Result<u64, MediaError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&file.id.to_le_bytes());
        payload.extend_from_slice(&file.generation.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_OPEN_FILE, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => Ok(
                u64::from_le_bytes(data[1..9].try_into().map_err(|_| MediaError::Crashed)?),
            ),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn info(&self, _session: SessionId, handle: u64) -> Result<MediaAbiInfo, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_INFO, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + MEDIA_ABI_INFO_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; MEDIA_ABI_INFO_BYTES] =
                    data[1..].try_into().map_err(|_| MediaError::Crashed)?;
                MediaAbiInfo::decode(raw)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn video_planes(
        &mut self,
        _session: SessionId,
        handle: u64,
    ) -> Result<Option<MediaAbiVideoPlanes>, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_VIDEO_PLANES, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(None),
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + MEDIA_ABI_VIDEO_PLANES_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; MEDIA_ABI_VIDEO_PLANES_BYTES] =
                    data[1..].try_into().map_err(|_| MediaError::Crashed)?;
                MediaAbiVideoPlanes::decode(raw).map(Some)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn set_paused(
        &mut self,
        _session: SessionId,
        handle: u64,
        paused: bool,
    ) -> Result<(), MediaError> {
        let mut payload = Vec::with_capacity(9);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.push(u8::from(paused));
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_SET_PAUSED, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn set_volume(
        &mut self,
        _session: SessionId,
        handle: u64,
        volume_pct: u8,
    ) -> Result<(), MediaError> {
        let mut payload = Vec::with_capacity(9);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.push(volume_pct);
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_SET_VOLUME, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn seek(
        &mut self,
        _session: SessionId,
        handle: u64,
        position_ms: u64,
    ) -> Result<MediaGeneration, MediaError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.extend_from_slice(&position_ms.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_SEEK, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let gen_u64 =
                    u64::from_le_bytes(data[1..9].try_into().map_err(|_| MediaError::Crashed)?);
                Ok(MediaGeneration(gen_u64))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn poll_frame(
        &mut self,
        _session: SessionId,
        handle: u64,
    ) -> Result<MediaAbiFrameMeta, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_POLL_FRAME, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + MEDIA_ABI_FRAME_META_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; MEDIA_ABI_FRAME_META_BYTES] =
                    data[1..].try_into().map_err(|_| MediaError::Crashed)?;
                MediaAbiFrameMeta::decode(raw)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn release_frame(
        &mut self,
        _session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.extend_from_slice(&lease_id.0.to_le_bytes());
        payload.extend_from_slice(&generation.0.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_RELEASE_FRAME, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn close(&mut self, _session: SessionId, handle: u64) -> Result<(), MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_CLOSE, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }
}

#[cfg(test)]
pub(crate) fn serve_abi_stdio(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let ticker = EpochTicker::new()?;
    serve_abi_stdio_with_shm(input, output, None, &ticker)
}

#[cfg(test)]
fn serve_abi_stdio_with_shm(
    input: &mut impl Read,
    output: &mut impl Write,
    shm_slots: Option<&mut ChildSharedSlots>,
    ticker: &EpochTicker,
) -> io::Result<()> {
    let pool = GuestThreadPool::new(0)?;
    serve_abi_stdio_with_shm_and_threads(input, output, shm_slots, None, ticker, pool)
}

fn serve_abi_stdio_with_shm_and_threads(
    input: &mut impl Read,
    output: &mut impl Write,
    mut shm_slots: Option<&mut ChildSharedSlots>,
    mut inherited_aot: Option<MappedAotArtifact>,
    ticker: &EpochTicker,
    thread_pool: Arc<GuestThreadPool>,
) -> io::Result<()> {
    let mut instance: Option<AbiInstance> = None;
    let mut next_bridge_corr: u64 = (1u64 << 63) | 1;

    while let Some(frame) = read_frame(input)? {
        if frame.header.kind != AbiRpcKind::HostCommand {
            return Err(invalid_data("tipo de trama IPC ABI inesperado en hijo"));
        }
        let corr = frame.header.correlation_id;
        let op = frame.header.op;
        let payload = frame.payload;
        match op {
            OP_SPAWN => {
                if instance.is_some() {
                    write_frame(
                        output,
                        AbiRpcKind::HostReply,
                        OP_REP_ERR,
                        corr,
                        vec![encode_error(AbiError::InstanceLimitExceeded)],
                    )?;
                    continue;
                }
                let (owner, width, height, limits, profile, wasm, precompiled, capture_aot) =
                    decode_spawn(&payload)?;
                if limits.max_guest_threads > thread_pool.capacity() {
                    write_frame(
                        output,
                        AbiRpcKind::HostReply,
                        OP_REP_ERR,
                        corr,
                        vec![encode_error(AbiError::InvalidLimits)],
                    )?;
                    continue;
                }
                let inherited_bytes = inherited_aot.take();
                let spawn_res = {
                    let bus = ChildIpcBus::new(input, output, &mut next_bridge_corr);
                    let mut child_gpu = ChildGpuBridge(&bus, profile);
                    let mut child_resources = ChildResourceBridge(&bus);
                    let mut child_audio = ChildAudioBridge(&bus);
                    let mut child_fetch = ChildFetchBridge(&bus);
                    let mut child_ws = ChildWsBridge(&bus);
                    let mut child_fs = ChildFsBridge(&bus);
                    let mut child_clipboard = ChildClipboardBridge(&bus);
                    let mut child_media = ChildMediaBridge(&bus);
                    let mut child_storage = ChildStorageBridge(&bus);
                    let effective_precompiled = precompiled
                        .as_deref()
                        .or_else(|| inherited_bytes.as_ref().map(MappedAotArtifact::as_bytes));
                    ValidatedAbiModule::parse_with_limits(&wasm, &limits).and_then(|validated| {
                        let engine = AbiInstance::build_engine(&limits)?;
                        let (module, captured_aot, aot_used) =
                            AbiInstance::compile_or_deserialize_module(
                                &engine,
                                &validated,
                                effective_precompiled,
                                capture_aot,
                            )?;
                        let inst = AbiInstance::instantiate_module_with_threads(
                            owner,
                            &engine,
                            &module,
                            validated.on_demand,
                            limits,
                            width,
                            height,
                            Some(&mut child_gpu),
                            Some(&mut child_resources),
                            Some(&mut child_audio),
                            Some(&mut child_fetch),
                            Some(&mut child_ws),
                            Some(&mut child_fs),
                            Some(&mut child_clipboard),
                            Some(&mut child_media),
                            Some(&mut child_storage),
                            ticker,
                            Some(Arc::clone(&thread_pool)),
                        )?;
                        Ok((inst, captured_aot, aot_used))
                    })
                };
                match spawn_res {
                    Ok((inst, captured_aot, aot_used)) => {
                        instance = Some(inst);
                        let reply = encode_spawn_ok(aot_used, captured_aot.as_deref())?;
                        write_frame(output, AbiRpcKind::HostReply, OP_REP_SPAWN_OK, corr, reply)?;
                    }
                    Err(err) => {
                        let stuck = err == AbiError::Timeout && thread_pool.has_stuck();
                        write_frame(
                            output,
                            AbiRpcKind::HostReply,
                            OP_REP_ERR,
                            corr,
                            encode_error_payload(err),
                        )?;
                        if stuck {
                            let _ = output.flush();
                            return Ok(());
                        }
                    }
                }
            }
            OP_STEP => {
                let (dt_ms, now_ms, events, gamepads, shm_meta) = decode_step_with_shm(&payload)?;
                let Some(inst) = instance.as_mut() else {
                    write_frame(
                        output,
                        AbiRpcKind::HostReply,
                        OP_REP_ERR,
                        corr,
                        vec![encode_error(AbiError::InstanceNotFound)],
                    )?;
                    continue;
                };
                inst.set_gamepad_states(gamepads);
                let step_res = {
                    let bus = ChildIpcBus::new(input, output, &mut next_bridge_corr);
                    let mut child_gpu = ChildGpuBridge(&bus, Default::default());
                    let mut child_resources = ChildResourceBridge(&bus);
                    let mut child_audio = ChildAudioBridge(&bus);
                    let mut child_fetch = ChildFetchBridge(&bus);
                    let mut child_ws = ChildWsBridge(&bus);
                    let mut child_fs = ChildFsBridge(&bus);
                    let mut child_clipboard = ChildClipboardBridge(&bus);
                    let mut child_media = ChildMediaBridge(&bus);
                    let mut child_storage = ChildStorageBridge(&bus);
                    let mut child_local_server = ChildLocalServerBridge(&bus);
                    inst.step_frame_with_local_server_and_ticker(
                        dt_ms,
                        now_ms,
                        events,
                        Some(&mut child_gpu),
                        Some(&mut child_resources),
                        Some(&mut child_audio),
                        Some(&mut child_fetch),
                        Some(&mut child_ws),
                        Some(&mut child_fs),
                        Some(&mut child_clipboard),
                        Some(&mut child_media),
                        Some(&mut child_storage),
                        Some(&mut child_local_server),
                        Some(ticker),
                    )
                };
                match step_res {
                    Ok(report) => {
                        let encoded = match (shm_slots.as_deref_mut(), shm_meta) {
                            (Some(slots), Some(meta)) => {
                                encode_frame_report_with_shm(&report, Some((slots, meta)))?
                            }
                            _ => encode_frame_report(&report)?,
                        };
                        write_frame(
                            output,
                            AbiRpcKind::HostReply,
                            OP_REP_FRAME_OK,
                            corr,
                            encoded,
                        )?;
                    }
                    Err(err) => {
                        let stuck = inst.has_stuck_thread() || thread_pool.has_stuck();
                        write_frame(
                            output,
                            AbiRpcKind::HostReply,
                            OP_REP_ERR,
                            corr,
                            encode_error_payload(err),
                        )?;
                        if stuck {
                            let _ = output.flush();
                            return Ok(());
                        }
                    }
                }
            }
            OP_PRECOMPILE_AOT => {
                let (_owner, _width, _height, limits, _profile, wasm, _precompiled, _capture_aot) =
                    decode_spawn(&payload)?;
                let compile_res =
                    ValidatedAbiModule::parse_with_limits(&wasm, &limits).and_then(|validated| {
                        let engine = AbiInstance::build_engine(&limits)?;
                        let (_module, captured_aot, _aot_used) =
                            AbiInstance::compile_or_deserialize_module(
                                &engine, &validated, None, true,
                            )?;
                        Ok(captured_aot.unwrap_or_default())
                    });
                match compile_res {
                    Ok(cwasm) => {
                        write_frame(
                            output,
                            AbiRpcKind::HostReply,
                            OP_REP_PRECOMPILE_OK,
                            corr,
                            cwasm,
                        )?;
                    }
                    Err(err) => {
                        write_frame(
                            output,
                            AbiRpcKind::HostReply,
                            OP_REP_ERR,
                            corr,
                            vec![encode_error(err)],
                        )?;
                    }
                }
                return Ok(());
            }
            OP_DESTROY => {
                drop(instance);
                write_frame(
                    output,
                    AbiRpcKind::HostReply,
                    OP_REP_DESTROY_OK,
                    corr,
                    vec![],
                )?;
                return Ok(());
            }
            _ => return Err(invalid_data("comando IPC ABI desconocido")),
        }
    }
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
struct ChildProcess {
    child: Option<NamespacedChild>,
    pid: u32,
    stdin: Option<ChildPipeIn>,
    stdout: Option<ChildPipeOut>,
    shm: Option<ParentSharedSlots>,
    shm_gen: u32,
    shm_next_slot: u8,
    shm_next_seq: u64,
    next_corr: u64,
    last_bridge_corr: u64,
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
struct ChildProcess {
    child: Option<Child>,
    pid: u32,
    stdin: Option<ChildPipeIn>,
    stdout: Option<ChildPipeOut>,
    shm: Option<ParentSharedSlots>,
    shm_gen: u32,
    shm_next_slot: u8,
    shm_next_seq: u64,
    next_corr: u64,
    last_bridge_corr: u64,
}

impl ChildProcess {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn spawn(
        program: &PathBuf,
        args: &[OsString],
        transport_mode: FrameTransportMode,
        force_deny_ns: bool,
        aot_fd: Option<&SealedAotArtifact>,
    ) -> Result<Self, AbiError> {
        let mut launch_args = args.to_vec();
        let shm = match transport_mode {
            FrameTransportMode::SharedMemfd => {
                if !launch_args.iter().any(|a| a == "--shm-slots") {
                    launch_args.push(OsString::from("--shm-slots"));
                }
                Some(
                    ParentSharedSlots::create(DEFAULT_SHM_SLOT_BYTES)
                        .map_err(|_| AbiError::Unavailable)?,
                )
            }
            FrameTransportMode::InlinePipe => None,
        };
        let mut extra_fds: Vec<(i32, i32)> = Vec::with_capacity(3);
        if let Some(s) = shm.as_ref() {
            extra_fds.extend_from_slice(&s.extra_fds());
        }
        if let Some(aot) = aot_fd {
            if !launch_args.iter().any(|a| a == "--aot-fd") {
                launch_args.push(OsString::from("--aot-fd"));
            }
            extra_fds.push((aot.raw_fd(), ABI_AOT_FD));
        }
        let mut child = spawn_isolated_process(program, &launch_args, &extra_fds, force_deny_ns)
            .map_err(|_| AbiError::Unavailable)?;
        let pid = child.id();
        let stdin = child.stdin.take().ok_or_else(|| {
            child.kill_and_wait();
            AbiError::Unavailable
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            child.kill_and_wait();
            AbiError::Unavailable
        })?;
        if set_nonblocking(&stdin).is_err() || set_nonblocking(&stdout).is_err() {
            child.kill_and_wait();
            return Err(AbiError::Unavailable);
        }
        Ok(Self {
            child: Some(child),
            pid,
            stdin: Some(stdin),
            stdout: Some(stdout),
            shm,
            shm_gen: 1,
            shm_next_slot: 0,
            shm_next_seq: 1,
            next_corr: 1,
            last_bridge_corr: 0,
        })
    }

    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    fn spawn(
        program: &PathBuf,
        args: &[OsString],
        transport_mode: FrameTransportMode,
        force_deny_ns: bool,
        _aot_fd: Option<&SealedAotArtifact>,
    ) -> Result<Self, AbiError> {
        if force_deny_ns || transport_mode == FrameTransportMode::SharedMemfd {
            return Err(AbiError::Unavailable);
        }
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| AbiError::Unavailable)?;
        let pid = child.id();
        let stdin = child.stdin.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            AbiError::Unavailable
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            AbiError::Unavailable
        })?;
        Ok(Self {
            child: Some(child),
            pid,
            stdin: Some(stdin),
            stdout: Some(stdout),
            shm: None,
            shm_gen: 1,
            shm_next_slot: 0,
            shm_next_seq: 1,
            next_corr: 1,
            last_bridge_corr: 0,
        })
    }

    fn exchange_with_dispatcher(
        &mut self,
        owner: SessionId,
        op: u16,
        payload: Vec<u8>,
        timeout: Duration,
        rpc_limits: AbiRpcTurnLimits,
        mut dispatcher: Option<&mut dyn AbiRpcDispatcher>,
    ) -> Result<(u16, Vec<u8>), AbiError> {
        let deadline = Instant::now() + timeout;
        let cmd_corr = self.next_corr;
        self.next_corr = cmd_corr.checked_add(1).ok_or(AbiError::ExecutionFailed)?;
        let frame = make_frame(AbiRpcKind::HostCommand, op, cmd_corr, payload)
            .map_err(|_| AbiError::ExecutionFailed)?;
        let stdin = self.stdin.as_mut().ok_or(AbiError::ExecutionFailed)?;
        write_frame_deadline(stdin, &frame, deadline).map_err(|_| AbiError::ExecutionFailed)?;

        let mut calls_in_turn = 0usize;
        let mut bytes_in_turn = 0usize;

        loop {
            let stdout = self.stdout.as_mut().ok_or(AbiError::ExecutionFailed)?;
            let incoming = read_limited_frame(stdout, deadline, || {
                dispatcher
                    .as_deref()
                    .map_or(0, |d| d.gpu_profile(owner).command_bytes as usize)
            })
            .map_err(|_| AbiError::ExecutionFailed)?;
            match incoming.header.kind {
                AbiRpcKind::HostReply => {
                    if incoming.header.correlation_id != cmd_corr {
                        return Err(AbiError::ExecutionFailed);
                    }
                    return Ok((incoming.header.op, incoming.payload));
                }
                AbiRpcKind::BridgeCall => {
                    let bridge_corr = incoming.header.correlation_id;
                    if bridge_corr == cmd_corr || bridge_corr <= self.last_bridge_corr {
                        return Err(AbiError::ExecutionFailed);
                    }
                    self.last_bridge_corr = bridge_corr;
                    calls_in_turn = calls_in_turn
                        .checked_add(1)
                        .ok_or(AbiError::ExecutionFailed)?;
                    if calls_in_turn > rpc_limits.max_calls_per_turn {
                        return Err(AbiError::ExecutionFailed);
                    }
                    bytes_in_turn = bytes_in_turn
                        .checked_add(incoming.header.payload_len as usize)
                        .ok_or(AbiError::ExecutionFailed)?;
                    if bytes_in_turn > rpc_limits.max_bytes_per_turn {
                        return Err(AbiError::ExecutionFailed);
                    }
                    let outcome = if incoming.payload.len() != incoming.header.payload_len as usize
                    {
                        AbiBridgeOutcome::Ok(vec![
                            2,
                            crate::abi_ipc::encode_gpu_error(GpuError::QuotaExceeded),
                        ])
                    } else {
                        match dispatcher.as_deref_mut() {
                            Some(d) => d.dispatch(owner, incoming.header.op, &incoming.payload),
                            None => AbiBridgeOutcome::Unavailable,
                        }
                    };
                    let reply_payload = outcome.encode_reply_payload();
                    bytes_in_turn = bytes_in_turn
                        .checked_add(reply_payload.len())
                        .ok_or(AbiError::ExecutionFailed)?;
                    if bytes_in_turn > rpc_limits.max_bytes_per_turn {
                        return Err(AbiError::ExecutionFailed);
                    }
                    let reply = make_frame(
                        AbiRpcKind::BridgeReply,
                        incoming.header.op,
                        bridge_corr,
                        reply_payload,
                    )
                    .map_err(|_| AbiError::ExecutionFailed)?;
                    let stdin = self.stdin.as_mut().ok_or(AbiError::ExecutionFailed)?;
                    write_frame_deadline(stdin, &reply, deadline)
                        .map_err(|_| AbiError::ExecutionFailed)?;
                }
                _ => return Err(AbiError::ExecutionFailed),
            }
        }
    }

    fn kill_and_wait(&mut self) {
        drop(self.stdin.take());
        drop(self.stdout.take());
        drop(self.shm.take());
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if let Some(mut child) = self.child.take() {
            child.kill_and_wait();
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn shutdown_graceful(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        if let (Some(mut stdin), Some(mut stdout)) = (self.stdin.take(), self.stdout.take()) {
            if let Some(next) = self.next_corr.checked_add(1) {
                let corr = self.next_corr;
                self.next_corr = next;
                if let Ok(frame) = make_frame(AbiRpcKind::HostCommand, OP_DESTROY, corr, vec![])
                    && write_frame_deadline(&mut stdin, &frame, deadline).is_ok()
                {
                    let _ = read_frame_deadline(&mut stdout, deadline);
                }
            }
            drop(stdin);
            drop(stdout);
        }
        drop(self.shm.take());
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if let Some(mut child) = self.child.take() {
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => thread::sleep(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
            child.kill_and_wait();
        }
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        if let Some(mut child) = self.child.take() {
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => thread::sleep(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

/// Compila un módulo `.wasm` a artefacto AOT (`.cwasm`) dentro de un subproceso
/// aislado `wasos-abi-child` (`seccomp-bpf` + namespaces), permitiendo cancelar
/// en cualquier instante mediante `cancel` (matando inmediatamente el PID hijo).
pub fn precompile_aot_in_child_cancellable(
    program: &std::path::Path,
    limits: AbiLimits,
    wasm: &[u8],
    timeout: Duration,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<u8>, AbiError> {
    use std::sync::atomic::Ordering;
    let effective_limits = limits.validate()?;
    let payload = encode_spawn(
        Default::default(),
        SessionId(0),
        1,
        1,
        effective_limits,
        wasm,
        None,
        true,
    )
    .map_err(|_| AbiError::InvalidModule)?;
    let args = vec![OsString::from("--abi-child")];
    let mut process = ChildProcess::spawn(
        &program.to_path_buf(),
        &args,
        FrameTransportMode::InlinePipe,
        false,
        None,
    )?;
    let deadline = Instant::now() + timeout;
    let frame =
        make_frame(AbiRpcKind::HostCommand, OP_PRECOMPILE_AOT, 1, payload).map_err(|_| {
            process.kill_and_wait();
            AbiError::InvalidModule
        })?;
    let res = (|| {
        let stdin = process.stdin.as_mut().ok_or(AbiError::ExecutionFailed)?;
        write_frame_deadline(stdin, &frame, deadline).map_err(|_| AbiError::Timeout)?;
        let stdout = process.stdout.as_mut().ok_or(AbiError::ExecutionFailed)?;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(AbiError::Timeout);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(AbiError::Timeout);
            }
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            {
                use std::os::unix::io::AsRawFd;
                let mut pfd = libc::pollfd {
                    fd: stdout.as_raw_fd(),
                    events: libc::POLLIN | libc::POLLHUP | libc::POLLERR,
                    revents: 0,
                };
                let slice_ms = (deadline - now).as_millis().min(80) as libc::c_int;
                // SAFETY: `pfd` apunta a un descriptor de tubería abierto.
                let rc = unsafe { libc::poll(&mut pfd, 1, slice_ms) };
                if rc < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(AbiError::ExecutionFailed);
                }
                if rc == 0 {
                    continue;
                }
            }
            let reply = read_frame_deadline(stdout, deadline).map_err(|_| AbiError::Timeout)?;
            return match reply.header.op {
                OP_REP_PRECOMPILE_OK => Ok(reply.payload),
                OP_REP_ERR => {
                    let code = reply.payload.first().copied().unwrap_or(15);
                    Err(decode_error(code).unwrap_or(AbiError::ExecutionFailed))
                }
                _ => Err(AbiError::ExecutionFailed),
            };
        }
    })();
    process.kill_and_wait();
    res
}

struct ManagedProcessInstance {
    on_demand: bool,
    owner: SessionId,
    limits: AbiLimits,
    surface_bytes: usize,
    process: ChildProcess,
}

fn default_transport_mode(args: &[OsString]) -> FrameTransportMode {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        if args.len() == 1 && args[0] == "--abi-child" {
            return FrameTransportMode::SharedMemfd;
        }
    }
    let _ = args;
    FrameTransportMode::InlinePipe
}

/// Gestor multi-sesión que aísla cada instancia `wasos_v0` en un proceso hijo sandboxeado.
pub struct ProcessAbiManager {
    program: PathBuf,
    args: Vec<OsString>,
    limits: AbiLimits,
    spawn_timeout: Duration,
    frame_timeout: Duration,
    rpc_limits: AbiRpcTurnLimits,
    max_aggregate_surface_bytes: usize,
    used_aggregate_surface_bytes: usize,
    transport_mode: FrameTransportMode,
    transport_stats: FrameTransportStats,
    force_deny_ns: bool,
    gamepads: [wasos_protocol::GamepadSnapshot; 4],
    next_id: u64,
    instances: BTreeMap<u64, ManagedProcessInstance>,
}

impl Provider for ProcessAbiManager {
    fn id(&self) -> u64 {
        ABI_PROCESS_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl ProcessAbiManager {
    pub fn new(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Self {
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let transport_mode = default_transport_mode(&args);
        Self {
            program: program.into(),
            args,
            limits: AbiLimits::default(),
            spawn_timeout: DEFAULT_SPAWN_TIMEOUT,
            frame_timeout: DEFAULT_FRAME_TIMEOUT,
            rpc_limits: AbiRpcTurnLimits::default(),
            max_aggregate_surface_bytes: DEFAULT_MAX_AGGREGATE_SURFACE_BYTES,
            used_aggregate_surface_bytes: 0,
            transport_mode,
            transport_stats: FrameTransportStats::default(),
            force_deny_ns: false,
            gamepads: [wasos_protocol::GamepadSnapshot::empty(); 4],
            next_id: 1,
            instances: BTreeMap::new(),
        }
    }

    pub fn with_limits(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
        limits: AbiLimits,
    ) -> Result<Self, AbiError> {
        let validated = limits.validate()?;
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let transport_mode = default_transport_mode(&args);
        Ok(Self {
            program: program.into(),
            args,
            limits: validated,
            spawn_timeout: DEFAULT_SPAWN_TIMEOUT,
            frame_timeout: DEFAULT_FRAME_TIMEOUT,
            rpc_limits: AbiRpcTurnLimits::default(),
            max_aggregate_surface_bytes: DEFAULT_MAX_AGGREGATE_SURFACE_BYTES,
            used_aggregate_surface_bytes: 0,
            transport_mode,
            transport_stats: FrameTransportStats::default(),
            force_deny_ns: false,
            gamepads: [wasos_protocol::GamepadSnapshot::empty(); 4],
            next_id: 1,
            instances: BTreeMap::new(),
        })
    }

    pub fn set_gamepad_states(&mut self, states: [wasos_protocol::GamepadSnapshot; 4]) {
        self.gamepads = states;
    }

    pub fn force_namespace_denied_for_test(mut self) -> Self {
        self.force_deny_ns = true;
        self
    }

    pub fn with_aggregate_surface_bytes(mut self, bytes: usize) -> Self {
        self.max_aggregate_surface_bytes = bytes;
        self
    }

    pub fn with_transport_mode(mut self, mode: FrameTransportMode) -> Self {
        self.transport_mode = mode;
        self
    }

    pub fn transport_stats(&self) -> FrameTransportStats {
        self.transport_stats
    }

    pub fn used_aggregate_surface_bytes(&self) -> usize {
        self.used_aggregate_surface_bytes
    }

    pub fn with_timeouts(mut self, spawn_timeout: Duration, frame_timeout: Duration) -> Self {
        self.spawn_timeout = spawn_timeout;
        self.frame_timeout = frame_timeout;
        self
    }

    pub fn with_rpc_limits(mut self, rpc_limits: AbiRpcTurnLimits) -> Self {
        self.rpc_limits = rpc_limits;
        self
    }

    pub fn limits(&self) -> AbiLimits {
        self.limits
    }

    pub fn active_instances(&self) -> usize {
        self.instances.len()
    }

    pub fn session_instances(&self, owner: SessionId) -> usize {
        self.instances
            .values()
            .filter(|entry| entry.owner == owner)
            .count()
    }

    pub fn child_pid(&self, caller: SessionId, id: AbiInstanceId) -> Option<u32> {
        let entry = self.instances.get(&id.0)?;
        (entry.owner == caller).then_some(entry.process.pid)
    }

    pub fn reclaim_instance_shared_slots(&self, caller: SessionId, id: AbiInstanceId) -> bool {
        let Some(entry) = self.instances.get(&id.0) else {
            return false;
        };
        if entry.owner != caller {
            return false;
        }
        entry
            .process
            .shm
            .as_ref()
            .is_some_and(|slots| slots.reclaim_pages().is_ok())
    }

    pub fn spawn(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_dispatcher(owner, bytes, width, height, None)
    }

    pub fn spawn_with_dispatcher(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        dispatcher: Option<&mut dyn AbiRpcDispatcher>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_limits_and_dispatcher(owner, bytes, width, height, None, dispatcher)
    }

    pub fn spawn_with_limits_and_dispatcher(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<AbiLimits>,
        dispatcher: Option<&mut dyn AbiRpcDispatcher>,
    ) -> Result<AbiInstanceId, AbiError> {
        let (id, _, _) = self.spawn_with_limits_aot_and_dispatcher(
            owner,
            bytes,
            width,
            height,
            limits_override,
            None,
            false,
            dispatcher,
        )?;
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_limits_aot_and_dispatcher(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<AbiLimits>,
        precompiled: Option<&[u8]>,
        capture_aot: bool,
        dispatcher: Option<&mut dyn AbiRpcDispatcher>,
    ) -> Result<(AbiInstanceId, Option<Vec<u8>>, bool), AbiError> {
        let effective_limits = match limits_override {
            Some(ov) => ov.validate()?,
            None => self.limits,
        };
        if self.instances.len() >= self.limits.max_instances {
            return Err(AbiError::InstanceLimitExceeded);
        }
        // El padre obtiene la marca del binario validado, nunca de la respuesta IPC.
        let on_demand = ValidatedAbiModule::parse_with_limits(bytes, &effective_limits)?.on_demand;
        let surface_bytes = effective_limits.validate_surface_bytes(width, height)?;
        let new_aggregate = self
            .used_aggregate_surface_bytes
            .checked_add(surface_bytes)
            .ok_or(AbiError::InstanceLimitExceeded)?;
        if new_aggregate > self.max_aggregate_surface_bytes {
            return Err(AbiError::InstanceLimitExceeded);
        }
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(AbiError::InstanceLimitExceeded)?;

        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let sealed_aot = match precompiled {
            Some(cwasm)
                if !cwasm.is_empty()
                    && cwasm.len() <= wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES =>
            {
                SealedAotArtifact::create_from_bytes(cwasm).ok()
            }
            _ => None,
        };
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        let sealed_aot: Option<SealedAotArtifact> = None;

        // En Linux x86_64 el artefacto `.cwasm` se entrega por `memfd` sellado (`ABI_AOT_FD`),
        // evitando copiar `100+ MiB` dentro de la trama `OP_SPAWN` de la tubería IPC (AOT02).
        let pipe_precompiled = if sealed_aot.is_some() {
            None
        } else {
            precompiled
        };
        let payload = encode_spawn(
            dispatcher
                .as_deref()
                .map(|d| d.gpu_profile(owner))
                .unwrap_or_default(),
            owner,
            width,
            height,
            effective_limits,
            bytes,
            pipe_precompiled,
            capture_aot,
        )
        .map_err(|_| AbiError::InvalidModule)?;
        let mut spawn_args = self.args.clone();
        if effective_limits.max_guest_threads > 0 {
            spawn_args.push(OsString::from(format!(
                "--threads={}",
                effective_limits.max_guest_threads
            )));
        }
        let mut process = ChildProcess::spawn(
            &self.program,
            &spawn_args,
            self.transport_mode,
            self.force_deny_ns,
            sealed_aot.as_ref(),
        )?;
        drop(sealed_aot);
        let spawn_timeout =
            if effective_limits.max_module_bytes > wasos_protocol::ABI_DEFAULT_MODULE_BYTES {
                self.spawn_timeout.max(HEAVY_SPAWN_TIMEOUT)
            } else {
                self.spawn_timeout
            };
        let (rep_tag, rep_payload) = match process.exchange_with_dispatcher(
            owner,
            OP_SPAWN,
            payload,
            spawn_timeout,
            self.rpc_limits,
            dispatcher,
        ) {
            Ok(reply) => reply,
            Err(err) => {
                process.kill_and_wait();
                return Err(err);
            }
        };
        match rep_tag {
            OP_REP_SPAWN_OK => {
                let (aot_used, captured_aot) = match decode_spawn_ok(&rep_payload) {
                    Ok(v) => v,
                    Err(_) => {
                        process.kill_and_wait();
                        return Err(AbiError::ExecutionFailed);
                    }
                };
                let id = AbiInstanceId(self.next_id);
                self.next_id = next_id;
                self.used_aggregate_surface_bytes = new_aggregate;
                self.instances.insert(
                    id.0,
                    ManagedProcessInstance {
                        owner,
                        limits: effective_limits,
                        surface_bytes,
                        process,
                        on_demand,
                    },
                );
                Ok((id, captured_aot, aot_used))
            }
            OP_REP_ERR => {
                process.kill_and_wait();
                Err(decode_error_payload(&rep_payload).unwrap_or(AbiError::ExecutionFailed))
            }
            _ => {
                process.kill_and_wait();
                Err(AbiError::ExecutionFailed)
            }
        }
    }

    pub fn step_frame(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_dispatcher(caller, id, dt_ms, now_ms, events, None)
    }

    pub fn step_frame_with_dispatcher(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        dispatcher: Option<&mut dyn AbiRpcDispatcher>,
    ) -> Result<AbiFrameReport, AbiError> {
        let entry = self
            .instances
            .get_mut(&id.0)
            .ok_or(AbiError::InstanceNotFound)?;
        if entry.owner != caller {
            return Err(AbiError::WrongOwner);
        }
        let max_events = events.len();
        let has_activation_event = AbiTurnActivation::events_have_activation(&events);
        let has_resize = events
            .iter()
            .any(|ev| ev.kind == wasos_protocol::AbiEventKind::Resize);
        let shm_meta = if entry.process.shm.is_some() {
            if has_resize {
                let next_gen = entry.process.shm_gen.wrapping_add(1);
                entry.process.shm_gen = if next_gen == 0 { 1 } else { next_gen };
            }
            Some((
                entry.process.shm_gen,
                entry.process.shm_next_slot,
                entry.process.shm_next_seq,
            ))
        } else {
            None
        };
        let payload =
            encode_step_with_gamepads_and_shm(dt_ms, now_ms, &events, self.gamepads, shm_meta)
                .map_err(|_| AbiError::InvalidEvent)?;
        let exchange_res = entry.process.exchange_with_dispatcher(
            caller,
            OP_STEP,
            payload,
            self.frame_timeout,
            self.rpc_limits,
            dispatcher,
        );
        let (rep_tag, rep_payload) = match exchange_res {
            Ok(reply) => reply,
            Err(err) => {
                if let Some(mut dead) = self.instances.remove(&id.0) {
                    self.used_aggregate_surface_bytes = self
                        .used_aggregate_surface_bytes
                        .saturating_sub(dead.surface_bytes);
                    dead.process.kill_and_wait();
                }
                return Err(err);
            }
        };
        match rep_tag {
            OP_REP_FRAME_OK => {
                let shm_arg = entry.process.shm.as_ref().map(|slots| {
                    (
                        slots,
                        entry.process.shm_next_slot,
                        entry.process.shm_next_seq,
                        entry.process.shm_gen,
                    )
                });
                match decode_frame_report_with_shm(
                    &rep_payload,
                    &entry.limits,
                    max_events,
                    entry.on_demand,
                    shm_arg,
                    &mut self.transport_stats,
                ) {
                    Ok(mut report) => {
                        if report.presented.is_some() && entry.process.shm.is_some() {
                            entry.process.shm_next_slot ^= 1;
                            entry.process.shm_next_seq =
                                entry.process.shm_next_seq.saturating_add(1);
                        }
                        if !has_activation_event {
                            report.nav_request = None;
                        }
                        Ok(report)
                    }
                    Err(_) => {
                        if let Some(mut dead) = self.instances.remove(&id.0) {
                            self.used_aggregate_surface_bytes = self
                                .used_aggregate_surface_bytes
                                .saturating_sub(dead.surface_bytes);
                            dead.process.kill_and_wait();
                        }
                        Err(AbiError::ExecutionFailed)
                    }
                }
            }
            OP_REP_ERR => decode_error_payload(&rep_payload)
                .map_err(|_| {
                    if let Some(mut dead) = self.instances.remove(&id.0) {
                        self.used_aggregate_surface_bytes = self
                            .used_aggregate_surface_bytes
                            .saturating_sub(dead.surface_bytes);
                        dead.process.kill_and_wait();
                    }
                    AbiError::ExecutionFailed
                })
                .and_then(Err),
            _ => {
                if let Some(mut dead) = self.instances.remove(&id.0) {
                    self.used_aggregate_surface_bytes = self
                        .used_aggregate_surface_bytes
                        .saturating_sub(dead.surface_bytes);
                    dead.process.kill_and_wait();
                }
                Err(AbiError::ExecutionFailed)
            }
        }
    }

    pub fn destroy(&mut self, caller: SessionId, id: AbiInstanceId) -> Result<(), AbiError> {
        let owner = self
            .instances
            .get(&id.0)
            .ok_or(AbiError::InstanceNotFound)?
            .owner;
        if owner != caller {
            return Err(AbiError::WrongOwner);
        }
        if let Some(mut entry) = self.instances.remove(&id.0) {
            self.used_aggregate_surface_bytes = self
                .used_aggregate_surface_bytes
                .saturating_sub(entry.surface_bytes);
            entry
                .process
                .shutdown_graceful(self.frame_timeout.min(Duration::from_millis(200)));
        }
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        let doomed: Vec<u64> = self
            .instances
            .iter()
            .filter_map(|(&id, entry)| (entry.owner == session).then_some(id))
            .collect();
        for id in doomed {
            if let Some(mut entry) = self.instances.remove(&id) {
                self.used_aggregate_surface_bytes = self
                    .used_aggregate_surface_bytes
                    .saturating_sub(entry.surface_bytes);
                entry.process.kill_and_wait();
            }
        }
    }

    pub fn clear_all(&mut self) {
        let instances = std::mem::take(&mut self.instances);
        self.used_aggregate_surface_bytes = 0;
        for (_, mut entry) in instances {
            entry.process.kill_and_wait();
        }
    }
}

impl Drop for ProcessAbiManager {
    fn drop(&mut self) {
        self.clear_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn abi_child_spawn_step_roundtrip() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32))
            )"#,
        )
        .unwrap();
        let limits = AbiLimits::default();
        let spawn = encode_spawn(
            Default::default(),
            SessionId(1),
            4,
            4,
            limits,
            &wasm,
            None,
            false,
        )
        .unwrap();
        let step = encode_step(16, 100, &[]).unwrap();

        let mut input = Vec::new();
        write_frame(&mut input, AbiRpcKind::HostCommand, OP_SPAWN, 1, spawn).unwrap();
        write_frame(&mut input, AbiRpcKind::HostCommand, OP_STEP, 2, step).unwrap();
        write_frame(&mut input, AbiRpcKind::HostCommand, OP_DESTROY, 3, vec![]).unwrap();

        let mut output = Vec::new();
        serve_abi_stdio(&mut input.as_slice(), &mut output).unwrap();
        let mut cursor = output.as_slice();
        let spawn_rep = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(spawn_rep.header.kind, AbiRpcKind::HostReply);
        assert_eq!(spawn_rep.header.op, OP_REP_SPAWN_OK);
        assert_eq!(spawn_rep.header.correlation_id, 1);
        assert_eq!(decode_spawn_ok(&spawn_rep.payload).unwrap(), (false, None));

        let step_rep = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(step_rep.header.kind, AbiRpcKind::HostReply);
        assert_eq!(step_rep.header.op, OP_REP_FRAME_OK);
        assert_eq!(step_rep.header.correlation_id, 2);
        let report = decode_frame_report(&step_rep.payload, &limits, 0, false).unwrap();
        assert_eq!(report.events_consumed, 0);

        let destroy_rep = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(destroy_rep.header.kind, AbiRpcKind::HostReply);
        assert_eq!(destroy_rep.header.op, OP_REP_DESTROY_OK);
        assert_eq!(destroy_rep.header.correlation_id, 3);
        assert!(destroy_rep.payload.is_empty());
    }

    #[test]
    fn abi_child_sandboxed_roundtrip() {
        if std::env::var_os("WASOS_ABI_SANDBOX_PROBE").is_some() {
            let wasm = wat::parse_str(
                r#"(module
                    (import "wasos_v0" "time_now_ms" (func $now (result i64)))
                    (memory (export "memory") 1)
                    (data (i32.const 16) "hello-seccomp")
                    (func (export "wasos_init") (param i32 i32))
                    (func (export "wasos_frame") (param i32) call $now drop)
                )"#,
            )
            .unwrap();
            let limits = AbiLimits::default();
            let spawn = encode_spawn(
                Default::default(),
                SessionId(1),
                4,
                4,
                limits,
                &wasm,
                None,
                false,
            )
            .unwrap();
            let step = encode_step(16, 100, &[]).unwrap();
            let mut input = Vec::new();
            write_frame(&mut input, AbiRpcKind::HostCommand, OP_SPAWN, 10, spawn).unwrap();
            write_frame(&mut input, AbiRpcKind::HostCommand, OP_STEP, 11, step).unwrap();
            write_frame(&mut input, AbiRpcKind::HostCommand, OP_DESTROY, 12, vec![]).unwrap();

            let ticker = apply_sandbox_with_config_and_hook(
                SandboxConfig::with_cpu(Some(ABI_CPU_LIMIT_SECS)),
                EpochTicker::new,
            )
            .unwrap();
            let mut output = Vec::new();
            serve_abi_stdio_with_shm(&mut input.as_slice(), &mut output, None, &ticker).unwrap();
            let mut cursor = output.as_slice();
            let spawn_rep = read_frame(&mut cursor).unwrap().unwrap();
            assert_eq!(spawn_rep.header.op, OP_REP_SPAWN_OK);
            assert_eq!(spawn_rep.header.correlation_id, 10);
            let step_rep = read_frame(&mut cursor).unwrap().unwrap();
            assert_eq!(step_rep.header.op, OP_REP_FRAME_OK);
            assert_eq!(step_rep.header.correlation_id, 11);
            let destroy_rep = read_frame(&mut cursor).unwrap().unwrap();
            assert_eq!(destroy_rep.header.op, OP_REP_DESTROY_OK);
            assert_eq!(destroy_rep.header.correlation_id, 12);
            std::process::exit(0);
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "abi_child::tests::abi_child_sandboxed_roundtrip"])
            .env("WASOS_ABI_SANDBOX_PROBE", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "status={}\nstderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
