use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use wasmparser::{Parser, ValType, Validator, types::EntityType};
use wasmtime::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
    TypedFunc,
};
use wasos_protocol::{
    ABI_EVENT_BYTES, ABI_MAX_NAV_BYTES, ABI_MODULE, ABI_RESOURCE_INFO_BYTES, AbiError, AbiEvent,
    AbiEventKind, AbiFrameReport, AbiInstanceId, AbiLimits, AbiNavRequest, AudioBridge, AudioError,
    AudioFormat, AudioSampleFormat, AudioStreamId, BlockError, ByteRange, ClipboardBridge,
    FETCH_MAX_BODY_BYTES, FETCH_MAX_HEADER_NAME_BYTES, FETCH_MAX_HEADER_VALUE_BYTES,
    FETCH_MAX_HEADERS, FETCH_MAX_INFLIGHT_PER_SESSION, FETCH_MAX_INFLIGHT_TOTAL,
    FETCH_MAX_TIMEOUT_MS, FETCH_MAX_URL_BYTES, FETCH_META_HEADER_BYTES, FetchBridge, FetchError,
    FetchLimits, FetchMethod, FetchPoll, FetchRequest, FetchRequestId, FetchResponseMeta,
    FileError, FileHandle, FilePickPoll, FileRights, FsBridge, GpuBridge, GpuBufferUsage, GpuError,
    GpuHandle, GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout, InputError,
    MAX_CLIPBOARD_BYTES, MEDIA_ABI_EOF, MEDIA_ABI_ERR_BAD_HANDLE, MEDIA_ABI_ERR_INVALID_ARG,
    MEDIA_ABI_ERR_OOB, MEDIA_ABI_ERR_UNAVAILABLE, MEDIA_ABI_FRAME_META_BYTES, MEDIA_ABI_INFO_BYTES,
    MEDIA_ABI_OK, MEDIA_ABI_PENDING, MediaAbiBridge, MediaFrameLeaseId, MediaGeneration,
    MediaPollStatus, NavMode, Provider, ReadPoll, ReadRequestId, ResourceBridge, ResourceId,
    STORAGE_ABI_BUFFER_TOO_SMALL, STORAGE_ABI_INVALID_PTR, STORAGE_ABI_NOT_FOUND,
    STORAGE_ABI_UNAVAILABLE, STORAGE_KEY_MAX_BYTES, SessionId, StorageAbiBridge,
    WS_MAX_MESSAGE_BYTES, WS_MAX_URL_BYTES, WsBridge, WsChannelId, WsError, WsMessage,
    WsMessageKind, WsPoll, validate_clipboard_text,
};

pub const ABI_PROVIDER_ID: u64 = 15;

static ABI_COMPILER: Mutex<()> = Mutex::new(());

/// Módulo Wasm core validado conforme al contrato `wasos_v0`.
#[derive(Debug, Clone)]
pub struct ValidatedAbiModule {
    bytes: Vec<u8>,
    pub(crate) on_demand: bool,
}

impl ValidatedAbiModule {
    pub fn parse(bytes: &[u8]) -> Result<Self, AbiError> {
        if bytes.len() > crate::MAX_BYTES || !Parser::is_core_wasm(bytes) {
            return Err(AbiError::InvalidModule);
        }
        let types = Validator::new()
            .validate_all(bytes)
            .map_err(|_| AbiError::InvalidModule)?;
        let types = types.as_ref();

        let mut event_only = true;
        for (module, name, entity) in types.core_imports().ok_or(AbiError::InvalidModule)? {
            if module != ABI_MODULE {
                return Err(AbiError::ForbiddenImport);
            }
            let EntityType::Func(func_id) = entity else {
                return Err(AbiError::ForbiddenImport);
            };
            let sig = types[func_id].unwrap_func();
            event_only &= matches!(name, "surface_present" | "input_poll" | "nav_request");
            let valid_sig = match name {
                "surface_present" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "input_poll" => sig.params() == [ValType::I32] && sig.results() == [ValType::I32],
                "time_now_ms" => sig.params().is_empty() && sig.results() == [ValType::I64],
                "log" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "nav_request" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_buffer" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_write_buffer" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_texture" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_write_texture" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_texture_pipeline" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I32]
                }
                "gpu_create_shader" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_create_pipeline" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "gpu_submit" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "gpu_destroy" => sig.params() == [ValType::I32] && sig.results() == [ValType::I32],
                "resource_info" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "resource_read_start" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I32]
                        && sig.results() == [ValType::I64]
                }
                "resource_read_poll" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "resource_read_cancel" => {
                    sig.params() == [ValType::I64] && sig.results() == [ValType::I32]
                }
                "audio_open" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "audio_write_pcm" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "audio_clock_ms" => {
                    sig.params() == [ValType::I32] && sig.results() == [ValType::I64]
                }
                "audio_close" => sig.params() == [ValType::I32] && sig.results() == [ValType::I32],
                "fetch_start" => {
                    sig.params()
                        == [
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                            ValType::I32,
                        ]
                        && sig.results() == [ValType::I64]
                }
                "fetch_poll" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fetch_cancel" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "ws_open" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I64]
                }
                "ws_send" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "ws_recv" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "ws_close" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "fs_pick_open" => sig.params() == [ValType::I32] && sig.results() == [ValType::I64],
                "fs_pick_poll" => sig.params().is_empty() && sig.results() == [ValType::I64],
                "fs_pick_cancel" => sig.params().is_empty() && sig.results() == [ValType::I32],
                "fs_read" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fs_write" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "fs_close" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "clipboard_read" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "clipboard_write" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                "media_open" => sig.params() == [ValType::I64] && sig.results() == [ValType::I64],
                "media_info" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "media_set_paused" => {
                    sig.params() == [ValType::I64, ValType::I32] && sig.results() == [ValType::I32]
                }
                "media_set_volume" => {
                    sig.params() == [ValType::I64, ValType::I32] && sig.results() == [ValType::I32]
                }
                "media_seek" => {
                    sig.params() == [ValType::I64, ValType::I64] && sig.results() == [ValType::I32]
                }
                "media_poll_frame" => {
                    sig.params() == [ValType::I64, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "media_release_frame" => {
                    sig.params() == [ValType::I64, ValType::I64, ValType::I64]
                        && sig.results() == [ValType::I32]
                }
                "media_close" => sig.params() == [ValType::I64] && sig.results() == [ValType::I32],
                "storage_get" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "storage_set" => {
                    sig.params() == [ValType::I32, ValType::I32, ValType::I32, ValType::I32]
                        && sig.results() == [ValType::I32]
                }
                "storage_delete" => {
                    sig.params() == [ValType::I32, ValType::I32] && sig.results() == [ValType::I32]
                }
                _ => false,
            };
            if !valid_sig {
                return Err(AbiError::ForbiddenImport);
            }
        }

        let mut on_demand = false;
        let mut has_memory = false;
        let mut has_init = false;
        let mut has_frame = false;
        for (name, entity) in types.core_exports().ok_or(AbiError::InvalidModule)? {
            match (name, entity) {
                (wasos_protocol::ABI_ON_DEMAND, EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    on_demand = event_only && sig.params().is_empty() && sig.results().is_empty();
                }
                ("memory", EntityType::Memory(_)) => has_memory = true,
                ("wasos_init", EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    if sig.params() == [ValType::I32, ValType::I32] && sig.results().is_empty() {
                        has_init = true;
                    }
                }
                ("wasos_frame", EntityType::Func(func_id)) => {
                    let sig = types[func_id].unwrap_func();
                    if sig.params() == [ValType::I32] && sig.results().is_empty() {
                        has_frame = true;
                    }
                }
                _ => {}
            }
        }

        if !has_memory || !has_init || !has_frame {
            return Err(AbiError::MissingExport);
        }

        Ok(Self {
            bytes: bytes.to_vec(),
            on_demand,
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

struct AbiHostState {
    session: SessionId,
    store_limits: StoreLimits,
    limits: AbiLimits,
    events: VecDeque<AbiEvent>,
    events_consumed: usize,
    now_ms: u64,
    frame_seq: u64,
    pending_frame: Option<(u32, u32, Vec<u8>)>,
    logs: Vec<String>,
    user_activated: bool,
    pending_nav: Option<AbiNavRequest>,
    gpu_bridge: Option<*mut dyn GpuBridge>,
    gpu_submitted: bool,
    // Al destruir un plano el servicio también retira sus pipelines dependientes.
    owned_gpu_handles: Vec<(GpuHandle, [GpuHandle; 3])>,
    resource_bridge: Option<*mut dyn ResourceBridge>,
    owned_read_requests: Vec<ReadRequestId>,
    audio_bridge: Option<*mut dyn AudioBridge>,
    owned_audio_streams: Vec<AudioStreamId>,
    fetch_bridge: Option<*mut dyn FetchBridge>,
    owned_fetch_requests: Vec<FetchRequestId>,
    ws_bridge: Option<*mut dyn WsBridge>,
    owned_ws_channels: Vec<WsChannelId>,
    fs_bridge: Option<*mut dyn FsBridge>,
    owned_file_handles: Vec<(i64, FileHandle, FileRights)>,
    pending_file_pick_rights: Option<FileRights>,
    next_file_token: i64,
    clipboard_bridge: Option<*mut dyn ClipboardBridge>,
    media_bridge: Option<*mut dyn MediaAbiBridge>,
    owned_media_handles: Vec<i64>,
    storage_bridge: Option<*mut dyn StorageAbiBridge>,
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
    }
}

fn map_clipboard_err_code(err: InputError) -> i32 {
    match err {
        InputError::InvalidLimits => -1,
        InputError::InvalidEvent => -3,
        InputError::NoFocus | InputError::NotFocused | InputError::HostDialogActive => -5,
        InputError::QueueFull => -4,
        InputError::Unavailable => -6,
    }
}

fn map_fs_err_code(err: FileError) -> i32 {
    match err {
        FileError::InvalidLimits => -1,
        FileError::EscapeDenied => -3,
        FileError::SizeExceeded => -4,
        FileError::PermissionDenied | FileError::WrongOwner => -5,
        FileError::Unavailable => -6,
        FileError::Revoked => -7,
        FileError::NotFound => -8,
        FileError::Pending => -11,
        FileError::IoError => -10,
    }
}

fn map_ws_err_code(err: WsError) -> i32 {
    match err {
        WsError::InvalidLimits
        | WsError::InvalidUrl
        | WsError::InvalidFrame
        | WsError::InvalidMessage
        | WsError::NotFound => -1,
        WsError::MessageTooLarge => -3,
        WsError::QuotaExceeded => -4,
        WsError::UnauthorizedOrigin | WsError::BlockedDestination | WsError::WrongOwner => -5,
        WsError::Unavailable => -6,
        WsError::StaleGeneration => -7,
        WsError::Cancelled => -8,
        WsError::Timeout => -9,
        WsError::TransportFailed | WsError::HandshakeFailed => -10,
        WsError::QueueFull => -11,
        WsError::Closed | WsError::NotOpen => -12,
    }
}

fn map_fetch_err_code(err: FetchError) -> i32 {
    match err {
        FetchError::InvalidLimits
        | FetchError::InvalidUrl
        | FetchError::InvalidMethod
        | FetchError::InvalidHeader
        | FetchError::ForbiddenHeader
        | FetchError::InvalidResponseMeta
        | FetchError::BodyNotAllowed
        | FetchError::NotFound => -1,
        FetchError::RequestTooLarge | FetchError::ResponseTooLarge => -3,
        FetchError::QuotaExceeded => -4,
        FetchError::UnauthorizedOrigin
        | FetchError::BlockedDestination
        | FetchError::WrongOwner => -5,
        FetchError::Unavailable => -6,
        FetchError::StaleGeneration => -7,
        FetchError::Cancelled => -8,
        FetchError::Timeout => -9,
        FetchError::TransportFailed => -10,
    }
}

fn map_audio_err_code(err: AudioError) -> i32 {
    match err {
        AudioError::InvalidHandle | AudioError::InvalidArgument | AudioError::InvalidLimits => -1,
        AudioError::InvalidFormat | AudioError::MisalignedPcm => -3,
        AudioError::QuotaExceeded => -4,
        AudioError::WrongOwner => -5,
        AudioError::Unavailable => -6,
        AudioError::BufferFull => -7,
        AudioError::StreamNotFound => -8,
        AudioError::OutputFailed => -10,
    }
}

fn gpu_pipeline_desc(shader: i32, layout: i32, flags: i32) -> Option<GpuPipelineDesc> {
    let flags = u32::try_from(flags).ok()?;
    Some(GpuPipelineDesc {
        shader: GpuHandle(u32::try_from(shader).ok()?),
        vertex_layout: GpuVertexLayout::from_u32(u32::try_from(layout).ok()?)?,
        depth_test: flags & 1 != 0,
        cull_back: flags & 2 != 0,
    })
}

fn record_gpu_handle(
    st: &mut AbiHostState,
    result: Result<GpuHandle, GpuError>,
    planes: &[GpuHandle],
) -> i32 {
    match result {
        Ok(handle) => {
            let mut bindings = [GpuHandle(0); 3];
            bindings[..planes.len()].copy_from_slice(planes);
            st.owned_gpu_handles.push((handle, bindings));
            i32::try_from(handle.0).unwrap_or(-1)
        }
        Err(err) => map_gpu_err_code(err),
    }
}

fn guest_bytes<'a>(
    caller: &'a mut Caller<'_, AbiHostState>,
    ptr: i32,
    len: i32,
) -> Option<&'a [u8]> {
    let start = usize::try_from(ptr).ok()?;
    let end = start.checked_add(usize::try_from(len).ok()?)?;
    guest_memory(caller)?.data(&*caller).get(start..end)
}

