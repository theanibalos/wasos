//! Ejecución GPU fuera del proceso de confianza (`GP02`–`GP03`).
//!
//! El host conserva únicamente contabilidad, límites, presupuestos y un canal binario
//! acotado (`O_NONBLOCK` + `poll` con plazo absoluto) hacia el proceso auxiliar `--gpu-child`.
//! Toda la compilación WGSL, validación Naga e inicialización `wgpu`/Vulkan ocurre
//! exclusivamente dentro del subproceso auxiliar.
//!
//! Nota de seguridad: matar el subproceso auxiliar libera los recursos del host y corta
//! el canal IPC, pero no acredita por sí solo la interrupción inmediata del trabajo ya
//! enviado al controlador o hardware GPU.

use crate::{GpuBudgetSnapshot, GpuService};
use std::collections::BTreeMap;
use std::io;
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
#[cfg(not(target_os = "linux"))]
use std::process::{ChildStdin, ChildStdout};
use std::time::{Duration, Instant};
use wasos_protocol::{
    GPU_MAX_BIND_GROUP_ENTRIES, GPU_MAX_BIND_GROUPS_PER_PIPELINE, GPU_MAX_COMPUTE_ENTRY_BYTES,
    GpuBindEntryKind, GpuBindGroupEntry, GpuBridge, GpuBufferUsage, GpuError, GpuExecutionBudget,
    GpuHandle, GpuLimits, GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout,
    Provider, SessionId,
};

pub const GPU_PROCESS_PROVIDER_ID: u64 = 22;

const IPC_VERSION: u16 = 1;
const IPC_HEADER_LEN: usize = 16;
const IPC_MAX_PAYLOAD: usize = 65 * 1024 * 1024;

const OP_INIT: u16 = 1;
const OP_CREATE_BUFFER: u16 = 2;
const OP_WRITE_BUFFER: u16 = 3;
const OP_CREATE_TEXTURE: u16 = 4;
const OP_WRITE_TEXTURE: u16 = 5;
const OP_CREATE_TEXTURE_PIPELINE: u16 = 6;
const OP_CREATE_SHADER: u16 = 7;
const OP_CREATE_PIPELINE: u16 = 8;
const OP_SUBMIT_COMMANDS: u16 = 9;
const OP_DESTROY_HANDLE: u16 = 10;
const OP_RENDER_OFFSCREEN: u16 = 11;
const OP_CLOSE_SESSION: u16 = 12;
const OP_CLEAR_ALL: u16 = 13;
const OP_SHUTDOWN: u16 = 14;
const OP_RENDER_OFFSCREEN_SHM: u16 = 15;
const OP_RENDER_DMABUF: u16 = 16;
const OP_COMPLETE_INFLIGHT: u16 = 17;
const OP_WRITE_TEXTURE_SHM: u16 = 18;
const OP_SET_SESSION_LIMITS: u16 = 19;
const OP_CLEAR_SESSION_LIMITS: u16 = 20;
const OP_CREATE_RENDER_TARGET: u16 = 21;
const OP_CREATE_BIND_GROUP: u16 = 22;
const OP_CREATE_BIND_GROUP_PIPELINE: u16 = 23;
const OP_CREATE_COMPUTE_PIPELINE: u16 = 24;
const OP_READ_BUFFER: u16 = 25;
const OP_QUERY_CAPS: u16 = 26;
const OP_POLL_TICKET: u16 = 27;
const OP_READ_START: u16 = 28;
const OP_READ_POLL: u16 = 29;
const OP_READ_TAKE: u16 = 30;
const OP_READ_CANCEL: u16 = 31;
const OP_WRITE_TEXTURE_REGION: u16 = 32;
#[cfg(target_os = "linux")]
const OP_WRITE_TEXTURE_REGION_SHM: u16 = 33;
const OP_COPY_BUFFER: u16 = 34;
const OP_COPY_TEXTURE: u16 = 35;
const OP_READ_TEXTURE_START: u16 = 36;
#[cfg(target_os = "linux")]
pub(crate) const GPU_SHM_FD: i32 = 3;
#[cfg(target_os = "linux")]
const GPU_SHM_BYTES: usize = 16 * 1024 * 1024;
#[cfg(target_os = "linux")]
pub(crate) const GPU_UPLOAD_SHM_FD: i32 = 4;
#[cfg(target_os = "linux")]
const GPU_UPLOAD_SHM_BYTES: usize = 16 * 1024 * 1024;
const GPU_SESSION_FAULT_LIMIT: u32 = 2;

const OP_REPLY_OK: u16 = 0x8000;
const OP_REPLY_ERR: u16 = 0x8001;

