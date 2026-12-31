//! Servicio GPU 3D acelerado por hardware (`wgpu 31` Vulkan + validación Naga WGSL).

mod bridge;
mod commands;
#[cfg(target_os = "linux")]
mod dmabuf;
mod pipeline;
mod present;
pub mod preview;
mod process;
mod readback;
mod sandbox;
mod texture;
mod uploads;

pub(crate) use commands::encode_session_pass;
#[cfg(debug_assertions)]
pub use process::GpuReplyStats;
pub use process::{GPU_PROCESS_PROVIDER_ID, ProcessGpuService, run_gpu_child_stdio};
#[cfg(test)]
mod texture_tests;

use present::{WindowPresenter, create_surface_from_native};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use wasos_protocol::{
    GpuBindEntryKind, GpuBufferUsage, GpuCommand, GpuCompletionStatus, GpuDeviceCaps,
    GpuEffectiveCaps, GpuError, GpuExecutionBudget, GpuHandle, GpuLimits, GpuPipelineDesc,
    GpuVertexLayout, NativeWindowHandle, Provider, SessionId,
};

pub const GPU_PROVIDER_ID: u64 = 17;
pub const GPU_ADAPTER_ENV: &str = "WASOS_GPU_ADAPTER";
const MAX_GPU_ADAPTER_INDEX: usize = 63;
const MAX_GPU_ADAPTER_SPEC_LEN: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuAdapterSelector {
    Auto,
    Performance,
    Eco,
    Index(usize),
    VendorDevice { vendor: u32, device: u32 },
    Name(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuAdapterSummary {
    pub index: usize,
    pub vendor: u32,
    pub device: u32,
    pub device_type: wgpu::DeviceType,
    pub backend: wgpu::Backend,
    pub name: String,
    pub driver: String,
}

impl GpuAdapterSelector {
    pub fn canonical(&self) -> Option<String> {
        match self {
            Self::Auto => None,
            Self::Performance => Some("performance".into()),
            Self::Eco => Some("eco".into()),
            Self::Index(i) => Some(format!("index:{i}")),
            Self::VendorDevice { vendor, device } => Some(format!("{vendor:04x}:{device:04x}")),
            Self::Name(needle) => Some(format!("name:{needle}")),
        }
    }

    // Solo los perfiles físicos cambian el orden de enumeración de Vulkan.
    fn hardware_rank(&self, kind: wgpu::DeviceType) -> Option<u8> {
        use wgpu::DeviceType::{DiscreteGpu, IntegratedGpu};
        match (self, kind) {
            (Self::Performance, DiscreteGpu) | (Self::Eco, IntegratedGpu) => Some(0),
            (Self::Performance, IntegratedGpu) | (Self::Eco, DiscreteGpu) => Some(1),
            _ => None,
        }
    }

    pub fn matches(&self, index: usize, info: &wgpu::AdapterInfo) -> bool {
        match self {
            Self::Auto => true,
            Self::Performance | Self::Eco => self.hardware_rank(info.device_type).is_some(),
            Self::Index(target) => index == *target,
            Self::VendorDevice { vendor, device } => {
                info.vendor == *vendor && info.device == *device
            }
            Self::Name(needle) => info
                .name
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase()),
        }
    }
}

fn parse_hex_u32(raw: &str) -> Result<u32, GpuError> {
    if !(4..=8).contains(&raw.len()) || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(GpuError::InvalidArgument);
    }
    u32::from_str_radix(raw, 16).map_err(|_| GpuError::InvalidArgument)
}

fn parse_vendor_device(raw: &str) -> Result<GpuAdapterSelector, GpuError> {
    let (v, d) = raw.split_once(':').ok_or(GpuError::InvalidArgument)?;
    let vendor = parse_hex_u32(v)?;
    let device = parse_hex_u32(d)?;
    if vendor == 0 {
        return Err(GpuError::InvalidArgument);
    }
    Ok(GpuAdapterSelector::VendorDevice { vendor, device })
}

pub fn parse_adapter_selector(raw: &str) -> Result<GpuAdapterSelector, GpuError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok(GpuAdapterSelector::Auto);
    }
    if trimmed.len() > MAX_GPU_ADAPTER_SPEC_LEN
        || trimmed.chars().any(|c| c.is_control() || c == ';')
    {
        return Err(GpuError::InvalidArgument);
    }
    if trimmed.eq_ignore_ascii_case("performance") {
        return Ok(GpuAdapterSelector::Performance);
    }
    if trimmed.eq_ignore_ascii_case("eco") {
        return Ok(GpuAdapterSelector::Eco);
    }
    if let Some((prefix, value)) = trimmed.split_once(':') {
        let lower = prefix.to_ascii_lowercase();
        if lower == "index" {
            let idx = value
                .trim()
                .parse::<usize>()
                .map_err(|_| GpuError::InvalidArgument)?;
            if idx > MAX_GPU_ADAPTER_INDEX {
                return Err(GpuError::InvalidArgument);
            }
            return Ok(GpuAdapterSelector::Index(idx));
        }
        if lower == "id" {
            return parse_vendor_device(value.trim());
        }
        if lower == "name" {
            let needle = value.trim();
            if needle.is_empty() {
                return Err(GpuError::InvalidArgument);
            }
            return Ok(GpuAdapterSelector::Name(needle.to_owned()));
        }
        if trimmed.split_once(':').is_some_and(|(a, b)| {
            (4..=8).contains(&a.len())
                && (4..=8).contains(&b.len())
                && a.bytes().all(|c| c.is_ascii_hexdigit())
                && b.bytes().all(|c| c.is_ascii_hexdigit())
        }) {
            return parse_vendor_device(trimmed);
        }
        return Err(GpuError::InvalidArgument);
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let idx = trimmed
            .parse::<usize>()
            .map_err(|_| GpuError::InvalidArgument)?;
        if idx > MAX_GPU_ADAPTER_INDEX {
            return Err(GpuError::InvalidArgument);
        }
        return Ok(GpuAdapterSelector::Index(idx));
    }
    Err(GpuError::InvalidArgument)
}

pub fn validate_gpu_adapter(raw: &str) -> Result<Option<String>, GpuError> {
    Ok(parse_adapter_selector(raw)?.canonical())
}

