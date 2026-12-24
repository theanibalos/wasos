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
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};
use wasos_protocol::{
    GpuBridge, GpuBufferUsage, GpuError, GpuExecutionBudget, GpuHandle, GpuLimits, GpuPipelineDesc,
    GpuTextureDesc, GpuTextureFormat, GpuVertexLayout, Provider, SessionId,
};

pub const GPU_PROCESS_PROVIDER_ID: u64 = 22;

const IPC_VERSION: u16 = 1;
const IPC_HEADER_LEN: usize = 16;
const IPC_MAX_PAYLOAD: usize = 32 * 1024 * 1024;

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

const OP_REPLY_OK: u16 = 0x8000;
const OP_REPLY_ERR: u16 = 0x8001;

const ALLOWED_ENV_VARS: &[&str] = &[
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "MESA_VK_DEVICE_SELECT",
    "XDG_RUNTIME_DIR",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "LIBGL_ALWAYS_SOFTWARE",
    "LP_NUM_THREADS",
    "HOME",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandleKind {
    Buffer { size: usize },
    Texture { size: usize },
    Shader,
    Pipeline,
}

#[derive(Default)]
struct ProcSessionCounts {
    vram_bytes: usize,
    buffers: usize,
    textures: usize,
    shaders: usize,
    pipelines: usize,
    shader_compiles: usize,
    command_submissions: usize,
    inflight_work: usize,
}

struct GpuChildProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
}

impl GpuChildProcess {
    fn spawn(program: &PathBuf, args: &[String]) -> Result<Self, GpuError> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for key in ALLOWED_ENV_VARS {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        let mut child = cmd.spawn().map_err(|_| GpuError::DeviceUnavailable)?;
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

        write_all_deadline(self.stdin.as_raw_fd(), &header, deadline)?;
        if !payload.is_empty() {
            write_all_deadline(self.stdin.as_raw_fd(), payload, deadline)?;
        }

        let mut resp_header = [0u8; IPC_HEADER_LEN];
        read_exact_deadline(self.stdout.as_raw_fd(), &mut resp_header, deadline)?;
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
            read_exact_deadline(self.stdout.as_raw_fd(), &mut resp_payload, deadline)?;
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
    limits: GpuLimits,
    budget: GpuExecutionBudget,
    child: Option<GpuChildProcess>,
    failed: bool,
    next_corr: u64,
    session_counts: BTreeMap<u64, ProcSessionCounts>,
    handles: BTreeMap<u32, (SessionId, HandleKind)>,
    total_vram_bytes: usize,
    active_buffers: usize,
    active_shaders: usize,
    active_pipelines: usize,
    total_shader_compiles: usize,
    total_command_submissions: usize,
    total_inflight_work: usize,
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

impl ProcessGpuService {
    pub fn new(
        program: PathBuf,
        args: Vec<String>,
        limits: GpuLimits,
        budget: GpuExecutionBudget,
    ) -> Result<Self, GpuError> {
        let validated_limits = GpuLimits::new(
            limits.max_buffer_bytes,
            limits.max_session_vram_bytes,
            limits.max_total_vram_bytes,
            limits.max_buffers_per_session,
            limits.max_shaders_per_session,
            limits.max_pipelines_per_session,
            limits.max_shader_bytes,
            limits.max_cmd_bytes,
            limits.max_draw_calls_per_frame,
            limits.max_vertices_per_frame,
        )?;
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
            limits: validated_limits,
            budget: validated_budget,
            child: None,
            failed: false,
            next_corr: 1,
            session_counts: BTreeMap::new(),
            handles: BTreeMap::new(),
            total_vram_bytes: 0,
            active_buffers: 0,
            active_shaders: 0,
            active_pipelines: 0,
            total_shader_compiles: 0,
            total_command_submissions: 0,
            total_inflight_work: 0,
        })
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(GpuChildProcess::pid)
    }