fn map_gpu_err_code(err: GpuError) -> i32 {
    match err {
        GpuError::QuotaExceeded => -4,
        GpuError::ShaderInvalid | GpuError::MalformedCommandStream => -3,
        GpuError::PermissionDenied => -5,
        _ => -1,
    }
}

fn map_block_err_code(err: BlockError) -> i32 {
    match err {
        BlockError::InvalidLimits | BlockError::InvalidRange => -1,
        BlockError::InvalidContentRange | BlockError::SizeMismatch | BlockError::HashMismatch => -3,
        BlockError::QuotaExceeded => -4,
        BlockError::WrongOwner => -5,
        BlockError::Unavailable => -6,
        BlockError::StaleGeneration => -7,
        BlockError::NotFound => -8,
        BlockError::Cancelled => -9,
        BlockError::TransportFailed => -10,
    }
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

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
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

    #[allow(clippy::too_many_arguments)]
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
        linker
            .func_wrap(
                ABI_MODULE,
                "surface_present",
                |mut caller: Caller<'_, AbiHostState>, ptr: i32, w: i32, h: i32| -> i32 {
                    let (Ok(w_u32), Ok(h_u32)) = (u32::try_from(w), u32::try_from(h)) else {
                        return -1;
                    };
                    let Ok(byte_len) = caller.data().limits.validate_surface_bytes(w_u32, h_u32)
                    else {
                        return -1;
                    };
                    let Ok(start) = usize::try_from(ptr) else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(byte_len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let data = mem.data(&caller);
                    let Some(slice) = data.get(start..end) else {
                        return -2;
                    };
                    let copied = slice.to_vec();
                    let state = caller.data_mut();
                    state.frame_seq = state.frame_seq.saturating_add(1);
                    state.pending_frame = Some((w_u32, h_u32, copied));
                    state.frame_seq.min(i32::MAX as u64) as i32
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "input_poll",
                |mut caller: Caller<'_, AbiHostState>, out_ptr: i32| -> i32 {
                    let Ok(start) = usize::try_from(out_ptr) else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(ABI_EVENT_BYTES) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    if end > mem.data(&caller).len() {
                        return -2;
                    }
                    let Some(ev) = caller.data_mut().events.pop_front() else {
                        return 0;
                    };
                    if matches!(ev.kind, AbiEventKind::MouseDown | AbiEventKind::KeyDown) {
                        caller.data_mut().user_activated = true;
                    }
                    let encoded = ev.encode();
                    let data = mem.data_mut(&mut caller);
                    data[start..end].copy_from_slice(&encoded);
                    caller.data_mut().events_consumed += 1;
                    1
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "time_now_ms",
                |caller: Caller<'_, AbiHostState>| -> i64 {
                    caller.data().now_ms.min(i64::MAX as u64) as i64
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "log",
                |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i32 {
                    let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len))
                    else {
                        return -2;
                    };
                    let (max_len, max_logs, current_logs) = {
                        let st = caller.data();
                        (
                            st.limits.max_log_bytes,
                            st.limits.max_logs_per_frame,
                            st.logs.len(),
                        )
                    };
                    if byte_len > max_len || current_logs >= max_logs {
                        return -1;
                    }
                    let Some(end) = start.checked_add(byte_len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let msg = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        let Ok(text) = std::str::from_utf8(slice) else {
                            return -3;
                        };
                        if text.chars().any(|c| c.is_control() && c != '\t') {
                            return -3;
                        }
                        text.to_owned()
                    };
                    caller.data_mut().logs.push(msg);
                    len
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "nav_request",
                |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32, mode: i32| -> i32 {
                    if !caller.data().user_activated {
                        return -4;
                    }
                    if caller.data().pending_nav.is_some() {
                        return -5;
                    }
                    let nav_mode = match mode {
                        0 => NavMode::Push,
                        1 => NavMode::Replace,
                        _ => return -1,
                    };
                    let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len))
                    else {
                        return -2;
                    };
                    if byte_len == 0 || byte_len > ABI_MAX_NAV_BYTES {
                        return -1;
                    }
                    let Some(end) = start.checked_add(byte_len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let req = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        let Ok(raw) = std::str::from_utf8(slice) else {
                            return -3;
                        };
                        let Ok(parsed) = AbiNavRequest::parse(raw, nav_mode) else {
                            return -3;
                        };
                        parsed
                    };
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.pending_nav = Some(req);
                    1
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_create_buffer",
                |mut caller: Caller<'_, AbiHostState>, usage_raw: i32, size_raw: i32| -> i32 {
                    let (Ok(usage_u32), Ok(size)) =
                        (u32::try_from(usage_raw), usize::try_from(size_raw))
                    else {
                        return -1;
                    };
                    let Some(usage) = GpuBufferUsage::from_u32(usage_u32) else {
                        return -1;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: `HostBridgeScope` garantiza que `gpu_bridge` apunta a un `&mut dyn GpuBridge` vivo durante esta llamada.
                    let res = unsafe { (&mut *bridge_ptr).create_buffer(session, usage, size) };
                    record_gpu_handle(caller.data_mut(), res, &[])
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_write_buffer",
                |mut caller: Caller<'_, AbiHostState>,
                 handle_raw: i32,
                 offset_raw: i32,
                 ptr: i32,
                 len: i32|
                 -> i32 {
                    let (Ok(handle_u32), Ok(offset), Ok(start), Ok(byte_len)) = (
                        u32::try_from(handle_raw),
                        usize::try_from(offset_raw),
                        usize::try_from(ptr),
                        usize::try_from(len),
                    ) else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(byte_len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let bytes = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        slice.to_vec()
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                    let res = unsafe {
                        (&mut *bridge_ptr).write_buffer(
                            session,
                            GpuHandle(handle_u32),
                            offset,
                            &bytes,
                        )
                    };
                    match res {
                        Ok(()) => 0,
                        Err(err) => map_gpu_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_create_texture",
                |mut caller: Caller<'_, AbiHostState>,
                 width: i32,
                 height: i32,
                 format: i32|
                 -> i32 {
                    let (Ok(width), Ok(height), Some(format)) = (
                        u32::try_from(width),
                        u32::try_from(height),
                        GpuTextureFormat::from_u32(format as u32),
                    ) else {
                        return -1;
                    };
                    let desc = GpuTextureDesc {
                        width,
                        height,
                        format,
                    };
                    let session = caller.data().session;
                    let Some(bridge) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                    let result = unsafe { (&mut *bridge).create_texture(session, desc) };
                    record_gpu_handle(caller.data_mut(), result, &[])
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_write_texture",
                |mut caller: Caller<'_, AbiHostState>,
                 handle: i32,
                 stride: i32,
                 ptr: i32,
                 len: i32|
                 -> i32 {
                    let (Ok(handle), Ok(stride)) = (u32::try_from(handle), u32::try_from(stride))
                    else {
                        return -1;
                    };
                    let session = caller.data().session;
                    let Some(bridge) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    let Some(bytes) = guest_bytes(&mut caller, ptr, len) else {
                        return -2;
                    };
                    // SAFETY: HostBridgeScope mantiene vivo el puente. La subida es síncrona
                    // y el invitado no puede modificar la memoria prestada durante la llamada.
                    let result = unsafe {
                        (&mut *bridge).write_texture(session, GpuHandle(handle), stride, bytes)
                    };
                    result.map_or_else(map_gpu_err_code, |_| 0)
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_create_texture_pipeline",
                |mut caller: Caller<'_, AbiHostState>,
                 shader: i32,
                 layout: i32,
                 flags: i32,
                 ptr: i32,
                 count: i32|
                 -> i32 {
                    let Some(desc) = gpu_pipeline_desc(shader, layout, flags) else {
                        return -1;
                    };
                    // Lista compacta de handles u32 LE: RGBA o Y, U, V.
                    if !matches!(count, 1 | 3) {
                        return -1;
                    }
                    let Some(bytes) = guest_bytes(&mut caller, ptr, count * 4) else {
                        return -2;
                    };
                    let mut planes = [GpuHandle(0); 3];
                    for (handle, raw) in planes.iter_mut().zip(bytes.as_chunks::<4>().0) {
                        *handle = GpuHandle(u32::from_le_bytes(*raw));
                    }
                    let session = caller.data().session;
                    let Some(bridge) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: HostBridgeScope mantiene el préstamo exclusivo durante la llamada.
                    let result = unsafe {
                        (&mut *bridge).create_texture_pipeline(
                            session,
                            desc,
                            &planes[..count as usize],
                        )
                    };
                    record_gpu_handle(caller.data_mut(), result, &planes[..count as usize])
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_create_shader",
                |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i32 {
                    let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(byte_len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let wgsl = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        let Ok(text) = std::str::from_utf8(slice) else {
                            return -3;
                        };
                        text.to_owned()
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).create_shader(session, &wgsl) };
                    record_gpu_handle(caller.data_mut(), res, &[])
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_create_pipeline",
                |mut caller: Caller<'_, AbiHostState>,
                 shader_raw: i32,
                 layout_raw: i32,
                 flags_raw: i32|
                 -> i32 {
                    let Some(desc) = gpu_pipeline_desc(shader_raw, layout_raw, flags_raw) else {
                        return -1;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).create_pipeline(session, desc) };
                    record_gpu_handle(caller.data_mut(), res, &[])
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_submit",
                |mut caller: Caller<'_, AbiHostState>, ptr: i32, len: i32| -> i32 {
                    let (Ok(start), Ok(byte_len)) = (usize::try_from(ptr), usize::try_from(len))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(byte_len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let cmd_bytes = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        slice.to_vec()
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: `GpuBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).submit_commands(session, &cmd_bytes) };
                    match res {
                        Ok(()) => {
                            caller.data_mut().gpu_submitted = true;
                            0
                        }
                        Err(err) => map_gpu_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "gpu_destroy",
                |mut caller: Caller<'_, AbiHostState>, handle_raw: i32| -> i32 {
                    let Ok(handle_u32) = u32::try_from(handle_raw) else {
                        return -1;
                    };
                    let handle = GpuHandle(handle_u32);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().gpu_bridge else {
                        return -1;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `bridge_ptr` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).destroy_handle(session, handle) };
                    match res {
                        Ok(()) => {
                            caller
                                .data_mut()
                                .owned_gpu_handles
                                .retain(|(h, planes)| *h != handle && !planes.contains(&handle));
                            0
                        }
                        Err(err) => map_gpu_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "resource_info",
                |mut caller: Caller<'_, AbiHostState>, index_raw: i32, out_ptr: i32| -> i32 {
                    let Ok(index) = usize::try_from(index_raw) else {
                        return -1;
                    };
                    let Ok(start) = usize::try_from(out_ptr) else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(ABI_RESOURCE_INFO_BYTES) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    if end > mem.data(&caller).len() {
                        return -2;
                    }
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().resource_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                    let res = unsafe { (&*bridge_ptr).resource_info(session, index) };
                    match res {
                        Ok(Some(info)) => {
                            let encoded = info.encode();
                            mem.data_mut(&mut caller)[start..end].copy_from_slice(&encoded);
                            1
                        }
                        Ok(None) => 0,
                        Err(err) => map_block_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "resource_read_start",
                |mut caller: Caller<'_, AbiHostState>,
                 res_id_raw: i64,
                 offset_raw: i64,
                 len_raw: i32|
                 -> i64 {
                    if res_id_raw <= 0 || offset_raw < 0 || len_raw <= 0 {
                        return -1;
                    }
                    let offset = offset_raw as u64;
                    let len = len_raw as u64;
                    let Some(end) = offset.checked_add(len - 1) else {
                        return -1;
                    };
                    let Ok(range) = ByteRange::new(offset, end) else {
                        return -1;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().resource_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                    let res = unsafe {
                        (&mut *bridge_ptr).start_read(session, ResourceId(res_id_raw as u64), range)
                    };
                    match res {
                        Ok(req) => {
                            let Ok(ret) = i64::try_from(req.0) else {
                                // SAFETY: `HostBridgeScope` sigue vivo; cancelamos la lectura si no cabe en i64.
                                let _ = unsafe { (&mut *bridge_ptr).cancel_read(session, req) };
                                return -4;
                            };
                            caller.data_mut().owned_read_requests.push(req);
                            ret
                        }
                        Err(err) => map_block_err_code(err) as i64,
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "resource_read_poll",
                |mut caller: Caller<'_, AbiHostState>,
                 req_id_raw: i64,
                 out_ptr: i32,
                 out_cap_raw: i32|
                 -> i32 {
                    if req_id_raw <= 0 {
                        return -1;
                    }
                    let (Ok(start), Ok(cap)) =
                        (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(cap) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    if end > mem.data(&caller).len() {
                        return -2;
                    }
                    if cap == 0 {
                        return -3;
                    }
                    let req = ReadRequestId(req_id_raw as u64);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().resource_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).poll_read(session, req, cap) };
                    match res {
                        Ok(ReadPoll::Pending) => 0,
                        Ok(ReadPoll::Ready(bytes)) => {
                            caller.data_mut().owned_read_requests.retain(|&r| r != req);
                            let Some(copy_end) = start.checked_add(bytes.len()) else {
                                return -2;
                            };
                            if bytes.len() > cap || copy_end > mem.data(&caller).len() {
                                return -3;
                            }
                            mem.data_mut(&mut caller)[start..copy_end].copy_from_slice(&bytes);
                            i32::try_from(bytes.len()).unwrap_or(-3)
                        }
                        Err(err) => {
                            if !matches!(err, BlockError::SizeMismatch | BlockError::WrongOwner) {
                                caller.data_mut().owned_read_requests.retain(|&r| r != req);
                            }
                            map_block_err_code(err)
                        }
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "resource_read_cancel",
                |mut caller: Caller<'_, AbiHostState>, req_id_raw: i64| -> i32 {
                    if req_id_raw <= 0 {
                        return -1;
                    }
                    let req = ReadRequestId(req_id_raw as u64);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().resource_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).cancel_read(session, req) };
                    match res {
                        Ok(cancelled) => {
                            caller.data_mut().owned_read_requests.retain(|&r| r != req);
                            i32::from(cancelled)
                        }
                        Err(err) => map_block_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "audio_open",
                |mut caller: Caller<'_, AbiHostState>,
                 sample_rate_raw: i32,
                 channels_raw: i32,
                 sample_format_raw: i32,
                 ring_buffer_raw: i32|
                 -> i32 {
                    let (Ok(sample_rate_hz), Ok(channels), Ok(fmt_u32), Ok(ring_buffer_bytes)) = (
                        u32::try_from(sample_rate_raw),
                        u8::try_from(channels_raw),
                        u32::try_from(sample_format_raw),
                        usize::try_from(ring_buffer_raw),
                    ) else {
                        return -1;
                    };
                    let Some(sample_format) = AudioSampleFormat::from_u32(fmt_u32) else {
                        return -3;
                    };
                    let Ok(format) = AudioFormat::new(sample_rate_hz, channels, sample_format)
                    else {
                        return -3;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().audio_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                    let res = unsafe {
                        (&mut *bridge_ptr).open_stream(session, format, ring_buffer_bytes)
                    };
                    match res {
                        Ok(stream) => {
                            let Ok(ret) = i32::try_from(stream.0) else {
                                // SAFETY: `HostBridgeScope` sigue vivo; cerramos el stream si no cabe en i32.
                                let _ = unsafe { (&mut *bridge_ptr).close_stream(session, stream) };
                                return -4;
                            };
                            caller.data_mut().owned_audio_streams.push(stream);
                            ret
                        }
                        Err(err) => map_audio_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "audio_write_pcm",
                |mut caller: Caller<'_, AbiHostState>,
                 stream_raw: i32,
                 ptr: i32,
                 len_raw: i32|
                 -> i32 {
                    if stream_raw <= 0 {
                        return -1;
                    }
                    let (Ok(start), Ok(len)) = (usize::try_from(ptr), usize::try_from(len_raw))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let pcm = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        slice.to_vec()
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().audio_bridge else {
                        return -6;
                    };
                    let stream = AudioStreamId(stream_raw as u32);
                    // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).write_pcm(session, stream, &pcm) };
                    match res {
                        Ok(frames) => i32::try_from(frames).unwrap_or(i32::MAX),
                        Err(err) => map_audio_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "audio_clock_ms",
                |caller: Caller<'_, AbiHostState>, stream_raw: i32| -> i64 {
                    if stream_raw <= 0 {
                        return -1;
                    }
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().audio_bridge else {
                        return -6;
                    };
                    let stream = AudioStreamId(stream_raw as u32);
                    // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).clock_ms(session, stream) };
                    match res {
                        Ok(ms) => ms.min(i64::MAX as u64) as i64,
                        Err(err) => map_audio_err_code(err) as i64,
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "audio_close",
                |mut caller: Caller<'_, AbiHostState>, stream_raw: i32| -> i32 {
                    if stream_raw <= 0 {
                        return -1;
                    }
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().audio_bridge else {
                        return -6;
                    };
                    let stream = AudioStreamId(stream_raw as u32);
                    // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).close_stream(session, stream) };
                    match res {
                        Ok(()) => {
                            caller
                                .data_mut()
                                .owned_audio_streams
                                .retain(|&s| s != stream);
                            0
                        }
                        Err(err) => map_audio_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fetch_start",
                |mut caller: Caller<'_, AbiHostState>,
                 method_raw: i32,
                 url_ptr: i32,
                 url_len: i32,
                 body_ptr: i32,
                 body_len: i32|
                 -> i64 {
                    let Ok(method_u32) = u32::try_from(method_raw) else {
                        return -1;
                    };
                    let Some(method) = FetchMethod::from_u32(method_u32) else {
                        return -1;
                    };
                    let Ok(url_len_usize) = usize::try_from(url_len) else {
                        return -2;
                    };
                    if url_len_usize == 0 || url_len_usize > FETCH_MAX_URL_BYTES {
                        return -1;
                    }
                    let Ok(body_len_usize) = usize::try_from(body_len) else {
                        return -2;
                    };
                    if body_len_usize > FETCH_MAX_BODY_BYTES {
                        return -3;
                    }
                    let Some(url_slice) = guest_bytes(&mut caller, url_ptr, url_len) else {
                        return -2;
                    };
                    let Ok(url_str) = std::str::from_utf8(url_slice) else {
                        return -1;
                    };
                    let url_owned = url_str.to_owned();
                    let body = if body_len_usize == 0 {
                        Vec::new()
                    } else {
                        let Some(slice) = guest_bytes(&mut caller, body_ptr, body_len) else {
                            return -2;
                        };
                        slice.to_vec()
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fetch_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                    let url = match unsafe { (&*bridge_ptr).resolve_url(session, &url_owned) } {
                        Ok(u) => u,
                        Err(err) => return map_fetch_err_code(err) as i64,
                    };
                    let req = FetchRequest::new(url, method, Vec::new(), body);
                    // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).start_fetch(session, req) };
                    match res {
                        Ok(req_id) => {
                            let Ok(ret) = i64::try_from(req_id.0) else {
                                // SAFETY: `HostBridgeScope` sigue vivo; cancelamos si no cabe en i64.
                                let _ = unsafe { (&mut *bridge_ptr).cancel_fetch(session, req_id) };
                                return -4;
                            };
                            caller.data_mut().owned_fetch_requests.push(req_id);
                            ret
                        }
                        Err(err) => map_fetch_err_code(err) as i64,
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fetch_poll",
                |mut caller: Caller<'_, AbiHostState>,
                 req_id_raw: i64,
                 out_ptr: i32,
                 out_cap_raw: i32|
                 -> i32 {
                    if req_id_raw <= 0 {
                        return -1;
                    }
                    let (Ok(start), Ok(cap)) =
                        (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(cap) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    if end > mem.data(&caller).len() {
                        return -2;
                    }
                    if cap < FETCH_META_HEADER_BYTES {
                        return -3;
                    }
                    let req_id = FetchRequestId(req_id_raw as u64);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fetch_bridge else {
                        return -6;
                    };
                    let max_body = cap.saturating_sub(FETCH_META_HEADER_BYTES);
                    // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).poll_fetch(session, req_id, max_body) };
                    match res {
                        Ok(FetchPoll::Pending) => 0,
                        Ok(FetchPoll::Ready {
                            status,
                            content_type,
                            body,
                        }) => {
                            caller
                                .data_mut()
                                .owned_fetch_requests
                                .retain(|&r| r != req_id);
                            let encode_limits = FetchLimits {
                                max_url_bytes: FETCH_MAX_URL_BYTES,
                                max_headers: FETCH_MAX_HEADERS,
                                max_header_name_bytes: FETCH_MAX_HEADER_NAME_BYTES,
                                max_header_value_bytes: FETCH_MAX_HEADER_VALUE_BYTES,
                                max_request_body_bytes: FETCH_MAX_BODY_BYTES,
                                max_response_body_bytes: FETCH_MAX_BODY_BYTES,
                                max_inflight_per_session: FETCH_MAX_INFLIGHT_PER_SESSION,
                                max_inflight_total: FETCH_MAX_INFLIGHT_TOTAL,
                                timeout_ms: FETCH_MAX_TIMEOUT_MS,
                            };
                            let Ok(meta) = FetchResponseMeta::new(
                                status,
                                content_type,
                                body.len() as u64,
                                &encode_limits,
                            ) else {
                                return -1;
                            };
                            let Ok(meta_bytes) = meta.encode() else {
                                return -1;
                            };
                            let Some(total) = meta_bytes.len().checked_add(body.len()) else {
                                return -3;
                            };
                            if total > cap {
                                return -3;
                            }
                            let Some(copy_end) = start.checked_add(total) else {
                                return -2;
                            };
                            if copy_end > mem.data(&caller).len() {
                                return -2;
                            }
                            let data = mem.data_mut(&mut caller);
                            let meta_end = start + meta_bytes.len();
                            data[start..meta_end].copy_from_slice(&meta_bytes);
                            data[meta_end..copy_end].copy_from_slice(&body);
                            i32::try_from(total).unwrap_or(-3)
                        }
                        Ok(FetchPoll::Failed(err)) => {
                            caller
                                .data_mut()
                                .owned_fetch_requests
                                .retain(|&r| r != req_id);
                            map_fetch_err_code(err)
                        }
                        Err(err) => {
                            if err != FetchError::WrongOwner {
                                caller
                                    .data_mut()
                                    .owned_fetch_requests
                                    .retain(|&r| r != req_id);
                            }
                            map_fetch_err_code(err)
                        }
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fetch_cancel",
                |mut caller: Caller<'_, AbiHostState>, req_id_raw: i64| -> i32 {
                    if req_id_raw <= 0 {
                        return -1;
                    }
                    let req_id = FetchRequestId(req_id_raw as u64);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fetch_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).cancel_fetch(session, req_id) };
                    match res {
                        Ok(cancelled) => {
                            caller
                                .data_mut()
                                .owned_fetch_requests
                                .retain(|&r| r != req_id);
                            i32::from(cancelled)
                        }
                        Err(err) => map_fetch_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "ws_open",
                |mut caller: Caller<'_, AbiHostState>, url_ptr: i32, url_len: i32| -> i64 {
                    if url_ptr < 0 || url_len < 0 {
                        return -1;
                    }
                    let url_len = url_len as usize;
                    if url_len == 0 || url_len > WS_MAX_URL_BYTES {
                        return -1;
                    }
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let mut url_bytes = vec![0u8; url_len];
                    if mem.read(&caller, url_ptr as usize, &mut url_bytes).is_err() {
                        return -2;
                    }
                    let Ok(raw_url) = std::str::from_utf8(&url_bytes) else {
                        return -1;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().ws_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                    let url = match unsafe { (&*bridge_ptr).resolve_url(session, raw_url) } {
                        Ok(u) => u,
                        Err(err) => return map_ws_err_code(err) as i64,
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).open_ws(session, url) };
                    match res {
                        Ok(ch_id) => {
                            let Ok(signed) = i64::try_from(ch_id.0) else {
                                // SAFETY: `bridge_ptr` sigue siendo válido.
                                let _ = unsafe { (&mut *bridge_ptr).close_ws(session, ch_id) };
                                return -4;
                            };
                            caller.data_mut().owned_ws_channels.push(ch_id);
                            signed
                        }
                        Err(err) => map_ws_err_code(err) as i64,
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "ws_send",
                |mut caller: Caller<'_, AbiHostState>,
                 ch_raw: i64,
                 kind_raw: i32,
                 ptr: i32,
                 len: i32|
                 -> i32 {
                    if ch_raw <= 0 || ptr < 0 || len < 0 {
                        return -1;
                    }
                    let Ok(kind) = WsMessageKind::from_i32(kind_raw) else {
                        return -1;
                    };
                    let len = len as usize;
                    if len > WS_MAX_MESSAGE_BYTES {
                        return -3;
                    }
                    let mut payload = vec![0u8; len];
                    if len > 0 {
                        let Some(mem) = guest_memory(&mut caller) else {
                            return -2;
                        };
                        if mem.read(&caller, ptr as usize, &mut payload).is_err() {
                            return -2;
                        }
                    }
                    let ch_id = WsChannelId(ch_raw as u64);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().ws_bridge else {
                        return -6;
                    };
                    let msg = WsMessage { kind, payload };
                    // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).send_ws(session, ch_id, msg) } {
                        Ok(()) => 0,
                        Err(err) => {
                            if matches!(
                                err,
                                WsError::Closed | WsError::StaleGeneration | WsError::Cancelled
                            ) {
                                caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                            }
                            map_ws_err_code(err)
                        }
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "ws_recv",
                |mut caller: Caller<'_, AbiHostState>,
                 ch_raw: i64,
                 out_ptr: i32,
                 out_cap: i32|
                 -> i32 {
                    if ch_raw <= 0 || out_ptr < 0 || out_cap < 0 {
                        return -1;
                    }
                    let out_cap = out_cap as usize;
                    if out_cap == 0 {
                        return -3;
                    }
                    let max_payload = out_cap - 1;
                    let ch_id = WsChannelId(ch_raw as u64);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().ws_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).recv_ws(session, ch_id, max_payload) };
                    match res {
                        Ok(WsPoll::Pending) => 0,
                        Ok(WsPoll::Closed) => {
                            caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                            -12
                        }
                        Ok(WsPoll::Message(msg)) => {
                            let total = match 1usize.checked_add(msg.payload.len()) {
                                Some(n) if n <= out_cap => n,
                                _ => return -3,
                            };
                            let Ok(signed_len) = i32::try_from(total) else {
                                return -3;
                            };
                            let Some(mem) = guest_memory(&mut caller) else {
                                return -2;
                            };
                            let mut wire = Vec::with_capacity(total);
                            wire.push(msg.kind.as_u8());
                            wire.extend_from_slice(&msg.payload);
                            if mem.write(&mut caller, out_ptr as usize, &wire).is_err() {
                                return -2;
                            }
                            signed_len
                        }
                        Err(err) => {
                            if matches!(
                                err,
                                WsError::Closed
                                    | WsError::StaleGeneration
                                    | WsError::Cancelled
                                    | WsError::InvalidFrame
                                    | WsError::InvalidMessage
                                    | WsError::TransportFailed
                                    | WsError::HandshakeFailed
                            ) {
                                caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                            }
                            map_ws_err_code(err)
                        }
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "ws_close",
                |mut caller: Caller<'_, AbiHostState>, ch_raw: i64| -> i32 {
                    if ch_raw <= 0 {
                        return -1;
                    }
                    let ch_id = WsChannelId(ch_raw as u64);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().ws_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).close_ws(session, ch_id) } {
                        Ok(closed) => {
                            caller.data_mut().owned_ws_channels.retain(|&c| c != ch_id);
                            i32::from(closed)
                        }
                        Err(err) => map_ws_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fs_pick_open",
                |mut caller: Caller<'_, AbiHostState>, rights_raw: i32| -> i64 {
                    if !caller.data().user_activated {
                        return -9;
                    }
                    let Ok(rights_u32) = u32::try_from(rights_raw) else {
                        return -1;
                    };
                    let Some(rights) = FileRights::from_u32(rights_u32) else {
                        return -1;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fs_bridge else {
                        return -6;
                    };
                    caller.data_mut().user_activated = false;
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).start_pick_file(session, rights) };
                    match res {
                        Ok(FilePickPoll::Pending) => {
                            caller.data_mut().pending_file_pick_rights = Some(rights);
                            0
                        }
                        Ok(FilePickPoll::Cancelled) => -8,
                        Ok(FilePickPoll::Ready(handle)) => {
                            let st = caller.data_mut();
                            let Some(next) = st.next_file_token.checked_add(1) else {
                                // SAFETY: `HostBridgeScope` sigue vivo; revocamos si agotamos tokens.
                                let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                                return -4;
                            };
                            let token = st.next_file_token;
                            st.next_file_token = next;
                            st.owned_file_handles.push((token, handle, rights));
                            token
                        }
                        Err(err) => map_fs_err_code(err) as i64,
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fs_pick_poll",
                |mut caller: Caller<'_, AbiHostState>| -> i64 {
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fs_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).poll_pick_file(session) };
                    match res {
                        Ok(FilePickPoll::Pending) => 0,
                        Ok(FilePickPoll::Cancelled) => {
                            caller.data_mut().pending_file_pick_rights = None;
                            -8
                        }
                        Ok(FilePickPoll::Ready(handle)) => {
                            let Some(rights) = caller.data_mut().pending_file_pick_rights.take()
                            else {
                                // SAFETY: `HostBridgeScope` sigue vivo; revocamos si no hay solicitud registrada.
                                let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                                return -7;
                            };
                            let st = caller.data_mut();
                            let Some(next) = st.next_file_token.checked_add(1) else {
                                // SAFETY: `HostBridgeScope` sigue vivo; revocamos si agotamos tokens.
                                let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                                return -4;
                            };
                            let token = st.next_file_token;
                            st.next_file_token = next;
                            st.owned_file_handles.push((token, handle, rights));
                            token
                        }
                        Err(err) => {
                            caller.data_mut().pending_file_pick_rights = None;
                            map_fs_err_code(err) as i64
                        }
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fs_pick_cancel",
                |mut caller: Caller<'_, AbiHostState>| -> i32 {
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fs_bridge else {
                        return -6;
                    };
                    caller.data_mut().pending_file_pick_rights = None;
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).cancel_pick_file(session) } {
                        Ok(cancelled) => i32::from(cancelled),
                        Err(err) => map_fs_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fs_read",
                |mut caller: Caller<'_, AbiHostState>,
                 token: i64,
                 offset_raw: i64,
                 out_ptr: i32,
                 out_cap_raw: i32|
                 -> i32 {
                    if token <= 0 || offset_raw < 0 {
                        return -1;
                    }
                    let (Ok(start), Ok(cap)) =
                        (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(cap) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    if end > mem.data(&caller).len() {
                        return -2;
                    }
                    let offset = offset_raw as u64;
                    let Ok(cap_u64) = u64::try_from(cap) else {
                        return -1;
                    };
                    if offset
                        .checked_add(cap_u64)
                        .and_then(|sum| i64::try_from(sum).ok())
                        .is_none()
                    {
                        return -1;
                    }
                    let Some(&(_, handle, _)) = caller
                        .data()
                        .owned_file_handles
                        .iter()
                        .find(|(t, _, _)| *t == token)
                    else {
                        return -7;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fs_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                    let res =
                        unsafe { (&*bridge_ptr).read_file_range(session, handle, offset, cap) };
                    match res {
                        Ok(bytes) => {
                            if bytes.is_empty() {
                                return 0;
                            }
                            if bytes.len() > cap {
                                return -4;
                            }
                            let Some(copy_end) = start.checked_add(bytes.len()) else {
                                return -2;
                            };
                            mem.data_mut(&mut caller)[start..copy_end].copy_from_slice(&bytes);
                            i32::try_from(bytes.len()).unwrap_or(-4)
                        }
                        Err(err) => {
                            if err == FileError::Revoked {
                                caller
                                    .data_mut()
                                    .owned_file_handles
                                    .retain(|(t, _, _)| *t != token);
                            }
                            map_fs_err_code(err)
                        }
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fs_write",
                |mut caller: Caller<'_, AbiHostState>, token: i64, ptr: i32, len_raw: i32| -> i32 {
                    if token <= 0 {
                        return -1;
                    }
                    let (Ok(start), Ok(len)) = (usize::try_from(ptr), usize::try_from(len_raw))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let payload = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        slice.to_vec()
                    };
                    let Some(&(_, handle, rights)) = caller
                        .data()
                        .owned_file_handles
                        .iter()
                        .find(|(t, _, _)| *t == token)
                    else {
                        return -7;
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fs_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                    let res = unsafe {
                        if rights == FileRights::Export {
                            (&mut *bridge_ptr).export_file(session, handle, &payload)
                        } else {
                            (&mut *bridge_ptr).write_file(session, handle, &payload)
                        }
                    };
                    match res {
                        Ok(()) => i32::try_from(payload.len()).unwrap_or(i32::MAX),
                        Err(err) => {
                            if err == FileError::Revoked {
                                caller
                                    .data_mut()
                                    .owned_file_handles
                                    .retain(|(t, _, _)| *t != token);
                            }
                            map_fs_err_code(err)
                        }
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "fs_close",
                |mut caller: Caller<'_, AbiHostState>, token: i64| -> i32 {
                    if token <= 0 {
                        return -1;
                    }
                    let Some(pos) = caller
                        .data()
                        .owned_file_handles
                        .iter()
                        .position(|(t, _, _)| *t == token)
                    else {
                        return -7;
                    };
                    let (_, handle, _) = caller.data_mut().owned_file_handles.remove(pos);
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().fs_bridge else {
                        return -6;
                    };
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).revoke_file(session, handle) };
                    match res {
                        Ok(()) => 0,
                        Err(err) => map_fs_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "clipboard_read",
                |mut caller: Caller<'_, AbiHostState>, out_ptr: i32, out_cap_raw: i32| -> i32 {
                    if !caller.data().user_activated {
                        return -9;
                    }
                    let (Ok(start), Ok(cap)) =
                        (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                    else {
                        return -2;
                    };
                    let Some(end) = start.checked_add(cap) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    if end > mem.data(&caller).len() {
                        return -2;
                    }
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().clipboard_bridge else {
                        return -6;
                    };
                    caller.data_mut().user_activated = false;
                    // SAFETY: `HostBridgeScope` mantiene válido `clipboard_bridge` durante la llamada al host.
                    let res = unsafe { (&*bridge_ptr).read_text(session) };
                    match res {
                        Ok(text) => {
                            let bytes = text.as_bytes();
                            if bytes.len() > cap {
                                return -4;
                            }
                            if bytes.is_empty() {
                                return 0;
                            }
                            let Some(copy_end) = start.checked_add(bytes.len()) else {
                                return -2;
                            };
                            mem.data_mut(&mut caller)[start..copy_end].copy_from_slice(bytes);
                            i32::try_from(bytes.len()).unwrap_or(-4)
                        }
                        Err(err) => map_clipboard_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "clipboard_write",
                |mut caller: Caller<'_, AbiHostState>, ptr: i32, len_raw: i32| -> i32 {
                    if !caller.data().user_activated {
                        return -9;
                    }
                    let (Ok(start), Ok(len)) = (usize::try_from(ptr), usize::try_from(len_raw))
                    else {
                        return -2;
                    };
                    if len > MAX_CLIPBOARD_BYTES {
                        return -4;
                    }
                    let Some(end) = start.checked_add(len) else {
                        return -2;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return -2;
                    };
                    let text = {
                        let data = mem.data(&caller);
                        let Some(slice) = data.get(start..end) else {
                            return -2;
                        };
                        let Ok(s) = std::str::from_utf8(slice) else {
                            return -3;
                        };
                        if validate_clipboard_text(s, MAX_CLIPBOARD_BYTES).is_err() {
                            return -3;
                        }
                        s.to_owned()
                    };
                    let session = caller.data().session;
                    let Some(bridge_ptr) = caller.data().clipboard_bridge else {
                        return -6;
                    };
                    caller.data_mut().user_activated = false;
                    // SAFETY: `HostBridgeScope` mantiene válido `clipboard_bridge` durante la llamada al host.
                    let res = unsafe { (&mut *bridge_ptr).write_text(session, &text) };
                    match res {
                        Ok(()) => i32::try_from(text.len()).unwrap_or(i32::MAX),
                        Err(err) => map_clipboard_err_code(err),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_open",
                |mut caller: Caller<'_, AbiHostState>, source_handle_raw: i64| -> i64 {
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE as i64;
                    };
                    let Ok(source_handle) = u64::try_from(source_handle_raw) else {
                        return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                    };
                    if source_handle == 0 {
                        return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                    }
                    let session = caller.data().session;
                    let picked_file = caller
                        .data()
                        .owned_file_handles
                        .iter()
                        .find(|(tok, _, _)| *tok == source_handle_raw)
                        .map(|(_, fh, rights)| (*fh, *rights));
                    let open_result = if let Some((file_handle, rights)) = picked_file {
                        if !rights.can_read() {
                            return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                        }
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                        unsafe { (&mut *bridge_ptr).open_file(session, file_handle) }
                    } else {
                        // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                        unsafe { (&mut *bridge_ptr).open(session, source_handle) }
                    };
                    match open_result {
                        Ok(handle) => {
                            let Ok(h_i64) = i64::try_from(handle) else {
                                let _ = unsafe { (&mut *bridge_ptr).close(session, handle) };
                                return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                            };
                            if h_i64 <= 0 {
                                let _ = unsafe { (&mut *bridge_ptr).close(session, handle) };
                                return MEDIA_ABI_ERR_BAD_HANDLE as i64;
                            }
                            caller.data_mut().owned_media_handles.push(h_i64);
                            h_i64
                        }
                        Err(err) => err.to_abi_code() as i64,
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_info",
                |mut caller: Caller<'_, AbiHostState>,
                 handle: i64,
                 out_ptr: i32,
                 out_cap_raw: i32|
                 -> i32 {
                    let (Ok(start), Ok(cap)) =
                        (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                    else {
                        return MEDIA_ABI_ERR_OOB;
                    };
                    let Some(end) = start.checked_add(cap) else {
                        return MEDIA_ABI_ERR_OOB;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return MEDIA_ABI_ERR_OOB;
                    };
                    if end > mem.data(&caller).len() {
                        return MEDIA_ABI_ERR_OOB;
                    }
                    if cap < MEDIA_ABI_INFO_BYTES {
                        return MEDIA_ABI_ERR_INVALID_ARG;
                    }
                    if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    }
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    match unsafe { (&*bridge_ptr).info(session, handle as u64) } {
                        Ok(info) => {
                            let encoded = info.encode();
                            mem.data_mut(&mut caller)[start..start + MEDIA_ABI_INFO_BYTES]
                                .copy_from_slice(&encoded);
                            MEDIA_ABI_OK
                        }
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_set_paused",
                |caller: Caller<'_, AbiHostState>, handle: i64, paused: i32| -> i32 {
                    if paused != 0 && paused != 1 {
                        return MEDIA_ABI_ERR_INVALID_ARG;
                    }
                    if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    }
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    match unsafe {
                        (&mut *bridge_ptr).set_paused(session, handle as u64, paused == 1)
                    } {
                        Ok(()) => MEDIA_ABI_OK,
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_set_volume",
                |caller: Caller<'_, AbiHostState>, handle: i64, volume_pct: i32| -> i32 {
                    if !(0..=100).contains(&volume_pct) {
                        return MEDIA_ABI_ERR_INVALID_ARG;
                    }
                    if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    }
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    match unsafe {
                        (&mut *bridge_ptr).set_volume(session, handle as u64, volume_pct as u8)
                    } {
                        Ok(()) => MEDIA_ABI_OK,
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_seek",
                |caller: Caller<'_, AbiHostState>, handle: i64, pos_raw: i64| -> i32 {
                    let Ok(pos_ms) = u64::try_from(pos_raw) else {
                        return MEDIA_ABI_ERR_INVALID_ARG;
                    };
                    if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    }
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).seek(session, handle as u64, pos_ms) } {
                        Ok(_) => MEDIA_ABI_OK,
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_poll_frame",
                |mut caller: Caller<'_, AbiHostState>,
                 handle: i64,
                 out_ptr: i32,
                 out_cap_raw: i32|
                 -> i32 {
                    let (Ok(start), Ok(cap)) =
                        (usize::try_from(out_ptr), usize::try_from(out_cap_raw))
                    else {
                        return MEDIA_ABI_ERR_OOB;
                    };
                    let Some(end) = start.checked_add(cap) else {
                        return MEDIA_ABI_ERR_OOB;
                    };
                    let Some(mem) = guest_memory(&mut caller) else {
                        return MEDIA_ABI_ERR_OOB;
                    };
                    if end > mem.data(&caller).len() {
                        return MEDIA_ABI_ERR_OOB;
                    }
                    if cap < MEDIA_ABI_FRAME_META_BYTES {
                        return MEDIA_ABI_ERR_INVALID_ARG;
                    }
                    if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    }
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).poll_frame(session, handle as u64) } {
                        Ok(meta) => {
                            let encoded = meta.encode();
                            mem.data_mut(&mut caller)[start..start + MEDIA_ABI_FRAME_META_BYTES]
                                .copy_from_slice(&encoded);
                            match meta.status {
                                MediaPollStatus::Ready => MEDIA_ABI_OK,
                                MediaPollStatus::Pending => MEDIA_ABI_PENDING,
                                MediaPollStatus::Eof => MEDIA_ABI_EOF,
                            }
                        }
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_release_frame",
                |caller: Caller<'_, AbiHostState>,
                 handle: i64,
                 lease_raw: i64,
                 gen_raw: i64|
                 -> i32 {
                    let (Ok(lease_id), Ok(generation)) =
                        (u64::try_from(lease_raw), u64::try_from(gen_raw))
                    else {
                        return MEDIA_ABI_ERR_INVALID_ARG;
                    };
                    if handle <= 0 || !caller.data().owned_media_handles.contains(&handle) {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    }
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    match unsafe {
                        (&mut *bridge_ptr).release_frame(
                            session,
                            handle as u64,
                            MediaFrameLeaseId(lease_id),
                            MediaGeneration(generation),
                        )
                    } {
                        Ok(()) => MEDIA_ABI_OK,
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "media_close",
                |mut caller: Caller<'_, AbiHostState>, handle: i64| -> i32 {
                    if handle <= 0 {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    }
                    let Some(pos) = caller
                        .data()
                        .owned_media_handles
                        .iter()
                        .position(|h| *h == handle)
                    else {
                        return MEDIA_ABI_ERR_BAD_HANDLE;
                    };
                    let Some(bridge_ptr) = caller.data().media_bridge else {
                        return MEDIA_ABI_ERR_UNAVAILABLE;
                    };
                    caller.data_mut().owned_media_handles.swap_remove(pos);
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).close(session, handle as u64) } {
                        Ok(()) => MEDIA_ABI_OK,
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "storage_get",
                |mut caller: Caller<'_, AbiHostState>,
                 key_ptr: i32,
                 key_len: i32,
                 out_ptr: i32,
                 out_cap: i32|
                 -> i32 {
                    let (Ok(kptr), Ok(klen), Ok(optr), Ok(ocap)) = (
                        usize::try_from(key_ptr),
                        usize::try_from(key_len),
                        usize::try_from(out_ptr),
                        usize::try_from(out_cap),
                    ) else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    if klen == 0 || klen > STORAGE_KEY_MAX_BYTES {
                        return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                    }
                    let Some(kend) = kptr.checked_add(klen) else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    if ocap > 0 && optr.checked_add(ocap).is_none() {
                        return STORAGE_ABI_INVALID_PTR;
                    }
                    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory())
                    else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    let mem_len = memory.data(&caller).len();
                    if kend > mem_len || (ocap > 0 && optr + ocap > mem_len) {
                        return STORAGE_ABI_INVALID_PTR;
                    }
                    let key_bytes = match memory.data(&caller).get(kptr..kend) {
                        Some(b) => b.to_vec(),
                        None => return STORAGE_ABI_INVALID_PTR,
                    };
                    let Ok(key) = core::str::from_utf8(&key_bytes) else {
                        return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                    };
                    let Some(bridge_ptr) = caller.data().storage_bridge else {
                        return STORAGE_ABI_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge` durante la llamada al host.
                    let val = match unsafe { (&*bridge_ptr).get(session, key) } {
                        Ok(Some(v)) => v,
                        Ok(None) => return STORAGE_ABI_NOT_FOUND,
                        Err(err) => return err.to_abi_code(),
                    };
                    let Ok(len_i32) = i32::try_from(val.len()) else {
                        return wasos_protocol::STORAGE_ABI_QUOTA;
                    };
                    // `out_cap == 0` permite consultar el tamaño antes de reservar.
                    if ocap == 0 {
                        return len_i32;
                    }
                    if ocap < val.len() {
                        return STORAGE_ABI_BUFFER_TOO_SMALL;
                    }
                    if !val.is_empty() {
                        let Some(dst) =
                            memory.data_mut(&mut caller).get_mut(optr..optr + val.len())
                        else {
                            return STORAGE_ABI_INVALID_PTR;
                        };
                        dst.copy_from_slice(&val);
                    }
                    len_i32
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "storage_set",
                |mut caller: Caller<'_, AbiHostState>,
                 key_ptr: i32,
                 key_len: i32,
                 val_ptr: i32,
                 val_len: i32|
                 -> i32 {
                    let (Ok(kptr), Ok(klen), Ok(vptr), Ok(vlen)) = (
                        usize::try_from(key_ptr),
                        usize::try_from(key_len),
                        usize::try_from(val_ptr),
                        usize::try_from(val_len),
                    ) else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    if klen == 0 || klen > STORAGE_KEY_MAX_BYTES {
                        return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                    }
                    let (Some(kend), Some(vend)) = (kptr.checked_add(klen), vptr.checked_add(vlen))
                    else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory())
                    else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    let data = memory.data(&caller);
                    if kend > data.len() || (vlen > 0 && vend > data.len()) {
                        return STORAGE_ABI_INVALID_PTR;
                    }
                    let key_bytes = data[kptr..kend].to_vec();
                    let val_bytes = if vlen > 0 {
                        data[vptr..vend].to_vec()
                    } else {
                        Vec::new()
                    };
                    let Ok(key) = core::str::from_utf8(&key_bytes) else {
                        return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                    };
                    let Some(bridge_ptr) = caller.data().storage_bridge else {
                        return STORAGE_ABI_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).set(session, key, &val_bytes) } {
                        Ok(()) => wasos_protocol::STORAGE_ABI_OK,
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

        linker
            .func_wrap(
                ABI_MODULE,
                "storage_delete",
                |mut caller: Caller<'_, AbiHostState>, key_ptr: i32, key_len: i32| -> i32 {
                    let (Ok(kptr), Ok(klen)) = (usize::try_from(key_ptr), usize::try_from(key_len))
                    else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    if klen == 0 || klen > STORAGE_KEY_MAX_BYTES {
                        return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                    }
                    let Some(kend) = kptr.checked_add(klen) else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory())
                    else {
                        return STORAGE_ABI_INVALID_PTR;
                    };
                    let data = memory.data(&caller);
                    if kend > data.len() {
                        return STORAGE_ABI_INVALID_PTR;
                    }
                    let key_bytes = data[kptr..kend].to_vec();
                    let Ok(key) = core::str::from_utf8(&key_bytes) else {
                        return wasos_protocol::STORAGE_ABI_INVALID_KEY;
                    };
                    let Some(bridge_ptr) = caller.data().storage_bridge else {
                        return STORAGE_ABI_UNAVAILABLE;
                    };
                    let session = caller.data().session;
                    // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge` durante la llamada al host.
                    match unsafe { (&mut *bridge_ptr).delete(session, key) } {
                        Ok(true) => 1,
                        Ok(false) => 0,
                        Err(err) => err.to_abi_code(),
                    }
                },
            )
            .map_err(|_| AbiError::ExecutionFailed)?;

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
            now_ms: 0,
            frame_seq: 0,
            pending_frame: None,
            logs: Vec::new(),
            user_activated: false,
            pending_nav: None,
            gpu_bridge: None,
            gpu_submitted: false,
            owned_gpu_handles: Vec::new(),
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
            clipboard_bridge: None,
            media_bridge: None,
            owned_media_handles: Vec::new(),
            storage_bridge: None,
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

    #[allow(clippy::too_many_arguments)]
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

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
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
        {
            let st = self.store.data_mut();
            st.events.clear();
            st.events.extend(events);
            st.events_consumed = 0;
            st.now_ms = now_ms;
            st.pending_frame = None;
            st.logs.clear();
            st.user_activated = false;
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
        Ok(AbiFrameReport {
            presented: st.pending_frame.take(),
            events_consumed: st.events_consumed,
            logs: std::mem::take(&mut st.logs),
            nav_request: st.pending_nav.take(),
            gpu_submitted: st.gpu_submitted,
            on_demand: self.on_demand,
        })
    }

    #[allow(clippy::too_many_arguments)]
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
        let handles = std::mem::take(&mut self.store.data_mut().owned_gpu_handles);
        let reqs = std::mem::take(&mut self.store.data_mut().owned_read_requests);
        let streams = std::mem::take(&mut self.store.data_mut().owned_audio_streams);
        let fetches = std::mem::take(&mut self.store.data_mut().owned_fetch_requests);
        let channels = std::mem::take(&mut self.store.data_mut().owned_ws_channels);
        let file_handles = std::mem::take(&mut self.store.data_mut().owned_file_handles);
        let had_pending_pick = self
            .store
            .data_mut()
            .pending_file_pick_rights
            .take()
            .is_some();
        let media_handles = std::mem::take(&mut self.store.data_mut().owned_media_handles);
        let session = self.store.data().session;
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
            for (_, h, _) in file_handles.into_iter().rev() {
                let _ = bridge.revoke_file(session, h);
            }
        }
    }
}

fn guest_memory(caller: &mut Caller<'_, AbiHostState>) -> Option<Memory> {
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

struct ManagedInstance {
    owner: SessionId,
    instance: AbiInstance,
}

/// Gestor multi-sesión acotado de instancias `wasos_v0` (provider 15).
pub struct AbiManager {
    limits: AbiLimits,
    engine: Option<Engine>,
    next_id: u64,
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
            next_id: 1,
            instances: BTreeMap::new(),
        }
    }

    pub fn with_limits(limits: AbiLimits) -> Result<Self, AbiError> {
        let validated = AbiLimits::new(
            limits.max_instances,
            limits.max_memory_bytes,
            limits.max_fuel_per_init,
            limits.max_fuel_per_frame,
            limits.max_surface_width,
            limits.max_surface_height,
            limits.max_log_bytes,
            limits.max_logs_per_frame,
        )?;
        Ok(Self {
            limits: validated,
            engine: None,
            next_id: 1,
            instances: BTreeMap::new(),
        })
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
        if self.instances.len() >= self.limits.max_instances {
            return Err(AbiError::InstanceLimitExceeded);
        }
        let validated = ValidatedAbiModule::parse(bytes)?;
        let engine = match &self.engine {
            Some(engine) => engine,
            None => {
                let created = AbiInstance::build_engine(&self.limits)?;
                self.engine.insert(created)
            }
        };
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(AbiError::InstanceLimitExceeded)?;
        let instance = AbiInstance::instantiate_with_storage(
            owner,
            engine,
            &validated,
            self.limits,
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
        )?;
        let id = AbiInstanceId(self.next_id);
        self.next_id = next_id;
        self.instances
            .insert(id.0, ManagedInstance { owner, instance });
        Ok(id)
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
        let entry = self
            .instances
            .get_mut(&id.0)
            .ok_or(AbiError::InstanceNotFound)?;
        if entry.owner != caller {
            return Err(AbiError::WrongOwner);
        }
        entry.instance.step_frame_with_storage(
            dt_ms, now_ms, events, gpu, resources, audio, fetch, ws, fs, clipboard, media, storage,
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
        let entry = self
            .instances
            .get(&id.0)
            .ok_or(AbiError::InstanceNotFound)?;
        if entry.owner != caller {
            return Err(AbiError::WrongOwner);
        }
        if let Some(mut removed) = self.instances.remove(&id.0) {
            removed
                .instance
                .destroy_bridge_resources_with_media(gpu, resources, audio, fetch, ws, fs, media);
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

#[cfg(test)]
mod tests {
    #[test]
    fn idle_marker_attack() {
        let marker = r#"(func (export "wasos_on_demand") unreachable)"#;
        let clock = r#"(import "wasos_v0" "time_now_ms" (func (result i64)))"#;
        let mut manager = AbiManager::default();
        for (imports, export, body, expected) in [
            ("", "", "", Ok(false)),
            ("", marker, "", Ok(true)),
            (clock, marker, "", Ok(false)),
            (
                "",
                r#"(func (export "wasos_on_demand") (param i32))"#,
                "",
                Ok(false),
            ),
            ("", marker, "loop br 0 end", Err(AbiError::OutOfFuel)),
        ] {
            let bytes = compile(&format!(
                r#"(module {imports}
                (memory (export "memory") 1) {export}
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32) {body}))"#
            ));
            let id = manager.spawn(SessionId(1), &bytes, 1, 1).unwrap();
            let result = manager.step_frame(SessionId(1), id, 16, 0, vec![]);
            assert_eq!(result.map(|report| report.on_demand), expected);
            manager.destroy(SessionId(1), id).unwrap();
        }
    }

    fn check_index_frame(w: u32, h: u32, events: Vec<AbiEvent>) {
        let module = ValidatedAbiModule::parse(include_bytes!("../../../www/index.wasm")).unwrap();
        let limits = AbiLimits::default();
        let engine = AbiInstance::build_engine(&limits).unwrap();
        let mut instance = AbiInstance::instantiate(
            SessionId(1),
            &engine,
            &module,
            limits,
            w,
            h,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let count = events.len();
        let result = instance.step_frame(16, 10, events, None, None, None, None, None, None, None);
        eprintln!(
            "fuel: {}",
            limits.max_fuel_per_frame - instance.store.get_fuel().unwrap()
        );
        let report = result.unwrap();
        assert_eq!(report.events_consumed as usize, count);
        let (width, height, pixels) = report.presented.unwrap();
        assert_eq!((width, height), (1024, 768));
        assert_eq!(pixels.len(), 1024 * 768 * 4);
        assert!(pixels.chunks_exact(4).all(|p| p[3] == 255));
        assert!(pixels.chunks_exact(4).any(|p| p != &pixels[..4]));
    }

    #[test]
    fn index_frame_budget() {
        check_index_frame(1024, 768, vec![]);
    }

    #[test]
    fn index_resize_attack() {
        check_index_frame(
            320,
            200,
            vec![AbiEvent {
                kind: AbiEventKind::Resize,
                a: i32::MAX as u32,
                b: i32::MAX as u32,
                c: 0,
            }],
        );
    }

    use super::*;
    use wasos_protocol::{ABI_EVENT_BYTES, AbiError, AbiEvent, AbiEventKind, AbiLimits};

    fn compile(wat_src: &str) -> Vec<u8> {
        wat::parse_str(wat_src).unwrap()
    }

    #[test]
    fn abi_v0_frame() {
        let guest = compile(
            r#"(module
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v0" "time_now_ms" (func $now (result i64)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "tick")
                (global $w (mut i32) (i32.const 0))
                (global $h (mut i32) (i32.const 0))
                (func (export "wasos_init") (param $pw i32) (param $ph i32)
                    local.get $pw
                    global.set $w
                    local.get $ph
                    global.set $h)
                (func (export "wasos_frame") (param $dt i32)
                    (local $tag i32)
                    (drop (call $log (i32.const 128) (i32.const 4)))
                    (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                        (then
                            (local.set $tag (i32.load (i32.const 4)))
                            (i32.store8 (i32.const 256) (local.get $tag))
                            (i32.store8 (i32.const 257) (i32.wrap_i64 (call $now)))
                            (i32.store8 (i32.const 258) (local.get $dt))
                            (i32.store8 (i32.const 259) (i32.const 255))))
                    (drop (call $present (i32.const 256) (global.get $w) (global.get $h))))
            )"#,
        );

        let module = ValidatedAbiModule::parse(&guest).unwrap();
        let limits = AbiLimits::default();
        let engine = AbiInstance::build_engine(&limits).unwrap();
        let mut instance = AbiInstance::instantiate(
            SessionId(1),
            &engine,
            &module,
            limits,
            1,
            1,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let ev = AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 42,
            b: 0,
            c: 0,
        };
        let report = instance
            .step_frame(16, 0x55, vec![ev], None, None, None, None, None, None, None)
            .unwrap();
        assert_eq!(report.events_consumed, 1);
        assert_eq!(report.logs, vec!["tick"]);
        assert_eq!(report.presented, Some((1, 1, vec![42, 0x55, 16, 255])));
    }

    #[test]
    fn abi_v0_reject() {
        let forbidden = [
            r#"(module (import "env" "foo" (func))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
            r#"(module (import "wasos_v0" "unknown" (func))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
            r#"(module (import "wasos_v0" "input_poll" (func (param i64) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        ];
        for src in forbidden {
            assert_eq!(
                ValidatedAbiModule::parse(&compile(src)).unwrap_err(),
                AbiError::ForbiddenImport
            );
        }

        let missing = [
            r#"(module
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_frame") (param i32)))"#,
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i64)))"#,
        ];
        for src in missing {
            assert_eq!(
                ValidatedAbiModule::parse(&compile(src)).unwrap_err(),
                AbiError::MissingExport
            );
        }

        assert_eq!(
            ValidatedAbiModule::parse(b"not-wasm").unwrap_err(),
            AbiError::InvalidModule
        );

        let limits = AbiLimits::new(2, 65536, 1000, 2000, 64, 64, 64, 2).unwrap();
        let engine = AbiInstance::build_engine(&limits).unwrap();

        let infinite = compile(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32) loop br 0 end))"#,
        );
        let inf_mod = ValidatedAbiModule::parse(&infinite).unwrap();
        let mut inf_inst = AbiInstance::instantiate(
            SessionId(1),
            &engine,
            &inf_mod,
            limits,
            1,
            1,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            inf_inst.step_frame(16, 10, Vec::new(), None, None, None, None, None, None, None),
            Err(AbiError::OutOfFuel)
        );

        let oob = compile(&format!(
            r#"(module
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (drop (call $poll (i32.const {})))
                    (drop (call $present (i32.const 65534) (i32.const 1) (i32.const 1)))
                    (drop (call $log (i32.const 65530) (i32.const 16)))))"#,
            65536 - ABI_EVENT_BYTES + 1
        ));
        let oob_mod = ValidatedAbiModule::parse(&oob).unwrap();
        let mut oob_inst = AbiInstance::instantiate(
            SessionId(1),
            &engine,
            &oob_mod,
            limits,
            1,
            1,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let ev = AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 1,
            b: 0,
            c: 0,
        };
        let report = oob_inst
            .step_frame(16, 10, vec![ev], None, None, None, None, None, None, None)
            .unwrap();
        assert_eq!(report.presented, None);
        assert_eq!(report.events_consumed, 0);
        assert!(report.logs.is_empty());
    }

    fn minimal_app(trap_on_frame: bool) -> Vec<u8> {
        let body = if trap_on_frame {
            "unreachable"
        } else {
            r#"
            (i32.store8 (i32.const 0) (i32.const 10))
            (i32.store8 (i32.const 1) (i32.const 20))
            (i32.store8 (i32.const 2) (i32.const 30))
            (i32.store8 (i32.const 3) (i32.const 255))
            (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))"#
        };
        compile(&format!(
            r#"(module
                (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32) {body}))"#
        ))
    }

    #[test]
    fn abi_lifecycle() {
        use wasos_protocol::{Provider, SessionId};

        assert_eq!(ABI_PROVIDER_ID, 15);
        let limits = AbiLimits::new(2, 65536, 10_000, 10_000, 64, 64, 64, 4).unwrap();
        let mut mgr = AbiManager::with_limits(limits).unwrap();
        assert_eq!(mgr.id(), 15);
        assert_eq!(mgr.limits(), limits);
        assert_eq!(mgr.active_instances(), 0);

        let s1 = SessionId(1);
        let s2 = SessionId(2);
        let bytes = minimal_app(false);

        let i1 = mgr.spawn(s1, &bytes, 1, 1).unwrap();
        let i2 = mgr.spawn(s2, &bytes, 1, 1).unwrap();
        assert_eq!(mgr.active_instances(), 2);
        assert_eq!(mgr.session_instances(s1), 1);
        assert_eq!(mgr.session_instances(s2), 1);
        assert_eq!(
            mgr.spawn(s1, &bytes, 1, 1),
            Err(AbiError::InstanceLimitExceeded)
        );

        let rep = mgr.step_frame(s1, i1, 16, 1, Vec::new()).unwrap();
        assert_eq!(rep.presented, Some((1, 1, vec![10, 20, 30, 255])));

        mgr.destroy(s1, i1).unwrap();
        assert_eq!(mgr.destroy(s1, i1), Err(AbiError::InstanceNotFound));
        assert_eq!(mgr.session_instances(s1), 0);
        assert_eq!(mgr.active_instances(), 1);

        let i3 = mgr.spawn(s1, &bytes, 1, 1).unwrap();
        mgr.close_session(s1);
        mgr.close_session(s1);
        assert_eq!(mgr.session_instances(s1), 0);
        assert_eq!(
            mgr.step_frame(s1, i3, 16, 2, Vec::new()),
            Err(AbiError::InstanceNotFound)
        );
        assert_eq!(mgr.active_instances(), 1);
        assert!(mgr.step_frame(s2, i2, 16, 2, Vec::new()).is_ok());

        mgr.stop();
        assert_eq!(mgr.active_instances(), 0);
        assert_eq!(mgr.session_instances(s2), 0);
    }

    #[test]
    fn abi_isolation() {
        use wasos_protocol::SessionId;

        let mut mgr = AbiManager::new();
        let s1 = SessionId(10);
        let s2 = SessionId(20);
        let healthy = minimal_app(false);
        let buggy = minimal_app(true);

        let i1 = mgr.spawn(s1, &healthy, 1, 1).unwrap();
        let i_bad = mgr.spawn(s2, &buggy, 1, 1).unwrap();

        assert_eq!(
            mgr.step_frame(s2, i1, 16, 1, Vec::new()),
            Err(AbiError::WrongOwner)
        );
        assert_eq!(mgr.destroy(s2, i1), Err(AbiError::WrongOwner));

        assert_eq!(
            mgr.step_frame(s2, i_bad, 16, 1, Vec::new()),
            Err(AbiError::ExecutionFailed)
        );
        let ok = mgr.step_frame(s1, i1, 16, 2, Vec::new()).unwrap();
        assert_eq!(ok.presented, Some((1, 1, vec![10, 20, 30, 255])));
    }

    #[test]
    fn abi_nav_request_valid() {
        use wasos_protocol::{AbiNavRequest, NavMode, SessionId};

        let guest = compile(
            r#"(module
                (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v0" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "/blog.wasm?post=2")
                (data (i32.const 256) "https://pay.example/checkout.wasm")
                (global $rc (mut i32) (i32.const 0))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (block $done
                        (loop $next
                            (br_if $done (i32.eqz (call $poll (i32.const 0))))
                            (if (i32.eq (i32.load (i32.const 0)) (i32.const 4))
                                (then
                                    (global.set $rc (call $nav (i32.const 128) (i32.const 17) (i32.const 0)))
                                    (i32.store (i32.const 64) (global.get $rc))
                                )
                            )
                            (if (i32.eq (i32.load (i32.const 0)) (i32.const 1))
                                (then
                                    (global.set $rc (call $nav (i32.const 256) (i32.const 33) (i32.const 1)))
                                    (i32.store (i32.const 64) (global.get $rc))
                                )
                            )
                            (br $next)
                        )
                    )
                )
            )"#,
        );

        let mut mgr = AbiManager::new();
        let sid = SessionId(1);
        let id = mgr.spawn(sid, &guest, 32, 32).unwrap();

        let rep1 = mgr
            .step_frame(
                sid,
                id,
                16,
                1,
                vec![AbiEvent {
                    kind: AbiEventKind::MouseDown,
                    a: 10,
                    b: 10,
                    c: 0,
                }],
            )
            .unwrap();
        assert_eq!(
            rep1.nav_request,
            Some(AbiNavRequest::parse("/blog.wasm?post=2", NavMode::Push).unwrap())
        );

        let rep2 = mgr
            .step_frame(
                sid,
                id,
                16,
                2,
                vec![AbiEvent {
                    kind: AbiEventKind::KeyDown,
                    a: 13,
                    b: 0,
                    c: 0,
                }],
            )
            .unwrap();
        assert_eq!(
            rep2.nav_request,
            Some(
                AbiNavRequest::parse("https://pay.example/checkout.wasm", NavMode::Replace)
                    .unwrap()
            )
        );
    }

    #[test]
    fn abi_nav_request_attack() {
        use wasos_protocol::SessionId;

        let silent_redirect = compile(
            r#"(module
                (import "wasos_v0" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "/evil.wasm")
                (func (export "wasos_init") (param i32 i32)
                    (drop (call $nav (i32.const 128) (i32.const 10) (i32.const 0)))
                )
                (func (export "wasos_frame") (param i32)
                    (drop (call $nav (i32.const 128) (i32.const 10) (i32.const 0)))
                )
            )"#,
        );

        let mut mgr = AbiManager::new();
        let sid = SessionId(2);
        let id = mgr.spawn(sid, &silent_redirect, 32, 32).unwrap();
        // Ni sin eventos, ni con MouseMove, ni con Wheel debe conceder navegación.
        for events in [
            Vec::new(),
            vec![AbiEvent {
                kind: AbiEventKind::MouseMove,
                a: 5,
                b: 5,
                c: 0,
            }],
            vec![AbiEvent {
                kind: AbiEventKind::Wheel,
                a: (-3i32) as u32,
                b: 0,
                c: 0,
            }],
        ] {
            let rep = mgr.step_frame(sid, id, 16, 1, events).unwrap();
            assert_eq!(rep.nav_request, None);
        }

        // Doble disparo con un solo clic, esquema http:// y puntero OOB.
        let bad_target = compile(
            r#"(module
                (import "wasos_v0" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v0" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "http://evil.com/a.wasm")
                (data (i32.const 200) "/ok.wasm")
                (data (i32.const 240) "/second.wasm")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                        (then
                            ;; OOB debe dar < 0 y no consumir navegación válida.
                            (if (i32.ge_s (call $nav (i32.const 999999) (i32.const 8) (i32.const 0)) (i32.const 0))
                                (then (unreachable))
                            )
                            ;; http:// prohibido debe dar < 0.
                            (if (i32.ge_s (call $nav (i32.const 128) (i32.const 22) (i32.const 0)) (i32.const 0))
                                (then (unreachable))
                            )
                            ;; Primera válida consume activación (devuelve 1).
                            (if (i32.ne (call $nav (i32.const 200) (i32.const 8) (i32.const 0)) (i32.const 1))
                                (then (unreachable))
                            )
                            ;; Segunda en el mismo clic debe rechazarse (< 0).
                            (if (i32.ge_s (call $nav (i32.const 240) (i32.const 12) (i32.const 0)) (i32.const 0))
                                (then (unreachable))
                            )
                        )
                    )
                )
            )"#,
        );
        let id2 = mgr.spawn(sid, &bad_target, 32, 32).unwrap();
        let rep = mgr
            .step_frame(
                sid,
                id2,
                16,
                2,
                vec![AbiEvent {
                    kind: AbiEventKind::MouseDown,
                    a: 1,
                    b: 1,
                    c: 0,
                }],
            )
            .unwrap();
        assert_eq!(
            rep.nav_request,
            Some(
                wasos_protocol::AbiNavRequest::parse("/ok.wasm", wasos_protocol::NavMode::Push)
                    .unwrap()
            )
        );
    }

    struct FakeResourceBridge {
        info: wasos_protocol::AbiResourceInfo,
        polls_until_ready: usize,
        corrupt: bool,
        next_req: u64,
        cancelled: Vec<ReadRequestId>,
        active: Option<(ReadRequestId, usize)>,
    }

    impl FakeResourceBridge {
        fn new(size: u64, polls_until_ready: usize, corrupt: bool) -> Self {
            Self {
                info: wasos_protocol::AbiResourceInfo {
                    id: ResourceId(7),
                    size,
                },
                polls_until_ready,
                corrupt,
                next_req: 1,
                cancelled: Vec::new(),
                active: None,
            }
        }
    }

    impl ResourceBridge for FakeResourceBridge {
        fn resource_info(
            &self,
            _session: SessionId,
            index: usize,
        ) -> Result<Option<wasos_protocol::AbiResourceInfo>, BlockError> {
            Ok((index == 0).then_some(self.info))
        }

        fn start_read(
            &mut self,
            _session: SessionId,
            resource: ResourceId,
            range: ByteRange,
        ) -> Result<ReadRequestId, BlockError> {
            if resource != self.info.id || range.end >= self.info.size {
                return Err(BlockError::InvalidRange);
            }
            let req = ReadRequestId(self.next_req);
            self.next_req += 1;
            self.active = Some((req, range.len() as usize));
            Ok(req)
        }

        fn poll_read(
            &mut self,
            _session: SessionId,
            request: ReadRequestId,
            max_len: usize,
        ) -> Result<ReadPoll, BlockError> {
            let Some((active_req, len)) = self.active else {
                return Err(BlockError::NotFound);
            };
            if active_req != request {
                return Err(BlockError::NotFound);
            }
            if max_len < len {
                return Err(BlockError::SizeMismatch);
            }
            if self.polls_until_ready > 0 {
                self.polls_until_ready -= 1;
                return Ok(ReadPoll::Pending);
            }
            self.active = None;
            if self.corrupt {
                return Err(BlockError::HashMismatch);
            }
            Ok(ReadPoll::Ready(vec![0x5A; len]))
        }

        fn cancel_read(
            &mut self,
            _session: SessionId,
            request: ReadRequestId,
        ) -> Result<bool, BlockError> {
            self.cancelled.push(request);
            if self.active.is_some_and(|(r, _)| r == request) {
                self.active = None;
                return Ok(true);
            }
            Ok(false)
        }
    }

    #[test]
    fn abi_resource_valid() {
        let guest = compile(
            r#"(module
                (import "wasos_v0" "resource_info" (func $info (param i32 i32) (result i32)))
                (import "wasos_v0" "resource_read_start" (func $start (param i64 i64 i32) (result i64)))
                (import "wasos_v0" "resource_read_poll" (func $poll (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "resource_read_cancel" (func $cancel (param i64) (result i32)))
                (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 256) "pend")
                (data (i32.const 264) "done")
                (data (i32.const 272) "gone")
                (global $req (mut i64) (i64.const 0))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param $step i32)
                    (local $rc i32)
                    (if (i32.eq (local.get $step) (i32.const 0))
                        (then
                            (if (i32.ne (call $info (i32.const 0) (i32.const 0)) (i32.const 1))
                                (then (unreachable)))
                            (global.set $req (call $start (i64.load (i32.const 0)) (i64.const 0) (i32.const 8)))
                            (if (i64.le_s (global.get $req) (i64.const 0))
                                (then (unreachable)))))
                    (local.set $rc (call $poll (global.get $req) (i32.const 64) (i32.const 8)))
                    (if (i32.eq (local.get $rc) (i32.const 0))
                        (then (drop (call $log (i32.const 256) (i32.const 4)))))
                    (if (i32.eq (local.get $rc) (i32.const 8))
                        (then
                            (if (i32.ne (i32.load8_u (i32.const 64)) (i32.const 0x5A))
                                (then (unreachable)))
                            (drop (call $log (i32.const 264) (i32.const 4)))))
                    (if (i32.eq (local.get $rc) (i32.const -8))
                        (then (drop (call $log (i32.const 272) (i32.const 4))))))
            )"#,
        );

        let mut mgr = AbiManager::new();
        let sid = SessionId(1);
        let mut bridge = FakeResourceBridge::new(64, 2, false);
        let id = mgr
            .spawn_with_bridges(sid, &guest, 16, 16, None, Some(&mut bridge))
            .unwrap();

        assert_eq!(
            mgr.step_frame_with_bridges(sid, id, 0, 1, Vec::new(), None, Some(&mut bridge))
                .unwrap()
                .logs,
            vec!["pend"]
        );
        assert_eq!(
            mgr.step_frame_with_bridges(sid, id, 1, 2, Vec::new(), None, Some(&mut bridge))
                .unwrap()
                .logs,
            vec!["pend"]
        );
        assert_eq!(
            mgr.step_frame_with_bridges(sid, id, 2, 3, Vec::new(), None, Some(&mut bridge))
                .unwrap()
                .logs,
            vec!["done"]
        );
        // Entrega única: un cuarto poll devuelve NotFound (-8).
        assert_eq!(
            mgr.step_frame_with_bridges(sid, id, 3, 4, Vec::new(), None, Some(&mut bridge))
                .unwrap()
                .logs,
            vec!["gone"]
        );
        mgr.destroy_with_bridges(sid, id, None, Some(&mut bridge))
            .unwrap();
        assert!(bridge.cancelled.is_empty());
    }

    #[test]
    fn abi_resource_attack() {
        let bad_sigs = [
            r#"(module (import "wasos_v0" "resource_info" (func (param i64 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
            r#"(module (import "wasos_v0" "resource_read_start" (func (param i32 i32 i32) (result i64)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
            r#"(module (import "wasos_v0" "resource_read_poll" (func (param i64 i32 i64) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
            r#"(module (import "wasos_v0" "resource_read_cancel" (func (param i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        ];
        for src in bad_sigs {
            assert_eq!(
                ValidatedAbiModule::parse(&compile(src)).unwrap_err(),
                AbiError::ForbiddenImport
            );
        }

        // Ausencia de bridge -> -6, OOB -> -2, out_cap insuficiente -> -3 sin consumir, corrupción -> -3 sin escribir.
        let guest = compile(
            r#"(module
                (import "wasos_v0" "resource_info" (func $info (param i32 i32) (result i32)))
                (import "wasos_v0" "resource_read_start" (func $start (param i64 i64 i32) (result i64)))
                (import "wasos_v0" "resource_read_poll" (func $poll (param i64 i32 i32) (result i32)))
                (import "wasos_v0" "resource_read_cancel" (func $cancel (param i64) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 64) "\A5\A5\A5\A5\A5\A5\A5\A5")
                (global $req (mut i64) (i64.const 0))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param $mode i32)
                    (if (i32.eq (local.get $mode) (i32.const 0))
                        (then
                            (if (i32.ne (call $info (i32.const 0) (i32.const 0)) (i32.const -6))
                                (then (unreachable)))
                            (if (i64.ne (call $start (i64.const 1) (i64.const 0) (i32.const 4)) (i64.const -6))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i64.const 1) (i32.const 64) (i32.const 4)) (i32.const -6))
                                (then (unreachable)))
                            (if (i32.ne (call $cancel (i64.const 1)) (i32.const -6))
                                (then (unreachable)))))
                    (if (i32.eq (local.get $mode) (i32.const 1))
                        (then
                            (if (i32.ne (call $info (i32.const 0) (i32.const 65530)) (i32.const -2))
                                (then (unreachable)))
                            (if (i32.ne (call $info (i32.const 0) (i32.const 0)) (i32.const 1))
                                (then (unreachable)))
                            (global.set $req (call $start (i64.load (i32.const 0)) (i64.const 0) (i32.const 8)))
                            (if (i32.ne (call $poll (global.get $req) (i32.const 65532) (i32.const 8)) (i32.const -2))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (global.get $req) (i32.const 64) (i32.const 4)) (i32.const -3))
                                (then (unreachable)))
                            ;; Sigue viva tras -2/-3; al sondear con 8 bytes recibe -3 por corrupción sin tocar 0xA5.
                            (if (i32.ne (call $poll (global.get $req) (i32.const 64) (i32.const 8)) (i32.const -3))
                                (then (unreachable)))
                            (if (i32.ne (i32.load8_u (i32.const 64)) (i32.const 0xA5))
                                (then (unreachable)))))
                    (if (i32.eq (local.get $mode) (i32.const 2))
                        (then
                            (drop (call $info (i32.const 0) (i32.const 0)))
                            (global.set $req (call $start (i64.load (i32.const 0)) (i64.const 0) (i32.const 8))))))
            )"#,
        );
        let mut mgr = AbiManager::new();
        let sid = SessionId(2);
        let id = mgr.spawn(sid, &guest, 16, 16).unwrap();
        mgr.step_frame(sid, id, 0, 1, Vec::new()).unwrap();

        let mut corrupt_bridge = FakeResourceBridge::new(64, 0, true);
        mgr.step_frame_with_bridges(sid, id, 1, 2, Vec::new(), None, Some(&mut corrupt_bridge))
            .unwrap();

        // destroy_with_bridges cancela lectura pendiente.
        let mut pending_bridge = FakeResourceBridge::new(64, 5, false);
        mgr.step_frame_with_bridges(sid, id, 2, 3, Vec::new(), None, Some(&mut pending_bridge))
            .unwrap();
        assert!(pending_bridge.cancelled.is_empty());
        mgr.destroy_with_bridges(sid, id, None, Some(&mut pending_bridge))
            .unwrap();
        assert_eq!(pending_bridge.cancelled, vec![ReadRequestId(1)]);

        // Trap en wasos_init cancela lectura recién iniciada.
        let init_trap = compile(
            r#"(module
                (import "wasos_v0" "resource_info" (func $info (param i32 i32) (result i32)))
                (import "wasos_v0" "resource_read_start" (func $start (param i64 i64 i32) (result i64)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32)
                    (drop (call $info (i32.const 0) (i32.const 0)))
                    (drop (call $start (i64.load (i32.const 0)) (i64.const 0) (i32.const 8)))
                    (unreachable))
                (func (export "wasos_frame") (param i32)))"#,
        );
        let mut trap_bridge = FakeResourceBridge::new(64, 5, false);
        assert_eq!(
            mgr.spawn_with_bridges(sid, &init_trap, 16, 16, None, Some(&mut trap_bridge)),
            Err(AbiError::ExecutionFailed)
        );
        assert_eq!(trap_bridge.cancelled, vec![ReadRequestId(1)]);
    }
}