pub(crate) fn env_adapter_selector() -> Result<GpuAdapterSelector, GpuError> {
    match std::env::var_os(GPU_ADAPTER_ENV) {
        None => Ok(GpuAdapterSelector::Auto),
        Some(raw) => {
            let text = raw.to_str().ok_or(GpuError::InvalidArgument)?;
            parse_adapter_selector(text)
        }
    }
}

pub fn list_gpu_adapters_confined() -> Result<Vec<GpuAdapterSummary>, GpuError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let conf = crate::sandbox::harden_gpu_child(false, false);
        if !conf.is_strictly_confined() {
            return Err(GpuError::DeviceUnavailable);
        }
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = crate::sandbox::harden_gpu_child(false, false);
    }
    list_gpu_adapters()
}

pub fn list_gpu_adapters() -> Result<Vec<GpuAdapterSummary>, GpuError> {
    let instance = create_vulkan_instance();
    let adapters = block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    Ok(adapters
        .into_iter()
        .enumerate()
        .map(|(index, adapter)| {
            let info = adapter.get_info();
            GpuAdapterSummary {
                index,
                vendor: info.vendor,
                device: info.device,
                device_type: info.device_type,
                backend: info.backend,
                name: info.name,
                driver: info.driver,
            }
        })
        .collect())
}

struct ThreadWaker(thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

pub(crate) fn block_on<F: Future>(fut: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut pinned = std::pin::pin!(fut);
    loop {
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(val) => return val,
            Poll::Pending => thread::park(),
        }
    }
}

pub(crate) struct GpuBufferResource {
    pub(crate) owner: SessionId,
    pub(crate) usage: GpuBufferUsage,
    pub(crate) size: usize,
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) uniform_bind_group: Option<wgpu::BindGroup>,
}

pub(crate) struct GpuShaderResource {
    pub(crate) owner: SessionId,
    pub(crate) module: wgpu::ShaderModule,
}

pub(crate) struct GpuPipelineResource {
    pub(crate) owner: SessionId,
    pub(crate) layout: GpuVertexLayout,
    pub(crate) pipeline: wgpu::RenderPipeline,
    pub(crate) textures: Option<texture::TextureBindings>,
    pub(crate) bgl_signatures: Vec<Vec<(u32, GpuBindEntryKind)>>,
}

pub(crate) struct GpuBindGroupResource {
    pub(crate) owner: SessionId,
    pub(crate) bgl: wgpu::BindGroupLayout,
    pub(crate) group: wgpu::BindGroup,
    pub(crate) signature: Vec<(u32, GpuBindEntryKind)>,
    pub(crate) buffers: Vec<GpuHandle>,
    pub(crate) writable_buffers: Vec<GpuHandle>,
    pub(crate) textures: Vec<GpuHandle>,
}

pub(crate) struct GpuComputePipelineResource {
    pub(crate) owner: SessionId,
    pub(crate) pipeline: wgpu::ComputePipeline,
    pub(crate) bgl_signatures: Vec<Vec<(u32, GpuBindEntryKind)>>,
}

pub(crate) struct OffscreenTargets {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) color_tex: wgpu::Texture,
    pub(crate) color_view: wgpu::TextureView,
    pub(crate) _depth_tex: wgpu::Texture,
    pub(crate) depth_view: wgpu::TextureView,
    /// Reservado de forma perezosa solo cuando se solicita lectura a CPU (`offscreen`).
    pub(crate) readback_buf: Option<wgpu::Buffer>,
    pub(crate) padded_row: u32,
    pub(crate) readback_size: u64,
}

pub(crate) struct GpuDeviceState {
    _instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    uniform_bgl: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    textures: BTreeMap<u32, texture::Texture>,
    buffers: BTreeMap<u32, GpuBufferResource>,
    shaders: BTreeMap<u32, GpuShaderResource>,
    pipelines: BTreeMap<u32, GpuPipelineResource>,
    bind_groups: BTreeMap<u32, GpuBindGroupResource>,
    compute_pipelines: BTreeMap<u32, GpuComputePipelineResource>,
    device_caps: GpuDeviceCaps,
    physical_vram_bytes: u64,
    offscreen_depth_cache: BTreeMap<(u32, u32), (wgpu::Texture, wgpu::TextureView)>,
    offscreen: Option<OffscreenTargets>,
    #[cfg(target_os = "linux")]
    dmabuf: Option<dmabuf::DmabufExportTarget>,
}

/// El índice de propietarios distingue una consulta ajena de un ID caducado.
/// Los recorridos de presentación y retirada se limitan a una sola sesión.
struct Tickets<T> {
    owners: BTreeMap<u64, u64>,
    sessions: BTreeMap<u64, BTreeMap<u64, T>>,
}

impl<T> Tickets<T> {
    fn new() -> Self {
        Self {
            owners: BTreeMap::new(),
            sessions: BTreeMap::new(),
        }
    }

    fn full(&self, session: SessionId, budget: GpuExecutionBudget) -> bool {
        self.owners.len() >= budget.max_inflight_global
            || self.sessions.get(&session.0).map_or(0, BTreeMap::len)
                >= budget.max_inflight_per_session
    }

    fn insert(&mut self, session: SessionId, id: u64, ticket: T) {
        self.owners.insert(id, session.0);
        self.sessions
            .entry(session.0)
            .or_default()
            .insert(id, ticket);
    }

    fn get(&self, session: SessionId, id: u64) -> Result<&T, GpuError> {
        match self.owners.get(&id) {
            Some(&owner) if owner != session.0 => Err(GpuError::PermissionDenied),
            Some(_) => self
                .sessions
                .get(&session.0)
                .and_then(|entries| entries.get(&id))
                .ok_or(GpuError::InvalidHandle),
            None => Err(GpuError::InvalidHandle),
        }
    }

    fn remove(&mut self, id: u64) -> Option<T> {
        let owner = self.owners.remove(&id)?;
        let entries = self.sessions.get_mut(&owner)?;
        let ticket = entries.remove(&id);
        if entries.is_empty() {
            self.sessions.remove(&owner);
        }
        ticket
    }

