use crate::abi_shm::SealedAotArtifact;
use crate::{
    ValidatedAbiModule,
    abi_ipc::{
        AbiBridgeOutcome, AbiRpcDispatcher, AbiRpcTurnLimits, AbiTurnActivation,
        OP_BRIDGE_AUDIO_CLOCK, OP_BRIDGE_AUDIO_CLOSE, OP_BRIDGE_AUDIO_OPEN, OP_BRIDGE_AUDIO_WRITE,
        OP_BRIDGE_CLIPBOARD_READ, OP_BRIDGE_CLIPBOARD_WRITE, OP_BRIDGE_FETCH_CANCEL,
        OP_BRIDGE_FETCH_POLL, OP_BRIDGE_FETCH_RESOLVE_URL, OP_BRIDGE_FETCH_START,
        OP_BRIDGE_FS_DIR_LIST, OP_BRIDGE_FS_DIR_OPEN_FILE, OP_BRIDGE_FS_DIR_PICK_CANCEL,
        OP_BRIDGE_FS_DIR_PICK_POLL, OP_BRIDGE_FS_DIR_PICK_START, OP_BRIDGE_FS_DIR_REVOKE,
        OP_BRIDGE_FS_EXPORT, OP_BRIDGE_FS_PICK_CANCEL, OP_BRIDGE_FS_PICK_POLL,
        OP_BRIDGE_FS_PICK_START, OP_BRIDGE_FS_READ_RANGE, OP_BRIDGE_FS_REVOKE, OP_BRIDGE_FS_WRITE,
        OP_BRIDGE_GPU_CAPS, OP_BRIDGE_GPU_COPY_BUFFER, OP_BRIDGE_GPU_COPY_TEXTURE,
        OP_BRIDGE_GPU_CREATE_BIND_GROUP, OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE,
        OP_BRIDGE_GPU_CREATE_BUFFER, OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE,
        OP_BRIDGE_GPU_CREATE_PIPELINE, OP_BRIDGE_GPU_CREATE_RENDER_TARGET,
        OP_BRIDGE_GPU_CREATE_SHADER, OP_BRIDGE_GPU_CREATE_TEXTURE,
        OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE, OP_BRIDGE_GPU_DESTROY, OP_BRIDGE_GPU_POLL_TICKET,
        OP_BRIDGE_GPU_READ_BUFFER, OP_BRIDGE_GPU_READ_CANCEL, OP_BRIDGE_GPU_READ_POLL,
        OP_BRIDGE_GPU_READ_START, OP_BRIDGE_GPU_READ_TAKE, OP_BRIDGE_GPU_READ_TEXTURE_START,
        OP_BRIDGE_GPU_SUBMIT, OP_BRIDGE_GPU_SUBMIT_TRACKED, OP_BRIDGE_GPU_UPLOAD_FROM_FILE,
        OP_BRIDGE_GPU_WRITE_BUFFER, OP_BRIDGE_GPU_WRITE_TEXTURE,
        OP_BRIDGE_GPU_WRITE_TEXTURE_REGION, OP_BRIDGE_LOCAL_ACCEPT, OP_BRIDGE_LOCAL_CLOSE_CONN,
        OP_BRIDGE_LOCAL_CLOSE_LISTENER, OP_BRIDGE_LOCAL_LISTEN, OP_BRIDGE_LOCAL_RECV,
        OP_BRIDGE_LOCAL_SEND, OP_BRIDGE_MEDIA_CLOSE, OP_BRIDGE_MEDIA_DECODE_IMAGE,
        OP_BRIDGE_MEDIA_INFO, OP_BRIDGE_MEDIA_OPEN, OP_BRIDGE_MEDIA_OPEN_FILE,
        OP_BRIDGE_MEDIA_OPEN_URL, OP_BRIDGE_MEDIA_POLL_FRAME, OP_BRIDGE_MEDIA_RELEASE_FRAME,
        OP_BRIDGE_MEDIA_SEEK, OP_BRIDGE_MEDIA_SET_PAUSED, OP_BRIDGE_MEDIA_SET_VOLUME,
        OP_BRIDGE_MEDIA_VIDEO_PLANES, OP_BRIDGE_RESOURCE_INFO, OP_BRIDGE_RESOURCE_READ_CANCEL,
        OP_BRIDGE_RESOURCE_READ_POLL, OP_BRIDGE_RESOURCE_READ_START, OP_BRIDGE_STORAGE_DELETE,
        OP_BRIDGE_STORAGE_GET, OP_BRIDGE_STORAGE_SET, OP_BRIDGE_WS_CLOSE, OP_BRIDGE_WS_OPEN,
        OP_BRIDGE_WS_RECV, OP_BRIDGE_WS_RESOLVE_URL, OP_BRIDGE_WS_SEND, OP_REP_ERR,
        OP_REP_FRAME_OK, OP_REP_SPAWN_OK, OP_SPAWN, OP_STEP, decode_audio_error,
        decode_block_error, decode_fetch_error, decode_file_error, decode_gpu_error,
        decode_input_error, decode_local_server_error, decode_media_error, decode_storage_error,
        decode_ws_error,
    },
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{Read, Write},
    path::PathBuf,
    time::Duration,
};
use wasos_protocol::{
    ABI_RESOURCE_INFO_BYTES, AbiError, AbiEvent, AbiFrameReport, AbiInstanceId, AbiLimits,
    AbiResourceInfo, AudioBridge, AudioError, AudioFormat, AudioStreamId, BlockError, ByteRange,
    ClipboardBridge, FetchBridge, FetchError, FetchMethod, FetchPoll, FetchRequest, FetchRequestId,
    FileError, FileHandle, FilePickPoll, FileRights, FsBridge, GpuBindGroupEntry, GpuBridge,
    GpuBufferUsage, GpuError, GpuHandle, GpuPipelineDesc, GpuTextureDesc, InputError,
    MEDIA_ABI_FRAME_META_BYTES, MEDIA_ABI_INFO_BYTES, MEDIA_ABI_VIDEO_PLANES_BYTES, MediaAbiBridge,
    MediaAbiFrameMeta, MediaAbiInfo, MediaAbiVideoPlanes, MediaError, MediaFrameLeaseId,
    MediaGeneration, NetUrl, Provider, ReadPoll, ReadRequestId, ResourceBridge, ResourceId,
    SessionId, StorageAbiBridge, StorageError, WsBridge, WsChannelId, WsError, WsMessage,
    WsMessageKind, WsPoll, WsUrl,
};

