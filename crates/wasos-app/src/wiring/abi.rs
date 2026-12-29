use crate::Host;
use wasos_protocol::DuplicateProvider;

// Observación local de la frontera del worker. No viaja por la ABI.
#[cfg(debug_assertions)]
thread_local! {
    static GPU_BRIDGE_STATS: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

#[cfg(debug_assertions)]
impl Host {
    /// Llamadas GPU y bytes de petición desde la última lectura del hilo de ensayo.
    pub fn sample_gpu_bridge(enable: bool) -> Option<(usize, usize)> {
        GPU_BRIDGE_STATS.replace(enable.then_some((0, 0)))
    }
}

impl Host {
    pub fn install_abi(&self) -> Result<(), DuplicateProvider> {
        self.install_abi_backend(
            Box::new(AbiAdapter {
                inner: wasos_worker::AbiManager::default(),
            }),
            wasos_worker::AbiManager::default(),
        )
    }

    pub fn install_abi_with_limits(
        &self,
        limits: wasos_protocol::AbiLimits,
    ) -> Result<(), wasos_protocol::AbiError> {
        let mgr = wasos_worker::AbiManager::with_limits(limits)?;
        let provider = wasos_worker::AbiManager::with_limits(limits)?;
        self.install_abi_backend(Box::new(AbiAdapter { inner: mgr }), provider)
            .map_err(|_| wasos_protocol::AbiError::Unavailable)
    }

    pub fn install_abi_process(&self) -> Result<(), DuplicateProvider> {
        let bin = abi_child_binary();
        let mgr = wasos_worker::ProcessAbiManager::new(bin.clone(), ["--abi-child"]);
        let provider = wasos_worker::ProcessAbiManager::new(bin, ["--abi-child"]);
        self.install_abi_backend(
            Box::new(ProcessAbiAdapter {
                inner: mgr,
                owned: std::collections::BTreeMap::new(),
            }),
            provider,
        )
    }

    pub fn install_abi_process_third_party(&self) -> Result<(), &'static str> {
        let exe = std::env::current_exe().map_err(|_| "ejecutable actual inaccesible")?;
        let bin = resolve_abi_child_binary_for_third_party(&exe)?;
        wasos_worker::check_abi_child_protocol_version(&bin)
            .map_err(|_| "wasos-abi-child incompatible")?;
        let mgr = wasos_worker::ProcessAbiManager::new(bin.clone(), ["--abi-child"]);
        let provider = wasos_worker::ProcessAbiManager::new(bin, ["--abi-child"]);
        self.install_abi_backend(
            Box::new(ProcessAbiAdapter {
                inner: mgr,
                owned: std::collections::BTreeMap::new(),
            }),
            provider,
        )
        .map_err(|_| "proveedor duplicado")
    }

    pub fn install_abi_process_with_limits(
        &self,
        limits: wasos_protocol::AbiLimits,
    ) -> Result<(), wasos_protocol::AbiError> {
        let bin = abi_child_binary();
        let mgr =
            wasos_worker::ProcessAbiManager::with_limits(bin.clone(), ["--abi-child"], limits)?;
        let provider = wasos_worker::ProcessAbiManager::with_limits(bin, ["--abi-child"], limits)?;
        self.install_abi_backend(
            Box::new(ProcessAbiAdapter {
                inner: mgr,
                owned: std::collections::BTreeMap::new(),
            }),
            provider,
        )
        .map_err(|_| wasos_protocol::AbiError::Unavailable)
    }
}

fn resolve_abi_child_binary_for_third_party(
    exe: &std::path::Path,
) -> Result<std::path::PathBuf, &'static str> {
    let child_name = format!("wasos-abi-child{}", std::env::consts::EXE_SUFFIX);
    if let Some(parent) = exe.parent() {
        let sibling = parent.join(&child_name);
        if sibling.is_file() {
            return Ok(sibling);
        }
        if parent.file_name().is_some_and(|name| name == "deps")
            && let Some(profile_dir) = parent.parent()
        {
            let profile_child = profile_dir.join(&child_name);
            if profile_child.is_file() {
                return Ok(profile_child);
            }
        }
    }
    Err("falta wasos-abi-child")
}

pub(super) fn check_abi_child_binary(
    path: &std::path::Path,
) -> Result<u16, wasos_protocol::AbiError> {
    wasos_worker::check_abi_child_protocol_version(path)
}

fn resolve_abi_child_binary_from(exe: &std::path::Path) -> std::path::PathBuf {
    let child_name = format!("wasos-abi-child{}", std::env::consts::EXE_SUFFIX);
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

pub(super) fn abi_child_binary() -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("ejecutable actual");
    resolve_abi_child_binary_from(&exe)
}

pub(super) fn run_abi_child_stdio() -> std::process::ExitCode {
    wasos_worker::run_abi_child_stdio()
}

pub(super) fn run_abi_child_shm_stdio() -> std::process::ExitCode {
    wasos_worker::run_abi_child_shm_stdio()
}

pub(super) fn run_abi_child_from_args(args: &[std::ffi::OsString]) -> std::process::ExitCode {
    wasos_worker::run_abi_child_from_args(args)
}

fn format_net_url(url: &wasos_protocol::NetUrl) -> String {
    let scheme = if url.is_plain_loopback() {
        "http"
    } else {
        "https"
    };
    let default_port = if url.is_plain_loopback() { 80 } else { 443 };
    let host = if url.host().contains(':') {
        format!("[{}]", url.host())
    } else {
        url.host().to_owned()
    };
    if url.port() == default_port {
        format!("{scheme}://{host}{}", url.path_and_query())
    } else {
        format!("{scheme}://{host}:{}{}", url.port(), url.path_and_query())
    }
}

fn format_ws_url(url: &wasos_protocol::WsUrl) -> String {
    let scheme = if url.is_plain_loopback() { "ws" } else { "wss" };
    let default_port = if url.is_plain_loopback() { 80 } else { 443 };
    let host = if url.host().contains(':') {
        format!("[{}]", url.host())
    } else {
        url.host().to_owned()
    };
    if url.port() == default_port {
        format!("{scheme}://{host}{}", url.path_and_query())
    } else {
        format!("{scheme}://{host}:{}{}", url.port(), url.path_and_query())
    }
}

struct ProcessInstanceResources {
    owner: wasos_protocol::SessionId,
    gpu_handles: Vec<wasos_protocol::GpuHandle>,
    reads: Vec<wasos_protocol::ReadRequestId>,
    audio_streams: Vec<wasos_protocol::AudioStreamId>,
    fetches: Vec<wasos_protocol::FetchRequestId>,
    ws_channels: Vec<wasos_protocol::WsChannelId>,
    local_listeners: Vec<wasos_protocol::LocalListenerId>,
    local_conns: Vec<wasos_protocol::LocalConnId>,
    file_handles: Vec<wasos_protocol::FileHandle>,
    dir_handles: Vec<wasos_protocol::DirHandle>,
    had_pending_pick: bool,
    had_pending_dir_pick: bool,
    media_handles: Vec<u64>,
}