    fn retain_session(&mut self, owner: u64, mut keep: impl FnMut(&mut T) -> bool) {
        if let Some(entries) = self.sessions.get_mut(&owner) {
            entries.retain(|id, ticket| {
                if keep(ticket) {
                    return true;
                }
                self.owners.remove(id);
                false
            });
            if entries.is_empty() {
                self.sessions.remove(&owner);
            }
        }
    }

    fn clear(&mut self) {
        self.owners.clear();
        self.sessions.clear();
    }
}

pub(crate) struct PendingTicket {
    pub(crate) tracked: bool,
    pub(crate) submitted: bool,
    pub(crate) counted_in_inflight: bool,
    pub(crate) window_counted: bool,
    pub(crate) done: Arc<AtomicU8>,
}

pub(crate) struct PendingAsyncRead {
    pub(crate) owner: SessionId,
    /// Bytes compactos comprometidos para entregar en `read_buffer_take`.
    pub(crate) len: usize,
    /// Bytes reservados realmente en el buffer `MAP_READ` (incluye padding de fila en texturas).
    pub(crate) staging_bytes: usize,
    /// `Some((row_bytes, padded_row, height))` para exportaciones de textura (GQ12).
    pub(crate) texture_layout: Option<(usize, usize, usize)>,
    pub(crate) staging: wgpu::Buffer,
    pub(crate) status: Arc<AtomicU8>,
}

#[derive(Default)]
struct SessionCounts {
    vram_bytes: usize,
    textures: usize,
    buffers: usize,
    shaders: usize,
    pipelines: usize,
    bind_groups: usize,
    shader_compiles: usize,
    command_submissions: usize,
    inflight_work: usize,
    submission: u64,
    // Solo los lotes enviados a la ventana tienen una notificación pendiente.
    window_queued: usize,
    window_done: Arc<AtomicUsize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuBudgetSnapshot {
    pub shader_compiles: usize,
    pub command_submissions: usize,
    pub inflight_work: usize,
    pub total_vram_bytes: usize,
    pub child_pid: Option<u32>,
    pub host_vulkan_initialized: bool,
}

pub struct GpuService {
    limits: GpuLimits,
    budget: GpuExecutionBudget,
    next_handle: u32,
    presenter: Option<WindowPresenter>,
    state: Option<GpuDeviceState>,
    uploads: uploads::Uploads,
    session_counts: BTreeMap<u64, SessionCounts>,
    session_limits: BTreeMap<u64, GpuLimits>,
    total_vram_bytes: usize,
    total_shader_compiles: usize,
    total_command_submissions: usize,
    total_inflight_work: usize,
    last_submission: u64,
    pending_frames: BTreeMap<u64, Vec<GpuCommand>>,
    pending_tickets: Tickets<PendingTicket>,
    pending_reads: BTreeMap<u64, PendingAsyncRead>,
    next_read_id: u64,
    retiring_reads: Vec<readback::RetiringRead>,
    read_cache: BTreeMap<u64, wgpu::Buffer>,
    caps_revision: u64,
}

impl Default for GpuService {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for GpuService {
    fn id(&self) -> u64 {
        GPU_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl GpuService {
    pub fn new() -> Self {
        Self {
            limits: GpuLimits::default(),
            budget: GpuExecutionBudget::default(),
            next_handle: 1,
            state: None,
            presenter: None,
            session_counts: BTreeMap::new(),
            session_limits: BTreeMap::new(),
            total_vram_bytes: 0,
            uploads: uploads::Uploads::default(),
            total_shader_compiles: 0,
            total_command_submissions: 0,
            total_inflight_work: 0,
            last_submission: 0,
            pending_frames: BTreeMap::new(),
            pending_tickets: Tickets::new(),
            pending_reads: BTreeMap::new(),
            next_read_id: 1,
            retiring_reads: Vec::new(),
            read_cache: BTreeMap::new(),
            caps_revision: 1,
        }
    }

    pub fn with_limits(limits: GpuLimits) -> Result<Self, GpuError> {
        Self::with_limits_and_budget(limits, GpuExecutionBudget::default())
    }

    pub fn with_limits_and_budget(
        limits: GpuLimits,
        budget: GpuExecutionBudget,
    ) -> Result<Self, GpuError> {
        let validated = limits.validate()?;
        let validated_budget = GpuExecutionBudget::new(
            budget.max_shader_compiles_per_session,
            budget.max_shader_compiles_global,
            budget.max_command_submissions_per_session,
            budget.max_inflight_per_session,
            budget.max_inflight_global,
            budget.watchdog_timeout_ms,
        )?;
        Ok(Self {
            limits: validated,
            budget: validated_budget,
            next_handle: 1,
            state: None,
            presenter: None,
            session_counts: BTreeMap::new(),
            session_limits: BTreeMap::new(),
            total_vram_bytes: 0,
            uploads: uploads::Uploads::default(),
            total_shader_compiles: 0,
            total_command_submissions: 0,
            total_inflight_work: 0,
            last_submission: 0,
            pending_frames: BTreeMap::new(),
            pending_tickets: Tickets::new(),
            pending_reads: BTreeMap::new(),
            next_read_id: 1,
            retiring_reads: Vec::new(),
            read_cache: BTreeMap::new(),
            caps_revision: 1,
        })
    }

    pub fn set_session_limits(
        &mut self,
        session: SessionId,
        limits: GpuLimits,
    ) -> Result<(), GpuError> {
        let validated = limits.validate()?;
        self.session_limits.insert(session.0, validated);
        self.caps_revision = self.caps_revision.wrapping_add(1).max(1);
        Ok(())
    }

    pub fn clear_session_limits(&mut self, session: SessionId) {
        if self.session_limits.remove(&session.0).is_some() {
            self.caps_revision = self.caps_revision.wrapping_add(1).max(1);
        }
    }

    pub fn device_caps(&self) -> GpuDeviceCaps {
        self.state
            .as_ref()
            .map_or_else(GpuDeviceCaps::conservative_baseline, |s| s.device_caps)
    }

    pub fn physical_vram_bytes(&self) -> u64 {
        self.state.as_ref().map_or(0, |s| s.physical_vram_bytes)
    }

    pub fn caps_revision(&self) -> u64 {
        self.caps_revision
    }

    pub fn effective_caps(&self, session: SessionId) -> GpuEffectiveCaps {
        GpuEffectiveCaps::from_limits_and_device(
            self.effective_session_limits(session),
            self.budget,
            self.device_caps(),
            self.caps_revision,
        )
    }

    pub fn session_limits(&self, session: SessionId) -> GpuLimits {
        self.effective_session_limits(session)
    }

    pub(crate) fn effective_session_limits(&self, session: SessionId) -> GpuLimits {
        self.session_limits
            .get(&session.0)
            .copied()
            .unwrap_or(self.limits)
    }

    pub(crate) fn max_bind_groups_for(&self, session: SessionId) -> usize {
        self.effective_session_limits(session)
            .max_buffers_per_session
    }

    pub(crate) fn effective_total_vram_limit(&self) -> usize {
        self.limits.max_total_vram_bytes.max(
            self.session_limits
                .values()
                .map(|l| l.max_total_vram_bytes)
                .max()
                .unwrap_or(0),
        )
    }

    pub fn host_vulkan_initialized(&self) -> bool {
        self.state.is_some()
    }

    pub fn budget_stats(&self) -> GpuBudgetSnapshot {
        GpuBudgetSnapshot {
            shader_compiles: self.total_shader_compiles,
            command_submissions: self.total_command_submissions,
            inflight_work: self.total_inflight_work,
            total_vram_bytes: self.total_vram_bytes,
            child_pid: None,
            host_vulkan_initialized: self.state.is_some(),
        }
    }

    fn reap_window_work(&mut self) {
        if self.total_inflight_work == 0 || self.presenter.is_none() {
            return;
        }
        // El propio submit de wgpu procesa callbacks. Si se llenó el cupo,
        // también necesitamos progresar antes de aceptar otro envío del guest.
        if let Some(state) = &self.state {
            let _ = state.device.poll(wgpu::PollType::Poll);
        }
        for (&sid, counts) in &mut self.session_counts {
            let done = counts.window_done.swap(0, Ordering::Relaxed);
            if done == 0 {
                continue;
            }
            counts.window_queued = counts.window_queued.saturating_sub(done);
            counts.inflight_work = counts.inflight_work.saturating_sub(done);
            self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
            counts.command_submissions = counts.command_submissions.saturating_sub(done);
            self.total_command_submissions = self.total_command_submissions.saturating_sub(done);
            let mut left = done;
            self.pending_tickets.retain_session(sid, |ticket| {
                if left > 0 && ticket.window_counted && ticket.counted_in_inflight {
                    ticket
                        .done
                        .store(GpuCompletionStatus::Completed as u8, Ordering::Release);
                    ticket.counted_in_inflight = false;
                    left -= 1;
                    return ticket.tracked;
                }
                true
            });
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
        self.pending_frames.remove(&session.0);
        self.pending_tickets
            .retain_session(session.0, |t| t.submitted);
        if let Some(c) = self.session_counts.get_mut(&session.0) {
            c.submission = 0;
        }
    }

    pub fn complete_session_inflight(&mut self, session: SessionId) -> Result<(), GpuError> {
        if self
            .session_counts
            .get(&session.0)
            .is_some_and(|c| c.inflight_work > 0)
        {
            // Una pestaña en segundo plano puede tener cálculo enviado sin presentación.
            let state = self.state.as_ref().ok_or(GpuError::DeviceUnavailable)?;
            state
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(std::time::Duration::from_millis(
                        self.budget.watchdog_timeout_ms,
                    )),
                })
                .map_err(|e| match e {
                    wgpu::PollError::Timeout => GpuError::TimedOut,
                    _ => GpuError::RenderFailed,
                })?;
            self.retire_session_inflight(session);
        }
        Ok(())
    }

    fn retire_session_inflight(&mut self, session: SessionId) {
        self.pending_tickets.retain_session(session.0, |_| false);
        if let Some(counts) = self.session_counts.get_mut(&session.0)
            && counts.inflight_work > 0
        {
            let done = counts.inflight_work;
            self.total_inflight_work = self.total_inflight_work.saturating_sub(done);
            counts.inflight_work = 0;
            counts.command_submissions = counts.command_submissions.saturating_sub(done);
            self.total_command_submissions = self.total_command_submissions.saturating_sub(done);
            // El readback esperó a toda la cola. Desvincular callbacks anteriores.
            counts.window_queued = 0;
            counts.window_done = Arc::default();
        }
    }

    pub fn total_vram_bytes(&self) -> usize {
        self.total_vram_bytes
    }

    pub fn active_buffers(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.buffers.len())
    }

