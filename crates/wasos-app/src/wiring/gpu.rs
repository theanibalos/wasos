use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    pub fn install_gpu(&self) -> Result<(), DuplicateProvider> {
        self.install_gpu_backend(
            Box::new(GpuAdapter {
                turn: Default::default(),
                inner: wasos_gpu::GpuService::default(),
            }),
            wasos_gpu::GpuService::default(),
        )
    }

    pub fn install_gpu_with_limits(
        &self,
        limits: wasos_protocol::GpuLimits,
    ) -> Result<(), wasos_protocol::GpuError> {
        let svc = wasos_gpu::GpuService::with_limits(limits)?;
        let provider = wasos_gpu::GpuService::with_limits(limits)?;
        self.install_gpu_backend(
            Box::new(GpuAdapter {
                inner: svc,
                turn: Default::default(),
            }),
            provider,
        )
        .map_err(|_| wasos_protocol::GpuError::Unavailable)
    }

    pub fn install_gpu_process(&self) -> Result<(), wasos_protocol::GpuError> {
        self.install_gpu_process_with_adapter(None)
    }

    pub fn install_gpu_process_with_adapter(
        &self,
        adapter: Option<&str>,
    ) -> Result<(), wasos_protocol::GpuError> {
        let selector = match adapter {
            Some(raw) => Some(wasos_gpu::parse_adapter_selector(raw)?),
            None => None,
        };
        self.install_gpu_process_with_budget_and_adapter(
            wasos_protocol::GpuLimits::default(),
            wasos_protocol::GpuExecutionBudget::default(),
            selector,
        )
    }

    pub fn install_gpu_process_with_budget(
        &self,
        limits: wasos_protocol::GpuLimits,
        budget: wasos_protocol::GpuExecutionBudget,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.install_gpu_process_with_budget_and_adapter(limits, budget, None)
    }

    fn install_gpu_process_with_budget_and_adapter(
        &self,
        limits: wasos_protocol::GpuLimits,
        budget: wasos_protocol::GpuExecutionBudget,
        selector: Option<wasos_gpu::GpuAdapterSelector>,
    ) -> Result<(), wasos_protocol::GpuError> {
        let bin = gpu_child_binary();
        self.install_gpu_process_with_command_and_adapter(
            bin,
            vec!["--gpu-child".to_owned()],
            limits,
            budget,
            selector,
        )
    }

    pub fn install_gpu_process_with_command(
        &self,
        program: std::path::PathBuf,
        args: Vec<String>,
        limits: wasos_protocol::GpuLimits,
        budget: wasos_protocol::GpuExecutionBudget,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.install_gpu_process_with_command_and_adapter(program, args, limits, budget, None)
    }

    fn install_gpu_process_with_command_and_adapter(
        &self,
        program: std::path::PathBuf,
        args: Vec<String>,
        limits: wasos_protocol::GpuLimits,
        budget: wasos_protocol::GpuExecutionBudget,
        selector: Option<wasos_gpu::GpuAdapterSelector>,
    ) -> Result<(), wasos_protocol::GpuError> {
        let svc = wasos_gpu::ProcessGpuService::new(program.clone(), args.clone(), limits, budget)?
            .with_adapter_selector(selector.clone());
        let provider = wasos_gpu::ProcessGpuService::new(program, args, limits, budget)?
            .with_adapter_selector(selector);
        self.install_gpu_backend(
            Box::new(ProcessGpuAdapter {
                inner: svc,
                turn: Default::default(),
            }),
            provider,
        )
        .map_err(|_| wasos_protocol::GpuError::Unavailable)
    }
}

pub(super) fn run_gpu_child_stdio() -> std::process::ExitCode {
    wasos_gpu::run_gpu_child_stdio()
}

pub(super) fn validate_gpu_adapter_spec(raw: &str) -> Result<Option<String>, String> {
    wasos_gpu::validate_gpu_adapter(raw).map_err(|e| format!("adaptador GPU inválido: {e:?}"))
}

pub(super) fn validate_gpu_adapter_or_env(explicit: Option<&str>) -> Result<(), &'static str> {
    match explicit {
        Some(raw) => wasos_gpu::validate_gpu_adapter(raw)
            .map(|_| ())
            .map_err(|_| "adaptador GPU inválido"),
        None => match std::env::var_os("WASOS_GPU_ADAPTER") {
            None => Ok(()),
            Some(val) => val.to_str().ok_or("adaptador GPU inválido").and_then(|s| {
                wasos_gpu::validate_gpu_adapter(s)
                    .map(|_| ())
                    .map_err(|_| "adaptador GPU inválido")
            }),
        },
    }
}