mod bridges;
mod codec;
mod fs_bridge;
mod gpu_bridge;
mod host_process;
mod io;
mod media_bridge;
mod server;

use codec::{
    decode_error_payload, decode_frame_report_with_shm, decode_spawn_ok, encode_spawn,
    encode_step_with_gamepads_and_shm, format_net_url, format_ws_url,
};
use host_process::ChildProcess;
pub use host_process::precompile_aot_in_child_cancellable;
pub use io::{FrameTransportMode, FrameTransportStats};
use server::ChildIpcBus;
#[cfg(test)]
pub(crate) use server::serve_abi_stdio;
pub use server::{
    check_abi_child_protocol_version, parse_abi_child_args, run_abi_child_from_args,
    run_abi_child_shm_stdio, run_abi_child_shm_stdio_with_threads, run_abi_child_stdio,
    run_abi_child_stdio_with_threads,
};

pub const ABI_PROCESS_PROVIDER_ID: u64 = 20;
const DEFAULT_SPAWN_TIMEOUT: Duration = Duration::from_secs(5);
const HEAVY_SPAWN_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_MAX_AGGREGATE_SURFACE_BYTES: usize = 128 * 1024 * 1024;
const MAX_EVENTS_PER_STEP: usize = 4096;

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

/// Gestor multi-sesión que aísla cada instancia `wasos_v1` en un proceso hijo sandboxeado.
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
    use super::codec::{decode_frame_report, encode_step};
    use super::io::{read_frame, write_frame};
    use super::server::serve_abi_stdio_with_shm;
    use super::*;
    use crate::{
        ABI_CPU_LIMIT_SECS, EpochTicker, SandboxConfig,
        abi_ipc::{AbiRpcKind, OP_DESTROY, OP_REP_DESTROY_OK},
        apply_sandbox_with_config_and_hook,
    };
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
        let mut payload = step_rep.payload;
        let end = payload.len() - 8;
        assert!(decode_frame_report(&payload[..end], &limits, 0, false).is_err());
        let max = limits.max_memory_bytes as u64;
        payload[end..].copy_from_slice(&max.to_le_bytes());
        assert_eq!(
            decode_frame_report(&payload, &limits, 0, false)
                .unwrap()
                .memory_bytes,
            max
        );
        payload[end..].copy_from_slice(&(max + 1).to_le_bytes());
        assert!(decode_frame_report(&payload, &limits, 0, false).is_err());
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
                    (import "wasos_v1" "time_now_ms" (func $now (result i64)))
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
