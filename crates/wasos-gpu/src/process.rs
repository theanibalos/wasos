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
    Buffer { size: usize },
    Texture { size: usize },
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
    static GPU_IPC_STATS: std::cell::Cell<Option<(usize, usize, Duration)>> = const { std::cell::Cell::new(None) };
}

#[cfg(debug_assertions)]
impl ProcessGpuService {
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
        Ok(())
    }

    pub fn clear_session_limits(&mut self, session: SessionId) {
        self.session_limits.remove(&session.0);
        if self.child.is_some() {
            let _ = self.call(OP_CLEAR_SESSION_LIMITS, &session.0.to_le_bytes());
        }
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
            let Some((ref fd, cached_gen, cached_desc)) = self.dmabuf_cache else {
                return Ok(None);
            };
            if cached_gen != generation || cached_desc != desc {
                return Err(GpuError::DeviceUnavailable);
            }
            Ok(Some((fd.as_raw_fd(), cached_gen, cached_desc)))
        }
    }

    pub fn complete_session_inflight(&mut self, session: SessionId) {
        if self
            .session_counts
            .get(&session.0)
            .is_none_or(|c| c.inflight_work == 0)
        {
            return;
        }
        if self
            .call(OP_COMPLETE_INFLIGHT, &session.0.to_le_bytes())
            .is_ok()
            && let Some(c) = self.session_counts.get_mut(&session.0)
            && c.inflight_work > 0
        {
            let done = c.inflight_work;
            self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
            c.inflight_work = 0;
            c.command_submissions = c.command_submissions.saturating_sub(done);
            self.total_command_submissions = self.total_command_submissions.saturating_sub(done);
        }
    }

    pub fn close_session(&mut self, session: SessionId) {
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
        }
        self.session_faults.remove(&session.0);
        self.tripped_sessions.remove(&session.0);
        self.handles.retain(|_, (owner, _)| *owner != session);
        if self.child.is_some() {
            if self.session_counts.is_empty() && self.handles.is_empty() {
                self.shutdown();
            } else {
                let _ = self.call(OP_CLOSE_SESSION, &session.0.to_le_bytes());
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

impl GpuBridge for ProcessGpuService {
    fn profile(&self, session: SessionId) -> wasos_protocol::GpuProfile {
        wasos_protocol::GpuProfile::from_limits(self.session_limits(session))
    }

    fn create_buffer(
        &mut self,
        session: SessionId,
        usage: GpuBufferUsage,
        size: usize,
    ) -> Result<GpuHandle, GpuError> {
        if size == 0 {
            return Err(GpuError::InvalidArgument);
        }
        let aligned = size
            .checked_add(3)
            .map(|v| v & !3)
            .ok_or(GpuError::QuotaExceeded)?;
        let sess_limits = self.effective_session_limits(session);
        let total_limit = self.effective_total_vram_limit();
        if aligned > sess_limits.max_buffer_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let cur = self.session_counts.get(&session.0);
        let cur_buffers = cur.map_or(0, |c| c.buffers + c.textures);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        if cur_buffers >= sess_limits.max_buffers_per_session
            || cur_vram
                .checked_add(aligned)
                .is_none_or(|v| v > sess_limits.max_session_vram_bytes)
            || self
                .total_vram_bytes
                .checked_add(aligned)
                .is_none_or(|v| v > total_limit)
        {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&(usage as u32).to_le_bytes());
        payload.extend_from_slice(&(size as u64).to_le_bytes());
        let resp = self.call_for_session(session, OP_CREATE_BUFFER, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Buffer { size: aligned }));
        let c = self.session_counts.entry(session.0).or_default();
        c.buffers += 1;
        c.vram_bytes += aligned;
        self.active_buffers += 1;
        self.total_vram_bytes += aligned;
        Ok(handle)
    }

    fn write_buffer(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), GpuError> {
        let mut payload = Vec::with_capacity(20 + data.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&(offset as u64).to_le_bytes());
        payload.extend_from_slice(data);
        let _ = self.call_for_session(session, OP_WRITE_BUFFER, &payload)?;
        Ok(())
    }

    fn read_buffer(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, GpuError> {
        if handle.0 == 0 || len == 0 || !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
            return Err(GpuError::InvalidArgument);
        }
        if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
            return Err(GpuError::QuotaExceeded);
        }
        let end = offset.checked_add(len).ok_or(GpuError::InvalidArgument)?;
        if self.failed {
            return Err(GpuError::DeviceUnavailable);
        }
        match self.handles.get(&handle.0) {
            Some((owner, HandleKind::Buffer { size })) if *owner == session => {
                if end > *size {
                    return Err(GpuError::InvalidArgument);
                }
            }
            Some(_) => return Err(GpuError::PermissionDenied),
            None => return Err(GpuError::InvalidHandle),
        }
        let len_u32 = u32::try_from(len).map_err(|_| GpuError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&(offset as u64).to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        let resp = self.call_for_session(session, OP_READ_BUFFER, &payload)?;
        if resp.len() != len {
            return Err(GpuError::RenderFailed);
        }
        if let Some(c) = self.session_counts.get_mut(&session.0)
            && c.inflight_work > 0
        {
            let done = c.inflight_work;
            self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
            c.inflight_work = 0;
            c.command_submissions = c.command_submissions.saturating_sub(done);
            self.total_command_submissions = self.total_command_submissions.saturating_sub(done);
        }
        Ok(resp)
    }

    fn create_texture(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut effective = self.effective_session_limits(session);
        effective.max_total_vram_bytes = self.effective_total_vram_limit();
        let cur = self.session_counts.get(&session.0);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        let cur_count = cur.map_or(0, |c| c.buffers + c.textures);
        if cur_count >= effective.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let bytes = desc.vram_bytes(&effective, cur_vram, self.total_vram_bytes)?;
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        let resp = self.call_for_session(session, OP_CREATE_TEXTURE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Texture { size: bytes }));
        let c = self.session_counts.entry(session.0).or_default();
        c.textures += 1;
        c.vram_bytes += bytes;
        self.total_vram_bytes += bytes;
        Ok(handle)
    }

    fn write_texture(
        &mut self,
        session: SessionId,
        handle: GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), GpuError> {
        #[cfg(target_os = "linux")]
        {
            self.ensure_child()?;
            if let Some(child) = self.child.as_mut()
                && let Some(upload) = child.upload_shm.as_mut()
                && data.len() <= upload.len()
            {
                upload.write_slice(data)?;
                let mut payload = [0u8; 20];
                payload[0..8].copy_from_slice(&session.0.to_le_bytes());
                payload[8..12].copy_from_slice(&handle.0.to_le_bytes());
                payload[12..16].copy_from_slice(&bytes_per_row.to_le_bytes());
                payload[16..20].copy_from_slice(&(data.len() as u32).to_le_bytes());
                let _ = self.call_for_session(session, OP_WRITE_TEXTURE_SHM, &payload)?;
                return Ok(());
            }
        }
        let mut payload = Vec::with_capacity(16 + data.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&bytes_per_row.to_le_bytes());
        payload.extend_from_slice(data);
        let _ = self.call_for_session(session, OP_WRITE_TEXTURE, &payload)?;
        Ok(())
    }

    fn create_texture_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if planes.len() > 3 {
            return Err(GpuError::InvalidArgument);
        }
        let mut payload = Vec::with_capacity(24 + planes.len() * 4);
        payload.extend_from_slice(&session.0.to_le_bytes());
        encode_pipeline_desc(&mut payload, desc);
        payload.extend_from_slice(&(planes.len() as u32).to_le_bytes());
        for p in planes {
            payload.extend_from_slice(&p.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_TEXTURE_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
    }

    fn create_render_target(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let mut effective = self.effective_session_limits(session);
        effective.max_total_vram_bytes = self.effective_total_vram_limit();
        let cur = self.session_counts.get(&session.0);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        let cur_count = cur.map_or(0, |c| c.buffers + c.textures);
        if cur_count >= effective.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let bytes = desc.vram_bytes(&effective, cur_vram, self.total_vram_bytes)?;
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        let resp = self.call_for_session(session, OP_CREATE_RENDER_TARGET, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Texture { size: bytes }));
        let c = self.session_counts.entry(session.0).or_default();
        c.textures += 1;
        c.vram_bytes += bytes;
        self.total_vram_bytes += bytes;
        Ok(handle)
    }

    fn create_bind_group(
        &mut self,
        session: SessionId,
        entries: &[GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError> {
        if entries.is_empty() || entries.len() > GPU_MAX_BIND_GROUP_ENTRIES {
            return Err(GpuError::InvalidArgument);
        }
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.bind_groups) >= sess_limits.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(12 + entries.len() * 12);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for e in entries {
            payload.extend_from_slice(&e.binding.to_le_bytes());
            payload.extend_from_slice(&(e.kind as u32).to_le_bytes());
            payload.extend_from_slice(&e.handle.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_BIND_GROUP, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::BindGroup));
        self.session_counts
            .entry(session.0)
            .or_default()
            .bind_groups += 1;
        Ok(handle)
    }

    fn create_bind_group_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if bind_groups.len() > GPU_MAX_BIND_GROUPS_PER_PIPELINE {
            return Err(GpuError::InvalidArgument);
        }
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.pipelines) >= sess_limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(24 + bind_groups.len() * 4);
        payload.extend_from_slice(&session.0.to_le_bytes());
        encode_pipeline_desc(&mut payload, desc);
        payload.extend_from_slice(&(bind_groups.len() as u32).to_le_bytes());
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_BIND_GROUP_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
    }

    fn create_compute_pipeline(
        &mut self,
        session: SessionId,
        shader: GpuHandle,
        entry_point: &str,
        bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        if bind_groups.len() > GPU_MAX_BIND_GROUPS_PER_PIPELINE
            || entry_point.len() > GPU_MAX_COMPUTE_ENTRY_BYTES
        {
            return Err(GpuError::InvalidArgument);
        }
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.pipelines) >= sess_limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let entry_bytes = entry_point.as_bytes();
        let mut payload = Vec::with_capacity(20 + entry_bytes.len() + bind_groups.len() * 4);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&shader.0.to_le_bytes());
        payload.extend_from_slice(&(entry_bytes.len() as u32).to_le_bytes());
        payload.extend_from_slice(entry_bytes);
        payload.extend_from_slice(&(bind_groups.len() as u32).to_le_bytes());
        for bg in bind_groups {
            payload.extend_from_slice(&bg.0.to_le_bytes());
        }
        let resp = self.call_for_session(session, OP_CREATE_COMPUTE_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
    }

    fn create_shader(&mut self, session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError> {
        if wgsl.is_empty() {
            return Err(GpuError::ShaderInvalid);
        }
        let sess_limits = self.effective_session_limits(session);
        if wgsl.len() > sess_limits.max_shader_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.shaders) >= sess_limits.max_shaders_per_session
            || cur.map_or(0, |c| c.shader_compiles) >= self.budget.max_shader_compiles_per_session
            || self.total_shader_compiles >= self.budget.max_shader_compiles_global
        {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(8 + wgsl.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(wgsl.as_bytes());
        let resp = self.call_for_session(session, OP_CREATE_SHADER, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles.insert(handle.0, (session, HandleKind::Shader));
        let c = self.session_counts.entry(session.0).or_default();
        c.shaders += 1;
        c.shader_compiles += 1;
        self.active_shaders += 1;
        self.total_shader_compiles += 1;
        Ok(handle)
    }

    fn create_pipeline(
        &mut self,
        session: SessionId,
        desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError> {
        let sess_limits = self.effective_session_limits(session);
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.pipelines) >= sess_limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        encode_pipeline_desc(&mut payload, desc);
        let resp = self.call_for_session(session, OP_CREATE_PIPELINE, &payload)?;
        let handle = decode_handle(&resp)?;
        self.handles
            .insert(handle.0, (session, HandleKind::Pipeline));
        self.session_counts.entry(session.0).or_default().pipelines += 1;
        self.active_pipelines += 1;
        Ok(handle)
    }

    fn submit_commands(&mut self, session: SessionId, cmd_bytes: &[u8]) -> Result<(), GpuError> {
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.command_submissions)
            >= self.budget.max_command_submissions_per_session
            || cur.map_or(0, |c| c.inflight_work) >= self.budget.max_inflight_per_session
            || self.total_inflight_work >= self.budget.max_inflight_global
        {
            return Err(GpuError::QuotaExceeded);
        }
        let sess_limits = self.effective_session_limits(session);
        if cmd_bytes.len() > sess_limits.max_cmd_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        wasos_protocol::validate_gpu_batch(cmd_bytes)?;
        let mut payload = Vec::with_capacity(8 + cmd_bytes.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(cmd_bytes);
        let _ = self.call_for_session(session, OP_SUBMIT_COMMANDS, &payload)?;
        let c = self.session_counts.entry(session.0).or_default();
        c.command_submissions += 1;
        c.inflight_work += 1;
        self.total_command_submissions += 1;
        self.total_inflight_work += 1;
        Ok(())
    }

    fn destroy_handle(&mut self, session: SessionId, handle: GpuHandle) -> Result<(), GpuError> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        let _ = self.call(OP_DESTROY_HANDLE, &payload)?;
        if let Some((owner, kind)) = self.handles.remove(&handle.0)
            && owner == session
            && let Some(c) = self.session_counts.get_mut(&session.0)
        {
            match kind {
                HandleKind::Buffer { size } => {
                    c.buffers = c.buffers.saturating_sub(1);
                    c.vram_bytes = c.vram_bytes.saturating_sub(size);
                    self.active_buffers = self.active_buffers.saturating_sub(1);
                    self.total_vram_bytes = self.total_vram_bytes.saturating_sub(size);
                }
                HandleKind::Texture { size } => {
                    c.textures = c.textures.saturating_sub(1);
                    c.vram_bytes = c.vram_bytes.saturating_sub(size);
                    self.total_vram_bytes = self.total_vram_bytes.saturating_sub(size);
                }
                HandleKind::Shader => {
                    c.shaders = c.shaders.saturating_sub(1);
                    self.active_shaders = self.active_shaders.saturating_sub(1);
                }
                HandleKind::Pipeline => {
                    c.pipelines = c.pipelines.saturating_sub(1);
                    self.active_pipelines = self.active_pipelines.saturating_sub(1);
                }
                HandleKind::BindGroup => {
                    c.bind_groups = c.bind_groups.saturating_sub(1);
                }
            }
        }
        Ok(())
    }
}

/// Bucle principal del proceso auxiliar `--gpu-child`.
pub fn run_gpu_child_stdio() -> ExitCode {
    // Limita el pool de hilos de llvmpipe (Mesa CPU) en máquinas con muchos núcleos
    // si el operador no fijó LP_NUM_THREADS. Las GPU físicas ignoran esta variable.
    if std::env::var_os("LP_NUM_THREADS").is_none() {
        let cores = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(2);
        let cap = cores.clamp(1, 4);
        // SAFETY: `run_gpu_child_stdio` es monohilo al entrar, antes de inicializar
        // Vulkan/Mesa o lanzar hilos auxiliares.
        unsafe {
            std::env::set_var("LP_NUM_THREADS", cap.to_string());
        }
    }
    #[cfg(target_os = "linux")]
    let mut shm_child = shm::GpuShmChild::adopt_from_fd3();
    #[cfg(target_os = "linux")]
    let upload_shm_child = shm::GpuShmUploadChild::adopt_from_fd4();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let conf =
            crate::sandbox::harden_gpu_child(shm_child.is_some(), upload_shm_child.is_some());
        if !conf.is_strictly_confined() {
            return ExitCode::FAILURE;
        }
    }
    #[cfg(all(target_os = "linux", not(target_arch = "x86_64")))]
    let _ = crate::sandbox::harden_gpu_child(shm_child.is_some(), upload_shm_child.is_some());
    #[cfg(not(target_os = "linux"))]
    let _ = crate::sandbox::harden_gpu_child(false, false);
    let stdin_fd = libc::STDIN_FILENO;
    let stdout_fd = libc::STDOUT_FILENO;
    let mut service: Option<GpuService> = None;

    loop {
        let mut header = [0u8; IPC_HEADER_LEN];
        match read_exact_blocking(stdin_fd, &mut header) {
            Ok(true) => {}
            Ok(false) => return ExitCode::SUCCESS,
            Err(_) => return ExitCode::FAILURE,
        }
        let ver = u16::from_le_bytes([header[0], header[1]]);
        let op = u16::from_le_bytes([header[2], header[3]]);
        let corr = u64::from_le_bytes([
            header[4], header[5], header[6], header[7], header[8], header[9], header[10],
            header[11],
        ]);
        let len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;

        if ver != IPC_VERSION
            || corr == 0
            || len > IPC_MAX_PAYLOAD
            || (op == OP_SUBMIT_COMMANDS
                && !(12..=8 + wasos_protocol::GPU_MAX_CMD_BYTES).contains(&len))
        {
            return ExitCode::FAILURE;
        }
        // Los lotes pequeños caben en la pila. Para los grandes, validar la
        // sesión del prefijo antes de reservar el resto del mensaje.
        let mut prefix = [0u8; 1024];
        let mut storage;
        let payload: &[u8] = if op == OP_SUBMIT_COMMANDS {
            let n = len.min(prefix.len());
            if read_exact_blocking(stdin_fd, &mut prefix[..n]).ok() != Some(true) {
                return ExitCode::FAILURE;
            }
            let Some(svc) = service.as_ref() else {
                return ExitCode::FAILURE;
            };
            let session = SessionId(u64::from_le_bytes(prefix[..8].try_into().unwrap()));
            if len - 8 > svc.session_limits(session).max_cmd_bytes {
                return ExitCode::FAILURE;
            }
            if len == n {
                &prefix[..n]
            } else {
                storage = vec![0u8; len];
                storage[..n].copy_from_slice(&prefix[..n]);
                if read_exact_blocking(stdin_fd, &mut storage[n..]).ok() != Some(true) {
                    return ExitCode::FAILURE;
                }
                &storage
            }
        } else {
            storage = vec![0u8; len];
            if len > 0 && read_exact_blocking(stdin_fd, &mut storage).ok() != Some(true) {
                return ExitCode::FAILURE;
            }
            &storage
        };

        if op == OP_SHUTDOWN {
            if let Some(svc) = service.as_mut() {
                svc.clear_all();
            }
            let _ = write_reply(stdout_fd, OP_REPLY_OK, corr, &[]);
            return ExitCode::SUCCESS;
        }

        let mut pending_dmabuf_fd: Option<std::os::unix::io::OwnedFd> = None;
        let result: Result<Vec<u8>, GpuError> = match op {
            OP_INIT => match decode_init_payload(payload) {
                Ok((limits, budget)) => {
                    GpuService::with_limits_and_budget(limits, budget).map(|svc| {
                        service = Some(svc);
                        Vec::new()
                    })
                }
                Err(err) => Err(err),
            },
            OP_RENDER_DMABUF => match service.as_mut() {
                #[cfg(target_os = "linux")]
                Some(svc) => {
                    if payload.len() != 16 {
                        Err(GpuError::InvalidArgument)
                    } else {
                        match (
                            read_u64(payload, 0),
                            read_u32(payload, 8),
                            read_u32(payload, 12),
                        ) {
                            (Ok(s), Ok(w), Ok(h)) => svc
                                .render_session_dmabuf(SessionId(s), w, h)
                                .map(|(maybe_fd, generation, desc)| {
                                    let has_fd = u8::from(maybe_fd.is_some());
                                    pending_dmabuf_fd = maybe_fd;
                                    let mut out = Vec::with_capacity(45);
                                    out.push(has_fd);
                                    out.extend_from_slice(&generation.to_le_bytes());
                                    out.extend_from_slice(&desc.width.to_le_bytes());
                                    out.extend_from_slice(&desc.height.to_le_bytes());
                                    out.extend_from_slice(&desc.stride.to_le_bytes());
                                    out.extend_from_slice(&desc.offset.to_le_bytes());
                                    out.extend_from_slice(&desc.drm_fourcc.to_le_bytes());
                                    out.extend_from_slice(&desc.modifier.to_le_bytes());
                                    out.extend_from_slice(&desc.drm_vendor_id.to_le_bytes());
                                    out.extend_from_slice(&desc.drm_device_id.to_le_bytes());
                                    out
                                }),
                            _ => Err(GpuError::InvalidArgument),
                        }
                    }
                }
                #[cfg(not(target_os = "linux"))]
                Some(_) => Err(GpuError::DeviceUnavailable),
                None => Err(GpuError::DeviceUnavailable),
            },
            _ => match service.as_mut() {
                #[cfg(target_os = "linux")]
                Some(svc) => handle_child_op(
                    svc,
                    op,
                    payload,
                    shm_child.as_mut(),
                    upload_shm_child.as_ref(),
                ),
                #[cfg(not(target_os = "linux"))]
                Some(svc) => handle_child_op(svc, op, payload),
                None => Err(GpuError::DeviceUnavailable),
            },
        };

        let write_ok = match result {
            Ok(data) => {
                let mut res = write_reply(stdout_fd, OP_REPLY_OK, corr, &data);
                #[cfg(target_os = "linux")]
                if res.is_ok()
                    && let Some(fd) = pending_dmabuf_fd.take()
                {
                    use std::os::unix::io::AsRawFd;
                    res = send_fd_blocking(stdout_fd, fd.as_raw_fd());
                }
                res
            }
            Err(err) => write_reply(stdout_fd, OP_REPLY_ERR, corr, &[encode_gpu_error(err)]),
        };
        if write_ok.is_err() {
            return ExitCode::FAILURE;
        }
    }
}