pub(super) fn run_list_gpus_stdout() -> std::process::ExitCode {
    match wasos_gpu::list_gpu_adapters_confined() {
        Ok(adapters) => {
            if adapters.is_empty() {
                println!("No se encontraron adaptadores GPU Vulkan.");
                return std::process::ExitCode::SUCCESS;
            }
            for a in adapters {
                println!(
                    "gpu index={} id={:04x}:{:04x} type={:?} backend={:?} name={:?} driver={:?}",
                    a.index, a.vendor, a.device, a.device_type, a.backend, a.name, a.driver
                );
            }
            std::process::ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error listando adaptadores GPU: {err:?}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn resolve_gpu_child_binary_from(exe: &std::path::Path) -> std::path::PathBuf {
    let child_name = format!("wasos-gpu-child{}", std::env::consts::EXE_SUFFIX);
    if let Some(parent) = exe.parent() {
        let sibling = parent.join(&child_name);
        if sibling.is_file() {
            return sibling;
        }
        if parent.file_name().is_some_and(|name| name == "deps")
            && let Some(profile_dir) = parent.parent()
        {
            let profile_child = profile_dir.join(&child_name);
            if profile_child.is_file() {
                return profile_child;
            }
            let candidate = profile_dir.join(format!("wasos-app{}", std::env::consts::EXE_SUFFIX));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    exe.to_path_buf()
}

pub(crate) fn gpu_child_binary() -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("ejecutable actual");
    resolve_gpu_child_binary_from(&exe)
}

#[derive(Default)]
struct GpuTurn {
    transfers: usize,
    transfer_time: std::time::Duration,
    usage: wasos_protocol::GpuTurnUsage,
    media_handles: Vec<wasos_protocol::GpuHandle>,
}

impl GpuTurn {
    const MAX_TRANSFERS: usize = 512;
    const TRANSFER_TIME: std::time::Duration =
        std::time::Duration::from_millis(wasos_protocol::ABI_DEFAULT_FRAME_MS as u64 / 2);

    // Medir solo el tiempo de puente. La cancelación y la destrucción siguen
    // disponibles al agotar el turno. Nunca interrumpimos una llamada en curso.
    fn transfer<T>(
        &mut self,
        operation: impl FnOnce() -> Result<T, wasos_protocol::GpuError>,
    ) -> Result<T, wasos_protocol::GpuError> {
        if self.transfers >= Self::MAX_TRANSFERS || self.transfer_time >= Self::TRANSFER_TIME {
            return Err(wasos_protocol::GpuError::QuotaExceeded);
        }
        self.transfers += 1;
        let start = std::time::Instant::now();
        let result = operation();
        self.transfer_time = self.transfer_time.saturating_add(start.elapsed());
        result
    }

    fn require_mutable(
        &self,
        handle: wasos_protocol::GpuHandle,
    ) -> Result<(), wasos_protocol::GpuError> {
        if self.media_handles.contains(&handle) {
            return Err(wasos_protocol::GpuError::PermissionDenied);
        }
        Ok(())
    }

    fn after_batch(
        &self,
        bytes: &[u8],
        limits: &wasos_protocol::GpuLimits,
    ) -> Result<wasos_protocol::GpuTurnUsage, wasos_protocol::GpuError> {
        let next = self.usage.after_batch(bytes, limits)?;
        if !self.media_handles.is_empty() {
            use wasos_protocol::GpuCommand;
            for command in wasos_protocol::decode_gpu_commands(bytes, limits)? {
                match command {
                    GpuCommand::BeginRenderPassOffscreen { color, depth, .. } => {
                        self.require_mutable(color)?;
                        self.require_mutable(depth)?;
                    }
                    GpuCommand::SetPipeline(handle) | GpuCommand::SetComputePipeline(handle) => {
                        self.require_mutable(handle)?;
                    }
                    GpuCommand::SetVertexBuffer { buffer, .. }
                    | GpuCommand::SetIndexBuffer { buffer }
                    | GpuCommand::SetUniformBuffer { buffer, .. } => {
                        self.require_mutable(buffer)?;
                    }
                    _ => {}
                }
            }
        }
        Ok(next)
    }
}

struct ProcessGpuAdapter {
    turn: GpuTurn,
    inner: wasos_gpu::ProcessGpuService,
}

impl wasos_protocol::GpuBridge for ProcessGpuAdapter {
    fn profile(&self, session: wasos_protocol::SessionId) -> wasos_protocol::GpuProfile {
        self.inner.profile(session)
    }

    fn effective_caps(
        &self,
        session: wasos_protocol::SessionId,
    ) -> wasos_protocol::GpuEffectiveCaps {
        self.inner.effective_caps(session)
    }

    fn refresh_effective_caps(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> wasos_protocol::GpuEffectiveCaps {
        self.turn
            .transfer(|| Ok(self.inner.refresh_effective_caps(session)))
            .unwrap_or_else(|_| wasos_protocol::GpuEffectiveCaps::unavailable(0))
    }

    fn submit_commands_tracked(
        &mut self,
        session: wasos_protocol::SessionId,
        cmd_bytes: &[u8],
    ) -> Result<wasos_protocol::GpuTicket, wasos_protocol::GpuError> {
        let next = self
            .turn
            .after_batch(cmd_bytes, &self.inner.session_limits(session))?;
        let ticket = self.inner.submit_commands_tracked(session, cmd_bytes)?;
        self.turn.usage = next;
        Ok(ticket)
    }

    fn poll_ticket(
        &mut self,
        session: wasos_protocol::SessionId,
        ticket: wasos_protocol::GpuTicket,
    ) -> Result<wasos_protocol::GpuCompletionStatus, wasos_protocol::GpuError> {
        self.turn
            .transfer(|| self.inner.poll_ticket(session, ticket))
    }

    fn read_buffer_start(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<wasos_protocol::GpuReadId, wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.read_buffer_start(session, handle, offset, len))
    }

    fn read_texture_start(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
    ) -> Result<wasos_protocol::GpuReadId, wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.read_texture_start(session, handle, region))
    }

    fn read_buffer_poll(
        &mut self,
        session: wasos_protocol::SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<wasos_protocol::GpuReadStatus, wasos_protocol::GpuError> {
        self.turn
            .transfer(|| self.inner.read_buffer_poll(session, read_id))
    }

    fn read_buffer_take(
        &mut self,
        session: wasos_protocol::SessionId,
        read_id: wasos_protocol::GpuReadId,
        max_len: usize,
    ) -> Result<Vec<u8>, wasos_protocol::GpuError> {
        self.turn
            .transfer(|| self.inner.read_buffer_take(session, read_id, max_len))
    }

    fn read_buffer_cancel(
        &mut self,
        session: wasos_protocol::SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.read_buffer_cancel(session, read_id)
    }

    fn create_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        usage: wasos_protocol::GpuBufferUsage,
        size: usize,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_buffer(session, usage, size)
    }

    fn write_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.write_buffer(session, handle, offset, data))
    }

    fn create_texture(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuTextureDesc,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_texture(session, desc)
    }

    fn write_texture(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn.transfer(|| {
            self.inner
                .write_texture(session, handle, bytes_per_row, data)
        })
    }

    fn write_texture_region(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn.transfer(|| {
            self.inner
                .write_texture_region(session, handle, region, bytes_per_row, data)
        })
    }

    fn copy_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        src: wasos_protocol::GpuHandle,
        src_offset: usize,
        dst: wasos_protocol::GpuHandle,
        dst_offset: usize,
        len: usize,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(src)?;
        self.turn.require_mutable(dst)?;
        self.turn.transfer(|| {
            self.inner
                .copy_buffer(session, src, src_offset, dst, dst_offset, len)
        })
    }

    fn copy_texture(
        &mut self,
        session: wasos_protocol::SessionId,
        src: wasos_protocol::GpuHandle,
        dst: wasos_protocol::GpuHandle,
        copy: wasos_protocol::GpuTextureCopy,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(src)?;
        self.turn.require_mutable(dst)?;
        self.turn
            .transfer(|| self.inner.copy_texture(session, src, dst, copy))
    }

    fn create_texture_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuPipelineDesc,
        planes: &[wasos_protocol::GpuHandle],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(desc.shader)?;
        self.inner.create_texture_pipeline(session, desc, planes)
    }

    fn create_render_target(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuTextureDesc,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_render_target(session, desc)
    }

    fn create_bind_group(
        &mut self,
        session: wasos_protocol::SessionId,
        entries: &[wasos_protocol::GpuBindGroupEntry],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        for entry in entries {
            if entry.kind != wasos_protocol::GpuBindEntryKind::Texture2D {
                self.turn.require_mutable(entry.handle)?;
            }
        }
        self.inner.create_bind_group(session, entries)
    }

    fn create_bind_group_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuPipelineDesc,
        bind_groups: &[wasos_protocol::GpuHandle],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(desc.shader)?;
        self.inner
            .create_bind_group_pipeline(session, desc, bind_groups)
    }

    fn create_compute_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        shader: wasos_protocol::GpuHandle,
        entry_point: &str,
        bind_groups: &[wasos_protocol::GpuHandle],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(shader)?;
        self.inner
            .create_compute_pipeline(session, shader, entry_point, bind_groups)
    }

    fn create_shader(
        &mut self,
        session: wasos_protocol::SessionId,
        wgsl: &str,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_shader(session, wgsl)
    }

    fn create_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuPipelineDesc,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(desc.shader)?;
        self.inner.create_pipeline(session, desc)
    }

    fn submit_commands(
        &mut self,
        session: wasos_protocol::SessionId,
        cmd_bytes: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        let next = self
            .turn
            .after_batch(cmd_bytes, &self.inner.session_limits(session))?;
        self.inner.submit_commands(session, cmd_bytes)?;
        self.turn.usage = next;
        Ok(())
    }

    fn read_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.read_buffer(session, handle, offset, len))
    }

    fn destroy_handle(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.inner.destroy_handle(session, handle)
    }
}

