use super::codec::{decode_error, encode_spawn};
use super::io::{
    ChildPipeIn, ChildPipeOut, FrameTransportMode, make_frame, read_frame_deadline,
    read_limited_frame, set_nonblocking, write_frame_deadline,
};
use crate::abi_ipc::{
    AbiBridgeOutcome, AbiRpcDispatcher, AbiRpcKind, AbiRpcTurnLimits, OP_DESTROY,
    OP_PRECOMPILE_AOT, OP_REP_ERR, OP_REP_PRECOMPILE_OK,
};
use crate::abi_shm::{ABI_AOT_FD, DEFAULT_SHM_SLOT_BYTES, ParentSharedSlots, SealedAotArtifact};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use crate::sandbox::{NamespacedChild, spawn_isolated_process};
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
use std::process::{Child, Command, Stdio};
use std::{
    ffi::OsString,
    io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use wasos_protocol::{AbiError, AbiLimits, GpuError, SessionId};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(super) struct ChildProcess {
    child: Option<NamespacedChild>,
    pub(super) pid: u32,
    stdin: Option<ChildPipeIn>,
    stdout: Option<ChildPipeOut>,
    pub(super) shm: Option<ParentSharedSlots>,
    pub(super) shm_gen: u32,
    pub(super) shm_next_slot: u8,
    pub(super) shm_next_seq: u64,
    next_corr: u64,
    last_bridge_corr: u64,
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(super) struct ChildProcess {
    child: Option<Child>,
    pub(super) pid: u32,
    stdin: Option<ChildPipeIn>,
    stdout: Option<ChildPipeOut>,
    pub(super) shm: Option<ParentSharedSlots>,
    pub(super) shm_gen: u32,
    pub(super) shm_next_slot: u8,
    pub(super) shm_next_seq: u64,
    next_corr: u64,
    last_bridge_corr: u64,
}

impl ChildProcess {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(super) fn spawn(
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
    pub(super) fn spawn(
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

    pub(super) fn exchange_with_dispatcher(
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

    pub(super) fn kill_and_wait(&mut self) {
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

    pub(super) fn shutdown_graceful(&mut self, timeout: Duration) {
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
