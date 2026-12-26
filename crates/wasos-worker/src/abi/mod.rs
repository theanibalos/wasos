//! Implementación de la ABI `wasos_v0` dividida por dominio.

mod audio;
mod blocks;
mod fs;
mod gpu;
mod manager;
mod media;
mod net;
mod storage;
mod surface;
mod validate;

pub use manager::AbiManager;
pub use validate::ValidatedAbiModule;

use std::collections::VecDeque;
use std::sync::Mutex;
use wasmtime::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
    TypedFunc,
};
use wasos_protocol::{
    AbiError, AbiEvent, AbiFrameReport, AbiLimits, AbiNavRequest, AudioBridge, AudioStreamId,
    ClipboardBridge, DirHandle, FetchBridge, FetchRequestId, FileHandle, FileRights, FsBridge,
    GamepadSnapshot, GpuBridge, GpuHandle, LocalConnId, LocalListenerId, LocalServerBridge,
    MediaAbiBridge, ReadRequestId, ResourceBridge, SessionId, StorageAbiBridge, WsBridge,
    WsChannelId,
};

pub const ABI_PROVIDER_ID: u64 = 15;

static ABI_COMPILER: Mutex<()> = Mutex::new(());

pub(super) struct AbiHostState {
    pub(super) session: SessionId,
    pub(super) store_limits: StoreLimits,
    pub(super) limits: AbiLimits,
    pub(super) events: VecDeque<AbiEvent>,
    pub(super) events_consumed: usize,
    pub(super) gamepads: [GamepadSnapshot; 4],
    pub(super) now_ms: u64,
    pub(super) frame_seq: u64,
    pub(super) pending_frame: Option<(u32, u32, Vec<u8>)>,
    pub(super) logs: Vec<String>,
    pub(super) user_activated: bool,
    pub(super) activation_used_in_frame: bool,
    pub(super) pending_nav: Option<AbiNavRequest>,
    pub(super) gpu_bridge: Option<*mut dyn GpuBridge>,
    pub(super) gpu_submitted: bool,
    // Al destruir un plano el servicio también retira sus pipelines dependientes.
    pub(super) owned_gpu_handles: Vec<(GpuHandle, [GpuHandle; 3])>,
    // Planos de vídeo cedidos por `media_video_planes` en modo solo lectura.
    pub(super) readonly_gpu_handles: Vec<GpuHandle>,
    pub(super) resource_bridge: Option<*mut dyn ResourceBridge>,
    pub(super) owned_read_requests: Vec<ReadRequestId>,
    pub(super) audio_bridge: Option<*mut dyn AudioBridge>,
    pub(super) owned_audio_streams: Vec<AudioStreamId>,
    pub(super) fetch_bridge: Option<*mut dyn FetchBridge>,
    pub(super) owned_fetch_requests: Vec<FetchRequestId>,
    pub(super) ws_bridge: Option<*mut dyn WsBridge>,
    pub(super) owned_ws_channels: Vec<WsChannelId>,
    pub(super) fs_bridge: Option<*mut dyn FsBridge>,
    pub(super) owned_file_handles: Vec<(i64, FileHandle, FileRights)>,
    pub(super) pending_file_pick_rights: Option<FileRights>,
    pub(super) next_file_token: i64,
    pub(super) owned_dir_handles: Vec<(i64, DirHandle, FileRights)>,
    pub(super) pending_dir_pick_rights: Option<FileRights>,
    pub(super) next_dir_token: i64,
    pub(super) clipboard_bridge: Option<*mut dyn ClipboardBridge>,
    pub(super) media_bridge: Option<*mut dyn MediaAbiBridge>,
    pub(super) owned_media_handles: Vec<i64>,
    pub(super) storage_bridge: Option<*mut dyn StorageAbiBridge>,
    pub(super) local_server_bridge: Option<*mut dyn LocalServerBridge>,
    pub(super) owned_local_listeners: Vec<LocalListenerId>,
    pub(super) owned_local_conns: Vec<LocalConnId>,
}