    pub fn active_shaders(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.shaders.len())
    }

    pub fn active_pipelines(&self) -> usize {
        self.state
            .as_ref()
            .map_or(0, |s| s.pipelines.len() + s.compute_pipelines.len())
    }

    pub fn session_vram_bytes(&self, session: SessionId) -> usize {
        self.session_counts
            .get(&session.0)
            .map_or(0, |c| c.vram_bytes)
    }

    pub fn session_has_handles(&self, session: SessionId) -> bool {
        self.session_counts.get(&session.0).is_some_and(|c| {
            c.buffers > 0 || c.textures > 0 || c.shaders > 0 || c.pipelines > 0 || c.bind_groups > 0
        })
    }

    pub fn has_attached_window(&self) -> bool {
        self.presenter.is_some()
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.pending_frames.remove(&session.0);
        self.pending_tickets.retain_session(session.0, |_| false);
        self.close_reads(Some(session));
        if let Some(counts) = self.session_counts.remove(&session.0) {
            self.total_vram_bytes = self.total_vram_bytes.saturating_sub(counts.vram_bytes);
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
        let Some(state) = self.state.as_mut() else {
            return;
        };
        self.uploads.flush(&state.queue);
        state.buffers.retain(|_, buf| buf.owner != session);
        state.textures.retain(|_, tex| tex.owner != session);
        state.shaders.retain(|_, sh| sh.owner != session);
        state.pipelines.retain(|_, pl| pl.owner != session);
        state.bind_groups.retain(|_, bg| bg.owner != session);
        state.compute_pipelines.retain(|_, cp| cp.owner != session);
        if self.session_counts.is_empty() {
            state.offscreen_depth_cache.clear();
        }
    }

    pub fn clear_all(&mut self) {
        self.pending_frames.clear();
        self.pending_tickets.clear();
        self.close_reads(None);
        self.session_counts.clear();
        self.session_limits.clear();
        self.total_vram_bytes = 0;
        self.total_shader_compiles = 0;
        self.total_command_submissions = 0;
        self.total_inflight_work = 0;
        self.caps_revision = self.caps_revision.wrapping_add(1).max(1);
        if let Some(state) = self.state.as_mut() {
            self.uploads.flush(&state.queue);
            state.buffers.clear();
            state.textures.clear();
            state.shaders.clear();
            state.pipelines.clear();
            state.bind_groups.clear();
            state.compute_pipelines.clear();
            state.offscreen_depth_cache.clear();
            state.offscreen = None;
        }
    }

    /// Adjunta una ventana nativa (Wayland/X11) y configura el swapchain Vulkan sin readback CPU.
    ///
    /// # Safety
    /// El handle nativo debe apuntar a una ventana viva mientras `GpuService` mantenga la superficie.
    pub fn attach_window(
        &mut self,
        handle: NativeWindowHandle,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        self.clear_all();
        self.presenter = None;
        self.state = None;
        self.retiring_reads.clear();
        self.uploads = uploads::Uploads::default();

        let instance = create_vulkan_instance();
        // SAFETY: El caller de ventana nativa mantiene viva la ventana mientras exista `WindowPresenter`.
        let surface = unsafe { create_surface_from_native(&instance, handle)? };
        let (adapter, device, queue) =
            request_adapter_and_device(&instance, Some(&surface), false)?;
        let presenter = WindowPresenter::new(surface, &adapter, &device, width, height)?;
        let state = build_device_state(instance, device, queue);
        self.state = Some(state);
        self.presenter = Some(presenter);
        Ok(())
    }

    pub fn detach_window(&mut self) {
        self.presenter = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present_window_3d(
        &mut self,
        session: SessionId,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        scene_dst: Option<(u32, u32, u32, u32)>,
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), GpuError> {
        let Some(state) = self.state.as_mut() else {
            return Err(GpuError::DeviceUnavailable);
        };
        let Some(presenter) = self.presenter.as_mut() else {
            return Err(GpuError::DeviceUnavailable);
        };
        let cmds = self
            .pending_frames
            .get(&session.0)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        presenter.present_3d(
            state,
            cmds,
            win_w,
            win_h,
            chrome_h,
            chrome_rgba,
            scene_dst,
            overlay,
        )?;
        if let Some(counts) = self.session_counts.get_mut(&session.0) {
            // Incluso sin superficie puede haber pasadas ya enviadas. El callback
            // pertenece al contador de esta generación y no al ID reutilizable.
            // No volver a contabilizar el mismo lote al repintar la ventana.
            let batch = counts.inflight_work - counts.window_queued;
            if batch > 0 {
                counts.window_queued += batch;
                let mut marked = 0usize;
                self.pending_tickets.retain_session(session.0, |ticket| {
                    if marked < batch && ticket.counted_in_inflight && !ticket.window_counted {
                        ticket.window_counted = true;
                        ticket.submitted = true;
                        marked += 1;
                    }
                    true
                });
                let done = Arc::clone(&counts.window_done);
                state.queue.on_submitted_work_done(move || {
                    done.fetch_add(batch, Ordering::Relaxed);
                });
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn present_window_2d(
        &mut self,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        fb_w: u32,
        fb_h: u32,
        fb_rgba: &[u8],
        dst_rect: (u32, u32, u32, u32),
    ) -> Result<(), GpuError> {
        if self.state.is_none() {
            self.ensure_device()?;
        }
        let Some(state) = self.state.as_mut() else {
            return Err(GpuError::DeviceUnavailable);
        };
        let Some(presenter) = self.presenter.as_mut() else {
            return Err(GpuError::DeviceUnavailable);
        };
        presenter.present_2d(
            state,
            win_w,
            win_h,
            chrome_h,
            chrome_rgba,
            fb_w,
            fb_h,
            fb_rgba,
            dst_rect,
        )
    }

    /// Renderiza el último frame enviado de `session` a una textura offscreen RGBA8 (para pruebas y composición aislada).
    pub fn render_session_offscreen(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, GpuError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(GpuError::InvalidArgument)?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(GpuError::InvalidArgument);
        }
        let mut pixels = vec![0u8; expected];
        self.render_session_offscreen_into(session, width, height, &mut pixels)?;
        Ok(pixels)
    }

    pub fn render_session_offscreen_into(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
        dst: &mut [u8],
    ) -> Result<(), GpuError> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(GpuError::InvalidArgument);
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(GpuError::InvalidArgument)?;
        if dst.len() < expected {
            return Err(GpuError::InvalidArgument);
        }
        self.ensure_device()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        let cmds = self
            .pending_frames
            .get(&session.0)
            .ok_or(GpuError::InvalidArgument)?;

        let unpadded_row = width.checked_mul(4).ok_or(GpuError::InvalidArgument)?;
        let needs_recreate = state
            .offscreen
            .as_ref()
            .is_none_or(|t| t.width != width || t.height != height);
        if needs_recreate {
            let color_tex = state.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("wasos-offscreen-color"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                texture_binding_view_dimension: None,
                view_formats: &[],
            });
            let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

            let depth_tex = state.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("wasos-offscreen-depth"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                texture_binding_view_dimension: None,
                view_formats: &[],
            });
            let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded_row = unpadded_row.div_ceil(align) * align;
            let readback_size = (padded_row as u64) * (height as u64);
            state.offscreen = Some(OffscreenTargets {
                width,
                height,
                color_tex,
                color_view,
                _depth_tex: depth_tex,
                depth_view,
                readback_buf: None,
                padded_row,
                readback_size,
            });
        }

        let (padded_row, readback_size, color_view, depth_view) = {
            let target = state.offscreen.as_mut().ok_or(GpuError::RenderFailed)?;
            if target.readback_buf.is_none() {
                let buf = state.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("wasos-offscreen-readback"),
                    size: target.readback_size,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                });
                target.readback_buf = Some(buf);
            }
            (
                target.padded_row,
                target.readback_size,
                target.color_view.clone(),
                target.depth_view.clone(),
            )
        };
        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-offscreen-encoder"),
            });
        encode_session_pass(
            state,
            &mut encoder,
            &color_view,
            &depth_view,
            width,
            height,
            cmds,
        );
        let target = state.offscreen.as_ref().ok_or(GpuError::RenderFailed)?;
        let readback_buf = target.readback_buf.as_ref().ok_or(GpuError::RenderFailed)?;
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: readback_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let submission_index = state.queue.submit([encoder.finish()]);
        self.uploads.submitted(&state.queue);

        let status = Arc::new(std::sync::Mutex::new(None));
        let status_cb = Arc::clone(&status);
        readback_buf.map_async(wgpu::MapMode::Read, .., move |res| {
            *status_cb.lock().unwrap() = Some(res.is_ok());
        });
        state
            .device
            .poll(wgpu::PollType::Wait {
                submission_index,
                timeout: Some(std::time::Duration::from_millis(
                    self.budget.watchdog_timeout_ms,
                )),
            })
            .map_err(|err| match err {
                wgpu::PollError::Timeout => GpuError::TimedOut,
                _ => GpuError::RenderFailed,
            })?;
        if !status.lock().unwrap().unwrap_or(false) {
            readback_buf.unmap();
            return Err(GpuError::RenderFailed);
        }

        let mapped = readback_buf
            .get_mapped_range(0..readback_size)
            .map_err(|_| GpuError::RenderFailed)?;
        let out = &mut dst[..expected];
        for row in 0..(height as usize) {
            let src_start = row * (padded_row as usize);
            let dst_start = row * (unpadded_row as usize);
            out[dst_start..dst_start + (unpadded_row as usize)]
                .copy_from_slice(&mapped[src_start..src_start + (unpadded_row as usize)]);
        }
        drop(mapped);
        readback_buf.unmap();
        self.retire_session_inflight(session);
        Ok(())
    }

    /// Renderiza en `OffscreenTargets::color_tex` y copia VRAM→VRAM hacia una textura
    /// DMA-BUF exportada (cero copia CPU). Solo devuelve `Some(fd)` cuando se crea o
    /// redimensiona la superficie compartida.
    #[cfg(target_os = "linux")]
    pub fn render_session_dmabuf(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<
        (
            Option<std::os::unix::io::OwnedFd>,
            u64,
            wasos_protocol::GpuSharedSurfaceDesc,
        ),
        GpuError,
    > {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err(GpuError::InvalidArgument);
        }
        self.ensure_device()?;
        let state = self.state.as_mut().ok_or(GpuError::DeviceUnavailable)?;
        let cmds = self
            .pending_frames
            .get(&session.0)
            .ok_or(GpuError::InvalidArgument)?;

        let unpadded_row = width.checked_mul(4).ok_or(GpuError::InvalidArgument)?;
        let needs_offscreen = state
            .offscreen
            .as_ref()
            .is_none_or(|t| t.width != width || t.height != height);
        if needs_offscreen {
            let color_tex = state.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("wasos-offscreen-color"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                texture_binding_view_dimension: None,
                view_formats: &[],
            });
            let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let depth_tex = state.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("wasos-offscreen-depth"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                texture_binding_view_dimension: None,
                view_formats: &[],
            });
            let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded_row = unpadded_row.div_ceil(align) * align;
            let readback_size = (padded_row as u64) * (height as u64);
            state.offscreen = Some(OffscreenTargets {
                width,
                height,
                color_tex,
                color_view,
                _depth_tex: depth_tex,
                depth_view,
                readback_buf: None,
                padded_row,
                readback_size,
            });
        }

        let mut new_fd = None;
        let needs_dmabuf = state
            .dmabuf
            .as_ref()
            .is_none_or(|d| d.width != width || d.height != height);
        if needs_dmabuf {
            let next_gen = state.dmabuf.as_ref().map_or(1, |d| d.generation + 1);
            let (export, fd) =
                dmabuf::create_dmabuf_export(&state.device, width, height, next_gen)?;
            state.dmabuf = Some(export);
            new_fd = Some(fd);
        }

        let (color_view, depth_view) = {
            let target = state.offscreen.as_ref().ok_or(GpuError::RenderFailed)?;
            (target.color_view.clone(), target.depth_view.clone())
        };
        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wasos-dmabuf-encoder"),
            });
        encode_session_pass(
            state,
            &mut encoder,
            &color_view,
            &depth_view,
            width,
            height,
            cmds,
        );
        let target = state.offscreen.as_ref().ok_or(GpuError::RenderFailed)?;
        let dmabuf = state.dmabuf.as_ref().ok_or(GpuError::RenderFailed)?;
        encoder.copy_texture_to_texture(
            target.color_tex.as_image_copy(),
            dmabuf.texture.as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let submission_index = state.queue.submit([encoder.finish()]);
        self.uploads.submitted(&state.queue);
        state
            .device
            .poll(wgpu::PollType::Wait {
                submission_index,
                timeout: Some(std::time::Duration::from_millis(
                    self.budget.watchdog_timeout_ms,
                )),
            })
            .map_err(|err| match err {
                wgpu::PollError::Timeout => GpuError::TimedOut,
                _ => GpuError::RenderFailed,
            })?;
        let generation = dmabuf.generation;
        let desc = dmabuf.desc;
        self.retire_session_inflight(session);
        Ok((new_fd, generation, desc))
    }

    pub(crate) fn ensure_device(&mut self) -> Result<(), GpuError> {
        if self.state.is_some() {
            return Ok(());
        }
        let instance = create_vulkan_instance();
        let (_adapter, device, queue) = request_adapter_and_device(
            &instance,
            None,
            self.session_limits
                .values()
                .any(|limits| *limits == GpuLimits::heavy_app_profile()),
        )?;
        self.state = Some(build_device_state(instance, device, queue));
        self.caps_revision = self.caps_revision.wrapping_add(1).max(1);
        Ok(())
    }

    pub(crate) fn alloc_handle(&mut self) -> Result<GpuHandle, GpuError> {
        let id = self.next_handle;
        if id == 0 || id == u32::MAX {
            return Err(GpuError::QuotaExceeded);
        }
        self.next_handle = id + 1;
        Ok(GpuHandle(id))
    }
}