const ALLOWED_ENV_VARS: &[&str] = &[
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "MESA_VK_DEVICE_SELECT",
    "LIBGL_ALWAYS_SOFTWARE",
    "LP_NUM_THREADS",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandleKind {
    Buffer { size: usize, usage: GpuBufferUsage },
    Texture { size: usize, desc: GpuTextureDesc },
    Shader,
    Pipeline,
    BindGroup,
}

#[derive(Default)]
struct ProcSessionCounts {
    vram_bytes: usize,
    buffers: usize,
    textures: usize,
    shaders: usize,
    pipelines: usize,
    bind_groups: usize,
    shader_compiles: usize,
    command_submissions: usize,
    inflight_work: usize,
    async_reads: usize,
    async_read_bytes: usize,
    submission: u64,
}

#[derive(Clone, Copy)]
struct ProcPendingTicket {
    child_ticket: u64,
    child_gen: u64,
    counted_in_inflight: bool,
}

#[derive(Clone, Copy)]
struct ProcPendingRead {
    owner: SessionId,
    child_read_id: u64,
    child_gen: u64,
    /// Bytes compactos esperados en `read_buffer_take`.
    len: usize,
    /// Bytes contabilizados contra la cuota de staging (incluye padding de fila en texturas).
    staging_bytes: usize,
}

struct GpuChildProcess {
    child: Child,
    #[cfg(target_os = "linux")]
    sock: std::os::unix::net::UnixStream,
    #[cfg(not(target_os = "linux"))]
    stdin: ChildStdin,
    #[cfg(not(target_os = "linux"))]
    stdout: ChildStdout,
    #[cfg(target_os = "linux")]
    shm: Option<shm::GpuShmParent>,
    #[cfg(target_os = "linux")]
    upload_shm: Option<shm::GpuShmUploadParent>,
}

impl GpuChildProcess {
    fn spawn(
        program: &PathBuf,
        args: &[String],
        adapter_selector: Option<&crate::GpuAdapterSelector>,
    ) -> Result<Self, GpuError> {
        let mut cmd = Command::new(program);
        cmd.args(args).env_clear().stderr(Stdio::null());
        // El proceso recibe solo la preferencia binaria del anfitrión.
        if let Some(value) = std::env::var_os("WASOS_GPU_HIGH_PERF")
            && (value == "0" || value == "1")
        {
            cmd.env("WASOS_GPU_HIGH_PERF", value);
        }
        let resolved_adapter = match adapter_selector {
            Some(sel) => sel.canonical(),
            None => crate::env_adapter_selector()?.canonical(),
        };
        if let Some(canonical) = resolved_adapter {
            cmd.env(crate::GPU_ADAPTER_ENV, canonical);
        }
        for key in ALLOWED_ENV_VARS {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        #[cfg(target_os = "linux")]
        let (parent_sock, child_sock) =
            std::os::unix::net::UnixStream::pair().map_err(|_| GpuError::DeviceUnavailable)?;
        #[cfg(target_os = "linux")]
        let shm = shm::GpuShmParent::new(GPU_SHM_BYTES).ok();
        #[cfg(target_os = "linux")]
        let upload_shm = shm::GpuShmUploadParent::new(GPU_UPLOAD_SHM_BYTES).ok();
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            let sock_fd = child_sock.as_raw_fd();
            let shm_fd = shm.as_ref().map(shm::GpuShmParent::raw_fd);
            let mut upload_shm_fd = upload_shm.as_ref().map(shm::GpuShmUploadParent::raw_fd);
            cmd.stdin(Stdio::null()).stdout(Stdio::null());
            // SAFETY: `pre_exec` únicamente invoca llamadas async-signal-safe (`dup2`/`fcntl`)
            // sobre `child_sock`, `shm` y `upload_shm`, que permanecen vivos durante `spawn()`.
            unsafe {
                cmd.pre_exec(move || {
                    if sock_fd != libc::STDIN_FILENO && libc::dup2(sock_fd, libc::STDIN_FILENO) < 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    if libc::dup2(libc::STDIN_FILENO, libc::STDOUT_FILENO) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if sock_fd == libc::STDIN_FILENO {
                        let flags = libc::fcntl(libc::STDIN_FILENO, libc::F_GETFD);
                        if flags >= 0 {
                            let _ = libc::fcntl(
                                libc::STDIN_FILENO,
                                libc::F_SETFD,
                                flags & !libc::FD_CLOEXEC,
                            );
                        }
                    }
                    if upload_shm_fd == Some(GPU_SHM_FD) {
                        let moved = libc::fcntl(GPU_SHM_FD, libc::F_DUPFD_CLOEXEC, 5);
                        if moved < 0 {
                            return Err(io::Error::last_os_error());
                        }
                        upload_shm_fd = Some(moved);
                    }
                    if let Some(src_shm) = shm_fd {
                        if src_shm != GPU_SHM_FD {
                            if libc::dup2(src_shm, GPU_SHM_FD) < 0 {
                                return Err(io::Error::last_os_error());
                            }
                        } else {
                            let flags = libc::fcntl(GPU_SHM_FD, libc::F_GETFD);
                            if flags < 0 {
                                return Err(io::Error::last_os_error());
                            }
                            if libc::fcntl(GPU_SHM_FD, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0
                            {
                                return Err(io::Error::last_os_error());
                            }
                        }
                    }
                    if let Some(src_upload) = upload_shm_fd {
                        if src_upload != GPU_UPLOAD_SHM_FD {
                            if libc::dup2(src_upload, GPU_UPLOAD_SHM_FD) < 0 {
                                return Err(io::Error::last_os_error());
                            }
                        } else {
                            let flags = libc::fcntl(GPU_UPLOAD_SHM_FD, libc::F_GETFD);
                            if flags < 0 {
                                return Err(io::Error::last_os_error());
                            }
                            if libc::fcntl(
                                GPU_UPLOAD_SHM_FD,
                                libc::F_SETFD,
                                flags & !libc::FD_CLOEXEC,
                            ) < 0
                            {
                                return Err(io::Error::last_os_error());
                            }
                        }
                    }
                    Ok(())
                });
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
        }
        #[cfg(target_os = "linux")]
        let child = cmd.spawn().map_err(|_| GpuError::DeviceUnavailable)?;
        #[cfg(not(target_os = "linux"))]
        let mut child = cmd.spawn().map_err(|_| GpuError::DeviceUnavailable)?;
        #[cfg(target_os = "linux")]
        {
            drop(child_sock);
            set_nonblocking(parent_sock.as_raw_fd()).map_err(|_| GpuError::DeviceUnavailable)?;
            Ok(Self {
                child,
                sock: parent_sock,
                shm,
                upload_shm,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let stdin = child.stdin.take().ok_or(GpuError::DeviceUnavailable)?;
            let stdout = child.stdout.take().ok_or(GpuError::DeviceUnavailable)?;
            set_nonblocking(stdin.as_raw_fd()).map_err(|_| GpuError::DeviceUnavailable)?;
            set_nonblocking(stdout.as_raw_fd()).map_err(|_| GpuError::DeviceUnavailable)?;
            Ok(Self {
                child,
                stdin,
                stdout,
            })
        }
    }

    fn write_fd(&self) -> RawFd {
        #[cfg(target_os = "linux")]
        {
            self.sock.as_raw_fd()
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.stdin.as_raw_fd()
        }
    }

    fn read_fd(&self) -> RawFd {
        #[cfg(target_os = "linux")]
        {
            self.sock.as_raw_fd()
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.stdout.as_raw_fd()
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn exchange(
        &mut self,
        op: u16,
        corr: u64,
        payload: &[u8],
        deadline: Instant,
    ) -> Result<Result<Vec<u8>, GpuError>, GpuError> {
        if payload.len() > IPC_MAX_PAYLOAD {
            return Err(GpuError::QuotaExceeded);
        }
        #[cfg(debug_assertions)]
        let probe = GPU_REPLY_STATS.get().map(|stats| (stats, Instant::now()));
        let mut header = [0u8; IPC_HEADER_LEN];
        header[0..2].copy_from_slice(&IPC_VERSION.to_le_bytes());
        header[2..4].copy_from_slice(&op.to_le_bytes());
        header[4..12].copy_from_slice(&corr.to_le_bytes());
        header[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());

        write_all_deadline(self.write_fd(), &header, deadline)?;
        if !payload.is_empty() {
            write_all_deadline(self.write_fd(), payload, deadline)?;
        }

        let mut resp_header = [0u8; IPC_HEADER_LEN];
        read_exact_deadline(self.read_fd(), &mut resp_header, deadline)?;
        let ver = u16::from_le_bytes([resp_header[0], resp_header[1]]);
        let resp_op = u16::from_le_bytes([resp_header[2], resp_header[3]]);
        let resp_corr = u64::from_le_bytes([
            resp_header[4],
            resp_header[5],
            resp_header[6],
            resp_header[7],
            resp_header[8],
            resp_header[9],
            resp_header[10],
            resp_header[11],
        ]);
        let resp_len = u32::from_le_bytes([
            resp_header[12],
            resp_header[13],
            resp_header[14],
            resp_header[15],
        ]) as usize;

        if ver != IPC_VERSION || resp_corr != corr || resp_len > IPC_MAX_PAYLOAD {
            return Err(GpuError::DeviceUnavailable);
        }
        let mut resp_payload = vec![0u8; resp_len];
        if resp_len > 0 {
            read_exact_deadline(self.read_fd(), &mut resp_payload, deadline)?;
        }
        #[cfg(debug_assertions)]
        if let Some((mut stats, start)) = probe {
            stats.replies = stats.replies.saturating_add(1);
            stats.errors = stats
                .errors
                .saturating_add(usize::from(resp_op != OP_REPLY_OK));
            stats.bytes = stats.bytes.saturating_add(resp_len);
            stats.max_latency = stats.max_latency.max(start.elapsed());
            GPU_REPLY_STATS.set(Some(stats));
        }
        match resp_op {
            OP_REPLY_OK => Ok(Ok(resp_payload)),
            OP_REPLY_ERR => {
                let code = resp_payload.first().copied().unwrap_or(0);
                Ok(Err(decode_gpu_error(code)))
            }
            _ => Err(GpuError::DeviceUnavailable),
        }
    }

    fn kill_and_reap(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct ProcessGpuService {
    program: PathBuf,
    args: Vec<String>,
    adapter_selector: Option<crate::GpuAdapterSelector>,
    limits: GpuLimits,
    budget: GpuExecutionBudget,
    child: Option<GpuChildProcess>,
    failed: bool,
    next_corr: u64,
    session_counts: BTreeMap<u64, ProcSessionCounts>,
    session_limits: BTreeMap<u64, GpuLimits>,
    session_faults: BTreeMap<u64, u32>,
    tripped_sessions: std::collections::BTreeSet<u64>,
    handles: BTreeMap<u32, (SessionId, HandleKind)>,
    total_vram_bytes: usize,
    active_buffers: usize,
    active_shaders: usize,
    active_pipelines: usize,
    total_shader_compiles: usize,
    total_command_submissions: usize,
    total_inflight_work: usize,
    last_submission: u64,
    device_caps: Option<wasos_protocol::GpuDeviceCaps>,
    physical_vram_bytes: u64,
    caps_revision: u64,
    child_gen: u64,
    pending_tickets: crate::Tickets<ProcPendingTicket>,
    pending_reads: BTreeMap<u64, ProcPendingRead>,
    next_read_id: u64,
    total_async_read_bytes: usize,
    #[cfg(target_os = "linux")]
    dmabuf_cache: Option<(
        std::os::unix::io::OwnedFd,
        u64,
        wasos_protocol::GpuSharedSurfaceDesc,
    )>,
    #[cfg(target_os = "linux")]
    child_epoch: u64,
}

impl Provider for ProcessGpuService {
    fn id(&self) -> u64 {
        GPU_PROCESS_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.shutdown();
    }
}

impl Drop for ProcessGpuService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(debug_assertions)]
thread_local! {
    static GPU_REPLY_STATS: std::cell::Cell<Option<GpuReplyStats>> = const { std::cell::Cell::new(None) };
    static GPU_IPC_STATS: std::cell::Cell<Option<(usize, usize, Duration)>> = const { std::cell::Cell::new(None) };
}

/// Métricas agregadas de respuestas completas. Excluye cabeceras, memoria
/// compartida y descriptores. No almacena identificadores ni contenido.
#[cfg(debug_assertions)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GpuReplyStats {
    pub replies: usize,
    pub errors: usize,
    pub bytes: usize,
    pub max_latency: Duration,
}

#[cfg(debug_assertions)]
impl ProcessGpuService {
    /// Inicia o finaliza una muestra local al hilo de laboratorio.
    pub fn sample_replies(enable: bool) -> Option<GpuReplyStats> {
        GPU_REPLY_STATS.replace(enable.then(GpuReplyStats::default))
    }

    /// Intercambios, bytes de petición y espera de submit en el hilo de ensayo.
    pub fn sample_ipc(enable: bool) -> Option<(usize, usize, Duration)> {
        GPU_IPC_STATS.replace(enable.then_some((0, 0, Duration::ZERO)))
    }
}

impl ProcessGpuService {
    pub fn new(
        program: PathBuf,
        args: Vec<String>,
        limits: GpuLimits,
        budget: GpuExecutionBudget,
    ) -> Result<Self, GpuError> {
        let validated_limits = limits.validate()?;
        let validated_budget = GpuExecutionBudget::new(
            budget.max_shader_compiles_per_session,
            budget.max_shader_compiles_global,
            budget.max_command_submissions_per_session,
            budget.max_inflight_per_session,
            budget.max_inflight_global,
            budget.watchdog_timeout_ms,
        )?;
        Ok(Self {
            program,
            args,
            adapter_selector: None,
            limits: validated_limits,
            budget: validated_budget,
            child: None,
            failed: false,
            next_corr: 1,
            session_counts: BTreeMap::new(),
            session_limits: BTreeMap::new(),
            session_faults: BTreeMap::new(),
            tripped_sessions: std::collections::BTreeSet::new(),
            handles: BTreeMap::new(),
            total_vram_bytes: 0,
            active_buffers: 0,
            active_shaders: 0,
            active_pipelines: 0,
            total_shader_compiles: 0,
            total_command_submissions: 0,
            total_inflight_work: 0,
            last_submission: 0,
            device_caps: None,
            physical_vram_bytes: 0,
            caps_revision: 1,
            child_gen: 1,
            pending_tickets: crate::Tickets::new(),
            pending_reads: BTreeMap::new(),
            next_read_id: 1,
            total_async_read_bytes: 0,
            #[cfg(target_os = "linux")]
            dmabuf_cache: None,
            #[cfg(target_os = "linux")]
            child_epoch: 0,
        })
    }

    pub fn with_adapter_selector(mut self, selector: Option<crate::GpuAdapterSelector>) -> Self {
        self.adapter_selector = selector;
        self
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(GpuChildProcess::pid)
    }

    pub fn total_vram_bytes(&self) -> usize {
        self.total_vram_bytes
    }

    pub fn session_vram_bytes(&self, session: SessionId) -> usize {
        self.session_counts
            .get(&session.0)
            .map_or(0, |c| c.vram_bytes)
    }

    pub fn session_has_handles(&self, session: SessionId) -> bool {
        self.handles.values().any(|(owner, _)| *owner == session)
    }

    pub fn session_limits(&self, session: SessionId) -> GpuLimits {
        self.effective_session_limits(session)
    }

    fn effective_session_limits(&self, session: SessionId) -> GpuLimits {
        self.session_limits
            .get(&session.0)
            .copied()
            .unwrap_or(self.limits)
    }

    fn effective_total_vram_limit(&self) -> usize {
        self.limits.max_total_vram_bytes.max(
            self.session_limits
                .values()
                .map(|l| l.max_total_vram_bytes)
                .max()
                .unwrap_or(0),
        )
    }

    pub fn set_session_limits(
        &mut self,
        session: SessionId,
        limits: GpuLimits,
    ) -> Result<(), GpuError> {
        let validated = limits.validate()?;
        if self.child.is_some() {
            let payload = encode_session_limits_payload(session, &validated);
            let _ = self.call(OP_SET_SESSION_LIMITS, &payload)?;
        }
        self.session_limits.insert(session.0, validated);
        self.caps_revision = self.caps_revision.wrapping_add(1).max(1);
        Ok(())
    }

    pub fn clear_session_limits(&mut self, session: SessionId) {
        if self.session_limits.remove(&session.0).is_some() {
            self.caps_revision = self.caps_revision.wrapping_add(1).max(1);
        }
        if self.child.is_some() {
            let _ = self.call(OP_CLEAR_SESSION_LIMITS, &session.0.to_le_bytes());
        }
    }

    pub fn caps_revision(&self) -> u64 {
        self.caps_revision
    }

    pub fn effective_caps(&self, session: SessionId) -> wasos_protocol::GpuEffectiveCaps {
        let device = self
            .device_caps
            .unwrap_or_else(wasos_protocol::GpuDeviceCaps::conservative_baseline);
        wasos_protocol::GpuEffectiveCaps::from_limits_and_device(
            self.effective_session_limits(session),
            self.budget,
            device,
            self.caps_revision,
        )
    }

    pub fn physical_vram_bytes(&self) -> u64 {
        self.physical_vram_bytes
    }

    pub fn refresh_effective_caps(
        &mut self,
        session: SessionId,
    ) -> wasos_protocol::GpuEffectiveCaps {
        if self.child.is_some()
            && !self.failed
            && self.device_caps.is_none()
            && let Ok(resp) = self.call(OP_QUERY_CAPS, &[])
            && resp.first() == Some(&1)
        {
            let caps_end = 1 + wasos_protocol::GpuDeviceCaps::BYTES;
            if (resp.len() == caps_end || resp.len() == caps_end + 8)
                && let Some(caps) = wasos_protocol::GpuDeviceCaps::decode(&resp[1..caps_end])
            {
                self.device_caps = Some(caps);
                if resp.len() == caps_end + 8 {
                    let mut raw = [0u8; 8];
                    raw.copy_from_slice(&resp[caps_end..caps_end + 8]);
                    self.physical_vram_bytes = u64::from_le_bytes(raw);
                }
                self.caps_revision = self.caps_revision.wrapping_add(1).max(1);
            }
        }
        self.effective_caps(session)
    }

    pub fn active_buffers(&self) -> usize {
        self.active_buffers
    }

    pub fn active_shaders(&self) -> usize {
        self.active_shaders
    }

    pub fn active_pipelines(&self) -> usize {
        self.active_pipelines
    }

    pub fn budget_stats(&self) -> GpuBudgetSnapshot {
        GpuBudgetSnapshot {
            shader_compiles: self.total_shader_compiles,
            command_submissions: self.total_command_submissions,
            inflight_work: self.total_inflight_work,
            total_vram_bytes: self.total_vram_bytes,
            child_pid: self.child_pid(),
            host_vulkan_initialized: false,
        }
    }

    pub fn kill_child(&mut self) -> bool {
        let had_child = self.child.is_some();
        if let Some(child) = self.child.take() {
            child.kill_and_reap();
        }
        self.reset_tracking();
        self.failed = true;
        had_child
    }

    pub fn shutdown(&mut self) {
        if let Some(mut child) = self.child.take() {
            let corr = self.next_corr();
            let deadline = Instant::now() + Duration::from_millis(200);
            let _ = child.exchange(OP_SHUTDOWN, corr, &[], deadline);
            child.kill_and_reap();
        }
        self.reset_tracking();
    }

    fn reset_tracking(&mut self) {
        self.session_counts.clear();
        self.handles.clear();
        self.pending_tickets.clear();
        self.pending_reads.clear();
        self.total_async_read_bytes = 0;
        self.device_caps = None;
        self.physical_vram_bytes = 0;
        self.child_gen = self.child_gen.wrapping_add(1).max(1);
        self.total_vram_bytes = 0;
        self.active_buffers = 0;
        self.active_shaders = 0;
        self.active_pipelines = 0;
        self.total_shader_compiles = 0;
        self.total_command_submissions = 0;
        self.total_inflight_work = 0;
        #[cfg(target_os = "linux")]
        {
            self.dmabuf_cache = None;
            // Incrementar la época para que `SdlWindow::ensure_dmabuf_texture` nunca
            // reutilice una textura DMA-BUF de un `gpu-child` anterior cuya generación
            // local vuelve a empezar en 1 tras `shutdown()` o caída.
            self.child_epoch = self.child_epoch.wrapping_add(1);
        }
    }

    fn next_corr(&mut self) -> u64 {
        let corr = self.next_corr;
        self.next_corr = self.next_corr.wrapping_add(1).max(1);
        corr
    }

    fn ensure_child(&mut self) -> Result<(), GpuError> {
        if self.failed {
            return Err(GpuError::DeviceUnavailable);
        }
        if self.child.is_some() {
            return Ok(());
        }
        let mut child =
            GpuChildProcess::spawn(&self.program, &self.args, self.adapter_selector.as_ref())?;
        let corr = self.next_corr();
        let deadline = Instant::now() + Duration::from_millis(self.budget.watchdog_timeout_ms);
        let init_payload = encode_init_payload(&self.limits, &self.budget);
        match child.exchange(OP_INIT, corr, &init_payload, deadline) {
            Ok(Ok(_)) => {
                let to_sync: Vec<(u64, GpuLimits)> = self
                    .session_limits
                    .iter()
                    .map(|(&sid, &lim)| (sid, lim))
                    .collect();
                for (sid, lim) in to_sync {
                    let sync_corr = self.next_corr();
                    let sync_payload = encode_session_limits_payload(SessionId(sid), &lim);
                    let sync_deadline =
                        Instant::now() + Duration::from_millis(self.budget.watchdog_timeout_ms);
                    match child.exchange(
                        OP_SET_SESSION_LIMITS,
                        sync_corr,
                        &sync_payload,
                        sync_deadline,
                    ) {
                        Ok(Ok(_)) => {}
                        Ok(Err(err)) | Err(err) => {
                            child.kill_and_reap();
                            self.failed = true;
                            return Err(err);
                        }
                    }
                }
                self.child = Some(child);
                Ok(())
            }
            Ok(Err(err)) => {
                child.kill_and_reap();
                self.failed = true;
                Err(err)
            }
            Err(err) => {
                child.kill_and_reap();
                self.failed = true;
                Err(err)
            }
        }
    }

    fn call(&mut self, op: u16, payload: &[u8]) -> Result<Vec<u8>, GpuError> {
        self.ensure_child()?;
        let corr = self.next_corr();
        let deadline = Instant::now() + Duration::from_millis(self.budget.watchdog_timeout_ms);
        let child = self.child.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        #[cfg(debug_assertions)]
        let sample = GPU_IPC_STATS.get();
        #[cfg(debug_assertions)]
        let submit_start = (sample.is_some() && op == OP_SUBMIT_COMMANDS).then(Instant::now);
        let reply = child.exchange(op, corr, payload, deadline);
        #[cfg(debug_assertions)]
        if let Some((calls, bytes, elapsed)) = sample {
            GPU_IPC_STATS.set(Some((
                calls.saturating_add(1),
                bytes.saturating_add(payload.len()),
                elapsed.saturating_add(submit_start.map_or(Duration::ZERO, |t| t.elapsed())),
            )));
        }
        match reply {
            Ok(inner) => inner,
            Err(err) => {
                if let Some(dead) = self.child.take() {
                    dead.kill_and_reap();
                }
                self.reset_tracking();
                self.failed = true;
                Err(err)
            }
        }
    }

    /// Permite relanzar `--gpu-child` para sesiones sanas tras un fallo previo,
    /// manteniendo bloqueadas las sesiones que ya dispararon el circuit breaker.
    pub fn recover_from_failure(&mut self) {
        if self.child.is_none() {
            self.failed = false;
        }
    }

    fn check_session_circuit(&self, session: SessionId) -> Result<(), GpuError> {
        if self.tripped_sessions.contains(&session.0) {
            return Err(GpuError::DeviceUnavailable);
        }
        Ok(())
    }

    fn record_session_fault(&mut self, session: SessionId, err: GpuError) {
        if matches!(
            err,
            GpuError::DeviceUnavailable | GpuError::TimedOut | GpuError::RenderFailed
        ) {
            let count = self.session_faults.entry(session.0).or_insert(0);
            *count = count.saturating_add(1);
            if *count >= GPU_SESSION_FAULT_LIMIT {
                self.tripped_sessions.insert(session.0);
            }
        }
    }

    fn call_for_session(
        &mut self,
        session: SessionId,
        op: u16,
        payload: &[u8],
    ) -> Result<Vec<u8>, GpuError> {
        self.check_session_circuit(session)?;
        match self.call(op, payload) {
            Ok(resp) => Ok(resp),
            Err(err) => {
                self.record_session_fault(session, err);
                Err(err)
            }
        }
    }

    pub fn render_session_offscreen(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError> {
        self.check_session_circuit(session)?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(GpuError::InvalidArgument);
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(GpuError::RenderFailed)?;
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());

        #[cfg(target_os = "linux")]
        let use_shm = {
            if let Err(err) = self.ensure_child() {
                self.record_session_fault(session, err);
                return Err(err);
            }
            self.child
                .as_ref()
                .is_some_and(|c| c.shm.as_ref().is_some_and(|s| expected <= s.len()))
        };
        #[cfg(not(target_os = "linux"))]
        let use_shm = false;

        let pixels = if use_shm {
            let resp = self.call_for_session(session, OP_RENDER_OFFSCREEN_SHM, &payload)?;
            if resp.len() != 12 {
                return Err(GpuError::DeviceUnavailable);
            }
            let rw = read_u32(&resp, 0)?;
            let rh = read_u32(&resp, 4)?;
            let rlen = read_u32(&resp, 8)? as usize;
            if rw != width || rh != height || rlen != expected {
                return Err(GpuError::DeviceUnavailable);
            }
            #[cfg(target_os = "linux")]
            {
                let shm = self
                    .child
                    .as_ref()
                    .and_then(|c| c.shm.as_ref())
                    .ok_or(GpuError::DeviceUnavailable)?;
                shm.read_volatile_vec(expected)?
            }
            #[cfg(not(target_os = "linux"))]
            {
                unreachable!()
            }
        } else {
            let resp = self.call_for_session(session, OP_RENDER_OFFSCREEN, &payload)?;
            if resp.len() != expected {
                return Err(GpuError::DeviceUnavailable);
            }
            resp
        };

        if let Some(c) = self.session_counts.get_mut(&session.0)
            && c.inflight_work > 0
        {
            let done = c.inflight_work;
            self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
            c.inflight_work = 0;
            c.command_submissions = c.command_submissions.saturating_sub(done);
            self.total_command_submissions = self.total_command_submissions.saturating_sub(done);
        }
        // El auxiliar retira los tickets al concluir el render.
        self.pending_tickets.retain_session(session.0, |_| false);
        Ok(pixels)
    }

    /// Renderiza en VRAM compartida (DMA-BUF en Linux) sin copia a CPU.
    /// Devuelve `Ok(None)` cuando la plataforma o el controlador no lo soportan
    /// para que el host caiga automáticamente al transporte `memfd`.
    pub fn render_session_dmabuf(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Option<(RawFd, u64, wasos_protocol::GpuSharedSurfaceDesc)>, GpuError> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (session, width, height);
            return Ok(None);
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::io::AsRawFd;
            self.check_session_circuit(session)?;
            if width == 0 || height == 0 || width > 4096 || height > 4096 {
                return Err(GpuError::InvalidArgument);
            }
            let mut payload = Vec::with_capacity(16);
            payload.extend_from_slice(&session.0.to_le_bytes());
            payload.extend_from_slice(&width.to_le_bytes());
            payload.extend_from_slice(&height.to_le_bytes());
            let resp = match self.call(OP_RENDER_DMABUF, &payload) {
                Ok(r) => r,
                Err(err) if self.failed => {
                    self.record_session_fault(session, err);
                    return Err(err);
                }
                Err(GpuError::DeviceUnavailable | GpuError::InvalidArgument) => {
                    return Ok(None);
                }
                Err(err) => {
                    self.record_session_fault(session, err);
                    return Err(err);
                }
            };
            if resp.len() != 45 {
                return Err(GpuError::DeviceUnavailable);
            }
            let has_fd = resp[0];
            let child_gen = read_u64(&resp, 1)?;
            let generation = (self.child_epoch << 32) | (child_gen & 0xFFFF_FFFF);
            let rw = read_u32(&resp, 9)?;
            let rh = read_u32(&resp, 13)?;
            let stride = read_u32(&resp, 17)?;
            let offset = read_u32(&resp, 21)?;
            let drm_fourcc = read_u32(&resp, 25)?;
            let modifier = read_u64(&resp, 29)?;
            let drm_vendor_id = read_u32(&resp, 37)?;
            let drm_device_id = read_u32(&resp, 41)?;
            if rw != width
                || rh != height
                || stride < width.saturating_mul(4)
                || drm_vendor_id == 0
                || drm_device_id == 0
            {
                return Err(GpuError::DeviceUnavailable);
            }
            let desc = wasos_protocol::GpuSharedSurfaceDesc {
                width: rw,
                height: rh,
                stride,
                offset,
                drm_fourcc,
                modifier,
                drm_vendor_id,
                drm_device_id,
            };
            if has_fd == 1 {
                let deadline =
                    Instant::now() + Duration::from_millis(self.budget.watchdog_timeout_ms);
                let read_fd = self
                    .child
                    .as_ref()
                    .ok_or(GpuError::DeviceUnavailable)?
                    .read_fd();
                let owned_fd = recv_fd_deadline(read_fd, deadline)?;
                self.dmabuf_cache = Some((owned_fd, generation, desc));
            }
            if let Some(c) = self.session_counts.get_mut(&session.0)
                && c.inflight_work > 0
            {
                let done = c.inflight_work;
                self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
                c.inflight_work = 0;
                c.command_submissions = c.command_submissions.saturating_sub(done);
                self.total_command_submissions =
                    self.total_command_submissions.saturating_sub(done);
            }
            self.pending_tickets.retain_session(session.0, |_| false);
            let Some((ref fd, cached_gen, cached_desc)) = self.dmabuf_cache else {
                return Ok(None);
            };
            if cached_gen != generation || cached_desc != desc {
                return Err(GpuError::DeviceUnavailable);
            }
            Ok(Some((fd.as_raw_fd(), cached_gen, cached_desc)))
        }
    }

    /// Identidad del último envío aceptado. El contador sobrevive al cierre y al reinicio.
    pub fn submission_id(&self, session: SessionId) -> Option<u64> {
        self.session_counts
            .get(&session.0)
            .map(|c| c.submission)
            .filter(|id| *id != 0)
    }

    pub fn invalidate_frame(&mut self, session: SessionId) {
        if self.submission_id(session).is_none() {
            return;
        }
        if self.finish_work(session, true).is_err() && self.child.is_some() {
            // Nunca conservar una imagen cuya retirada no confirmó el auxiliar.
            self.kill_child();
        }
    }

    pub fn complete_session_inflight(&mut self, session: SessionId) -> Result<(), GpuError> {
        self.finish_work(session, false)
    }

    fn finish_work(&mut self, session: SessionId, discard: bool) -> Result<(), GpuError> {
        if !discard
            && self
                .session_counts
                .get(&session.0)
                .is_none_or(|c| c.inflight_work == 0)
        {
            return Ok(());
        }
        let mut payload = [0; 9];
        payload[..8].copy_from_slice(&session.0.to_le_bytes());
        payload[8] = u8::from(discard);
        self.call(OP_COMPLETE_INFLIGHT, &payload)?;
        if let Some(c) = self.session_counts.get_mut(&session.0) {
            if discard {
                c.submission = 0;
            }
            let done = c.inflight_work;
            self.total_inflight_work -= done;
            c.inflight_work = 0;
            c.command_submissions -= done;
            self.total_command_submissions -= done;
        }
        self.pending_tickets.retain_session(session.0, |_| false);
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.pending_tickets.retain_session(session.0, |_| false);
        self.pending_reads.retain(|_, r| r.owner != session);
        if let Some(counts) = self.session_counts.remove(&session.0) {
            self.total_vram_bytes = self.total_vram_bytes.saturating_sub(counts.vram_bytes);
            self.active_buffers = self.active_buffers.saturating_sub(counts.buffers);
            self.active_shaders = self.active_shaders.saturating_sub(counts.shaders);
            self.active_pipelines = self.active_pipelines.saturating_sub(counts.pipelines);
            self.total_shader_compiles = self
                .total_shader_compiles
                .saturating_sub(counts.shader_compiles);
            self.total_command_submissions = self
                .total_command_submissions
                .saturating_sub(counts.command_submissions);
            self.total_inflight_work = self
                .total_inflight_work
                .saturating_sub(counts.inflight_work);
            self.total_async_read_bytes = self
                .total_async_read_bytes
                .saturating_sub(counts.async_read_bytes);
        }
        self.session_faults.remove(&session.0);
        self.tripped_sessions.remove(&session.0);
        self.handles.retain(|_, (owner, _)| *owner != session);
        if self.child.is_some() {
            if self.session_counts.is_empty() && self.handles.is_empty() {
                self.shutdown();
            } else {
                let reply = self.call(OP_CLOSE_SESSION, &session.0.to_le_bytes());
                if !matches!(reply, Ok(bytes) if bytes.is_empty()) && self.child.is_some() {
                    self.kill_child();
                }
            }
        }
        if self.child.is_none() {
            self.failed = false;
        }
    }

    pub fn clear_all(&mut self) {
        self.session_faults.clear();
        self.tripped_sessions.clear();
        self.session_limits.clear();
        self.failed = false;
        self.reset_tracking();
        if self.child.is_some() {
            self.shutdown();
        }
    }
}

mod bridge_impl;
mod child;
mod codec;
mod fd_io;
#[cfg(target_os = "linux")]
mod shm;

pub use child::run_gpu_child_stdio;
use codec::*;
use fd_io::*;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::shm::{GpuShmChild, GpuShmParent};

    #[test]
    fn gpu_shm_sealed_roundtrip_and_truncate_rejected() {
        let len = 4096;
        let parent = GpuShmParent::new(len).expect("crear memfd GPU sellado");
        // No se puede truncar ni ampliar un memfd sellado.
        let dup_fd = unsafe { libc::dup(parent.raw_fd()) };
        assert!(dup_fd >= 0);
        assert_eq!(unsafe { libc::ftruncate(dup_fd, 64) }, -1);

        let mut child = GpuShmChild::adopt_from_fd(dup_fd, len).expect("adoptar memfd sellado");
        let pattern: Vec<u8> = (0u8..=255).cycle().take(123).collect();
        child.as_mut_slice()[..pattern.len()].copy_from_slice(&pattern);

        let read_back = parent.read_volatile_vec(pattern.len()).unwrap();
        assert_eq!(read_back, pattern);
    }
}
