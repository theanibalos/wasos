//! Recursos rastreados por instancia ABI en proceso y limpieza determinista en orden inverso.
//! La autoridad de propiedad permanece en el host; el hijo nunca decide qué liberar.

pub(crate) struct ProcessInstanceResources {
    pub(crate) owner: wasos_protocol::SessionId,
    pub(crate) gpu_handles: Vec<wasos_protocol::GpuHandle>,
    pub(crate) video_planes: std::collections::BTreeMap<u64, [wasos_protocol::GpuHandle; 3]>,
    pub(crate) reads: Vec<wasos_protocol::ReadRequestId>,
    pub(crate) audio_streams: Vec<wasos_protocol::AudioStreamId>,
    pub(crate) fetches: Vec<wasos_protocol::FetchRequestId>,
    pub(crate) ws_channels: Vec<wasos_protocol::WsChannelId>,
    pub(crate) local_listeners: Vec<wasos_protocol::LocalListenerId>,
    pub(crate) local_conns: Vec<wasos_protocol::LocalConnId>,
    pub(crate) file_handles: Vec<wasos_protocol::FileHandle>,
    pub(crate) dir_handles: Vec<wasos_protocol::DirHandle>,
    pub(crate) had_pending_pick: bool,
    pub(crate) had_pending_dir_pick: bool,
    pub(crate) media_handles: Vec<u64>,
}

impl ProcessInstanceResources {
    pub(crate) fn new(owner: wasos_protocol::SessionId) -> Self {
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
    pub(crate) fn cleanup(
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