fn handle_child_op(
    svc: &mut GpuService,
    op: u16,
    p: &[u8],
    #[cfg(target_os = "linux")] shm_child: Option<&mut shm::GpuShmChild>,
    #[cfg(target_os = "linux")] upload_shm_child: Option<&shm::GpuShmUploadChild>,
) -> Result<Vec<u8>, GpuError> {
    match op {
        OP_CREATE_BUFFER => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let usage =
                GpuBufferUsage::from_u32(read_u32(p, 8)?).ok_or(GpuError::InvalidArgument)?;
            let size = read_u64(p, 12)? as usize;
            let h = svc.create_buffer(session, usage, size)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_WRITE_BUFFER => {
            if p.len() < 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let offset = read_u64(p, 12)? as usize;
            svc.write_buffer(session, handle, offset, &p[20..])?;
            Ok(Vec::new())
        }
        OP_READ_BUFFER => {
            if p.len() != 24 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let offset = read_u64(p, 12)? as usize;
            let len = read_u32(p, 20)? as usize;
            if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
                return Err(GpuError::QuotaExceeded);
            }
            svc.read_buffer(session, handle, offset, len)
        }
        OP_CREATE_TEXTURE => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let width = read_u32(p, 8)?;
            let height = read_u32(p, 12)?;
            let format =
                GpuTextureFormat::from_u32(read_u32(p, 16)?).ok_or(GpuError::InvalidArgument)?;
            let h = svc.create_texture(
                session,
                GpuTextureDesc {
                    width,
                    height,
                    format,
                },
            )?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_WRITE_TEXTURE => {
            if p.len() < 16 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let bytes_per_row = read_u32(p, 12)?;
            svc.write_texture(session, handle, bytes_per_row, &p[16..])?;
            Ok(Vec::new())
        }
        #[cfg(target_os = "linux")]
        OP_WRITE_TEXTURE_SHM => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let bytes_per_row = read_u32(p, 12)?;
            let data_len = read_u32(p, 16)? as usize;
            let upload = upload_shm_child.ok_or(GpuError::DeviceUnavailable)?;
            let slice = upload.slice(data_len)?;
            svc.write_texture(session, handle, bytes_per_row, slice)?;
            Ok(Vec::new())
        }
        OP_CREATE_TEXTURE_PIPELINE => {
            if p.len() < 24 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let desc = decode_pipeline_desc(&p[8..20])?;
            let count = read_u32(p, 20)? as usize;
            if count > 3 || p.len() != 24 + count * 4 {
                return Err(GpuError::InvalidArgument);
            }
            let mut planes = Vec::with_capacity(count);
            for i in 0..count {
                planes.push(GpuHandle(read_u32(p, 24 + i * 4)?));
            }
            let h = svc.create_texture_pipeline(session, desc, &planes)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_RENDER_TARGET => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let width = read_u32(p, 8)?;
            let height = read_u32(p, 12)?;
            let format =
                GpuTextureFormat::from_u32(read_u32(p, 16)?).ok_or(GpuError::InvalidArgument)?;
            let h = svc.create_render_target(
                session,
                GpuTextureDesc {
                    width,
                    height,
                    format,
                },
            )?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_BIND_GROUP => {
            if p.len() < 12 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let count = read_u32(p, 8)? as usize;
            if count == 0 || count > GPU_MAX_BIND_GROUP_ENTRIES || p.len() != 12 + count * 12 {
                return Err(GpuError::InvalidArgument);
            }
            let mut entries = Vec::with_capacity(count);
            for i in 0..count {
                let base = 12 + i * 12;
                let binding = read_u32(p, base)?;
                let kind = GpuBindEntryKind::from_u32(read_u32(p, base + 4)?)
                    .ok_or(GpuError::InvalidArgument)?;
                let handle = GpuHandle(read_u32(p, base + 8)?);
                entries.push(GpuBindGroupEntry {
                    binding,
                    kind,
                    handle,
                });
            }
            let h = svc.create_bind_group(session, &entries)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_BIND_GROUP_PIPELINE => {
            if p.len() < 24 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let desc = decode_pipeline_desc(&p[8..20])?;
            let count = read_u32(p, 20)? as usize;
            if count > GPU_MAX_BIND_GROUPS_PER_PIPELINE || p.len() != 24 + count * 4 {
                return Err(GpuError::InvalidArgument);
            }
            let mut bgs = Vec::with_capacity(count);
            for i in 0..count {
                bgs.push(GpuHandle(read_u32(p, 24 + i * 4)?));
            }
            let h = svc.create_bind_group_pipeline(session, desc, &bgs)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_COMPUTE_PIPELINE => {
            if p.len() < 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let shader = GpuHandle(read_u32(p, 8)?);
            let entry_len = read_u32(p, 12)? as usize;
            if entry_len > GPU_MAX_COMPUTE_ENTRY_BYTES || p.len() < 16 + entry_len + 4 {
                return Err(GpuError::InvalidArgument);
            }
            let entry = std::str::from_utf8(&p[16..16 + entry_len])
                .map_err(|_| GpuError::InvalidArgument)?;
            let bg_count_off = 16 + entry_len;
            let count = read_u32(p, bg_count_off)? as usize;
            if count > GPU_MAX_BIND_GROUPS_PER_PIPELINE || p.len() != bg_count_off + 4 + count * 4 {
                return Err(GpuError::InvalidArgument);
            }
            let mut bgs = Vec::with_capacity(count);
            for i in 0..count {
                bgs.push(GpuHandle(read_u32(p, bg_count_off + 4 + i * 4)?));
            }
            let h = svc.create_compute_pipeline(session, shader, entry, &bgs)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_SHADER => {
            if p.len() < 8 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let wgsl = std::str::from_utf8(&p[8..]).map_err(|_| GpuError::ShaderInvalid)?;
            let h = svc.create_shader(session, wgsl)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_PIPELINE => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let desc = decode_pipeline_desc(&p[8..20])?;
            let h = svc.create_pipeline(session, desc)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_SUBMIT_COMMANDS => {
            if p.len() < 8 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            svc.submit_commands(session, &p[8..])?;
            Ok(Vec::new())
        }
        OP_DESTROY_HANDLE => {
            if p.len() != 12 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            svc.destroy_handle(session, handle)?;
            Ok(Vec::new())
        }
        OP_RENDER_OFFSCREEN => {
            if p.len() != 16 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let width = read_u32(p, 8)?;
            let height = read_u32(p, 12)?;
            svc.render_session_offscreen(session, width, height)
        }
        OP_RENDER_OFFSCREEN_SHM => {
            #[cfg(target_os = "linux")]
            {
                if p.len() != 16 {
                    return Err(GpuError::InvalidArgument);
                }
                let session = SessionId(read_u64(p, 0)?);
                let width = read_u32(p, 8)?;
                let height = read_u32(p, 12)?;
                let expected = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or(GpuError::InvalidArgument)?;
                let shm = shm_child.ok_or(GpuError::InvalidArgument)?;
                if expected > shm.len() {
                    return Err(GpuError::InvalidArgument);
                }
                svc.render_session_offscreen_into(
                    session,
                    width,
                    height,
                    &mut shm.as_mut_slice()[..expected],
                )?;
                let mut reply = Vec::with_capacity(12);
                reply.extend_from_slice(&width.to_le_bytes());
                reply.extend_from_slice(&height.to_le_bytes());
                reply.extend_from_slice(&(expected as u32).to_le_bytes());
                Ok(reply)
            }
            #[cfg(not(target_os = "linux"))]
            {
                Err(GpuError::InvalidArgument)
            }
        }
        OP_CLOSE_SESSION => {
            if p.len() != 8 {
                return Err(GpuError::InvalidArgument);
            }
            svc.close_session(SessionId(read_u64(p, 0)?));
            Ok(Vec::new())
        }
        OP_SET_SESSION_LIMITS => {
            let (session, limits) = decode_session_limits_payload(p)?;
            svc.set_session_limits(session, limits)?;
            Ok(Vec::new())
        }
        OP_CLEAR_SESSION_LIMITS => {
            if p.len() != 8 {
                return Err(GpuError::InvalidArgument);
            }
            svc.clear_session_limits(SessionId(read_u64(p, 0)?));
            Ok(Vec::new())
        }
        OP_COMPLETE_INFLIGHT => {
            if p.len() != 8 {
                return Err(GpuError::InvalidArgument);
            }
            svc.complete_session_inflight(SessionId(read_u64(p, 0)?));
            Ok(Vec::new())
        }
        OP_CLEAR_ALL => {
            svc.clear_all();
            Ok(Vec::new())
        }
        _ => Err(GpuError::InvalidArgument),
    }
}

fn encode_session_limits_payload(session: SessionId, limits: &GpuLimits) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 * 8);
    out.extend_from_slice(&session.0.to_le_bytes());
    for val in [
        limits.max_buffer_bytes as u64,
        limits.max_session_vram_bytes as u64,
        limits.max_total_vram_bytes as u64,
        limits.max_buffers_per_session as u64,
        limits.max_shaders_per_session as u64,
        limits.max_pipelines_per_session as u64,
        limits.max_shader_bytes as u64,
        limits.max_cmd_bytes as u64,
        limits.max_draw_calls_per_frame as u64,
        limits.max_vertices_per_frame as u64,
        limits.max_compute_dispatches_per_frame as u64,
        limits.max_workgroups_per_dim as u64,
        limits.max_total_workgroups_per_frame,
    ] {
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

fn decode_session_limits_payload(p: &[u8]) -> Result<(SessionId, GpuLimits), GpuError> {
    if p.len() != 14 * 8 {
        return Err(GpuError::InvalidLimits);
    }
    let session = SessionId(read_u64(p, 0)?);
    let u = |idx: usize| read_u64(p, (idx + 1) * 8);
    let limits = GpuLimits::new(
        u(0)? as usize,
        u(1)? as usize,
        u(2)? as usize,
        u(3)? as usize,
        u(4)? as usize,
        u(5)? as usize,
        u(6)? as usize,
        u(7)? as usize,
        u(8)? as usize,
        u(9)? as u32,
    )?
    .with_compute_limits(u(10)? as usize, u(11)? as u32, u(12)?)?;
    Ok((session, limits))
}

fn encode_init_payload(limits: &GpuLimits, budget: &GpuExecutionBudget) -> Vec<u8> {
    let mut out = Vec::with_capacity(19 * 8);
    for val in [
        limits.max_buffer_bytes as u64,
        limits.max_session_vram_bytes as u64,
        limits.max_total_vram_bytes as u64,
        limits.max_buffers_per_session as u64,
        limits.max_shaders_per_session as u64,
        limits.max_pipelines_per_session as u64,
        limits.max_shader_bytes as u64,
        limits.max_cmd_bytes as u64,
        limits.max_draw_calls_per_frame as u64,
        limits.max_vertices_per_frame as u64,
        limits.max_compute_dispatches_per_frame as u64,
        limits.max_workgroups_per_dim as u64,
        limits.max_total_workgroups_per_frame,
        budget.max_shader_compiles_per_session as u64,
        budget.max_shader_compiles_global as u64,
        budget.max_command_submissions_per_session as u64,
        budget.max_inflight_per_session as u64,
        budget.max_inflight_global as u64,
        budget.watchdog_timeout_ms,
    ] {
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

fn decode_init_payload(p: &[u8]) -> Result<(GpuLimits, GpuExecutionBudget), GpuError> {
    if p.len() != 19 * 8 {
        return Err(GpuError::InvalidLimits);
    }
    let u = |idx: usize| read_u64(p, idx * 8);
    let limits = GpuLimits::new(
        u(0)? as usize,
        u(1)? as usize,
        u(2)? as usize,
        u(3)? as usize,
        u(4)? as usize,
        u(5)? as usize,
        u(6)? as usize,
        u(7)? as usize,
        u(8)? as usize,
        u(9)? as u32,
    )?
    .with_compute_limits(u(10)? as usize, u(11)? as u32, u(12)?)?;
    let budget = GpuExecutionBudget::new(
        u(13)? as usize,
        u(14)? as usize,
        u(15)? as usize,
        u(16)? as usize,
        u(17)? as usize,
        u(18)?,
    )?;
    Ok((limits, budget))
}

fn encode_pipeline_desc(out: &mut Vec<u8>, desc: GpuPipelineDesc) {
    out.extend_from_slice(&desc.shader.0.to_le_bytes());
    out.extend_from_slice(&(desc.vertex_layout as u32).to_le_bytes());
    let flags = u32::from(desc.depth_test)
        | (u32::from(desc.cull_back) << 1)
        | (u32::from(desc.alpha_blend) << 2)
        | (u32::from(desc.line_list) << 3);
    out.extend_from_slice(&flags.to_le_bytes());
}

fn decode_pipeline_desc(p: &[u8]) -> Result<GpuPipelineDesc, GpuError> {
    let shader = GpuHandle(read_u32(p, 0)?);
    let vertex_layout =
        GpuVertexLayout::from_u32(read_u32(p, 4)?).ok_or(GpuError::InvalidArgument)?;
    let flags = read_u32(p, 8)?;
    if flags & !0b1111 != 0 {
        return Err(GpuError::InvalidArgument);
    }
    Ok(GpuPipelineDesc {
        shader,
        vertex_layout,
        depth_test: flags & 1 != 0,
        cull_back: flags & 2 != 0,
        alpha_blend: flags & 4 != 0,
        line_list: flags & 8 != 0,
    })
}

fn decode_handle(p: &[u8]) -> Result<GpuHandle, GpuError> {
    if p.len() != 4 {
        return Err(GpuError::DeviceUnavailable);
    }
    let raw = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
    if raw == 0 {
        return Err(GpuError::DeviceUnavailable);
    }
    Ok(GpuHandle(raw))
}

fn read_u32(p: &[u8], off: usize) -> Result<u32, GpuError> {
    let s = p.get(off..off + 4).ok_or(GpuError::InvalidArgument)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64(p: &[u8], off: usize) -> Result<u64, GpuError> {
    let s = p.get(off..off + 8).ok_or(GpuError::InvalidArgument)?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn encode_gpu_error(err: GpuError) -> u8 {
    match err {
        GpuError::Unavailable => 1,
        GpuError::InvalidLimits => 2,
        GpuError::InvalidArgument => 3,
        GpuError::InvalidHandle => 4,
        GpuError::PermissionDenied => 5,
        GpuError::QuotaExceeded => 6,
        GpuError::ShaderInvalid => 7,
        GpuError::MalformedCommandStream => 8,
        GpuError::DeviceUnavailable => 9,
        GpuError::RenderFailed => 10,
        GpuError::TimedOut => 11,
    }
}

fn decode_gpu_error(code: u8) -> GpuError {
    match code {
        1 => GpuError::Unavailable,
        2 => GpuError::InvalidLimits,
        3 => GpuError::InvalidArgument,
        4 => GpuError::InvalidHandle,
        5 => GpuError::PermissionDenied,
        6 => GpuError::QuotaExceeded,
        7 => GpuError::ShaderInvalid,
        8 => GpuError::MalformedCommandStream,
        9 => GpuError::DeviceUnavailable,
        10 => GpuError::RenderFailed,
        11 => GpuError::TimedOut,
        _ => GpuError::DeviceUnavailable,
    }
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let res = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if res < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn poll_fd(fd: RawFd, events: i16, deadline: Instant) -> Result<(), GpuError> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(GpuError::TimedOut);
        }
        let rem = deadline - now;
        let timeout_ms = rem.as_millis().min(i32::MAX as u128).max(1) as i32;
        let mut pfd = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 {
            return Ok(());
        }
        if rc == 0 {
            return Err(GpuError::TimedOut);
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(GpuError::DeviceUnavailable);
        }
    }
}

fn write_all_deadline(fd: RawFd, mut buf: &[u8], deadline: Instant) -> Result<(), GpuError> {
    while !buf.is_empty() {
        let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
        if n > 0 {
            buf = &buf[n as usize..];
            continue;
        }
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if err.kind() == io::ErrorKind::WouldBlock {
                poll_fd(fd, libc::POLLOUT, deadline)?;
                continue;
            }
        }
        return Err(GpuError::DeviceUnavailable);
    }
    Ok(())
}

fn read_exact_deadline(fd: RawFd, mut buf: &mut [u8], deadline: Instant) -> Result<(), GpuError> {
    while !buf.is_empty() {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            buf = &mut buf[n as usize..];
            continue;
        }
        if n == 0 {
            return Err(GpuError::DeviceUnavailable);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if err.kind() == io::ErrorKind::WouldBlock {
            poll_fd(fd, libc::POLLIN, deadline)?;
            continue;
        }
        return Err(GpuError::DeviceUnavailable);
    }
    Ok(())
}

fn read_exact_blocking(fd: RawFd, mut buf: &mut [u8]) -> io::Result<bool> {
    let mut read_any = false;
    while !buf.is_empty() {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            read_any = true;
            buf = &mut buf[n as usize..];
            continue;
        }
        if n == 0 {
            return if !read_any {
                Ok(false)
            } else {
                Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof"))
            };
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
    Ok(true)
}

fn write_reply(fd: RawFd, op: u16, corr: u64, payload: &[u8]) -> io::Result<()> {
    let mut header = [0u8; IPC_HEADER_LEN];
    header[0..2].copy_from_slice(&IPC_VERSION.to_le_bytes());
    header[2..4].copy_from_slice(&op.to_le_bytes());
    header[4..12].copy_from_slice(&corr.to_le_bytes());
    header[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    write_all_blocking(fd, &header)?;
    if !payload.is_empty() {
        write_all_blocking(fd, payload)?;
    }
    Ok(())
}

fn write_all_blocking(fd: RawFd, mut buf: &[u8]) -> io::Result<()> {
    while !buf.is_empty() {
        let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
        if n > 0 {
            buf = &buf[n as usize..];
            continue;
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn send_fd_blocking(sock_fd: RawFd, fd_to_send: RawFd) -> io::Result<()> {
    let marker = [0xFDu8];
    let mut iov = libc::iovec {
        iov_base: marker.as_ptr() as *mut libc::c_void,
        iov_len: marker.len(),
    };
    let cmsg_space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize };
    let mut cmsg_buf = vec![0u64; cmsg_space.div_ceil(8)];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast();
    msg.msg_controllen = cmsg_space;

    unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as usize;
        std::ptr::copy_nonoverlapping(
            &fd_to_send as *const RawFd as *const u8,
            libc::CMSG_DATA(cmsg),
            std::mem::size_of::<RawFd>(),
        );
    }

    loop {
        let n = unsafe { libc::sendmsg(sock_fd, &msg, 0) };
        if n > 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
}

#[cfg(target_os = "linux")]
fn recv_fd_deadline(
    sock_fd: RawFd,
    deadline: Instant,
) -> Result<std::os::unix::io::OwnedFd, GpuError> {
    use std::os::unix::io::FromRawFd;
    let mut marker = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: marker.as_mut_ptr().cast(),
        iov_len: marker.len(),
    };
    let cmsg_space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize };
    let mut cmsg_buf = vec![0u64; cmsg_space.div_ceil(8)];
    loop {
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cmsg_buf.as_mut_ptr().cast();
        msg.msg_controllen = cmsg_space;

        let n = unsafe { libc::recvmsg(sock_fd, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if n > 0 {
            if marker[0] != 0xFD {
                return Err(GpuError::DeviceUnavailable);
            }
            unsafe {
                let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
                while !cmsg.is_null() {
                    if (*cmsg).cmsg_level == libc::SOL_SOCKET
                        && (*cmsg).cmsg_type == libc::SCM_RIGHTS
                    {
                        let mut raw_fd: RawFd = -1;
                        std::ptr::copy_nonoverlapping(
                            libc::CMSG_DATA(cmsg),
                            &mut raw_fd as *mut RawFd as *mut u8,
                            std::mem::size_of::<RawFd>(),
                        );
                        if raw_fd >= 0 {
                            return Ok(std::os::unix::io::OwnedFd::from_raw_fd(raw_fd));
                        }
                    }
                    cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
                }
            }
            return Err(GpuError::DeviceUnavailable);
        }
        if n == 0 {
            return Err(GpuError::DeviceUnavailable);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            poll_fd(sock_fd, libc::POLLIN, deadline)?;
            continue;
        }
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(GpuError::DeviceUnavailable);
    }
}

#[cfg(target_os = "linux")]
mod shm {
    use super::{GPU_SHM_BYTES, GPU_SHM_FD, GPU_UPLOAD_SHM_BYTES, GPU_UPLOAD_SHM_FD, GpuError};
    use std::io;
    use std::os::unix::io::RawFd;
    use std::ptr;

    const REQUIRED_SEALS: libc::c_int = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

    pub(super) struct GpuShmParent {
        fd: RawFd,
        ptr: *mut u8,
        len: usize,
    }

    // SAFETY: `GpuShmParent` solo se usa bajo `&mut ProcessGpuService`; el mapeo es `PROT_READ`.
    unsafe impl Send for GpuShmParent {}

    impl GpuShmParent {
        pub(super) fn new(len: usize) -> io::Result<Self> {
            let fd = unsafe {
                libc::memfd_create(
                    c"wasos-gpu-frame".as_ptr(),
                    libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            if unsafe { libc::ftruncate(fd, len as libc::off_t) } < 0 {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, REQUIRED_SEALS) } < 0 {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    fd,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            Ok(Self {
                fd,
                ptr: ptr.cast::<u8>(),
                len,
            })
        }

        pub(super) fn raw_fd(&self) -> RawFd {
            self.fd
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }

        /// Lectura volátil defensiva: segura frente a un hijo hostil que escriba concurrentemente.
        pub(super) fn read_volatile_vec(&self, byte_len: usize) -> Result<Vec<u8>, GpuError> {
            if byte_len > self.len {
                return Err(GpuError::DeviceUnavailable);
            }
            let mut out = vec![0u8; byte_len];
            let chunks = byte_len / 8;
            let rem = byte_len % 8;
            // SAFETY: `self.ptr` apunta a `self.len` bytes sellados (`PROT_READ`), `byte_len <= self.len`.
            unsafe {
                let src_u64 = self.ptr.cast::<u64>();
                let dst_u64 = out.as_mut_ptr().cast::<u64>();
                for i in 0..chunks {
                    let word = ptr::read_volatile(src_u64.add(i));
                    ptr::write_unaligned(dst_u64.add(i), word);
                }
                let base = chunks * 8;
                for i in 0..rem {
                    let b = ptr::read_volatile(self.ptr.add(base + i));
                    out[base + i] = b;
                }
            }
            Ok(out)
        }
    }

    impl Drop for GpuShmParent {
        fn drop(&mut self) {
            unsafe {
                if !self.ptr.is_null() {
                    let _ = libc::munmap(self.ptr.cast(), self.len);
                }
                if self.fd >= 0 {
                    let _ = libc::close(self.fd);
                }
            }
        }
    }

    pub(super) struct GpuShmChild {
        fd: RawFd,
        ptr: *mut u8,
        len: usize,
    }

    impl GpuShmChild {
        pub(super) fn adopt_from_fd3() -> Option<Self> {
            Self::adopt_from_fd(GPU_SHM_FD, GPU_SHM_BYTES)
        }

        pub(super) fn adopt_from_fd(fd: RawFd, expected_len: usize) -> Option<Self> {
            let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
            if seals < 0 || (seals & REQUIRED_SEALS) != REQUIRED_SEALS {
                return None;
            }
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstat(fd, &mut st) } < 0 {
                return None;
            }
            if st.st_size < 0 || (st.st_size as usize) != expected_len {
                return None;
            }
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    expected_len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return None;
            }
            Some(Self {
                fd,
                ptr: ptr.cast::<u8>(),
                len: expected_len,
            })
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }

        pub(super) fn as_mut_slice(&mut self) -> &mut [u8] {
            // SAFETY: El subproceso `--gpu-child` es el único escritor del mapeo mientras atiende
            // de forma síncrona el RPC `OP_RENDER_OFFSCREEN_SHM`.
            unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
        }
    }

    impl Drop for GpuShmChild {
        fn drop(&mut self) {
            unsafe {
                if !self.ptr.is_null() {
                    let _ = libc::munmap(self.ptr.cast(), self.len);
                }
                if self.fd >= 0 {
                    let _ = libc::close(self.fd);
                }
            }
        }
    }

    /// Canal `memfd` sellado y unidireccional (host `PROT_READ|PROT_WRITE` → hijo `PROT_READ`)
    /// para subir planos Y/U/V y texturas a `--gpu-child` sin serializar megabytes por socket.
    pub(super) struct GpuShmUploadParent {
        fd: RawFd,
        ptr: *mut u8,
        len: usize,
    }

    // SAFETY: `GpuShmUploadParent` solo se usa bajo `&mut GpuProcessService`.
    unsafe impl Send for GpuShmUploadParent {}

    impl GpuShmUploadParent {
        pub(super) fn new(len: usize) -> io::Result<Self> {
            let fd = unsafe {
                libc::memfd_create(
                    c"wasos-gpu-upload".as_ptr(),
                    libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            if unsafe { libc::ftruncate(fd, len as libc::off_t) } < 0 {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, REQUIRED_SEALS) } < 0 {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            Ok(Self {
                fd,
                ptr: ptr.cast::<u8>(),
                len,
            })
        }

        pub(super) fn raw_fd(&self) -> RawFd {
            self.fd
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }

        pub(super) fn write_slice(&mut self, data: &[u8]) -> Result<(), GpuError> {
            if data.len() > self.len {
                return Err(GpuError::InvalidArgument);
            }
            // SAFETY: `self.ptr` mapea `self.len` bytes RW sellados; el hijo solo tiene `PROT_READ`
            // y atiende RPC síncronos uno a uno.
            unsafe {
                ptr::copy_nonoverlapping(data.as_ptr(), self.ptr, data.len());
            }
            Ok(())
        }
    }

    impl Drop for GpuShmUploadParent {
        fn drop(&mut self) {
            unsafe {
                if !self.ptr.is_null() {
                    let _ = libc::munmap(self.ptr.cast(), self.len);
                }
                if self.fd >= 0 {
                    let _ = libc::close(self.fd);
                }
            }
        }
    }

    pub(super) struct GpuShmUploadChild {
        fd: RawFd,
        ptr: *const u8,
        len: usize,
    }

    impl GpuShmUploadChild {
        pub(super) fn adopt_from_fd4() -> Option<Self> {
            Self::adopt_from_fd(GPU_UPLOAD_SHM_FD, GPU_UPLOAD_SHM_BYTES)
        }

        pub(super) fn adopt_from_fd(fd: RawFd, expected_len: usize) -> Option<Self> {
            let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
            if seals < 0 || (seals & REQUIRED_SEALS) != REQUIRED_SEALS {
                return None;
            }
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstat(fd, &mut st) } < 0 {
                return None;
            }
            if st.st_size < 0 || (st.st_size as usize) < expected_len {
                return None;
            }
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    expected_len,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    fd,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return None;
            }
            Some(Self {
                fd,
                ptr: ptr.cast::<u8>(),
                len: expected_len,
            })
        }

        pub(super) fn slice(&self, byte_len: usize) -> Result<&[u8], GpuError> {
            if byte_len > self.len {
                return Err(GpuError::InvalidArgument);
            }
            // SAFETY: `self.ptr` apunta a `self.len` bytes sellados (`PROT_READ`).
            Ok(unsafe { std::slice::from_raw_parts(self.ptr, byte_len) })
        }
    }

    impl Drop for GpuShmUploadChild {
        fn drop(&mut self) {
            unsafe {
                if !self.ptr.is_null() {
                    let _ = libc::munmap(self.ptr.cast_mut().cast(), self.len);
                }
                if self.fd >= 0 {
                    let _ = libc::close(self.fd);
                }
            }
        }
    }
}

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