impl crate::GpuBackend for ProcessGpuAdapter {
    fn as_bridge_mut(&mut self) -> &mut dyn wasos_protocol::GpuBridge {
        &mut self.inner
    }

    fn begin_gpu_turn(
        &mut self,
        media_handles: Vec<wasos_protocol::GpuHandle>,
    ) -> &mut dyn wasos_protocol::GpuBridge {
        self.turn = GpuTurn {
            media_handles,
            ..Default::default()
        };
        self
    }

    fn attach_window(
        &mut self,
        _handle: wasos_protocol::NativeWindowHandle,
        _width: u32,
        _height: u32,
    ) -> Result<(), wasos_protocol::GpuError> {
        Err(wasos_protocol::GpuError::DeviceUnavailable)
    }

    fn detach_window(&mut self) {}

    fn render_offscreen(
        &mut self,
        session: wasos_protocol::SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, wasos_protocol::GpuError> {
        self.inner.render_session_offscreen(session, width, height)
    }

    fn render_dmabuf(
        &mut self,
        session: wasos_protocol::SessionId,
        width: u32,
        height: u32,
    ) -> Result<Option<(i32, u64, wasos_protocol::GpuSharedSurfaceDesc)>, wasos_protocol::GpuError>
    {
        self.inner.render_session_dmabuf(session, width, height)
    }

    fn submission_id(&self, session: wasos_protocol::SessionId) -> Option<u64> {
        self.inner.submission_id(session)
    }

    fn invalidate_frame(&mut self, session: wasos_protocol::SessionId) {
        self.inner.invalidate_frame(session);
    }

    fn complete_session_inflight(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.complete_session_inflight(session)
    }

    fn present_window_3d(
        &mut self,
        _session: wasos_protocol::SessionId,
        _win_w: u32,
        _win_h: u32,
        _chrome_h: u32,
        _chrome_rgba: &[u8],
        _scene_dst: Option<(u32, u32, u32, u32)>,
        _overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), wasos_protocol::GpuError> {
        Err(wasos_protocol::GpuError::DeviceUnavailable)
    }

    fn present_window_2d(
        &mut self,
        _win_w: u32,
        _win_h: u32,
        _chrome_h: u32,
        _chrome_rgba: &[u8],
        _fb_w: u32,
        _fb_h: u32,
        _fb_rgba: &[u8],
        _dst_rect: (u32, u32, u32, u32),
    ) -> Result<(), wasos_protocol::GpuError> {
        Err(wasos_protocol::GpuError::DeviceUnavailable)
    }

    fn stats(&self) -> crate::GpuStats {
        crate::GpuStats {
            active_buffers: self.inner.active_buffers(),
            active_shaders: self.inner.active_shaders(),
            active_pipelines: self.inner.active_pipelines(),
            total_vram_bytes: self.inner.total_vram_bytes(),
        }
    }

    fn budget_stats(&self) -> crate::GpuBudgetStats {
        let s = self.inner.budget_stats();
        crate::GpuBudgetStats {
            shader_compiles: s.shader_compiles,
            command_submissions: s.command_submissions,
            inflight_work: s.inflight_work,
            total_vram_bytes: s.total_vram_bytes,
            child_pid: s.child_pid,
            host_vulkan_initialized: s.host_vulkan_initialized,
        }
    }

    fn kill_gpu_child(&mut self) -> bool {
        self.inner.kill_child()
    }

    fn recover_gpu_child(&mut self) {
        self.inner.recover_from_failure();
    }

    fn is_out_of_process(&self) -> bool {
        true
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn session_vram_bytes(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.session_vram_bytes(session)
    }

    fn session_has_handles(&self, session: wasos_protocol::SessionId) -> bool {
        self.inner.session_has_handles(session)
    }

    fn session_limits(&self, session: wasos_protocol::SessionId) -> wasos_protocol::GpuLimits {
        self.inner.session_limits(session)
    }

    fn set_session_limits(
        &mut self,
        session: wasos_protocol::SessionId,
        limits: wasos_protocol::GpuLimits,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.set_session_limits(session, limits)
    }

    fn clear_session_limits(&mut self, session: wasos_protocol::SessionId) {
        self.inner.clear_session_limits(session);
    }

    fn physical_vram_bytes(&self) -> u64 {
        self.inner.physical_vram_bytes()
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

struct GpuAdapter {
    turn: GpuTurn,
    inner: wasos_gpu::GpuService,
}

impl wasos_protocol::GpuBridge for GpuAdapter {
    fn profile(&self, session: wasos_protocol::SessionId) -> wasos_protocol::GpuProfile {
        self.inner.profile(session)
    }

    fn effective_caps(
        &self,
        session: wasos_protocol::SessionId,
    ) -> wasos_protocol::GpuEffectiveCaps {
        self.inner.effective_caps(session)
    }

    fn refresh_effective_caps(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> wasos_protocol::GpuEffectiveCaps {
        self.turn
            .transfer(|| Ok(self.inner.refresh_effective_caps(session)))
            .unwrap_or_else(|_| wasos_protocol::GpuEffectiveCaps::unavailable(0))
    }

    fn submit_commands_tracked(
        &mut self,
        session: wasos_protocol::SessionId,
        cmd_bytes: &[u8],
    ) -> Result<wasos_protocol::GpuTicket, wasos_protocol::GpuError> {
        let next = self
            .turn
            .after_batch(cmd_bytes, &self.inner.session_limits(session))?;
        let ticket = self.inner.submit_commands_tracked(session, cmd_bytes)?;
        self.turn.usage = next;
        Ok(ticket)
    }

    fn poll_ticket(
        &mut self,
        session: wasos_protocol::SessionId,
        ticket: wasos_protocol::GpuTicket,
    ) -> Result<wasos_protocol::GpuCompletionStatus, wasos_protocol::GpuError> {
        self.turn
            .transfer(|| self.inner.poll_ticket(session, ticket))
    }

    fn read_buffer_start(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<wasos_protocol::GpuReadId, wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.read_buffer_start(session, handle, offset, len))
    }

    fn read_texture_start(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
    ) -> Result<wasos_protocol::GpuReadId, wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.read_texture_start(session, handle, region))
    }

    fn read_buffer_poll(
        &mut self,
        session: wasos_protocol::SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<wasos_protocol::GpuReadStatus, wasos_protocol::GpuError> {
        self.turn
            .transfer(|| self.inner.read_buffer_poll(session, read_id))
    }

    fn read_buffer_take(
        &mut self,
        session: wasos_protocol::SessionId,
        read_id: wasos_protocol::GpuReadId,
        max_len: usize,
    ) -> Result<Vec<u8>, wasos_protocol::GpuError> {
        self.turn
            .transfer(|| self.inner.read_buffer_take(session, read_id, max_len))
    }

    fn read_buffer_cancel(
        &mut self,
        session: wasos_protocol::SessionId,
        read_id: wasos_protocol::GpuReadId,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.read_buffer_cancel(session, read_id)
    }

    fn create_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        usage: wasos_protocol::GpuBufferUsage,
        size: usize,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_buffer(session, usage, size)
    }

    fn write_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.write_buffer(session, handle, offset, data))
    }