    pub fn total_vram_bytes(&self) -> usize {
        self.total_vram_bytes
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
        let mut child = GpuChildProcess::spawn(&self.program, &self.args)?;
        let corr = self.next_corr();
        let deadline = Instant::now() + Duration::from_millis(self.budget.watchdog_timeout_ms);
        let init_payload = encode_init_payload(&self.limits, &self.budget);
        match child.exchange(OP_INIT, corr, &init_payload, deadline) {
            Ok(Ok(_)) => {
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
        match child.exchange(op, corr, payload, deadline) {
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

    pub fn render_session_offscreen(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(GpuError::InvalidArgument);
        }
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());
        let resp = self.call(OP_RENDER_OFFSCREEN, &payload)?;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(GpuError::RenderFailed)?;
        if resp.len() != expected {
            return Err(GpuError::DeviceUnavailable);
        }
        if let Some(c) = self.session_counts.get_mut(&session.0)
            && c.inflight_work > 0
        {
            self.total_inflight_work = self.total_inflight_work.saturating_sub(c.inflight_work);
            c.inflight_work = 0;
        }
        Ok(resp)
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
        self.handles.retain(|_, (owner, _)| *owner != session);
        if self.child.is_some() {
            let _ = self.call(OP_CLOSE_SESSION, &session.0.to_le_bytes());
        }
    }

    pub fn clear_all(&mut self) {
        self.reset_tracking();
        if self.child.is_some() {
            let _ = self.call(OP_CLEAR_ALL, &[]);
        }
    }
}

impl GpuBridge for ProcessGpuService {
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
        if aligned > self.limits.max_buffer_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let cur = self.session_counts.get(&session.0);
        let cur_buffers = cur.map_or(0, |c| c.buffers + c.textures);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        if cur_buffers >= self.limits.max_buffers_per_session
            || cur_vram
                .checked_add(aligned)
                .is_none_or(|v| v > self.limits.max_session_vram_bytes)
            || self
                .total_vram_bytes
                .checked_add(aligned)
                .is_none_or(|v| v > self.limits.max_total_vram_bytes)
        {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&(usage as u32).to_le_bytes());
        payload.extend_from_slice(&(size as u64).to_le_bytes());
        let resp = self.call(OP_CREATE_BUFFER, &payload)?;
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
        let _ = self.call(OP_WRITE_BUFFER, &payload)?;
        Ok(())
    }

    fn create_texture(
        &mut self,
        session: SessionId,
        desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        let cur = self.session_counts.get(&session.0);
        let cur_vram = cur.map_or(0, |c| c.vram_bytes);
        let cur_count = cur.map_or(0, |c| c.buffers + c.textures);
        if cur_count >= self.limits.max_buffers_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let bytes = desc.vram_bytes(&self.limits, cur_vram, self.total_vram_bytes)?;
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&desc.width.to_le_bytes());
        payload.extend_from_slice(&desc.height.to_le_bytes());
        payload.extend_from_slice(&(desc.format as u32).to_le_bytes());
        let resp = self.call(OP_CREATE_TEXTURE, &payload)?;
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
        let mut payload = Vec::with_capacity(16 + data.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(&handle.0.to_le_bytes());
        payload.extend_from_slice(&bytes_per_row.to_le_bytes());
        payload.extend_from_slice(data);
        let _ = self.call(OP_WRITE_TEXTURE, &payload)?;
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
        let resp = self.call(OP_CREATE_TEXTURE_PIPELINE, &payload)?;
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
        if wgsl.len() > self.limits.max_shader_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.shaders) >= self.limits.max_shaders_per_session
            || cur.map_or(0, |c| c.shader_compiles) >= self.budget.max_shader_compiles_per_session
            || self.total_shader_compiles >= self.budget.max_shader_compiles_global
        {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(8 + wgsl.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(wgsl.as_bytes());
        let resp = self.call(OP_CREATE_SHADER, &payload)?;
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
        let cur = self.session_counts.get(&session.0);
        if cur.map_or(0, |c| c.pipelines) >= self.limits.max_pipelines_per_session {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(20);
        payload.extend_from_slice(&session.0.to_le_bytes());
        encode_pipeline_desc(&mut payload, desc);
        let resp = self.call(OP_CREATE_PIPELINE, &payload)?;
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
        if cmd_bytes.len() > self.limits.max_cmd_bytes {
            return Err(GpuError::QuotaExceeded);
        }
        let mut payload = Vec::with_capacity(8 + cmd_bytes.len());
        payload.extend_from_slice(&session.0.to_le_bytes());
        payload.extend_from_slice(cmd_bytes);
        let _ = self.call(OP_SUBMIT_COMMANDS, &payload)?;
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
            }
        }
        Ok(())
    }
}

/// Bucle principal del proceso auxiliar `--gpu-child`.
pub fn run_gpu_child_stdio() -> ExitCode {
    harden_gpu_child();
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

        if ver != IPC_VERSION || corr == 0 || len > IPC_MAX_PAYLOAD {
            return ExitCode::FAILURE;
        }
        let mut payload = vec![0u8; len];
        if len > 0 && read_exact_blocking(stdin_fd, &mut payload).ok() != Some(true) {
            return ExitCode::FAILURE;
        }

        if op == OP_SHUTDOWN {
            if let Some(svc) = service.as_mut() {
                svc.clear_all();
            }
            let _ = write_reply(stdout_fd, OP_REPLY_OK, corr, &[]);
            return ExitCode::SUCCESS;
        }

        let result: Result<Vec<u8>, GpuError> = match op {
            OP_INIT => match decode_init_payload(&payload) {
                Ok((limits, budget)) => {
                    GpuService::with_limits_and_budget(limits, budget).map(|svc| {
                        service = Some(svc);
                        Vec::new()
                    })
                }
                Err(err) => Err(err),
            },
            _ => match service.as_mut() {
                Some(svc) => handle_child_op(svc, op, &payload),
                None => Err(GpuError::DeviceUnavailable),
            },
        };

        let write_ok = match result {
            Ok(data) => write_reply(stdout_fd, OP_REPLY_OK, corr, &data),
            Err(err) => write_reply(stdout_fd, OP_REPLY_ERR, corr, &[encode_gpu_error(err)]),
        };
        if write_ok.is_err() {
            return ExitCode::FAILURE;
        }
    }
}

fn handle_child_op(svc: &mut GpuService, op: u16, p: &[u8]) -> Result<Vec<u8>, GpuError> {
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
        OP_CLOSE_SESSION => {
            if p.len() != 8 {
                return Err(GpuError::InvalidArgument);
            }
            svc.close_session(SessionId(read_u64(p, 0)?));
            Ok(Vec::new())
        }
        OP_CLEAR_ALL => {
            svc.clear_all();
            Ok(Vec::new())
        }
        _ => Err(GpuError::InvalidArgument),
    }
}

fn harden_gpu_child() {
    #[cfg(target_os = "linux")]
    unsafe {
        let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
        let _ = libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        let _ = libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
        let core_zero = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let _ = libc::setrlimit(libc::RLIMIT_CORE, &core_zero);
        let _ = libc::syscall(libc::SYS_close_range, 3usize, u32::MAX as usize, 0usize);
    }
}

fn encode_init_payload(limits: &GpuLimits, budget: &GpuExecutionBudget) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 * 8);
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
    if p.len() != 16 * 8 {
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
    )?;
    let budget = GpuExecutionBudget::new(
        u(10)? as usize,
        u(11)? as usize,
        u(12)? as usize,
        u(13)? as usize,
        u(14)? as usize,
        u(15)?,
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