impl ProcessInstanceResources {
    fn new(owner: wasos_protocol::SessionId) -> Self {
        Self {
            owner,
            gpu_handles: Vec::new(),
            reads: Vec::new(),
            audio_streams: Vec::new(),
            fetches: Vec::new(),
            ws_channels: Vec::new(),
            local_listeners: Vec::new(),
            local_conns: Vec::new(),
            file_handles: Vec::new(),
            dir_handles: Vec::new(),
            had_pending_pick: false,
            had_pending_dir_pick: false,
            media_handles: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cleanup(
        self,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        local_server: Option<&mut dyn wasos_protocol::LocalServerBridge>,
    ) {
        if let Some(bridge) = local_server {
            for c in self.local_conns.into_iter().rev() {
                let _ = bridge.close_conn(self.owner, c);
            }
            for l in self.local_listeners.into_iter().rev() {
                let _ = bridge.close_listener(self.owner, l);
            }
        }
        if let Some(bridge) = media {
            for h in self.media_handles.into_iter().rev() {
                let _ = bridge.close(self.owner, h);
            }
        }
        if let Some(bridge) = gpu {
            for h in self.gpu_handles.into_iter().rev() {
                let _ = bridge.destroy_handle(self.owner, h);
            }
        }
        if let Some(bridge) = resources {
            for req in self.reads.into_iter().rev() {
                let _ = bridge.cancel_read(self.owner, req);
            }
        }
        if let Some(bridge) = audio {
            for s in self.audio_streams.into_iter().rev() {
                let _ = bridge.close_stream(self.owner, s);
            }
        }
        if let Some(bridge) = fetch {
            for f in self.fetches.into_iter().rev() {
                let _ = bridge.cancel_fetch(self.owner, f);
            }
        }
        if let Some(bridge) = ws {
            for c in self.ws_channels.into_iter().rev() {
                let _ = bridge.close_ws(self.owner, c);
            }
        }
        if let Some(bridge) = fs {
            if self.had_pending_pick {
                let _ = bridge.cancel_pick_file(self.owner);
            }
            if self.had_pending_dir_pick {
                let _ = bridge.cancel_pick_dir(self.owner);
            }
            for d in self.dir_handles.into_iter().rev() {
                let _ = bridge.revoke_dir(self.owner, d);
            }
            for h in self.file_handles.into_iter().rev() {
                let _ = bridge.revoke_file(self.owner, h);
            }
        }
    }
}

struct ProcessBridgeDispatcher<'a, 'gpu, 'res, 'aud, 'fet, 'ws, 'fs, 'clp, 'med, 'stg, 'loc> {
    activation: Option<&'a std::cell::RefCell<crate::host::TurnActivation>>,
    gpu: Option<&'a mut (dyn wasos_protocol::GpuBridge + 'gpu)>,
    resources: Option<&'a mut (dyn wasos_protocol::ResourceBridge + 'res)>,
    audio: Option<&'a mut (dyn wasos_protocol::AudioBridge + 'aud)>,
    fetch: Option<&'a mut (dyn wasos_protocol::FetchBridge + 'fet)>,
    ws: Option<&'a mut (dyn wasos_protocol::WsBridge + 'ws)>,
    fs: Option<&'a mut (dyn wasos_protocol::FsBridge + 'fs)>,
    clipboard: Option<&'a mut (dyn wasos_protocol::ClipboardBridge + 'clp)>,
    media: Option<&'a mut (dyn wasos_protocol::MediaAbiBridge + 'med)>,
    storage: Option<&'a mut (dyn wasos_protocol::StorageAbiBridge + 'stg)>,
    local_server: Option<&'a mut (dyn wasos_protocol::LocalServerBridge + 'loc)>,
    tracked: &'a mut ProcessInstanceResources,
}