fn create_vulkan_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

fn high_performance_preference(setting: Option<&str>, heavy: bool) -> bool {
    match setting {
        Some("1") => true,
        Some("0") => false,
        _ => heavy,
    }
}

#[test]
fn concurrent_gpu_host_preference() {
    assert!(!high_performance_preference(None, false));
    assert!(high_performance_preference(None, true));
    assert!(high_performance_preference(Some("1"), false));
    assert!(!high_performance_preference(Some("0"), true));
    assert!(!high_performance_preference(Some("1;untrusted"), false));
}

fn request_adapter_and_device(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    heavy: bool,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), GpuError> {
    let selector = env_adapter_selector()?;
    request_adapter_and_device_with_selector(instance, surface, heavy, &selector)
}

fn open_device_for_adapter(adapter: &wgpu::Adapter) -> Option<(wgpu::Device, wgpu::Queue)> {
    let required_limits_candidates = [
        wgpu::Limits::default().using_resolution(adapter.limits()),
        wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
    ];
    for req_limits in required_limits_candidates {
        if let Ok(pair) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("wasos-gpu-device"),
            required_features: wgpu::Features::empty(),
            required_limits: req_limits,
            memory_hints: wgpu::MemoryHints::Performance,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            trace: wgpu::Trace::Off,
            default_queue: wgpu::QueueDescriptor::default(),
        })) {
            pair.0.on_uncaptured_error(Arc::new(|_| {}));
            return Some(pair);
        }
    }
    None
}

