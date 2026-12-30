mod fs_dispatch;
mod gpu_dispatch;
mod media_dispatch;
mod net_dispatch;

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
    video_planes: std::collections::BTreeMap<u64, [wasos_protocol::GpuHandle; 3]>,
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
            video_planes: Default::default(),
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
            ReadPoll, ReadRequestId, ResourceId, StorageError,
        };
        use wasos_worker::abi_ipc::{
            AbiBridgeOutcome, MAX_ABI_BULK_PAYLOAD_BYTES, OP_BRIDGE_ACTIVATION_PROBE,
            OP_BRIDGE_AUDIO_CLOCK, OP_BRIDGE_AUDIO_CLOSE, OP_BRIDGE_AUDIO_OPEN,
            OP_BRIDGE_AUDIO_WRITE, OP_BRIDGE_CLIPBOARD_READ, OP_BRIDGE_CLIPBOARD_WRITE,
            OP_BRIDGE_RESOURCE_INFO, OP_BRIDGE_RESOURCE_READ_CANCEL, OP_BRIDGE_RESOURCE_READ_POLL,
            OP_BRIDGE_RESOURCE_READ_START, OP_BRIDGE_STORAGE_DELETE, OP_BRIDGE_STORAGE_GET,
            OP_BRIDGE_STORAGE_SET, encode_audio_error, encode_block_error, encode_input_error,
            encode_storage_error,
        };

        #[cfg(debug_assertions)]
        {
            use wasos_worker::abi_ipc::{
                OP_BRIDGE_GPU_COPY_BUFFER, OP_BRIDGE_GPU_COPY_TEXTURE, OP_BRIDGE_GPU_CREATE_BUFFER,
                OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE, OP_BRIDGE_GPU_READ_TEXTURE_START,
                OP_BRIDGE_GPU_WRITE_TEXTURE_REGION,
            };
            if ((OP_BRIDGE_GPU_CREATE_BUFFER..=OP_BRIDGE_GPU_CREATE_COMPUTE_PIPELINE).contains(&op)
                || matches!(
                    op,
                    OP_BRIDGE_GPU_WRITE_TEXTURE_REGION
                        | OP_BRIDGE_GPU_COPY_BUFFER
                        | OP_BRIDGE_GPU_COPY_TEXTURE
                        | OP_BRIDGE_GPU_READ_TEXTURE_START
                ))
                && let Some((calls, bytes)) = GPU_BRIDGE_STATS.get()
            {
                GPU_BRIDGE_STATS.set(Some((
                    calls.saturating_add(1),
                    bytes.saturating_add(payload.len()),
                )));
            }
        }

        if let Some(out) = self.dispatch_net(owner, op, payload) {
            return out;
        }
        if let Some(out) = self.dispatch_fs(owner, op, payload) {
            return out;
        }
        if let Some(out) = self.dispatch_gpu(owner, op, payload) {
            return out;
        }
        if let Some(out) = self.dispatch_media(owner, op, payload) {
            return out;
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