struct HostBridgeScope<'a> {
    store: &'a mut Store<AbiHostState>,
}

impl Drop for HostBridgeScope<'_> {
    fn drop(&mut self) {
        let st = self.store.data_mut();
        st.gpu_bridge = None;
        st.resource_bridge = None;
        st.audio_bridge = None;
        st.fetch_bridge = None;
        st.ws_bridge = None;
        st.fs_bridge = None;
        st.clipboard_bridge = None;
        st.media_bridge = None;
        st.storage_bridge = None;
        st.local_server_bridge = None;
    }
}

pub(super) fn guest_bytes<'a>(
    caller: &'a mut Caller<'_, AbiHostState>,
    ptr: i32,
    len: i32,
) -> Option<&'a [u8]> {
    let start = usize::try_from(ptr).ok()?;
    let end = start.checked_add(usize::try_from(len).ok()?)?;
    guest_memory(caller)?.data(&*caller).get(start..end)
}

pub(crate) struct AbiInstance {
    store: Store<AbiHostState>,
    limits: AbiLimits,
    frame_fn: TypedFunc<i32, ()>,
    on_demand: bool,
}

impl AbiInstance {
    pub(crate) fn build_engine(limits: &AbiLimits) -> Result<Engine, AbiError> {
        let mut config = Config::new();
        config
            .consume_fuel(true)
            .memory_init_cow(false)
            .memory_reservation(limits.max_memory_bytes as u64)
            .memory_reservation_for_growth(0)
            .memory_guard_size(64 * 1024);
        Engine::new(&config).map_err(|_| AbiError::ExecutionFailed)
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub(crate) fn instantiate(
        owner: SessionId,
        engine: &Engine,
        validated: &ValidatedAbiModule,
        limits: AbiLimits,
        width: u32,
        height: u32,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
    ) -> Result<Self, AbiError> {
        Self::instantiate_with_media(
            owner, engine, validated, limits, width, height, gpu, resources, audio, fetch, ws, fs,
            clipboard, None,
        )
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub(crate) fn instantiate_with_media(
        owner: SessionId,
        engine: &Engine,
        validated: &ValidatedAbiModule,
        limits: AbiLimits,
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
    ) -> Result<Self, AbiError> {
        Self::instantiate_with_storage(
            owner, engine, validated, limits, width, height, gpu, resources, audio, fetch, ws, fs,
            clipboard, media, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn instantiate_with_storage(
        owner: SessionId,
        engine: &Engine,
        validated: &ValidatedAbiModule,
        limits: AbiLimits,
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
    ) -> Result<Self, AbiError> {
        let _ = limits.validate_surface_bytes(width, height)?;

        let module = {
            let _slot = ABI_COMPILER.lock().map_err(|_| AbiError::ExecutionFailed)?;
            Module::from_binary(engine, validated.as_bytes())
                .map_err(|_| AbiError::InvalidModule)?
        };

        let mut linker: Linker<AbiHostState> = Linker::new(engine);
        surface::register_core_hostcalls(&mut linker)?;
        gpu::register_gpu_hostcalls(&mut linker)?;
        blocks::register_block_hostcalls(&mut linker)?;
        audio::register_audio_hostcalls(&mut linker)?;
        net::register_net_hostcalls(&mut linker)?;
        fs::register_fs_and_clipboard_hostcalls(&mut linker)?;
        media::register_media_hostcalls(&mut linker)?;
        storage::register_storage_hostcalls(&mut linker)?;

        let store_limits = StoreLimitsBuilder::new()
            .instances(1)
            .memories(1)
            .memory_size(limits.max_memory_bytes)
            .tables(1)
            .table_elements(256)
            .trap_on_grow_failure(true)
            .build();
        let state = AbiHostState {
            session: owner,
            store_limits,
            limits,
            events: VecDeque::new(),
            events_consumed: 0,
            gamepads: [GamepadSnapshot::empty(); 4],
            now_ms: 0,
            frame_seq: 0,
            pending_frame: None,
            logs: Vec::new(),
            user_activated: false,
            activation_used_in_frame: false,
            pending_nav: None,
            gpu_bridge: None,
            gpu_submitted: false,
            owned_gpu_handles: Vec::new(),
            readonly_gpu_handles: Vec::new(),
            resource_bridge: None,
            owned_read_requests: Vec::new(),
            audio_bridge: None,
            owned_audio_streams: Vec::new(),
            fetch_bridge: None,
            owned_fetch_requests: Vec::new(),
            ws_bridge: None,
            owned_ws_channels: Vec::new(),
            fs_bridge: None,
            owned_file_handles: Vec::new(),
            pending_file_pick_rights: None,
            next_file_token: 1,
            owned_dir_handles: Vec::new(),
            pending_dir_pick_rights: None,
            next_dir_token: 1,
            clipboard_bridge: None,
            media_bridge: None,
            owned_media_handles: Vec::new(),
            storage_bridge: None,
            local_server_bridge: None,
            owned_local_listeners: Vec::new(),
            owned_local_conns: Vec::new(),
        };
        let mut store = Store::new(engine, state);
        store.limiter(|st| &mut st.store_limits);
        store
            .set_fuel(limits.max_fuel_per_init)
            .map_err(|_| AbiError::ExecutionFailed)?;

        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(map_wasm_err)?;
        let init_fn = instance
            .get_typed_func::<(i32, i32), ()>(&mut store, "wasos_init")
            .map_err(|_| AbiError::MissingExport)?;
        let frame_fn = instance
            .get_typed_func::<i32, ()>(&mut store, "wasos_frame")
            .map_err(|_| AbiError::MissingExport)?;

        let init_res = {
            if let Some(bridge) = gpu {
                let raw: *mut (dyn GpuBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `gpu_bridge` en `Drop` antes de que finalice el préstamo `gpu`.
                let erased: *mut (dyn GpuBridge + 'static) = unsafe { std::mem::transmute(raw) };
                store.data_mut().gpu_bridge = Some(erased);
            }
            if let Some(bridge) = resources {
                let raw: *mut (dyn ResourceBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `resource_bridge` en `Drop` antes de que finalice el préstamo `resources`.
                let erased: *mut (dyn ResourceBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                store.data_mut().resource_bridge = Some(erased);
            }
            if let Some(bridge) = audio {
                let raw: *mut (dyn AudioBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `audio_bridge` en `Drop` antes de que finalice el préstamo `audio`.
                let erased: *mut (dyn AudioBridge + 'static) = unsafe { std::mem::transmute(raw) };
                store.data_mut().audio_bridge = Some(erased);
            }
            if let Some(bridge) = fetch {
                let raw: *mut (dyn FetchBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `fetch_bridge` en `Drop` antes de que finalice el préstamo `fetch`.
                let erased: *mut (dyn FetchBridge + 'static) = unsafe { std::mem::transmute(raw) };
                store.data_mut().fetch_bridge = Some(erased);
            }
            if let Some(bridge) = ws {
                let raw: *mut (dyn WsBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `ws_bridge` en `Drop` antes de que finalice el préstamo `ws`.
                let erased: *mut (dyn WsBridge + 'static) = unsafe { std::mem::transmute(raw) };
                store.data_mut().ws_bridge = Some(erased);
            }
            if let Some(bridge) = fs {
                let raw: *mut (dyn FsBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `fs_bridge` en `Drop` antes de que finalice el préstamo `fs`.
                let erased: *mut (dyn FsBridge + 'static) = unsafe { std::mem::transmute(raw) };
                store.data_mut().fs_bridge = Some(erased);
            }
            if let Some(bridge) = clipboard {
                let raw: *mut (dyn ClipboardBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `clipboard_bridge` en `Drop` antes de que finalice el préstamo `clipboard`.
                let erased: *mut (dyn ClipboardBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                store.data_mut().clipboard_bridge = Some(erased);
            }
            if let Some(bridge) = media {
                let raw: *mut (dyn MediaAbiBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `media_bridge` en `Drop` antes de que finalice el préstamo `media`.
                let erased: *mut (dyn MediaAbiBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                store.data_mut().media_bridge = Some(erased);
            }
            if let Some(bridge) = storage {
                let raw: *mut (dyn StorageAbiBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` borra `storage_bridge` en `Drop` antes de que finalice el préstamo `storage`.
                let erased: *mut (dyn StorageAbiBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                store.data_mut().storage_bridge = Some(erased);
            }
            let scope = HostBridgeScope { store: &mut store };
            let res = init_fn
                .call(
                    &mut *scope.store,
                    (
                        i32::try_from(width).map_err(|_| AbiError::InvalidSurfaceDimensions)?,
                        i32::try_from(height).map_err(|_| AbiError::InvalidSurfaceDimensions)?,
                    ),
                )
                .map_err(map_wasm_err);
            if res.is_err() {
                if let Some(bridge_ptr) = scope.store.data().gpu_bridge {
                    let handles = std::mem::take(&mut scope.store.data_mut().owned_gpu_handles);
                    for (h, _) in handles.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).destroy_handle(owner, h) };
                    }
                }
                if let Some(bridge_ptr) = scope.store.data().resource_bridge {
                    let reqs = std::mem::take(&mut scope.store.data_mut().owned_read_requests);
                    for r in reqs.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).cancel_read(owner, r) };
                    }
                }
                if let Some(bridge_ptr) = scope.store.data().audio_bridge {
                    let streams = std::mem::take(&mut scope.store.data_mut().owned_audio_streams);
                    for s in streams.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).close_stream(owner, s) };
                    }
                }
                if let Some(bridge_ptr) = scope.store.data().fetch_bridge {
                    let reqs = std::mem::take(&mut scope.store.data_mut().owned_fetch_requests);
                    for r in reqs.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).cancel_fetch(owner, r) };
                    }
                }
                if let Some(bridge_ptr) = scope.store.data().ws_bridge {
                    let chs = std::mem::take(&mut scope.store.data_mut().owned_ws_channels);
                    for c in chs.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).close_ws(owner, c) };
                    }
                }
                if let Some(bridge_ptr) = scope.store.data().fs_bridge {
                    let had_pending_dir_pick = scope
                        .store
                        .data_mut()
                        .pending_dir_pick_rights
                        .take()
                        .is_some();
                    if had_pending_dir_pick {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).cancel_pick_dir(owner) };
                    }
                    let dirs = std::mem::take(&mut scope.store.data_mut().owned_dir_handles);
                    for (_, d, _) in dirs.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).revoke_dir(owner, d) };
                    }
                    let handles = std::mem::take(&mut scope.store.data_mut().owned_file_handles);
                    for (_, h, _) in handles.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).revoke_file(owner, h) };
                    }
                }
                if let Some(bridge_ptr) = scope.store.data().media_bridge {
                    let handles = std::mem::take(&mut scope.store.data_mut().owned_media_handles);
                    for h in handles.into_iter().rev() {
                        // SAFETY: `bridge_ptr` sigue vivo mientras `scope` no se haya soltado.
                        let _ = unsafe { (&mut *bridge_ptr).close(owner, h as u64) };
                    }
                }
            }
            res
        };
        init_res?;

        let st = store.data_mut();
        st.events.clear();
        st.events_consumed = 0;
        st.pending_frame = None;
        st.logs.clear();
        st.user_activated = false;
        st.pending_nav = None;
        st.gpu_submitted = false;

        Ok(Self {
            store,
            limits,
            frame_fn,
            on_demand: validated.on_demand,
        })
    }

    pub(crate) fn set_gamepad_states(&mut self, states: [GamepadSnapshot; 4]) {
        self.store.data_mut().gamepads = states;
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub(crate) fn step_frame(
        &mut self,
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
        self.step_frame_with_media(
            dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard, None,
        )
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub(crate) fn step_frame_with_media(
        &mut self,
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
        self.step_frame_with_storage(
            dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard, media, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step_frame_with_storage(
        &mut self,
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
        self.step_frame_with_local_server(
            dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard, media, storage,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step_frame_with_local_server(
        &mut self,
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
        {
            let st = self.store.data_mut();
            st.events.clear();
            st.events.extend(events);
            st.events_consumed = 0;
            st.now_ms = now_ms;
            st.pending_frame = None;
            st.logs.clear();
            st.user_activated = false;
            st.activation_used_in_frame = false;
            st.pending_nav = None;
            st.gpu_submitted = false;
        }
        self.store
            .set_fuel(self.limits.max_fuel_per_frame)
            .map_err(|_| AbiError::ExecutionFailed)?;

        let dt = i32::try_from(dt_ms).unwrap_or(i32::MAX);
        {
            if let Some(bridge) = gpu {
                let raw: *mut (dyn GpuBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `gpu_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn GpuBridge + 'static) = unsafe { std::mem::transmute(raw) };
                self.store.data_mut().gpu_bridge = Some(erased);
            }
            if let Some(bridge) = resources {
                let raw: *mut (dyn ResourceBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `resource_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn ResourceBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                self.store.data_mut().resource_bridge = Some(erased);
            }
            if let Some(bridge) = audio {
                let raw: *mut (dyn AudioBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `audio_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn AudioBridge + 'static) = unsafe { std::mem::transmute(raw) };
                self.store.data_mut().audio_bridge = Some(erased);
            }
            if let Some(bridge) = fetch {
                let raw: *mut (dyn FetchBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `fetch_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn FetchBridge + 'static) = unsafe { std::mem::transmute(raw) };
                self.store.data_mut().fetch_bridge = Some(erased);
            }
            if let Some(bridge) = ws {
                let raw: *mut (dyn WsBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `ws_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn WsBridge + 'static) = unsafe { std::mem::transmute(raw) };
                self.store.data_mut().ws_bridge = Some(erased);
            }
            if let Some(bridge) = fs {
                let raw: *mut (dyn FsBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `fs_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn FsBridge + 'static) = unsafe { std::mem::transmute(raw) };
                self.store.data_mut().fs_bridge = Some(erased);
            }
            if let Some(bridge) = clipboard {
                let raw: *mut (dyn ClipboardBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `clipboard_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn ClipboardBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                self.store.data_mut().clipboard_bridge = Some(erased);
            }
            if let Some(bridge) = media {
                let raw: *mut (dyn MediaAbiBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `media_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn MediaAbiBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                self.store.data_mut().media_bridge = Some(erased);
            }
            if let Some(bridge) = storage {
                let raw: *mut (dyn StorageAbiBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `storage_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn StorageAbiBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                self.store.data_mut().storage_bridge = Some(erased);
            }
            if let Some(bridge) = local_server {
                let raw: *mut (dyn LocalServerBridge + '_) = bridge;
                // SAFETY: `HostBridgeScope` limpia `local_server_bridge` en `Drop` antes de salir de este bloque.
                let erased: *mut (dyn LocalServerBridge + 'static) =
                    unsafe { std::mem::transmute(raw) };
                self.store.data_mut().local_server_bridge = Some(erased);
            }
            let scope = HostBridgeScope {
                store: &mut self.store,
            };
            self.frame_fn
                .call(&mut *scope.store, dt)
                .map_err(map_wasm_err)?;
        }

        let st = self.store.data_mut();
        st.events.clear();
        st.user_activated = false;
        st.activation_used_in_frame = false;
        Ok(AbiFrameReport {
            presented: st.pending_frame.take(),
            events_consumed: st.events_consumed,
            logs: std::mem::take(&mut st.logs),
            nav_request: st.pending_nav.take(),
            gpu_submitted: st.gpu_submitted,
            on_demand: self.on_demand,
        })
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub(crate) fn destroy_bridge_resources_with_media(
        &mut self,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
    ) {
        self.destroy_bridge_resources_with_local_server(
            gpu, resources, audio, fetch, ws, fs, media, None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn destroy_bridge_resources_with_local_server(
        &mut self,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        local_server: Option<&mut dyn LocalServerBridge>,
    ) {
        let handles = std::mem::take(&mut self.store.data_mut().owned_gpu_handles);
        self.store.data_mut().readonly_gpu_handles.clear();
        let reqs = std::mem::take(&mut self.store.data_mut().owned_read_requests);
        let streams = std::mem::take(&mut self.store.data_mut().owned_audio_streams);
        let fetches = std::mem::take(&mut self.store.data_mut().owned_fetch_requests);
        let channels = std::mem::take(&mut self.store.data_mut().owned_ws_channels);
        let local_listeners = std::mem::take(&mut self.store.data_mut().owned_local_listeners);
        let local_conns = std::mem::take(&mut self.store.data_mut().owned_local_conns);
        let file_handles = std::mem::take(&mut self.store.data_mut().owned_file_handles);
        let dir_handles = std::mem::take(&mut self.store.data_mut().owned_dir_handles);
        let had_pending_pick = self
            .store
            .data_mut()
            .pending_file_pick_rights
            .take()
            .is_some();
        let had_pending_dir_pick = self
            .store
            .data_mut()
            .pending_dir_pick_rights
            .take()
            .is_some();
        let media_handles = std::mem::take(&mut self.store.data_mut().owned_media_handles);
        let session = self.store.data().session;
        if let Some(bridge) = local_server {
            for c in local_conns.into_iter().rev() {
                let _ = bridge.close_conn(session, c);
            }
            for l in local_listeners.into_iter().rev() {
                let _ = bridge.close_listener(session, l);
            }
        }
        if let Some(bridge) = media {
            for h in media_handles.into_iter().rev() {
                let _ = bridge.close(session, h as u64);
            }
        }
        if let Some(bridge) = gpu {
            for (h, _) in handles.into_iter().rev() {
                let _ = bridge.destroy_handle(session, h);
            }
        }
        if let Some(bridge) = resources {
            for r in reqs.into_iter().rev() {
                let _ = bridge.cancel_read(session, r);
            }
        }
        if let Some(bridge) = audio {
            for s in streams.into_iter().rev() {
                let _ = bridge.close_stream(session, s);
            }
        }
        if let Some(bridge) = fetch {
            for f in fetches.into_iter().rev() {
                let _ = bridge.cancel_fetch(session, f);
            }
        }
        if let Some(bridge) = ws {
            for c in channels.into_iter().rev() {
                let _ = bridge.close_ws(session, c);
            }
        }
        if let Some(bridge) = fs {
            if had_pending_pick {
                let _ = bridge.cancel_pick_file(session);
            }
            if had_pending_dir_pick {
                let _ = bridge.cancel_pick_dir(session);
            }
            for (_, d, _) in dir_handles.into_iter().rev() {
                let _ = bridge.revoke_dir(session, d);
            }
            for (_, h, _) in file_handles.into_iter().rev() {
                let _ = bridge.revoke_file(session, h);
            }
        }
    }
}

pub(super) fn guest_memory(caller: &mut Caller<'_, AbiHostState>) -> Option<Memory> {
    caller
        .get_export("memory")
        .and_then(|ext| ext.into_memory())
}

fn map_wasm_err(err: wasmtime::Error) -> AbiError {
    if matches!(err.downcast_ref::<Trap>(), Some(Trap::OutOfFuel)) {
        AbiError::OutOfFuel
    } else {
        AbiError::ExecutionFailed
    }
}

#[cfg(test)]
mod tests;