    fn create_texture(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuTextureDesc,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_texture(session, desc)
    }

    fn write_texture(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn.transfer(|| {
            self.inner
                .write_texture(session, handle, bytes_per_row, data)
        })
    }

    fn write_texture_region(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        region: wasos_protocol::GpuTextureRegion,
        bytes_per_row: u32,
        data: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn.transfer(|| {
            self.inner
                .write_texture_region(session, handle, region, bytes_per_row, data)
        })
    }

    fn copy_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        src: wasos_protocol::GpuHandle,
        src_offset: usize,
        dst: wasos_protocol::GpuHandle,
        dst_offset: usize,
        len: usize,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(src)?;
        self.turn.require_mutable(dst)?;
        self.turn.transfer(|| {
            self.inner
                .copy_buffer(session, src, src_offset, dst, dst_offset, len)
        })
    }

    fn copy_texture(
        &mut self,
        session: wasos_protocol::SessionId,
        src: wasos_protocol::GpuHandle,
        dst: wasos_protocol::GpuHandle,
        copy: wasos_protocol::GpuTextureCopy,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(src)?;
        self.turn.require_mutable(dst)?;
        self.turn
            .transfer(|| self.inner.copy_texture(session, src, dst, copy))
    }

    fn create_texture_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuPipelineDesc,
        planes: &[wasos_protocol::GpuHandle],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(desc.shader)?;
        self.inner.create_texture_pipeline(session, desc, planes)
    }

    fn create_render_target(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuTextureDesc,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_render_target(session, desc)
    }

    fn create_bind_group(
        &mut self,
        session: wasos_protocol::SessionId,
        entries: &[wasos_protocol::GpuBindGroupEntry],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        for entry in entries {
            if entry.kind != wasos_protocol::GpuBindEntryKind::Texture2D {
                self.turn.require_mutable(entry.handle)?;
            }
        }
        self.inner.create_bind_group(session, entries)
    }

    fn create_bind_group_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuPipelineDesc,
        bind_groups: &[wasos_protocol::GpuHandle],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(desc.shader)?;
        self.inner
            .create_bind_group_pipeline(session, desc, bind_groups)
    }

    fn create_compute_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        shader: wasos_protocol::GpuHandle,
        entry_point: &str,
        bind_groups: &[wasos_protocol::GpuHandle],
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(shader)?;
        self.inner
            .create_compute_pipeline(session, shader, entry_point, bind_groups)
    }

    fn create_shader(
        &mut self,
        session: wasos_protocol::SessionId,
        wgsl: &str,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.inner.create_shader(session, wgsl)
    }

    fn create_pipeline(
        &mut self,
        session: wasos_protocol::SessionId,
        desc: wasos_protocol::GpuPipelineDesc,
    ) -> Result<wasos_protocol::GpuHandle, wasos_protocol::GpuError> {
        self.turn.require_mutable(desc.shader)?;
        self.inner.create_pipeline(session, desc)
    }

    fn submit_commands(
        &mut self,
        session: wasos_protocol::SessionId,
        cmd_bytes: &[u8],
    ) -> Result<(), wasos_protocol::GpuError> {
        let next = self
            .turn
            .after_batch(cmd_bytes, &self.inner.session_limits(session))?;
        self.inner.submit_commands(session, cmd_bytes)?;
        self.turn.usage = next;
        Ok(())
    }

    fn read_buffer(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.turn
            .transfer(|| self.inner.read_buffer(session, handle, offset, len))
    }

    fn destroy_handle(
        &mut self,
        session: wasos_protocol::SessionId,
        handle: wasos_protocol::GpuHandle,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.turn.require_mutable(handle)?;
        self.inner.destroy_handle(session, handle)
    }
}

