//! Implementación de la ABI `wasos_v0` dividida por dominio.

mod audio;
mod blocks;
mod epoch;
mod fs;
mod gpu;
mod manager;
mod media;
mod net;
mod storage;
mod surface;
mod threads;
mod v1;
mod validate;
mod wasi_lite;

pub(crate) use epoch::EpochTicker;
pub use manager::AbiManager;
pub(crate) use threads::GuestThreadPool;
pub use validate::{AbiVersion, ValidatedAbiModule, diagnose_abi_module};

/// Calcula una huella determinista de 32 bytes para invalidar caché AOT ante cambios
/// de versión de Wasmtime, arquitectura, SO o configuración del `Engine`.
pub fn aot_engine_fingerprint(limits: &AbiLimits) -> Result<[u8; 32], AbiError> {
    let limits = limits.validate()?;
    let mut buf = Vec::with_capacity(128);
    buf.extend_from_slice(b"wasos-aot-v1\0");
    buf.extend_from_slice(b"wasmtime-51\0");
    buf.extend_from_slice(env!("CARGO_PKG_VERSION").as_bytes());
    buf.push(0);
    buf.extend_from_slice(std::env::consts::ARCH.as_bytes());
    buf.push(0);
    buf.extend_from_slice(std::env::consts::OS.as_bytes());
    buf.push(0);
    // Flags explícitos de `AbiInstance::build_engine`.
    buf.push(1); // epoch_interruption = true
    buf.push(1); // wasm_simd = true
    buf.push(0); // memory_init_cow = false
    buf.push(u8::from(limits.wasm_threads_enabled()));
    buf.extend_from_slice(&(limits.max_memory_bytes as u64).to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes()); // memory_reservation_for_growth = 0
    buf.extend_from_slice(&(64u64 * 1024).to_le_bytes()); // memory_guard_size = 64 KiB
    Ok(wasos_protocol::sha256(&buf).0)
}

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wasmtime::{
    Caller, Config, Engine, Extern, ExternType, Linker, Memory, Module, SharedMemory, Store,
    StoreLimits, StoreLimitsBuilder, Trap, TypedFunc,
};
use wasos_protocol::{
    ABI_MODULE, AbiError, AbiEvent, AbiFrameReport, AbiLimits, AbiNavRequest, AudioBridge,
    AudioStreamId, ClipboardBridge, DirHandle, FetchBridge, FetchRequestId, FileHandle, FileRights,
    FsBridge, GamepadSnapshot, GpuBridge, GpuHandle, LocalConnId, LocalListenerId,
    LocalServerBridge, MediaAbiBridge, ReadRequestId, ResourceBridge, SessionId, StorageAbiBridge,
    WsBridge, WsChannelId,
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
    pub(super) pending_pointer_capture: Option<bool>,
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
    pub(super) v1_handles: v1::HandleTable,
    pub(super) v1_io: v1::IoQueueEngine,
    pub(super) shared_memory: Option<SharedMemory>,
    pub(super) thread_pool: Option<Arc<GuestThreadPool>>,
    pub(super) thread_module: Option<Module>,
    pub(super) frame_deadline: Option<Instant>,
    pub(super) has_stuck_thread: bool,
    pub(super) wasi_exit_code: Option<i32>,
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
    memory: Option<Memory>,
    on_demand: bool,
    gpu_caps_target: Option<(Memory, usize, u64)>,
}

pub(super) const fn max_table_elements(limits: &AbiLimits) -> usize {
    if limits.max_module_bytes > wasos_protocol::ABI_DEFAULT_MODULE_BYTES {
        65_536
    } else {
        16_384
    }
}