fn request_adapter_and_device_with_selector(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    heavy: bool,
    selector: &GpuAdapterSelector,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), GpuError> {
    if *selector != GpuAdapterSelector::Auto {
        let adapters = block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
        let mut candidates = Vec::new();
        for (index, adapter) in adapters.into_iter().enumerate() {
            let info = adapter.get_info();
            if selector.matches(index, &info) {
                candidates.push((
                    selector.hardware_rank(info.device_type).unwrap_or(0),
                    adapter,
                ));
            }
        }
        candidates.sort_by_key(|(rank, _)| *rank);
        for (_, adapter) in candidates {
            if let Some(surf) = surface
                && !adapter.is_surface_supported(surf)
            {
                continue;
            }
            if let Some((device, queue)) = open_device_for_adapter(&adapter) {
                return Ok((adapter, device, queue));
            }
        }
        return Err(GpuError::DeviceUnavailable);
    }

    let high_perf =
        high_performance_preference(std::env::var("WASOS_GPU_HIGH_PERF").ok().as_deref(), heavy);
    let primary = if high_perf {
        wgpu::PowerPreference::HighPerformance
    } else {
        wgpu::PowerPreference::LowPower
    };
    let secondary = if high_perf {
        wgpu::PowerPreference::LowPower
    } else {
        wgpu::PowerPreference::HighPerformance
    };
    for (power_preference, force_fallback_adapter) in [
        (primary, false),
        (secondary, false),
        (wgpu::PowerPreference::LowPower, true),
    ] {
        let Ok(adapter) = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference,
            compatible_surface: surface,
            force_fallback_adapter,
            apply_limit_buckets: false,
        })) else {
            continue;
        };
        if let Some((device, queue)) = open_device_for_adapter(&adapter) {
            return Ok((adapter, device, queue));
        }
    }
    Err(GpuError::DeviceUnavailable)
}

