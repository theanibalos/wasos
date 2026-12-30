use super::bridges::{
    ChildAudioBridge, ChildClipboardBridge, ChildFetchBridge, ChildLocalServerBridge,
    ChildResourceBridge, ChildStorageBridge, ChildWsBridge,
};
use super::codec::{
    decode_spawn, decode_step_with_shm, encode_error, encode_error_payload, encode_frame_report,
    encode_frame_report_with_shm, encode_spawn_ok, invalid_data,
};
use super::fs_bridge::ChildFsBridge;
use super::gpu_bridge::ChildGpuBridge;
use super::io::{read_frame, write_frame};
use super::media_bridge::ChildMediaBridge;
use crate::abi_shm::{
    ABI_AOT_FD, ABI_SHM_SLOT0_FD, ABI_SHM_SLOT1_FD, ChildSharedSlots, MappedAotArtifact,
};
use crate::{
    ABI_CPU_LIMIT_SECS, EpochTicker, GuestThreadPool, SandboxConfig, ValidatedAbiModule,
    abi::AbiInstance,
    abi_ipc::{
        AbiBridgeOutcome, AbiRpcClass, AbiRpcHeader, AbiRpcKind, OP_DESTROY, OP_PRECOMPILE_AOT,
        OP_REP_DESTROY_OK, OP_REP_ERR, OP_REP_FRAME_OK, OP_REP_PRECOMPILE_OK, OP_REP_SPAWN_OK,
        OP_SPAWN, OP_STEP,
    },
    apply_sandbox_with_config_and_hook,
};
use std::{
    cell::RefCell,
    ffi::OsString,
    io::{self, Read, Write},
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};
use wasos_protocol::AbiError;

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

pub(super) struct ChildIpcBus<'a, R: Read, W: Write> {
    io: RefCell<(&'a mut R, &'a mut W, &'a mut u64)>,
}

impl<'a, R: Read, W: Write> ChildIpcBus<'a, R, W> {
    fn new(input: &'a mut R, output: &'a mut W, next_corr: &'a mut u64) -> Self {
        Self {
            io: RefCell::new((input, output, next_corr)),
        }
    }

    pub(super) fn rpc_call(&self, op: u16, payload: Vec<u8>) -> Result<AbiBridgeOutcome, ()> {
        self.rpc_slice(op, &payload)
    }

    pub(super) fn rpc_slice(&self, op: u16, payload: &[u8]) -> Result<AbiBridgeOutcome, ()> {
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

#[cfg(test)]
pub(crate) fn serve_abi_stdio(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let ticker = EpochTicker::new()?;
    serve_abi_stdio_with_shm(input, output, None, &ticker)
}

#[cfg(test)]
pub(super) fn serve_abi_stdio_with_shm(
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