impl AbiInstance {
    pub(crate) fn build_engine(limits: &AbiLimits) -> Result<Engine, AbiError> {
        let mut config = Config::new();
        config
            .epoch_interruption(true)
            .wasm_simd(true)
            .wasm_threads(limits.wasm_threads_enabled())
            .shared_memory(limits.wasm_threads_enabled())
            // En Linux, el `mmap` anónimo de Wasmtime ya hace asignación física perezosa (demand-paging).
            // `memory_init_cow(true)` sin archivo `.cwasm` (AOT01) invoca `memfd_create`/`fcntl`,
            // bloqueados intencionalmente por `seccomp-bpf` en `wasos-abi-child`.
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
        let abi_version = detect_module_abi_version(&module);
        if abi_version == AbiVersion::V1 {
            v1::register_v1_hostcalls(&mut linker)?;
        } else {
            surface::register_core_hostcalls(&mut linker)?;
            surface::register_thread_hostcalls(&mut linker)?;
            gpu::register_gpu_hostcalls(&mut linker)?;
            blocks::register_block_hostcalls(&mut linker)?;
            audio::register_audio_hostcalls(&mut linker)?;
            net::register_net_hostcalls(&mut linker)?;
            fs::register_fs_and_clipboard_hostcalls(&mut linker)?;
            media::register_media_hostcalls(&mut linker)?;
            storage::register_storage_hostcalls(&mut linker)?;
        }
        wasi_lite::register_wasi_lite_hostcalls(&mut linker, limits.wasi_lite_enabled())?;

        let (shared_memory, thread_pool, thread_module) =
            prepare_shared_memory_and_pool(engine, &module, &limits, None)?;

        let store_limits = StoreLimitsBuilder::new()
            .instances(1)
            .memories(1)
            .memory_size(limits.max_memory_bytes)
            .tables(1)
            .table_elements(max_table_elements(&limits))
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
            pending_pointer_capture: None,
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
            v1_handles: v1::HandleTable::new(),
            v1_io: v1::IoQueueEngine::new(),
            shared_memory: shared_memory.clone(),
            thread_pool,
            thread_module,
            frame_deadline: None,
            has_stuck_thread: false,
            wasi_exit_code: None,
        };
        let mut store = Store::new(engine, state);
        if let Some(shared_mem) = shared_memory {
            let mem_mod = if abi_version == AbiVersion::V1 {
                wasos_abi::ABI_V1_MODULE
            } else {
                ABI_MODULE
            };
            linker
                .define(&store, mem_mod, "memory", Extern::SharedMemory(shared_mem))
                .map_err(|_| AbiError::ExecutionFailed)?;
        }
        store.limiter(|st| &mut st.store_limits);
        store.set_epoch_deadline(1);
        let init_ticker = EpochTicker::new().map_err(|_| AbiError::ExecutionFailed)?;
        Self::instantiate_with_ticker(
            owner,
            engine,
            linker,
            store,
            &module,
            validated.on_demand,
            limits,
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
            &init_ticker,
        )
    }

    pub(crate) fn compile_or_deserialize_module(
        engine: &Engine,
        validated: &ValidatedAbiModule,
        precompiled: Option<&[u8]>,
        capture_aot: bool,
    ) -> Result<(Module, Option<Vec<u8>>, bool), AbiError> {
        if let Some(cwasm) = precompiled
            && !cwasm.is_empty()
            && cwasm.len() <= wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES
            && matches!(
                Engine::detect_precompiled(cwasm),
                Some(wasmtime::Precompiled::Module)
            )
        {
            // SAFETY: El host verifica la integridad BLAKE3 del envoltorio y la huella del motor
            // antes de enviar los bytes; además el hijo ejecuta bajo `seccomp-bpf` y namespaces.
            // Si Wasmtime rechaza el artefacto, caemos en recompilación limpia (fail-closed).
            if let Ok(module) = unsafe { Module::deserialize(engine, cwasm) } {
                return Ok((module, None, true));
            }
        }

        let module = {
            let _slot = ABI_COMPILER.lock().map_err(|_| AbiError::ExecutionFailed)?;
            Module::from_binary(engine, validated.as_bytes())
                .map_err(|_| AbiError::InvalidModule)?
        };
        let captured = if capture_aot {
            module
                .serialize()
                .ok()
                .filter(|b| !b.is_empty() && b.len() <= wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES)
        } else {
            None
        };
        Ok((module, captured, false))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn instantiate_module_with_storage_and_ticker(
        owner: SessionId,
        engine: &Engine,
        module: &Module,
        on_demand: bool,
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
        ticker: &EpochTicker,
    ) -> Result<Self, AbiError> {
        Self::instantiate_module_with_threads(
            owner, engine, module, on_demand, limits, width, height, gpu, resources, audio, fetch,
            ws, fs, clipboard, media, storage, ticker, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn instantiate_module_with_threads(
        owner: SessionId,
        engine: &Engine,
        module: &Module,
        on_demand: bool,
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
        ticker: &EpochTicker,
        external_pool: Option<Arc<GuestThreadPool>>,
    ) -> Result<Self, AbiError> {
        let _ = limits.validate_surface_bytes(width, height)?;

        let mut linker: Linker<AbiHostState> = Linker::new(engine);
        let abi_version = detect_module_abi_version(module);
        if abi_version == AbiVersion::V1 {
            v1::register_v1_hostcalls(&mut linker)?;
        } else {
            surface::register_core_hostcalls(&mut linker)?;
            surface::register_thread_hostcalls(&mut linker)?;
            gpu::register_gpu_hostcalls(&mut linker)?;
            blocks::register_block_hostcalls(&mut linker)?;
            audio::register_audio_hostcalls(&mut linker)?;
            net::register_net_hostcalls(&mut linker)?;
            fs::register_fs_and_clipboard_hostcalls(&mut linker)?;
            media::register_media_hostcalls(&mut linker)?;
            storage::register_storage_hostcalls(&mut linker)?;
        }
        wasi_lite::register_wasi_lite_hostcalls(&mut linker, limits.wasi_lite_enabled())?;

        let (shared_memory, thread_pool, thread_module) =
            prepare_shared_memory_and_pool(engine, module, &limits, external_pool)?;

        let store_limits = StoreLimitsBuilder::new()
            .instances(1)
            .memories(1)
            .memory_size(limits.max_memory_bytes)
            .tables(1)
            .table_elements(max_table_elements(&limits))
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
            pending_pointer_capture: None,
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
            v1_handles: v1::HandleTable::new(),
            v1_io: v1::IoQueueEngine::new(),
            shared_memory: shared_memory.clone(),
            thread_pool,
            thread_module,
            frame_deadline: None,
            has_stuck_thread: false,
            wasi_exit_code: None,
        };
        let mut store = Store::new(engine, state);
        if let Some(shared_mem) = shared_memory {
            let mem_mod = if abi_version == AbiVersion::V1 {
                wasos_abi::ABI_V1_MODULE
            } else {
                ABI_MODULE
            };
            linker
                .define(&store, mem_mod, "memory", Extern::SharedMemory(shared_mem))
                .map_err(|_| AbiError::ExecutionFailed)?;
        }
        store.limiter(|st| &mut st.store_limits);
        store.set_epoch_deadline(1);
        Self::instantiate_with_ticker(
            owner, engine, linker, store, module, on_demand, limits, width, height, gpu, resources,
            audio, fetch, ws, fs, clipboard, media, storage, ticker,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn instantiate_with_ticker(
        owner: SessionId,
        engine: &Engine,
        linker: Linker<AbiHostState>,
        mut store: Store<AbiHostState>,
        module: &Module,
        on_demand: bool,
        limits: AbiLimits,
        width: u32,
        height: u32,
        mut gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        storage: Option<&mut dyn StorageAbiBridge>,
        ticker: &EpochTicker,
    ) -> Result<Self, AbiError> {
        let init_timeout = Duration::from_millis(u64::from(limits.max_init_ms));
        let init_deadline = Instant::now() + init_timeout;
        store.data_mut().frame_deadline = Some(init_deadline);
        let _init_guard = ticker.arm(engine, init_timeout);

        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(map_wasm_err)?;
        // El módulo opta por recibir una instantánea en su propia memoria.
        // La dirección exportada nunca se interpreta como puntero nativo.
        if let Some(global) = instance.get_global(&mut store, "wasos_gpu_profile") {
            let addr = global
                .get(&mut store)
                .i32()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or(AbiError::InvalidModule)?;
            let mut profile = gpu.as_deref().map(|b| b.profile(owner)).unwrap_or_default();
            if media.is_some() && profile.features != 0 {
                profile.features |= wasos_protocol::GpuProfile::VIDEO;
            }
            instance
                .get_memory(&mut store, "memory")
                .ok_or(AbiError::InvalidModule)?
                .write(&mut store, addr, &profile.encode())
                .map_err(|_| AbiError::InvalidModule)?;
        }
        let gpu_caps_target =
            if let Some(global) = instance.get_global(&mut store, "wasos_gpu_caps") {
                let addr = global
                    .get(&mut store)
                    .i32()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or(AbiError::InvalidModule)?;
                let memory = instance
                    .get_memory(&mut store, "memory")
                    .ok_or(AbiError::InvalidModule)?;
                let caps = gpu
                    .as_deref_mut()
                    .map(|b| b.refresh_effective_caps(owner))
                    .unwrap_or_else(|| wasos_protocol::GpuEffectiveCaps::unavailable(0));
                memory
                    .write(&mut store, addr, &caps.encode())
                    .map_err(|_| AbiError::InvalidModule)?;
                Some((memory, addr, caps.revision))
            } else {
                None
            };
        let init_fn = instance
            .get_typed_func::<(i32, i32), ()>(&mut store, "wasos_init")
            .map_err(|_| AbiError::MissingExport)?;
        let memory = instance.get_memory(&mut store, "memory");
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
            let pool_opt = scope.store.data().thread_pool.clone();
            let clean = if let Some(pool) = pool_opt {
                pool.drain_all(engine, init_deadline, res.is_err())
            } else {
                true
            };
            scope.store.data_mut().frame_deadline = None;
            let res = if !clean {
                scope.store.data_mut().has_stuck_thread = true;
                Err(AbiError::Timeout)
            } else {
                res
            };
            if res.is_err() {
                let mut v1_io = std::mem::take(&mut scope.store.data_mut().v1_io);
                v1_io.cancel_all(scope.store.data_mut());
                let mut v1_handles = std::mem::take(&mut scope.store.data_mut().v1_handles);
                let gpu_ptr = scope.store.data().gpu_bridge;
                let aud_ptr = scope.store.data().audio_bridge;
                let ws_ptr = scope.store.data().ws_bridge;
                let fs_ptr = scope.store.data().fs_bridge;
                let med_ptr = scope.store.data().media_bridge;
                let loc_ptr = scope.store.data().local_server_bridge;
                v1_handles.revoke_all(
                    owner,
                    gpu_ptr.map(|p| unsafe { &mut *p }),
                    aud_ptr.map(|p| unsafe { &mut *p }),
                    ws_ptr.map(|p| unsafe { &mut *p }),
                    fs_ptr.map(|p| unsafe { &mut *p }),
                    med_ptr.map(|p| unsafe { &mut *p }),
                    loc_ptr.map(|p| unsafe { &mut *p }),
                );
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
        st.pending_pointer_capture = None;
        st.gpu_submitted = false;

        Ok(Self {
            store,
            limits,
            frame_fn,
            memory,
            on_demand,
            gpu_caps_target,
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
        self.step_frame_with_local_server_and_ticker(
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
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step_frame_with_local_server_and_ticker(
        &mut self,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
        mut gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
        media: Option<&mut dyn MediaAbiBridge>,
        storage: Option<&mut dyn StorageAbiBridge>,
        local_server: Option<&mut dyn LocalServerBridge>,
        ticker: Option<&EpochTicker>,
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
        self.store.set_epoch_deadline(1);
        let owned_ticker = if ticker.is_none() {
            Some(EpochTicker::new().map_err(|_| AbiError::ExecutionFailed)?)
        } else {
            None
        };
        let active_ticker = ticker.or(owned_ticker.as_ref()).expect("ticker presente");
        let frame_timeout = Duration::from_millis(u64::from(self.limits.max_frame_ms));
        let frame_deadline = Instant::now() + frame_timeout;
        self.store.data_mut().frame_deadline = Some(frame_deadline);
        let _frame_guard = active_ticker.arm(self.store.engine(), frame_timeout);

        let dt = i32::try_from(dt_ms).unwrap_or(i32::MAX);
        if let Some((memory, addr, last_rev)) = self.gpu_caps_target.as_mut() {
            let owner = self.store.data().session;
            let caps = match gpu.as_deref_mut() {
                Some(b) => b.refresh_effective_caps(owner),
                None => wasos_protocol::GpuEffectiveCaps::unavailable(0),
            };
            if caps.revision != *last_rev {
                memory
                    .write(&mut self.store, *addr, &caps.encode())
                    .map_err(|_| AbiError::ExecutionFailed)?;
                *last_rev = caps.revision;
            }
        }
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
            let call_res = self
                .frame_fn
                .call(&mut *scope.store, dt)
                .map_err(map_wasm_err);
            let engine_clone = scope.store.engine().clone();
            let pool_opt = scope.store.data().thread_pool.clone();
            let clean = if let Some(pool) = pool_opt {
                pool.drain_all(&engine_clone, frame_deadline, call_res.is_err())
            } else {
                true
            };
            scope.store.data_mut().frame_deadline = None;
            if !clean {
                scope.store.data_mut().has_stuck_thread = true;
                return Err(AbiError::Timeout);
            }
            call_res?;
        }

        let memory_bytes = if let Some(shared) = self.store.data().shared_memory.as_ref() {
            shared.data_size() as u64
        } else {
            self.memory
                .map(|m| m.data_size(&self.store) as u64)
                .unwrap_or(0)
        };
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
            pointer_capture: st.pending_pointer_capture.take(),
            on_demand: self.on_demand,
            memory_bytes,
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
        let mut v1_io = std::mem::take(&mut self.store.data_mut().v1_io);
        let mut v1_handles = std::mem::take(&mut self.store.data_mut().v1_handles);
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
        let mut gpu = gpu;
        let mut resources = resources;
        let mut audio = audio;
        let mut fetch = fetch;
        let mut ws = ws;
        let mut fs = fs;
        let mut media = media;
        let mut local_server = local_server;
        {
            if let Some(b) = gpu.as_deref_mut() {
                let raw: *mut (dyn GpuBridge + '_) = b;
                self.store.data_mut().gpu_bridge = Some(unsafe { std::mem::transmute(raw) });
            }
            if let Some(b) = resources.as_deref_mut() {
                let raw: *mut (dyn ResourceBridge + '_) = b;
                self.store.data_mut().resource_bridge = Some(unsafe { std::mem::transmute(raw) });
            }
            if let Some(b) = fetch.as_deref_mut() {
                let raw: *mut (dyn FetchBridge + '_) = b;
                self.store.data_mut().fetch_bridge = Some(unsafe { std::mem::transmute(raw) });
            }
            if let Some(b) = fs.as_deref_mut() {
                let raw: *mut (dyn FsBridge + '_) = b;
                self.store.data_mut().fs_bridge = Some(unsafe { std::mem::transmute(raw) });
            }
            let scope = HostBridgeScope {
                store: &mut self.store,
            };
            v1_io.cancel_all(scope.store.data_mut());
        }
        {
            let g = gpu.as_deref_mut();
            let a = audio.as_deref_mut();
            let w = ws.as_deref_mut();
            let f = fs.as_deref_mut();
            let m = media.as_deref_mut();
            let l = local_server.as_deref_mut();
            v1_handles.revoke_all(session, g, a, w, f, m, l);
        }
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

pub(super) fn guest_memory_len(caller: &mut Caller<'_, AbiHostState>) -> Option<usize> {
    if let Some(shared) = caller.data().shared_memory.as_ref() {
        return Some(shared.data_size());
    }
    guest_memory(caller).map(|m| m.data(caller).len())
}

pub(super) fn guest_read_vec(
    caller: &mut Caller<'_, AbiHostState>,
    ptr: i32,
    len: usize,
) -> Option<Vec<u8>> {
    let start = usize::try_from(ptr).ok()?;
    let end = start.checked_add(len)?;
    if let Some(shared) = caller.data().shared_memory.as_ref() {
        let data = shared.data();
        let slice = data.get(start..end)?;
        let mut out = Vec::with_capacity(len);
        for cell in slice {
            // SAFETY: `SharedMemory::data()` expone memoria compartida byte a byte;
            // lectura atómica relajada evita UB ante escrituras concurrentes de hilos guest.
            let byte = unsafe { AtomicU8::from_ptr(cell.get()).load(Ordering::Relaxed) };
            out.push(byte);
        }
        return Some(out);
    }
    let mem = guest_memory(caller)?;
    mem.data(&*caller).get(start..end).map(<[u8]>::to_vec)
}

pub(super) fn guest_write_slice(
    caller: &mut Caller<'_, AbiHostState>,
    ptr: i32,
    src: &[u8],
) -> bool {
    let Ok(start) = usize::try_from(ptr) else {
        return false;
    };
    let Some(end) = start.checked_add(src.len()) else {
        return false;
    };
    if let Some(shared) = caller.data().shared_memory.as_ref() {
        let data = shared.data();
        let Some(slice) = data.get(start..end) else {
            return false;
        };
        for (cell, &byte) in slice.iter().zip(src.iter()) {
            // SAFETY: escritura atómica relajada evita UB ante accesos concurrentes de hilos guest.
            unsafe {
                AtomicU8::from_ptr(cell.get()).store(byte, Ordering::Relaxed);
            }
        }
        return true;
    }
    let Some(mem) = guest_memory(caller) else {
        return false;
    };
    let data = mem.data_mut(caller);
    let Some(dst) = data.get_mut(start..end) else {
        return false;
    };
    dst.copy_from_slice(src);
    true
}

impl AbiInstance {
    pub(crate) fn has_stuck_thread(&self) -> bool {
        self.store.data().has_stuck_thread
            || self
                .store
                .data()
                .thread_pool
                .as_ref()
                .is_some_and(|p| p.has_stuck())
    }
}

fn detect_module_abi_version(module: &Module) -> AbiVersion {
    for import in module.imports() {
        if import.module() == wasos_abi::ABI_V1_MODULE {
            return AbiVersion::V1;
        }
    }
    AbiVersion::V0
}

fn prepare_shared_memory_and_pool(
    engine: &Engine,
    module: &Module,
    limits: &AbiLimits,
    external_pool: Option<Arc<GuestThreadPool>>,
) -> Result<
    (
        Option<SharedMemory>,
        Option<Arc<GuestThreadPool>>,
        Option<Module>,
    ),
    AbiError,
> {
    let mut imported_shared_ty = None;
    for import in module.imports() {
        if (import.module() == ABI_MODULE || import.module() == wasos_abi::ABI_V1_MODULE)
            && import.name() == "memory"
        {
            if let ExternType::Memory(mem_ty) = import.ty() {
                imported_shared_ty = Some(mem_ty);
            } else {
                return Err(AbiError::ForbiddenImport);
            }
        }
    }
    let Some(mem_ty) = imported_shared_ty else {
        return Ok((None, None, None));
    };
    if !limits.wasm_threads_enabled() {
        return Err(AbiError::ForbiddenImport);
    }
    if !mem_ty.is_shared() || mem_ty.is_64() {
        return Err(AbiError::InvalidModule);
    }
    let max_pages = mem_ty.maximum().ok_or(AbiError::InvalidModule)?;
    let max_bytes_req = max_pages
        .checked_mul(65_536)
        .ok_or(AbiError::MemoryOutOfBounds)?;
    if max_bytes_req > limits.max_memory_bytes as u64 {
        return Err(AbiError::MemoryOutOfBounds);
    }
    let shared_mem = SharedMemory::new(engine, mem_ty).map_err(|_| AbiError::ExecutionFailed)?;
    let pool = match external_pool {
        Some(p) if p.capacity() >= limits.max_guest_threads => p,
        Some(_) => return Err(AbiError::InvalidLimits),
        None => {
            GuestThreadPool::new(limits.max_guest_threads).map_err(|_| AbiError::ExecutionFailed)?
        }
    };
    Ok((Some(shared_mem), Some(pool), Some(module.clone())))
}

fn map_wasm_err(err: wasmtime::Error) -> AbiError {
    if let Some(exit) = err.downcast_ref::<wasi_lite::WasiProcExit>() {
        return AbiError::Exited(exit.0);
    }
    match err.downcast_ref::<Trap>() {
        Some(Trap::Interrupt) => AbiError::Timeout,
        Some(Trap::OutOfFuel) => AbiError::OutOfFuel,
        _ => AbiError::ExecutionFailed,
    }
}

#[cfg(test)]
mod tests;