#[test]
fn gpu_adapter_selector_profiles() {
    use wgpu::DeviceType::*;
    for (spec, first, second) in [
        ("performance", DiscreteGpu, IntegratedGpu),
        ("eco", IntegratedGpu, DiscreteGpu),
    ] {
        let selector = parse_adapter_selector(spec).unwrap();
        assert_eq!(selector.hardware_rank(first), Some(0));
        assert_eq!(selector.hardware_rank(second), Some(1));
        for kind in [Cpu, VirtualGpu, Other] {
            assert_eq!(selector.hardware_rank(kind), None);
        }
    }
}

#[test]
fn gpu_adapter_selector_valid() {
    assert_eq!(
        validate_gpu_adapter("Performance").unwrap().as_deref(),
        Some("performance")
    );
    assert_eq!(validate_gpu_adapter("eco").unwrap().as_deref(), Some("eco"));
    assert_eq!(
        parse_adapter_selector("").unwrap(),
        GpuAdapterSelector::Auto
    );
    assert_eq!(
        parse_adapter_selector("auto").unwrap(),
        GpuAdapterSelector::Auto
    );
    assert_eq!(parse_adapter_selector("auto").unwrap().canonical(), None);
    let idx = parse_adapter_selector("1").unwrap();
    assert_eq!(idx, GpuAdapterSelector::Index(1));
    assert_eq!(idx.canonical().as_deref(), Some("index:1"));
    assert_eq!(
        parse_adapter_selector("index:0").unwrap(),
        GpuAdapterSelector::Index(0)
    );
    let id = parse_adapter_selector("10DE:1F91").unwrap();
    assert_eq!(
        id,
        GpuAdapterSelector::VendorDevice {
            vendor: 0x10de,
            device: 0x1f91
        }
    );
    assert_eq!(id.canonical().as_deref(), Some("10de:1f91"));
    assert_eq!(
        parse_adapter_selector("id:1002:1636").unwrap(),
        GpuAdapterSelector::VendorDevice {
            vendor: 0x1002,
            device: 0x1636
        }
    );
    let sw = parse_adapter_selector("10005:0000").unwrap();
    assert_eq!(
        sw,
        GpuAdapterSelector::VendorDevice {
            vendor: 0x10005,
            device: 0x0000
        }
    );
    assert_eq!(sw.canonical().as_deref(), Some("10005:0000"));
    let name = parse_adapter_selector("name:Radeon").unwrap();
    assert_eq!(name.canonical().as_deref(), Some("name:Radeon"));
}

