//! Proveedor `AbiManager` (ciclo de vida, cuotas y despacho a `AbiInstance`).

use super::{ABI_PROVIDER_ID, AbiInstance, EpochTicker, ValidatedAbiModule};
use std::collections::BTreeMap;
use wasmtime::Engine;
use wasos_protocol::{
    AbiError, AbiEvent, AbiFrameReport, AbiInstanceId, AbiLimits, AudioBridge, ClipboardBridge,
    FetchBridge, FsBridge, GamepadSnapshot, GpuBridge, LocalServerBridge, MediaAbiBridge, Provider,
    ResourceBridge, SessionId, StorageAbiBridge, WsBridge,
};

struct ManagedInstance {
    owner: SessionId,
    instance: AbiInstance,
}

/// Gestor multi-sesión acotado de instancias `wasos_v1` (provider 15).
pub struct AbiManager {
    limits: AbiLimits,
    engine: Option<Engine>,
    ticker: Option<EpochTicker>,
    next_id: u64,
    gamepads: [GamepadSnapshot; 4],
    instances: BTreeMap<u64, ManagedInstance>,
}

impl Default for AbiManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for AbiManager {
    fn id(&self) -> u64 {
        ABI_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl AbiManager {
    pub fn new() -> Self {
        Self {
            limits: AbiLimits::default(),
            engine: None,
            ticker: None,
            next_id: 1,
            gamepads: [GamepadSnapshot::empty(); 4],
            instances: BTreeMap::new(),
        }
    }

    pub fn with_limits(limits: AbiLimits) -> Result<Self, AbiError> {
        let validated = limits.validate()?;
        Ok(Self {
            limits: validated,
            engine: None,
            ticker: None,
            next_id: 1,
            gamepads: [GamepadSnapshot::empty(); 4],
            instances: BTreeMap::new(),
        })
    }

    pub fn set_gamepad_states(&mut self, states: [GamepadSnapshot; 4]) {
        self.gamepads = states;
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

    pub fn spawn(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_gpu(owner, bytes, width, height, None)
    }

    pub fn spawn_with_gpu(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_bridges(owner, bytes, width, height, gpu, None)
    }

    pub fn spawn_with_bridges(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_all_bridges(owner, bytes, width, height, gpu, resources, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_all_bridges(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_fetch_bridge(owner, bytes, width, height, gpu, resources, audio, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_fetch_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_ws_bridge(
            owner, bytes, width, height, gpu, resources, audio, fetch, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_ws_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_fs_bridge(
            owner, bytes, width, height, gpu, resources, audio, fetch, ws, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_fs_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_clipboard_bridge(
            owner, bytes, width, height, gpu, resources, audio, fetch, ws, fs, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_clipboard_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_media_bridge(
            owner, bytes, width, height, gpu, resources, audio, fetch, ws, fs, clipboard, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_media_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_storage_bridge(
            owner, bytes, width, height, gpu, resources, audio, fetch, ws, fs, clipboard, media,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_storage_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        storage: Option<&mut dyn StorageAbiBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        self.spawn_with_limits_and_storage_bridge(
            owner, bytes, width, height, None, gpu, resources, audio, fetch, ws, fs, clipboard,
            media, storage,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_limits_and_storage_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<AbiLimits>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        storage: Option<&mut dyn StorageAbiBridge>,
    ) -> Result<AbiInstanceId, AbiError> {
        let (id, _, _) = self.spawn_with_limits_aot_and_storage_bridge(
            owner,
            bytes,
            width,
            height,
            limits_override,
            None,
            false,
            gpu,
            resources,
            audio,
            fetch,
            ws,
            fs,
            clipboard,
            media,
            storage,
        )?;
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_limits_aot_and_storage_bridge(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<AbiLimits>,
        precompiled: Option<&[u8]>,
        capture_aot: bool,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        storage: Option<&mut dyn StorageAbiBridge>,
    ) -> Result<(AbiInstanceId, Option<Vec<u8>>, bool), AbiError> {
        let effective_limits = match limits_override {
            Some(ov) => ov.validate()?,
            None => self.limits,
        };
        if self.instances.len() >= self.limits.max_instances {
            return Err(AbiError::InstanceLimitExceeded);
        }
        let validated = ValidatedAbiModule::parse_with_limits(bytes, &effective_limits)?;
        let custom_engine = if effective_limits.max_memory_bytes != self.limits.max_memory_bytes
            || effective_limits.wasm_threads_enabled() != self.limits.wasm_threads_enabled()
        {
            Some(AbiInstance::build_engine(&effective_limits)?)
        } else {
            None
        };
        let engine = match (&custom_engine, &self.engine) {
            (Some(engine), _) => engine,
            (None, Some(engine)) => engine,
            (None, None) => {
                let created = AbiInstance::build_engine(&self.limits)?;
                self.engine.insert(created)
            }
        };
        let ticker = match &self.ticker {
            Some(ticker) => ticker,
            None => {
                let created = EpochTicker::new().map_err(|_| AbiError::ExecutionFailed)?;
                self.ticker.insert(created)
            }
        };
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(AbiError::InstanceLimitExceeded)?;
        let (module, captured_aot, aot_used) = AbiInstance::compile_or_deserialize_module(
            engine,
            &validated,
            precompiled,
            capture_aot,
        )?;
        let instance = AbiInstance::instantiate_module_with_storage_and_ticker(
            owner,
            engine,
            &module,
            validated.on_demand,
            effective_limits,
            width,
            height,
            gpu,
            resources,
            audio,
            fetch,
            ws,
            fs,
            clipboard,
            media,
            storage,
            ticker,
        )?;
        let id = AbiInstanceId(self.next_id);
        self.next_id = next_id;
        self.instances
            .insert(id.0, ManagedInstance { owner, instance });
        Ok((id, captured_aot, aot_used))
    }

    pub fn step_frame(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_gpu(caller, id, dt_ms, now_ms, events, None)
    }

    pub fn step_frame_with_gpu(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_bridges(caller, id, dt_ms, now_ms, events, gpu, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_bridges(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_all_bridges(caller, id, dt_ms, now_ms, events, gpu, resources, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_all_bridges(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_fetch_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_fetch_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_ws_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_ws_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_fs_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_fs_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_clipboard_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_clipboard_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_media_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_media_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_storage_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard,
            media, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_storage_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        storage: Option<&mut dyn StorageAbiBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_frame_with_local_server_bridge(
            caller, id, dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard,
            media, storage, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_frame_with_local_server_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        storage: Option<&mut dyn StorageAbiBridge>,
        local_server: Option<&mut dyn LocalServerBridge>,
    ) -> Result<AbiFrameReport, AbiError> {
        let entry = self
            .instances
            .get_mut(&id.0)
            .ok_or(AbiError::InstanceNotFound)?;
        if entry.owner != caller {
            return Err(AbiError::WrongOwner);
        }
        entry.instance.set_gamepad_states(self.gamepads);
        entry.instance.step_frame_with_local_server_and_ticker(
            dt_ms,
            now_ms,
            events,
            gpu,
            resources,
            audio,
            fetch,
            ws,
            fs,
            clipboard,
            media,
            storage,
            local_server,
            self.ticker.as_ref(),
        )
    }

    pub fn destroy(&mut self, caller: SessionId, id: AbiInstanceId) -> Result<(), AbiError> {
        self.destroy_with_gpu(caller, id, None)
    }

    pub fn destroy_with_gpu(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
    ) -> Result<(), AbiError> {
        self.destroy_with_bridges(caller, id, gpu, None)
    }

    pub fn destroy_with_bridges(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
    ) -> Result<(), AbiError> {
        self.destroy_with_all_bridges(caller, id, gpu, resources, None)
    }

    pub fn destroy_with_all_bridges(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
    ) -> Result<(), AbiError> {
        self.destroy_with_fetch_bridge(caller, id, gpu, resources, audio, None)
    }

    pub fn destroy_with_fetch_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
    ) -> Result<(), AbiError> {
        self.destroy_with_ws_bridge(caller, id, gpu, resources, audio, fetch, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn destroy_with_ws_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
    ) -> Result<(), AbiError> {
        self.destroy_with_fs_bridge(caller, id, gpu, resources, audio, fetch, ws, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn destroy_with_fs_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
    ) -> Result<(), AbiError> {
        self.destroy_with_media_bridge(caller, id, gpu, resources, audio, fetch, ws, fs, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn destroy_with_media_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
    ) -> Result<(), AbiError> {
        self.destroy_with_local_server_bridge(
            caller, id, gpu, resources, audio, fetch, ws, fs, media, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn destroy_with_local_server_bridge(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        local_server: Option<&mut dyn LocalServerBridge>,
    ) -> Result<(), AbiError> {
        let entry = self
            .instances
            .get(&id.0)
            .ok_or(AbiError::InstanceNotFound)?;
        if entry.owner != caller {
            return Err(AbiError::WrongOwner);
        }
        if let Some(mut removed) = self.instances.remove(&id.0) {
            removed.instance.destroy_bridge_resources_with_local_server(
                gpu,
                resources,
                audio,
                fetch,
                ws,
                fs,
                media,
                local_server,
            );
        }
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.instances.retain(|_, entry| entry.owner != session);
    }

    pub fn clear_all(&mut self) {
        self.instances.clear();
    }
}