impl crate::GpuBackend for GpuAdapter {
    fn as_bridge_mut(&mut self) -> &mut dyn wasos_protocol::GpuBridge {
        &mut self.inner
    }

    fn begin_gpu_turn(
        &mut self,
        media_handles: Vec<wasos_protocol::GpuHandle>,
    ) -> &mut dyn wasos_protocol::GpuBridge {
        self.turn = GpuTurn {
            media_handles,
            ..Default::default()
        };
        self
    }

    fn attach_window(
        &mut self,
        handle: wasos_protocol::NativeWindowHandle,
        width: u32,
        height: u32,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.attach_window(handle, width, height)
    }

    fn detach_window(&mut self) {
        self.inner.detach_window();
    }

    fn render_offscreen(
        &mut self,
        session: wasos_protocol::SessionId,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, wasos_protocol::GpuError> {
        self.inner.render_session_offscreen(session, width, height)
    }

    fn present_window_3d(
        &mut self,
        session: wasos_protocol::SessionId,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        scene_dst: Option<(u32, u32, u32, u32)>,
        overlay: Option<(u32, u32, &[u8], (u32, u32, u32, u32))>,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.present_window_3d(
            session,
            win_w,
            win_h,
            chrome_h,
            chrome_rgba,
            scene_dst,
            overlay,
        )
    }

    fn present_window_2d(
        &mut self,
        win_w: u32,
        win_h: u32,
        chrome_h: u32,
        chrome_rgba: &[u8],
        fb_w: u32,
        fb_h: u32,
        fb_rgba: &[u8],
        dst_rect: (u32, u32, u32, u32),
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.present_window_2d(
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

    fn stats(&self) -> crate::GpuStats {
        crate::GpuStats {
            active_buffers: self.inner.active_buffers(),
            active_shaders: self.inner.active_shaders(),
            active_pipelines: self.inner.active_pipelines(),
            total_vram_bytes: self.inner.total_vram_bytes(),
        }
    }

    fn budget_stats(&self) -> crate::GpuBudgetStats {
        let s = self.inner.budget_stats();
        crate::GpuBudgetStats {
            shader_compiles: s.shader_compiles,
            command_submissions: s.command_submissions,
            inflight_work: s.inflight_work,
            total_vram_bytes: s.total_vram_bytes,
            child_pid: s.child_pid,
            host_vulkan_initialized: s.host_vulkan_initialized,
        }
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn session_vram_bytes(&self, session: wasos_protocol::SessionId) -> usize {
        self.inner.session_vram_bytes(session)
    }

    fn session_has_handles(&self, session: wasos_protocol::SessionId) -> bool {
        self.inner.session_has_handles(session)
    }

    fn session_limits(&self, session: wasos_protocol::SessionId) -> wasos_protocol::GpuLimits {
        self.inner.session_limits(session)
    }

    fn set_session_limits(
        &mut self,
        session: wasos_protocol::SessionId,
        limits: wasos_protocol::GpuLimits,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.set_session_limits(session, limits)
    }

    fn clear_session_limits(&mut self, session: wasos_protocol::SessionId) {
        self.inner.clear_session_limits(session);
    }

    fn physical_vram_bytes(&self) -> u64 {
        self.inner.physical_vram_bytes()
    }

    fn submission_id(&self, session: wasos_protocol::SessionId) -> Option<u64> {
        self.inner.submission_id(session)
    }

    fn invalidate_frame(&mut self, session: wasos_protocol::SessionId) {
        self.inner.invalidate_frame(session);
    }

    fn complete_session_inflight(
        &mut self,
        session: wasos_protocol::SessionId,
    ) -> Result<(), wasos_protocol::GpuError> {
        self.inner.complete_session_inflight(session)
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

#[cfg(test)]
mod tests {
    use super::GpuAdapter;
    use crate::GpuBackend;
    use wasos_protocol::{
        GpuBridge, GpuError, GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout,
        SessionId,
    };

    const PLANE: GpuTextureDesc = GpuTextureDesc {
        width: 2,
        height: 2,
        format: GpuTextureFormat::R8Unorm,
    };

    fn pipeline(bridge: &mut dyn GpuBridge, session: SessionId) -> GpuPipelineDesc {
        let shader = bridge
            .create_shader(
                session,
                r#"
            @group(0) @binding(0) var y: texture_2d<f32>;
            @group(0) @binding(1) var u: texture_2d<f32>;
            @group(0) @binding(2) var v: texture_2d<f32>;
            @vertex fn vs_main(@location(0) p: vec3f) -> @builtin(position) vec4f {
                return vec4f(p, 1.);
            }
            @fragment fn fs_main() -> @location(0) vec4f {
                let p = vec2i(0);
                return vec4f(textureLoad(y,p,0).r, textureLoad(u,p,0).r, textureLoad(v,p,0).r, 1.);
            }
        "#,
            )
            .unwrap();
        GpuPipelineDesc {
            shader,
            vertex_layout: GpuVertexLayout::Pos3Color3,
            depth_test: false,
            cull_back: false,
            alpha_blend: false,
            line_list: false,
        }
    }

    #[test]
    fn gpu_fair_turn_caps_and_preview_buffer() {
        let mut adapter = GpuAdapter {
            turn: Default::default(),
            inner: Default::default(),
        };
        let session = SessionId(1);
        let buffer = adapter
            .as_bridge_mut()
            .create_buffer(session, wasos_protocol::GpuBufferUsage::Vertex, 16)
            .unwrap();
        let bridge = adapter.begin_gpu_turn(vec![buffer]);
        assert_eq!(
            bridge.read_buffer(session, buffer, 0, 4),
            Err(GpuError::PermissionDenied)
        );
        assert_eq!(
            bridge.read_buffer_start(session, buffer, 0, 4),
            Err(GpuError::PermissionDenied)
        );
        assert_eq!(
            bridge.write_buffer(session, buffer, 0, &[0; 4]),
            Err(GpuError::PermissionDenied)
        );
        assert_eq!(
            bridge.copy_buffer(session, buffer, 0, buffer, 4, 4),
            Err(GpuError::PermissionDenied)
        );
        adapter.turn.transfers = super::GpuTurn::MAX_TRANSFERS - 1;
        assert_ne!(adapter.refresh_effective_caps(session).operations, 0);
        assert_eq!(adapter.refresh_effective_caps(session).operations, 0);
        let bridge = adapter.begin_gpu_turn(vec![]);
        assert_ne!(bridge.refresh_effective_caps(session).operations, 0);
        bridge.destroy_handle(session, buffer).unwrap();
    }

    #[test]
    fn gpu_fair_turn_progress() {
        let mut adapter = GpuAdapter {
            turn: Default::default(),
            inner: Default::default(),
        };
        let a = SessionId(1);
        let b = SessionId(2);
        let handle = adapter
            .begin_gpu_turn(vec![])
            .create_texture(a, PLANE)
            .unwrap();
        adapter.turn.transfer_time = super::GpuTurn::TRANSFER_TIME;
        assert_eq!(
            adapter.write_texture(a, handle, 2, &[1; 4]),
            Err(GpuError::QuotaExceeded)
        );
        adapter.destroy_handle(a, handle).unwrap();
        let bridge = adapter.begin_gpu_turn(vec![]);
        let other = bridge.create_texture(b, PLANE).unwrap();
        bridge.write_texture(b, other, 2, &[2; 4]).unwrap();
        bridge.destroy_handle(b, other).unwrap();
        assert_eq!(adapter.stats().total_vram_bytes, 0);
    }

    #[test]
    fn gpu_fair_turn_split_attack() {
        let mut turn = super::GpuTurn::default();
        for _ in 0..super::GpuTurn::MAX_TRANSFERS {
            assert_eq!(
                turn.transfer::<()>(|| Err(GpuError::InvalidHandle)),
                Err(GpuError::InvalidHandle)
            );
        }
        assert_eq!(
            turn.transfer::<()>(|| panic!("operación fuera de cuota")),
            Err(GpuError::QuotaExceeded)
        );
    }

    #[test]
    fn gpu_texture_bridge_planes() {
        let mut adapter = GpuAdapter {
            turn: Default::default(),
            inner: Default::default(),
        };
        let session = SessionId(1);
        let bridge = adapter.begin_gpu_turn(Vec::new());
        let planes = [76, 84, 255].map(|value| {
            let plane = bridge.create_texture(session, PLANE).unwrap();
            bridge
                .write_texture(session, plane, 2, &[value; 4])
                .unwrap();
            plane
        });
        let desc = pipeline(bridge, session);
        bridge
            .create_texture_pipeline(session, desc, &planes)
            .unwrap();
        assert_eq!(adapter.stats().total_vram_bytes, 12);
        assert_eq!(adapter.stats().active_pipelines, 1);
        adapter.close_session(session);
        assert_eq!(adapter.stats().total_vram_bytes, 0);
        assert_eq!(adapter.stats().active_pipelines, 0);
    }

    #[test]
    fn gpu_authority_media_plane_attack() {
        use wasos_protocol::{GpuCommand, GpuHandle, GpuTextureRegion, encode_gpu_commands};
        let mut adapter = GpuAdapter {
            turn: Default::default(),
            inner: Default::default(),
        };
        let owner = SessionId(1);
        let planes = [76, 84, 255].map(|value| {
            let media = adapter.as_bridge_mut();
            let handle = media.create_texture(owner, PLANE).unwrap();
            media.write_texture(owner, handle, 2, &[value; 4]).unwrap();
            handle
        });
        let bridge = adapter.begin_gpu_turn(planes.to_vec());
        let desc = pipeline(bridge, owner);
        bridge
            .create_texture_pipeline(owner, desc, &planes)
            .unwrap();
        let plane = planes[0];
        assert_eq!(
            bridge.write_texture(owner, plane, 2, &[0; 4]),
            Err(GpuError::PermissionDenied)
        );
        assert_eq!(
            bridge.read_texture_start(
                owner,
                plane,
                GpuTextureRegion {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2
                }
            ),
            Err(GpuError::PermissionDenied)
        );
        assert_eq!(
            bridge.destroy_handle(owner, plane),
            Err(GpuError::PermissionDenied)
        );
        let batch = encode_gpu_commands(&[
            GpuCommand::BeginRenderPassOffscreen {
                color: plane,
                depth: GpuHandle(0),
                clear_r: 0.,
                clear_g: 0.,
                clear_b: 0.,
                clear_a: 1.,
            },
            GpuCommand::EndRenderPass,
        ]);
        assert_eq!(
            bridge.submit_commands(owner, &batch),
            Err(GpuError::PermissionDenied)
        );
        adapter
            .as_bridge_mut()
            .write_texture(owner, plane, 2, &[2; 4])
            .unwrap();
        adapter.close_session(owner);
        assert_eq!(adapter.stats().total_vram_bytes, 0);
    }

    #[test]
    fn gpu_texture_bridge_owner_attack() {
        let mut adapter = GpuAdapter {
            turn: Default::default(),
            inner: Default::default(),
        };
        let (owner, other) = (SessionId(1), SessionId(2));
        let foreign = adapter.create_texture(owner, PLANE).unwrap();
        let y = adapter.create_texture(other, PLANE).unwrap();
        let u = adapter.create_texture(other, PLANE).unwrap();
        let desc = pipeline(&mut adapter, other);
        assert_eq!(
            adapter.write_texture(other, foreign, 2, &[1; 4]),
            Err(GpuError::PermissionDenied)
        );
        assert_eq!(
            adapter.create_texture_pipeline(other, desc, &[y, u, foreign]),
            Err(GpuError::PermissionDenied)
        );
        assert_eq!(adapter.stats().active_pipelines, 0);
        adapter.close_session(other);
        assert_eq!(adapter.stats().total_vram_bytes, 4);
        adapter
            .begin_gpu_turn(Vec::new())
            .write_texture(owner, foreign, 2, &[2; 4])
            .unwrap();
        adapter.close_session(owner);
        assert_eq!(adapter.stats().total_vram_bytes, 0);
    }

    #[test]
    fn gpu_child_binary_prefers_dedicated_helper() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "wasos-gpu-child-resolve-{}-{stamp}",
            std::process::id()
        ));
        let deps = root.join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let test_exe = deps.join(format!("gpu_test{suffix}"));
        let child_bin = root.join(format!("wasos-gpu-child{suffix}"));
        std::fs::write(&test_exe, b"test").unwrap();
        std::fs::write(&child_bin, b"gpu-child").unwrap();
        assert_eq!(super::resolve_gpu_child_binary_from(&test_exe), child_bin);
        let sibling_parent = root.join(format!("wasos-desktop{suffix}"));
        std::fs::write(&sibling_parent, b"desktop").unwrap();
        assert_eq!(
            super::resolve_gpu_child_binary_from(&sibling_parent),
            child_bin
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