impl wasos_worker::abi_ipc::AbiRpcDispatcher
    for ProcessBridgeDispatcher<'_, '_, '_, '_, '_, '_, '_, '_, '_, '_, '_>
{
    fn gpu_profile(&self, owner: wasos_protocol::SessionId) -> wasos_protocol::GpuProfile {
        let Some(gpu) = self.gpu.as_deref() else {
            return Default::default();
        };
        let mut profile = gpu.profile(owner);
        if self.media.is_some() && profile.features != 0 {
            profile.features |= wasos_protocol::GpuProfile::VIDEO;
        }
        profile
    }

    fn dispatch(
        &mut self,
        owner: wasos_protocol::SessionId,
        op: u16,
        payload: &[u8],
    ) -> wasos_worker::abi_ipc::AbiBridgeOutcome {
        use wasos_protocol::{
            AudioError, AudioFormat, AudioSampleFormat, AudioStreamId, BlockError, ByteRange,
            FetchError, FetchMethod, FetchPoll, FetchRequest, FetchRequestId, FileError,
            FileHandle, FilePickPoll, FileRights, GpuBufferUsage, GpuError, GpuHandle,
            GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout, MediaFrameLeaseId,
            MediaGeneration, NetUrl, ReadPoll, ReadRequestId, ResourceId, StorageError,
            WsChannelId, WsError, WsMessage, WsMessageKind, WsPoll, WsUrl,
        };
        use wasos_worker::abi_ipc::{
            AbiBridgeOutcome, MAX_ABI_BULK_PAYLOAD_BYTES, OP_BRIDGE_ACTIVATION_PROBE,
            OP_BRIDGE_AUDIO_CLOCK, OP_BRIDGE_AUDIO_CLOSE, OP_BRIDGE_AUDIO_OPEN,
            OP_BRIDGE_AUDIO_WRITE, OP_BRIDGE_CLIPBOARD_READ, OP_BRIDGE_CLIPBOARD_WRITE,
            OP_BRIDGE_FETCH_CANCEL, OP_BRIDGE_FETCH_POLL, OP_BRIDGE_FETCH_RESOLVE_URL,
            OP_BRIDGE_FETCH_START, OP_BRIDGE_FS_DIR_LIST, OP_BRIDGE_FS_DIR_OPEN_FILE,
            OP_BRIDGE_FS_DIR_PICK_CANCEL, OP_BRIDGE_FS_DIR_PICK_POLL, OP_BRIDGE_FS_DIR_PICK_START,
            OP_BRIDGE_FS_DIR_REVOKE, OP_BRIDGE_FS_EXPORT, OP_BRIDGE_FS_PICK_CANCEL,
            OP_BRIDGE_FS_PICK_POLL, OP_BRIDGE_FS_PICK_START, OP_BRIDGE_FS_READ_RANGE,
            OP_BRIDGE_FS_REVOKE, OP_BRIDGE_FS_WRITE, OP_BRIDGE_GPU_CREATE_BIND_GROUP,
            OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE, OP_BRIDGE_GPU_CREATE_BUFFER,
            OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE, OP_BRIDGE_GPU_CREATE_PIPELINE,
            OP_BRIDGE_GPU_CREATE_RENDER_TARGET, OP_BRIDGE_GPU_CREATE_SHADER,
            OP_BRIDGE_GPU_CREATE_TEXTURE, OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE,
            OP_BRIDGE_GPU_DESTROY, OP_BRIDGE_GPU_READ_BUFFER, OP_BRIDGE_GPU_SUBMIT,
            OP_BRIDGE_GPU_UPLOAD_FROM_FILE, OP_BRIDGE_GPU_WRITE_BUFFER,
            OP_BRIDGE_GPU_WRITE_TEXTURE, OP_BRIDGE_LOCAL_ACCEPT, OP_BRIDGE_LOCAL_CLOSE_CONN,
            OP_BRIDGE_LOCAL_CLOSE_LISTENER, OP_BRIDGE_LOCAL_LISTEN, OP_BRIDGE_LOCAL_RECV,
            OP_BRIDGE_LOCAL_SEND, OP_BRIDGE_MEDIA_CLOSE, OP_BRIDGE_MEDIA_INFO,
            OP_BRIDGE_MEDIA_OPEN, OP_BRIDGE_MEDIA_OPEN_FILE, OP_BRIDGE_MEDIA_POLL_FRAME,
            OP_BRIDGE_MEDIA_RELEASE_FRAME, OP_BRIDGE_MEDIA_SEEK, OP_BRIDGE_MEDIA_SET_PAUSED,
            OP_BRIDGE_MEDIA_SET_VOLUME, OP_BRIDGE_MEDIA_VIDEO_PLANES, OP_BRIDGE_RESOURCE_INFO,
            OP_BRIDGE_RESOURCE_READ_CANCEL, OP_BRIDGE_RESOURCE_READ_POLL,
            OP_BRIDGE_RESOURCE_READ_START, OP_BRIDGE_STORAGE_DELETE, OP_BRIDGE_STORAGE_GET,
            OP_BRIDGE_STORAGE_SET, OP_BRIDGE_WS_CLOSE, OP_BRIDGE_WS_OPEN, OP_BRIDGE_WS_RECV,
            OP_BRIDGE_WS_RESOLVE_URL, OP_BRIDGE_WS_SEND, encode_audio_error, encode_block_error,
            encode_fetch_error, encode_file_error, encode_gpu_error, encode_input_error,
            encode_local_server_error, encode_media_error, encode_storage_error, encode_ws_error,
        };

        #[cfg(debug_assertions)]
        if (OP_BRIDGE_GPU_CREATE_BUFFER..=OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE).contains(&op)
            && let Some((calls, bytes)) = GPU_BRIDGE_STATS.get()
        {
            GPU_BRIDGE_STATS.set(Some((
                calls.saturating_add(1),
                bytes.saturating_add(payload.len()),
            )));
        }

        match op {
            OP_BRIDGE_ACTIVATION_PROBE => {
                if !payload.is_empty() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                if self
                    .activation
                    .is_some_and(|act| act.borrow_mut().consume(owner))
                {
                    AbiBridgeOutcome::Ok(vec![1])
                } else {
                    AbiBridgeOutcome::Denied
                }
            }
            OP_BRIDGE_RESOURCE_INFO => {
                if payload.len() != 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.resources.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let index =
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                match bridge.resource_info(owner, index) {
                    Ok(None) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(Some(info)) => {
                        let encoded = info.encode();
                        let mut out = Vec::with_capacity(1 + encoded.len());
                        out.push(1);
                        out.extend_from_slice(&encoded);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_block_error(err)]),
                }
            }
            OP_BRIDGE_RESOURCE_READ_START => {
                if payload.len() != 24 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.resources.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let res_id = ResourceId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let start = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                let end = u64::from_le_bytes(payload[16..24].try_into().unwrap());
                let Ok(range) = ByteRange::new(start, end) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                match bridge.start_read(owner, res_id, range) {
                    Ok(req) => {
                        self.tracked.reads.push(req);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&req.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_block_error(err)]),
                }
            }
            OP_BRIDGE_RESOURCE_READ_POLL => {
                if payload.len() != 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.resources.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let req = ReadRequestId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let req_cap = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                let max_len = req_cap.min(MAX_ABI_BULK_PAYLOAD_BYTES.saturating_sub(2));
                if max_len == 0 {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_block_error(BlockError::SizeMismatch),
                    ]);
                }
                match bridge.poll_read(owner, req, max_len) {
                    Ok(ReadPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(ReadPoll::Ready(bytes)) => {
                        self.tracked.reads.retain(|&r| r != req);
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if !matches!(err, BlockError::SizeMismatch | BlockError::WrongOwner) {
                            self.tracked.reads.retain(|&r| r != req);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_block_error(err)])
                    }
                }
            }
            OP_BRIDGE_RESOURCE_READ_CANCEL => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.resources.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let req = ReadRequestId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                match bridge.cancel_read(owner, req) {
                    Ok(cancelled) => {
                        self.tracked.reads.retain(|&r| r != req);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(cancelled)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_block_error(err)]),
                }
            }
            OP_BRIDGE_AUDIO_OPEN => {
                if payload.len() != 10 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.audio.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let sample_rate =
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let channels = payload[4];
                let Some(sample_format) = AudioSampleFormat::from_u32(payload[5] as u32) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_audio_error(AudioError::InvalidFormat),
                    ]);
                };
                let ring =
                    u32::from_le_bytes([payload[6], payload[7], payload[8], payload[9]]) as usize;
                let Ok(format) = AudioFormat::new(sample_rate, channels, sample_format) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_audio_error(AudioError::InvalidFormat),
                    ]);
                };
                match bridge.open_stream(owner, format, ring) {
                    Ok(stream) => {
                        self.tracked.audio_streams.push(stream);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&stream.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_audio_error(err)]),
                }
            }
            OP_BRIDGE_AUDIO_WRITE => {
                if payload.len() < 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.audio.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let stream = AudioStreamId(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                match bridge.write_pcm(owner, stream, &payload[4..]) {
                    Ok(frames) => {
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&(frames as u32).to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_audio_error(err)]),
                }
            }
            OP_BRIDGE_AUDIO_CLOCK => {
                if payload.len() != 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.audio.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let stream = AudioStreamId(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                match bridge.clock_ms(owner, stream) {
                    Ok(ms) => {
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&ms.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_audio_error(err)]),
                }
            }
            OP_BRIDGE_AUDIO_CLOSE => {
                if payload.len() != 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.audio.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let stream = AudioStreamId(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                match bridge.close_stream(owner, stream) {
                    Ok(()) => {
                        self.tracked.audio_streams.retain(|&s| s != stream);
                        AbiBridgeOutcome::Ok(vec![1])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_audio_error(err)]),
                }
            }
            OP_BRIDGE_FETCH_RESOLVE_URL => {
                let Ok(raw) = std::str::from_utf8(payload) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidUrl),
                    ]);
                };
                let Some(bridge) = self.fetch.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                match bridge.resolve_url(owner, raw) {
                    Ok(url) => {
                        let formatted = format_net_url(&url);
                        let mut out = Vec::with_capacity(1 + formatted.len());
                        out.push(1);
                        out.extend_from_slice(formatted.as_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)]),
                }
            }
            OP_BRIDGE_FETCH_START => {
                if payload.len() < 5 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fetch.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Some(method) = FetchMethod::from_u32(payload[0] as u32) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidMethod),
                    ]);
                };
                let url_len =
                    u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
                let Some(url_end) = 5usize.checked_add(url_len) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                if url_end > payload.len() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Ok(url_str) = std::str::from_utf8(&payload[5..url_end]) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidUrl),
                    ]);
                };
                let Ok(url) = NetUrl::parse_https_or_loopback_http(url_str) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidUrl),
                    ]);
                };
                let req = FetchRequest::new(url, method, Vec::new(), payload[url_end..].to_vec());
                match bridge.start_fetch(owner, req) {
                    Ok(req_id) => {
                        self.tracked.fetches.push(req_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&req_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)]),
                }
            }
            OP_BRIDGE_FETCH_POLL => {
                if payload.len() != 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fetch.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let req_id = FetchRequestId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let req_cap = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                let max_len = req_cap.min(MAX_ABI_BULK_PAYLOAD_BYTES.saturating_sub(1024));
                match bridge.poll_fetch(owner, req_id, max_len) {
                    Ok(FetchPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(FetchPoll::Ready {
                        status,
                        content_type,
                        body,
                    }) => {
                        self.tracked.fetches.retain(|&r| r != req_id);
                        let ct_bytes = content_type.as_deref().map_or(&[][..], str::as_bytes);
                        let Ok(ct_len) = u16::try_from(ct_bytes.len()) else {
                            return AbiBridgeOutcome::Ok(vec![
                                2,
                                encode_fetch_error(FetchError::InvalidResponseMeta),
                            ]);
                        };
                        let mut out = Vec::with_capacity(5 + ct_bytes.len() + body.len());
                        out.push(1);
                        out.extend_from_slice(&status.to_le_bytes());
                        out.extend_from_slice(&ct_len.to_le_bytes());
                        out.extend_from_slice(ct_bytes);
                        out.extend_from_slice(&body);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Ok(FetchPoll::Failed(err)) => {
                        self.tracked.fetches.retain(|&r| r != req_id);
                        AbiBridgeOutcome::Ok(vec![3, encode_fetch_error(err)])
                    }
                    Err(err) => {
                        if err != FetchError::WrongOwner {
                            self.tracked.fetches.retain(|&r| r != req_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)])
                    }
                }
            }
            OP_BRIDGE_FETCH_CANCEL => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fetch.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let req_id = FetchRequestId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                match bridge.cancel_fetch(owner, req_id) {
                    Ok(cancelled) => {
                        self.tracked.fetches.retain(|&r| r != req_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(cancelled)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)]),
                }
            }
            OP_BRIDGE_WS_RESOLVE_URL => {
                let Ok(raw) = std::str::from_utf8(payload) else {
                    return AbiBridgeOutcome::Ok(vec![2, encode_ws_error(WsError::InvalidUrl)]);
                };
                let Some(bridge) = self.ws.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                match bridge.resolve_url(owner, raw) {
                    Ok(url) => {
                        let formatted = format_ws_url(&url);
                        let mut out = Vec::with_capacity(1 + formatted.len());
                        out.push(1);
                        out.extend_from_slice(formatted.as_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)]),
                }
            }
            OP_BRIDGE_WS_OPEN => {
                let Ok(raw) = std::str::from_utf8(payload) else {
                    return AbiBridgeOutcome::Ok(vec![2, encode_ws_error(WsError::InvalidUrl)]);
                };
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Ok(url) = WsUrl::parse(raw) else {
                    return AbiBridgeOutcome::Ok(vec![2, encode_ws_error(WsError::InvalidUrl)]);
                };
                match bridge.open_ws(owner, url) {
                    Ok(ch_id) => {
                        self.tracked.ws_channels.push(ch_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&ch_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)]),
                }
            }
            OP_BRIDGE_WS_SEND => {
                if payload.len() < 9 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let ch_id = WsChannelId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let Ok(kind) = WsMessageKind::from_u8(payload[8]) else {
                    return AbiBridgeOutcome::Ok(vec![2, encode_ws_error(WsError::InvalidMessage)]);
                };
                let msg = WsMessage {
                    kind,
                    payload: payload[9..].to_vec(),
                };
                match bridge.send_ws(owner, ch_id, msg) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => {
                        if matches!(
                            err,
                            WsError::Closed | WsError::StaleGeneration | WsError::Cancelled
                        ) {
                            self.tracked.ws_channels.retain(|&c| c != ch_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)])
                    }
                }
            }
            OP_BRIDGE_WS_RECV => {
                if payload.len() != 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let ch_id = WsChannelId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let req_cap = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                let max_len = req_cap.min(MAX_ABI_BULK_PAYLOAD_BYTES.saturating_sub(4));
                match bridge.recv_ws(owner, ch_id, max_len) {
                    Ok(WsPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(WsPoll::Closed) => {
                        self.tracked.ws_channels.retain(|&c| c != ch_id);
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(WsPoll::Message(msg)) => {
                        let mut out = Vec::with_capacity(2 + msg.payload.len());
                        out.push(1);
                        out.push(msg.kind.as_u8());
                        out.extend_from_slice(&msg.payload);
                        AbiBridgeOutcome::Ok(out)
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
                            self.tracked.ws_channels.retain(|&c| c != ch_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)])
                    }
                }
            }
            OP_BRIDGE_WS_CLOSE => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let ch_id = WsChannelId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                match bridge.close_ws(owner, ch_id) {
                    Ok(closed) => {
                        self.tracked.ws_channels.retain(|&c| c != ch_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(closed)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)]),
                }
            }
            OP_BRIDGE_FS_PICK_START => {
                if payload.len() != 1 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Some(rights) = FileRights::from_u32(payload[0] as u32) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                match bridge.start_pick_file(owner, rights) {
                    Ok(FilePickPoll::Pending) => {
                        self.tracked.had_pending_pick = true;
                        AbiBridgeOutcome::Ok(vec![0])
                    }
                    Ok(FilePickPoll::Cancelled) => AbiBridgeOutcome::Ok(vec![3]),
                    Ok(FilePickPoll::Ready(handle)) => {
                        self.tracked.file_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_PICK_POLL => {
                if !payload.is_empty() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                match bridge.poll_pick_file(owner) {
                    Ok(FilePickPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(FilePickPoll::Cancelled) => {
                        self.tracked.had_pending_pick = false;
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(FilePickPoll::Ready(handle)) => {
                        self.tracked.had_pending_pick = false;
                        self.tracked.file_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        self.tracked.had_pending_pick = false;
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_PICK_CANCEL => {
                if !payload.is_empty() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                self.tracked.had_pending_pick = false;
                match bridge.cancel_pick_file(owner) {
                    Ok(cancelled) => AbiBridgeOutcome::Ok(vec![1, u8::from(cancelled)]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_READ_RANGE => {
                if payload.len() != 28 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let offset = u64::from_le_bytes(payload[16..24].try_into().unwrap());
                let req_cap = u32::from_le_bytes(payload[24..28].try_into().unwrap()) as usize;
                let max_len = req_cap.min(MAX_ABI_BULK_PAYLOAD_BYTES.saturating_sub(2));
                match bridge.read_file_range(owner, handle, offset, max_len) {
                    Ok(bytes) => {
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.file_handles.retain(|&h| h != handle);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_WRITE => {
                if payload.len() < 16 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                match bridge.write_file(owner, handle, &payload[16..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.file_handles.retain(|&h| h != handle);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_EXPORT => {
                if payload.len() < 16 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                match bridge.export_file(owner, handle, &payload[16..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.file_handles.retain(|&h| h != handle);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_REVOKE => {
                if payload.len() != 16 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                self.tracked.file_handles.retain(|&h| h != handle);
                match bridge.revoke_file(owner, handle) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_DIR_PICK_START => {
                if payload.len() != 1 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Some(rights) = FileRights::from_u32(payload[0] as u32) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                match bridge.start_pick_dir(owner, rights) {
                    Ok(wasos_protocol::DirPickPoll::Pending) => {
                        self.tracked.had_pending_dir_pick = true;
                        AbiBridgeOutcome::Ok(vec![0])
                    }
                    Ok(wasos_protocol::DirPickPoll::Cancelled) => AbiBridgeOutcome::Ok(vec![3]),
                    Ok(wasos_protocol::DirPickPoll::Ready(handle)) => {
                        self.tracked.dir_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_DIR_PICK_POLL => {
                if !payload.is_empty() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                match bridge.poll_pick_dir(owner) {
                    Ok(wasos_protocol::DirPickPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(wasos_protocol::DirPickPoll::Cancelled) => {
                        self.tracked.had_pending_dir_pick = false;
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(wasos_protocol::DirPickPoll::Ready(handle)) => {
                        self.tracked.had_pending_dir_pick = false;
                        self.tracked.dir_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        self.tracked.had_pending_dir_pick = false;
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_DIR_PICK_CANCEL => {
                if !payload.is_empty() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                self.tracked.had_pending_dir_pick = false;
                match bridge.cancel_pick_dir(owner) {
                    Ok(cancelled) => AbiBridgeOutcome::Ok(vec![1, u8::from(cancelled)]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_DIR_LIST => {
                if payload.len() < 16 || payload.len() > 16 + wasos_protocol::MAX_DIR_REL_PATH_BYTES
                {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let dir = wasos_protocol::DirHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let Ok(subpath) = std::str::from_utf8(&payload[16..]) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                match bridge.list_dir(owner, dir, subpath) {
                    Ok(entries) => match wasos_protocol::encode_dir_entries(
                        &entries,
                        wasos_protocol::MAX_DIR_LIST_BYTES,
                    ) {
                        Ok(encoded) => {
                            let mut out = Vec::with_capacity(1 + encoded.len());
                            out.push(1);
                            out.extend_from_slice(&encoded);
                            AbiBridgeOutcome::Ok(out)
                        }
                        Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                    },
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.dir_handles.retain(|&d| d != dir);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_DIR_OPEN_FILE => {
                if payload.len() < 17 || payload.len() > 17 + wasos_protocol::MAX_DIR_REL_PATH_BYTES
                {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let dir = wasos_protocol::DirHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let Some(rights) = FileRights::from_u32(payload[16] as u32) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                let Ok(rel_path) = std::str::from_utf8(&payload[17..]) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                match bridge.open_dir_file(owner, dir, rel_path, rights) {
                    Ok(handle) => {
                        self.tracked.file_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.dir_handles.retain(|&d| d != dir);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_DIR_REVOKE => {
                if payload.len() != 16 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let dir = wasos_protocol::DirHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                self.tracked.dir_handles.retain(|&d| d != dir);
                match bridge.revoke_dir(owner, dir) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_CLIPBOARD_READ => {
                if !payload.is_empty() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.clipboard.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                match bridge.read_text(owner) {
                    Ok(text) => {
                        let mut out = Vec::with_capacity(1 + text.len());
                        out.push(1);
                        out.extend_from_slice(text.as_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_input_error(err)]),
                }
            }
            OP_BRIDGE_CLIPBOARD_WRITE => {
                let Some(bridge) = self.clipboard.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Ok(text) = std::str::from_utf8(payload) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_input_error(wasos_protocol::InputError::InvalidEvent),
                    ]);
                };
                match bridge.write_text(owner, text) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_input_error(err)]),
                }
            }
            OP_BRIDGE_STORAGE_GET => {
                let Some(bridge) = self.storage.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Ok(key) = std::str::from_utf8(payload) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_storage_error(StorageError::InvalidKey),
                    ]);
                };
                match bridge.get(owner, key) {
                    Ok(None) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(Some(val)) => {
                        let mut out = Vec::with_capacity(1 + val.len());
                        out.push(1);
                        out.extend_from_slice(&val);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_storage_error(err)]),
                }
            }
            OP_BRIDGE_STORAGE_SET => {
                if payload.len() < 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.storage.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let klen =
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                let Some(kend) = 4usize.checked_add(klen) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                if kend > payload.len() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Ok(key) = std::str::from_utf8(&payload[4..kend]) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_storage_error(StorageError::InvalidKey),
                    ]);
                };
                match bridge.set(owner, key, &payload[kend..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_storage_error(err)]),
                }
            }
            OP_BRIDGE_STORAGE_DELETE => {
                let Some(bridge) = self.storage.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Ok(key) = std::str::from_utf8(payload) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_storage_error(StorageError::InvalidKey),
                    ]);
                };
                match bridge.delete(owner, key) {
                    Ok(removed) => AbiBridgeOutcome::Ok(vec![1, u8::from(removed)]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_storage_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_LISTEN => {
                if payload.len() < 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let port = u16::from_le_bytes([payload[0], payload[1]]);
                let hlen = u16::from_le_bytes([payload[2], payload[3]]) as usize;
                let Some(hend) = 4usize.checked_add(hlen) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                if hend != payload.len() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Ok(host) = std::str::from_utf8(&payload[4..hend]) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_local_server_error(
                            wasos_protocol::LocalServerError::ForbiddenBindHost,
                        ),
                    ]);
                };
                match bridge.listen(owner, host, port) {
                    Ok(listener_id) => {
                        self.tracked.local_listeners.push(listener_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&listener_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_ACCEPT => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let listener_id = wasos_protocol::LocalListenerId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                match bridge.accept(owner, listener_id) {
                    Ok(wasos_protocol::LocalServerAcceptPoll::None) => {
                        AbiBridgeOutcome::Ok(vec![0])
                    }
                    Ok(wasos_protocol::LocalServerAcceptPoll::Accepted(conn_id)) => {
                        self.tracked.local_conns.push(conn_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&conn_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_RECV => {
                if payload.len() != 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let conn_id = wasos_protocol::LocalConnId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                let max_len =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
                match bridge.recv(owner, conn_id, max_len) {
                    Ok(wasos_protocol::LocalServerRecvPoll::Empty) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(wasos_protocol::LocalServerRecvPoll::Closed) => {
                        self.tracked.local_conns.retain(|&c| c != conn_id);
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(wasos_protocol::LocalServerRecvPoll::Data(bytes)) => {
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            wasos_protocol::LocalServerError::Closed
                                | wasos_protocol::LocalServerError::StaleGeneration
                                | wasos_protocol::LocalServerError::AirgapBlocked
                                | wasos_protocol::LocalServerError::NotFound
                        ) {
                            self.tracked.local_conns.retain(|&c| c != conn_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)])
                    }
                }
            }
            OP_BRIDGE_LOCAL_SEND => {
                if payload.len() < 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let conn_id = wasos_protocol::LocalConnId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                let data_len =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
                let Some(dend) = 12usize.checked_add(data_len) else {
                    return AbiBridgeOutcome::InvalidInput;
                };
                if dend != payload.len() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                match bridge.send(owner, conn_id, &payload[12..dend]) {
                    Ok(sent) => {
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&(sent as u32).to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            wasos_protocol::LocalServerError::Closed
                                | wasos_protocol::LocalServerError::StaleGeneration
                                | wasos_protocol::LocalServerError::AirgapBlocked
                                | wasos_protocol::LocalServerError::NotFound
                        ) {
                            self.tracked.local_conns.retain(|&c| c != conn_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)])
                    }
                }
            }
            OP_BRIDGE_LOCAL_CLOSE_CONN => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let conn_id = wasos_protocol::LocalConnId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                match bridge.close_conn(owner, conn_id) {
                    Ok(closed) => {
                        self.tracked.local_conns.retain(|&c| c != conn_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(closed)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_CLOSE_LISTENER => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let listener_id = wasos_protocol::LocalListenerId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                match bridge.close_listener(owner, listener_id) {
                    Ok(closed) => {
                        self.tracked.local_listeners.retain(|&l| l != listener_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(closed)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_BUFFER => {
                if payload.len() != 5 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Some(usage) = GpuBufferUsage::from_u32(payload[0] as u32) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                let size =
                    u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
                match bridge.create_buffer(owner, usage, size) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_WRITE_BUFFER => {
                if payload.len() < 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let offset =
                    u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]) as usize;
                match bridge.write_buffer(owner, h, offset, &payload[8..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_READ_BUFFER => {
                if payload.len() != 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let offset =
                    u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]) as usize;
                let len =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
                if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::QuotaExceeded),
                    ]);
                }
                match bridge.read_buffer(owner, h, offset, len) {
                    Ok(bytes) => {
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_UPLOAD_FROM_FILE => {
                if payload.len() != 36 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let file_handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let file_offset = u64::from_le_bytes(payload[16..24].try_into().unwrap());
                let gpu_handle = GpuHandle(u32::from_le_bytes(payload[24..28].try_into().unwrap()));
                let gpu_offset = u32::from_le_bytes(payload[28..32].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(payload[32..36].try_into().unwrap()) as usize;
                if gpu_handle.0 == 0
                    || len == 0
                    || !gpu_offset.is_multiple_of(4)
                    || !len.is_multiple_of(4)
                {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                }
                if len > wasos_protocol::GPU_MAX_FILE_UPLOAD_BYTES {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::QuotaExceeded),
                    ]);
                }
                let Ok(len_u64) = u64::try_from(len) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                if file_offset
                    .checked_add(len_u64)
                    .and_then(|s| i64::try_from(s).ok())
                    .is_none()
                {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                }
                let Some(gpu_end) = gpu_offset.checked_add(len) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                let Some(fs_bridge) = self.fs.as_deref() else {
                    return AbiBridgeOutcome::Ok(vec![
                        3,
                        encode_file_error(FileError::Unavailable),
                    ]);
                };
                let Some(gpu_bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                if let Err(err) = fs_bridge.read_file_range(owner, file_handle, file_offset, 0) {
                    if err == FileError::Revoked {
                        self.tracked.file_handles.retain(|&h| h != file_handle);
                    }
                    return AbiBridgeOutcome::Ok(vec![3, encode_file_error(err)]);
                }
                if let Err(err) = gpu_bridge.write_buffer(owner, gpu_handle, gpu_end, &[]) {
                    return AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]);
                }
                let mut done = 0usize;
                while done < len {
                    let chunk_len = (len - done).min(wasos_protocol::GPU_FILE_UPLOAD_CHUNK_BYTES);
                    let chunk_off = file_offset + done as u64;
                    let bytes =
                        match fs_bridge.read_file_range(owner, file_handle, chunk_off, chunk_len) {
                            Ok(b) => b,
                            Err(err) => {
                                if err == FileError::Revoked {
                                    self.tracked.file_handles.retain(|&h| h != file_handle);
                                }
                                return AbiBridgeOutcome::Ok(vec![3, encode_file_error(err)]);
                            }
                        };
                    if bytes.len() != chunk_len {
                        return AbiBridgeOutcome::Ok(vec![4]);
                    }
                    if let Err(err) =
                        gpu_bridge.write_buffer(owner, gpu_handle, gpu_offset + done, &bytes)
                    {
                        return AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]);
                    }
                    done += chunk_len;
                }
                AbiBridgeOutcome::Ok(vec![1])
            }
            OP_BRIDGE_GPU_CREATE_TEXTURE => {
                if payload.len() != 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let width = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let height = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let Some(format) = GpuTextureFormat::from_u32(u32::from_le_bytes([
                    payload[8],
                    payload[9],
                    payload[10],
                    payload[11],
                ])) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                match bridge.create_texture(
                    owner,
                    GpuTextureDesc {
                        width,
                        height,
                        format,
                    },
                ) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_WRITE_TEXTURE => {
                if payload.len() < 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let stride = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                match bridge.write_texture(owner, h, stride, &payload[8..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_TEXTURE_PIPELINE => {
                if payload.len() < 10 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let Some(vertex_layout) = GpuVertexLayout::from_u32(u32::from_le_bytes([
                    payload[4], payload[5], payload[6], payload[7],
                ])) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                let flags = payload[8];
                let count = payload[9] as usize;
                if count != 1 && count != 3 || payload.len() != 10 + count * 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let mut planes = Vec::with_capacity(count);
                for i in 0..count {
                    let base = 10 + i * 4;
                    planes.push(GpuHandle(u32::from_le_bytes([
                        payload[base],
                        payload[base + 1],
                        payload[base + 2],
                        payload[base + 3],
                    ])));
                }
                let desc = GpuPipelineDesc {
                    shader,
                    vertex_layout,
                    depth_test: flags & 1 != 0,
                    cull_back: flags & 2 != 0,
                    alpha_blend: flags & 4 != 0,
                    line_list: flags & 8 != 0,
                };
                match bridge.create_texture_pipeline(owner, desc, &planes) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_RENDER_TARGET => {
                if payload.len() != 12 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let width = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let height = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let Some(format) = GpuTextureFormat::from_u32(u32::from_le_bytes([
                    payload[8],
                    payload[9],
                    payload[10],
                    payload[11],
                ])) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                match bridge.create_render_target(
                    owner,
                    GpuTextureDesc {
                        width,
                        height,
                        format,
                    },
                ) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_BIND_GROUP => {
                if payload.is_empty() {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let count = payload[0] as usize;
                if count == 0
                    || count > wasos_protocol::GPU_MAX_BIND_GROUP_ENTRIES
                    || payload.len() != 1 + count * 12
                {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let mut entries = Vec::with_capacity(count);
                for i in 0..count {
                    let b = 1 + i * 12;
                    let binding = u32::from_le_bytes([
                        payload[b],
                        payload[b + 1],
                        payload[b + 2],
                        payload[b + 3],
                    ]);
                    let Some(kind) =
                        wasos_protocol::GpuBindEntryKind::from_u32(u32::from_le_bytes([
                            payload[b + 4],
                            payload[b + 5],
                            payload[b + 6],
                            payload[b + 7],
                        ]))
                    else {
                        return AbiBridgeOutcome::Ok(vec![
                            2,
                            encode_gpu_error(GpuError::InvalidArgument),
                        ]);
                    };
                    let handle = GpuHandle(u32::from_le_bytes([
                        payload[b + 8],
                        payload[b + 9],
                        payload[b + 10],
                        payload[b + 11],
                    ]));
                    entries.push(wasos_protocol::GpuBindGroupEntry {
                        binding,
                        kind,
                        handle,
                    });
                }
                match bridge.create_bind_group(owner, &entries) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_BIND_GROUP_PIPELINE => {
                if payload.len() < 10 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let Some(vertex_layout) = GpuVertexLayout::from_u32(u32::from_le_bytes([
                    payload[4], payload[5], payload[6], payload[7],
                ])) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                let flags = payload[8];
                let count = payload[9] as usize;
                if count > wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE
                    || payload.len() != 10 + count * 4
                {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let mut bgs = Vec::with_capacity(count);
                for i in 0..count {
                    let base = 10 + i * 4;
                    bgs.push(GpuHandle(u32::from_le_bytes([
                        payload[base],
                        payload[base + 1],
                        payload[base + 2],
                        payload[base + 3],
                    ])));
                }
                let desc = GpuPipelineDesc {
                    shader,
                    vertex_layout,
                    depth_test: flags & 1 != 0,
                    cull_back: flags & 2 != 0,
                    alpha_blend: flags & 4 != 0,
                    line_list: flags & 8 != 0,
                };
                match bridge.create_bind_group_pipeline(owner, desc, &bgs) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE => {
                if payload.len() < 6 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let entry_len = payload[4] as usize;
                if entry_len > wasos_protocol::GPU_MAX_COMPUTE_ENTRY_BYTES
                    || payload.len() < 5 + entry_len + 1
                {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Ok(entry_point) = std::str::from_utf8(&payload[5..5 + entry_len]) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                let bg_count_off = 5 + entry_len;
                let count = payload[bg_count_off] as usize;
                if count > wasos_protocol::GPU_MAX_BIND_GROUPS_PER_PIPELINE
                    || payload.len() != bg_count_off + 1 + count * 4
                {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let mut bgs = Vec::with_capacity(count);
                for i in 0..count {
                    let base = bg_count_off + 1 + i * 4;
                    bgs.push(GpuHandle(u32::from_le_bytes([
                        payload[base],
                        payload[base + 1],
                        payload[base + 2],
                        payload[base + 3],
                    ])));
                }
                match bridge.create_compute_pipeline(owner, shader, entry_point, &bgs) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_SHADER => {
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let Ok(wgsl) = std::str::from_utf8(payload) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::ShaderInvalid),
                    ]);
                };
                match bridge.create_shader(owner, wgsl) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_CREATE_PIPELINE => {
                if payload.len() != 9 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let shader = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                let Some(vertex_layout) = GpuVertexLayout::from_u32(u32::from_le_bytes([
                    payload[4], payload[5], payload[6], payload[7],
                ])) else {
                    return AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_gpu_error(GpuError::InvalidArgument),
                    ]);
                };
                let flags = payload[8];
                let desc = GpuPipelineDesc {
                    shader,
                    vertex_layout,
                    depth_test: flags & 1 != 0,
                    cull_back: flags & 2 != 0,
                    alpha_blend: flags & 4 != 0,
                    line_list: flags & 8 != 0,
                };
                match bridge.create_pipeline(owner, desc) {
                    Ok(h) => {
                        self.tracked.gpu_handles.push(h);
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&h.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_SUBMIT => {
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                match bridge.submit_commands(owner, payload) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_GPU_DESTROY => {
                if payload.len() != 4 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.gpu.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = GpuHandle(u32::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3],
                ]));
                match bridge.destroy_handle(owner, h) {
                    Ok(()) => {
                        self.tracked.gpu_handles.retain(|&g| g != h);
                        AbiBridgeOutcome::Ok(vec![1])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_gpu_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_OPEN => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let src = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.open(owner, src) {
                    Ok(h) => {
                        self.tracked.media_handles.push(h);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&h.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_OPEN_FILE => {
                if payload.len() != 16 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let file = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                match bridge.open_file(owner, file) {
                    Ok(h) => {
                        self.tracked.media_handles.push(h);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&h.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_INFO => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.info(owner, h) {
                    Ok(info) => {
                        let enc = info.encode();
                        let mut out = Vec::with_capacity(1 + enc.len());
                        out.push(1);
                        out.extend_from_slice(&enc);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_VIDEO_PLANES => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.video_planes(owner, h) {
                    Ok(None) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(Some(planes)) => {
                        let enc = planes.encode();
                        let mut out = Vec::with_capacity(1 + enc.len());
                        out.push(1);
                        out.extend_from_slice(&enc);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_SET_PAUSED => {
                if payload.len() != 9 || (payload[8] != 0 && payload[8] != 1) {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.set_paused(owner, h, payload[8] == 1) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_SET_VOLUME => {
                if payload.len() != 9 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.set_volume(owner, h, payload[8]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_SEEK => {
                if payload.len() != 16 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                let pos_ms = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                match bridge.seek(owner, h, pos_ms) {
                    Ok(gen_id) => {
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&gen_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_POLL_FRAME => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.poll_frame(owner, h) {
                    Ok(meta) => {
                        let enc = meta.encode();
                        let mut out = Vec::with_capacity(1 + enc.len());
                        out.push(1);
                        out.extend_from_slice(&enc);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_RELEASE_FRAME => {
                if payload.len() != 24 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                let lease =
                    MediaFrameLeaseId(u64::from_le_bytes(payload[8..16].try_into().unwrap()));
                let gen_id =
                    MediaGeneration(u64::from_le_bytes(payload[16..24].try_into().unwrap()));
                match bridge.release_frame(owner, h, lease, gen_id) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_CLOSE => {
                if payload.len() != 8 {
                    return AbiBridgeOutcome::InvalidInput;
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return AbiBridgeOutcome::Unavailable;
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                self.tracked.media_handles.retain(|&m| m != h);
                match bridge.close(owner, h) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            _ => AbiBridgeOutcome::Unavailable,
        }
    }
}

struct ProcessAbiAdapter {
    inner: wasos_worker::ProcessAbiManager,
    owned: std::collections::BTreeMap<u64, ProcessInstanceResources>,
}

impl crate::AbiBackend for ProcessAbiAdapter {
    fn aot_engine_fingerprint(
        &self,
        limits_override: Option<wasos_protocol::AbiLimits>,
    ) -> Result<[u8; 32], wasos_protocol::AbiError> {
        let effective = limits_override.unwrap_or_else(|| self.inner.limits());
        wasos_worker::aot_engine_fingerprint(&effective)
    }

    fn spawn_with_limits_and_aot(
        &mut self,
        owner: wasos_protocol::SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<wasos_protocol::AbiLimits>,
        precompiled: Option<&[u8]>,
        capture_aot: bool,
        mut gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        mut resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        mut audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        mut fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        mut ws: Option<&mut dyn wasos_protocol::WsBridge>,
        mut fs: Option<&mut dyn wasos_protocol::FsBridge>,
        mut clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        mut media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        mut storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
    ) -> Result<(wasos_protocol::AbiInstanceId, Option<Vec<u8>>, bool), wasos_protocol::AbiError>
    {
        let mut tracked = ProcessInstanceResources::new(owner);
        let res = {
            let mut dispatcher = ProcessBridgeDispatcher {
                activation: None,
                gpu: gpu.as_deref_mut(),
                resources: resources.as_deref_mut(),
                audio: audio.as_deref_mut(),
                fetch: fetch.as_deref_mut(),
                ws: ws.as_deref_mut(),
                fs: fs.as_deref_mut(),
                clipboard: clipboard.as_deref_mut(),
                media: media.as_deref_mut(),
                storage: storage.as_deref_mut(),
                local_server: None,
                tracked: &mut tracked,
            };
            self.inner.spawn_with_limits_aot_and_dispatcher(
                owner,
                bytes,
                width,
                height,
                limits_override,
                precompiled,
                capture_aot,
                Some(&mut dispatcher),
            )
        };
        match res {
            Ok((id, artifact, aot_used)) => {
                self.owned.insert(id.0, tracked);
                Ok((id, artifact, aot_used))
            }
            Err(err) => {
                tracked.cleanup(gpu, resources, audio, fetch, ws, fs, media, None);
                Err(err)
            }
        }
    }

    fn step_frame(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<wasos_protocol::AbiEvent>,
        mut gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        mut resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        mut audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        mut fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        mut ws: Option<&mut dyn wasos_protocol::WsBridge>,
        mut fs: Option<&mut dyn wasos_protocol::FsBridge>,
        mut clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        mut media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        mut storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
        mut local_server: Option<&mut dyn wasos_protocol::LocalServerBridge>,
        activation: &std::cell::RefCell<crate::host::TurnActivation>,
    ) -> Result<wasos_protocol::AbiFrameReport, wasos_protocol::AbiError> {
        let owns_entry = self
            .owned
            .get(&id.0)
            .is_some_and(|entry| entry.owner == caller);
        let mut tracked = if owns_entry {
            self.owned
                .remove(&id.0)
                .unwrap_or_else(|| ProcessInstanceResources::new(caller))
        } else {
            ProcessInstanceResources::new(caller)
        };
        let res = {
            let mut dispatcher = ProcessBridgeDispatcher {
                activation: Some(activation),
                gpu: gpu.as_deref_mut(),
                resources: resources.as_deref_mut(),
                audio: audio.as_deref_mut(),
                fetch: fetch.as_deref_mut(),
                ws: ws.as_deref_mut(),
                fs: fs.as_deref_mut(),
                clipboard: clipboard.as_deref_mut(),
                media: media.as_deref_mut(),
                storage: storage.as_deref_mut(),
                local_server: local_server.as_deref_mut(),
                tracked: &mut tracked,
            };
            self.inner.step_frame_with_dispatcher(
                caller,
                id,
                dt_ms,
                now_ms,
                events,
                Some(&mut dispatcher),
            )
        };
        if self.inner.child_pid(caller, id).is_some() {
            if owns_entry {
                self.owned.insert(id.0, tracked);
            }
        } else if owns_entry {
            tracked.cleanup(gpu, resources, audio, fetch, ws, fs, media, local_server);
        }
        res
    }

    fn destroy(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        local_server: Option<&mut dyn wasos_protocol::LocalServerBridge>,
    ) -> Result<(), wasos_protocol::AbiError> {
        let res = self.inner.destroy(caller, id);
        let owns_entry = self
            .owned
            .get(&id.0)
            .is_some_and(|entry| entry.owner == caller);
        if (res.is_ok() || res == Err(wasos_protocol::AbiError::InstanceNotFound))
            && owns_entry
            && let Some(tracked) = self.owned.remove(&id.0)
        {
            tracked.cleanup(gpu, resources, audio, fetch, ws, fs, media, local_server);
        }
        res
    }

    fn limits(&self) -> wasos_protocol::AbiLimits {
        self.inner.limits()
    }

    fn set_gamepad_states(&mut self, states: [wasos_protocol::GamepadSnapshot; 4]) {
        self.inner.set_gamepad_states(states);
    }

    fn active_instances(&self) -> usize {
        self.inner.active_instances()
    }

    fn session_instances(&self, owner: wasos_protocol::SessionId) -> usize {
        self.inner.session_instances(owner)
    }

    fn child_pid(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
    ) -> Option<u32> {
        self.inner.child_pid(caller, id)
    }

    fn reclaim_shared_slots(
        &self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
    ) -> bool {
        self.inner.reclaim_instance_shared_slots(caller, id)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.owned.retain(|_, entry| entry.owner != session);
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.owned.clear();
        self.inner.clear_all();
    }
}

struct AbiAdapter {
    inner: wasos_worker::AbiManager,
}

impl crate::AbiBackend for AbiAdapter {
    fn aot_engine_fingerprint(
        &self,
        limits_override: Option<wasos_protocol::AbiLimits>,
    ) -> Result<[u8; 32], wasos_protocol::AbiError> {
        let effective = limits_override.unwrap_or_else(|| self.inner.limits());
        wasos_worker::aot_engine_fingerprint(&effective)
    }

    fn spawn_with_limits_and_aot(
        &mut self,
        owner: wasos_protocol::SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<wasos_protocol::AbiLimits>,
        precompiled: Option<&[u8]>,
        capture_aot: bool,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
    ) -> Result<(wasos_protocol::AbiInstanceId, Option<Vec<u8>>, bool), wasos_protocol::AbiError>
    {
        self.inner.spawn_with_limits_aot_and_storage_bridge(
            owner,
            bytes,
            width,
            height,
            limits_override,
            precompiled,
            capture_aot,
            gpu,
            resources,
            audio,
            fetch,
            ws,
            fs,
            clipboard,
            media,
            storage,
        )
    }

    fn step_frame(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<wasos_protocol::AbiEvent>,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        clipboard: Option<&mut dyn wasos_protocol::ClipboardBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        storage: Option<&mut dyn wasos_protocol::StorageAbiBridge>,
        local_server: Option<&mut dyn wasos_protocol::LocalServerBridge>,
        _activation: &std::cell::RefCell<crate::host::TurnActivation>,
    ) -> Result<wasos_protocol::AbiFrameReport, wasos_protocol::AbiError> {
        self.inner.step_frame_with_local_server_bridge(
            caller,
            id,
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
        )
    }

    fn destroy(
        &mut self,
        caller: wasos_protocol::SessionId,
        id: wasos_protocol::AbiInstanceId,
        gpu: Option<&mut dyn wasos_protocol::GpuBridge>,
        resources: Option<&mut dyn wasos_protocol::ResourceBridge>,
        audio: Option<&mut dyn wasos_protocol::AudioBridge>,
        fetch: Option<&mut dyn wasos_protocol::FetchBridge>,
        ws: Option<&mut dyn wasos_protocol::WsBridge>,
        fs: Option<&mut dyn wasos_protocol::FsBridge>,
        media: Option<&mut dyn wasos_protocol::MediaAbiBridge>,
        local_server: Option<&mut dyn wasos_protocol::LocalServerBridge>,
    ) -> Result<(), wasos_protocol::AbiError> {
        self.inner.destroy_with_local_server_bridge(
            caller,
            id,
            gpu,
            resources,
            audio,
            fetch,
            ws,
            fs,
            media,
            local_server,
        )
    }

    fn limits(&self) -> wasos_protocol::AbiLimits {
        self.inner.limits()
    }

    fn set_gamepad_states(&mut self, states: [wasos_protocol::GamepadSnapshot; 4]) {
        self.inner.set_gamepad_states(states);
    }

    fn active_instances(&self) -> usize {
        self.inner.active_instances()
    }

    fn session_instances(&self, owner: wasos_protocol::SessionId) -> usize {
        self.inner.session_instances(owner)
    }

    fn close_session(&mut self, session: wasos_protocol::SessionId) {
        self.inner.close_session(session);
    }

    fn clear_all(&mut self) {
        self.inner.clear_all();
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_abi_child_binary_from;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn prefers_sibling_abi_child_and_falls_back_to_wasos_app() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "wasos-abi-child-resolve-{}-{stamp}",
            std::process::id()
        ));
        let deps = root.join("deps");
        fs::create_dir_all(&deps).unwrap();

        let suffix = std::env::consts::EXE_SUFFIX;
        let test_exe = deps.join(format!("abi_process-123{suffix}"));
        let app_bin = root.join(format!("wasos-app{suffix}"));
        let child_bin = root.join(format!("wasos-abi-child{suffix}"));

        fs::write(&test_exe, b"").unwrap();
        assert_eq!(resolve_abi_child_binary_from(&test_exe), test_exe);

        fs::write(&app_bin, b"").unwrap();
        assert_eq!(resolve_abi_child_binary_from(&test_exe), app_bin);

        fs::write(&child_bin, b"").unwrap();
        assert_eq!(resolve_abi_child_binary_from(&test_exe), child_bin);

        let desktop_bin = root.join(format!("wasos-desktop{suffix}"));
        fs::write(&desktop_bin, b"").unwrap();
        assert_eq!(resolve_abi_child_binary_from(&desktop_bin), child_bin);

        let _ = fs::remove_dir_all(&root);
    }
}