#[test]
fn gpu_adapter_selector_invalid_attack() {
    for bad in [
        "performance;auto",
        "eco:0",
        "index:64",
        "index:-1",
        "index:abc",
        "64",
        "0000:0000",
        "10de:1f9",
        "123456789:0000",
        "zzzz:1111",
        "id:invalid",
        "name:",
        "name:   ",
        "name:bad;rm",
        "name:bad\0nul",
        "unknown:0",
        "foo",
    ] {
        assert_eq!(
            parse_adapter_selector(bad),
            Err(GpuError::InvalidArgument),
            "debe rechazar {bad:?}"
        );
    }
    let long = format!("name:{}", "a".repeat(65));
    assert_eq!(
        parse_adapter_selector(&long),
        Err(GpuError::InvalidArgument)
    );

    let instance = create_vulkan_instance();
    for profile in [GpuAdapterSelector::Performance, GpuAdapterSelector::Eco] {
        let adapters = block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
        let eligible = adapters.iter().any(|a| {
            matches!(
                a.get_info().device_type,
                wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
            )
        });
        if !eligible {
            assert_eq!(
                request_adapter_and_device_with_selector(&instance, None, true, &profile).err(),
                Some(GpuError::DeviceUnavailable)
            );
        }
    }
    let missing = GpuAdapterSelector::VendorDevice {
        vendor: 0xffff,
        device: 0xfffe,
    };
    assert_eq!(
        request_adapter_and_device_with_selector(&instance, None, false, &missing).err(),
        Some(GpuError::DeviceUnavailable)
    );
}

fn build_device_state(
    instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
) -> GpuDeviceState {
    let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wasos-guest-uniform-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wasos-guest-pl"),
        bind_group_layouts: &[Some(&uniform_bgl)],
        immediate_size: 0,
    });
    let l = device.limits();
    let device_caps = GpuDeviceCaps {
        max_buffer_size: l.max_buffer_size,
        max_uniform_buffer_binding_size: u64::from(l.max_uniform_buffer_binding_size),
        max_storage_buffer_binding_size: u64::from(l.max_storage_buffer_binding_size),
        max_texture_dimension_2d: l.max_texture_dimension_2d,
        max_bind_groups: l.max_bind_groups,
    };
    let physical_vram_bytes = query_vulkan_device_local_vram_bytes(&device);
    GpuDeviceState {
        _instance: instance,
        device,
        queue,
        uniform_bgl,
        pipeline_layout,
        textures: BTreeMap::new(),
        buffers: BTreeMap::new(),
        shaders: BTreeMap::new(),
        pipelines: BTreeMap::new(),
        bind_groups: BTreeMap::new(),
        compute_pipelines: BTreeMap::new(),
        device_caps,
        physical_vram_bytes,
        offscreen_depth_cache: BTreeMap::new(),
        offscreen: None,
        #[cfg(target_os = "linux")]
        dmabuf: None,
    }
}

#[cfg(target_os = "linux")]
fn query_vulkan_device_local_vram_bytes(device: &wgpu::Device) -> u64 {
    // SAFETY: solo se consultan propiedades de memoria de solo lectura sobre el handle HAL activo.
    unsafe {
        let Some(hal_guard) = device.as_hal::<wgpu::hal::api::Vulkan>() else {
            return 0;
        };
        let raw_inst = hal_guard.shared_instance().raw_instance();
        let raw_phys = hal_guard.raw_physical_device();
        let props = raw_inst.get_physical_device_properties(raw_phys);
        if props.device_type == ash::vk::PhysicalDeviceType::CPU {
            return 0;
        }
        let mem_props = raw_inst.get_physical_device_memory_properties(raw_phys);
        let heap_count = (mem_props.memory_heap_count as usize).min(mem_props.memory_heaps.len());
        let has_budget = raw_inst
            .enumerate_device_extension_properties(raw_phys)
            .ok()
            .is_some_and(|exts| {
                exts.iter().any(|e| {
                    std::ffi::CStr::from_ptr(e.extension_name.as_ptr())
                        == ash::ext::memory_budget::NAME
                })
            });
        let mut total = 0u64;
        if has_budget {
            let mut budget_props = ash::vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
            let mut props2 =
                ash::vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget_props);
            raw_inst.get_physical_device_memory_properties2(raw_phys, &mut props2);
            let mem_heaps = props2.memory_properties.memory_heaps;
            let _ = props2;
            for heap_idx in 0..heap_count {
                let heap = mem_heaps[heap_idx];
                if heap.flags.contains(ash::vk::MemoryHeapFlags::DEVICE_LOCAL) {
                    let cap = if budget_props.heap_budget[heap_idx] > 0 {
                        heap.size.min(budget_props.heap_budget[heap_idx])
                    } else {
                        heap.size
                    };
                    total = total.saturating_add(cap);
                }
            }
        } else {
            for i in 0..heap_count {
                let heap = mem_props.memory_heaps[i];
                if heap.flags.contains(ash::vk::MemoryHeapFlags::DEVICE_LOCAL) {
                    total = total.saturating_add(heap.size);
                }
            }
        }
        total
    }
}

#[cfg(not(target_os = "linux"))]
fn query_vulkan_device_local_vram_bytes(_device: &wgpu::Device) -> u64 {
    0
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
#[test]
fn gpu_list_adapters_confined_blocks_fs_and_net() {
    if std::env::var_os("WASOS_LIST_GPUS_CONFINED_CHILD").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gpu_list_adapters_confined_blocks_fs_and_net",
                "--test-threads=1",
            ])
            .env("WASOS_LIST_GPUS_CONFINED_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0, "fork falló: {}", std::io::Error::last_os_error());
    if pid == 0 {
        let code = if list_gpu_adapters_confined().is_err() {
            1
        } else if std::fs::read("/etc/passwd")
            .err()
            .is_none_or(|e| e.kind() != std::io::ErrorKind::PermissionDenied)
        {
            2
        } else {
            let sock = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
            if sock >= 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EPERM) {
                3
            } else {
                0
            }
        };
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "hijo confinado falló con status={status:#x} (exit={})",
        libc::WEXITSTATUS(status)
    );
}
