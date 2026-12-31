//! Tabla unificada de handles `wasos_v1` (`Handle(i64)`) por sesión.

use super::AbiHostState;
use std::collections::BTreeMap;
use wasos_abi::AbiStatus;
use wasos_protocol::{
    AudioBridge, AudioStreamId, DirHandle, FileHandle, FileRights, FsBridge, GpuBridge, GpuHandle,
    LocalConnId, LocalListenerId, LocalServerBridge, MediaAbiBridge, SessionId, WsBridge,
    WsChannelId,
};

/// Primer identificador opaco para handles no-GPU (`>= 2^32`).
/// Los handles GPU viven en `1..=u32::MAX` para que los command streams `0x82`
/// no necesiten reescritura de IDs en la ruta caliente de 60 FPS.
const NON_GPU_ID_BASE: i64 = 1i64 << 32;

/// Recurso del host propiedad de una sesión `wasos_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostHandle {
    File {
        handle: FileHandle,
        rights: FileRights,
    },
    Dir {
        handle: DirHandle,
        rights: FileRights,
    },
    Gpu {
        handle: GpuHandle,
        dep_planes: [GpuHandle; 3],
        readonly: bool,
    },
    Audio(AudioStreamId),
    Media(u64),
    Ws(WsChannelId),
    LocalListener(LocalListenerId),
    LocalConn(LocalConnId),
}

/// Tabla única que impide falsificar tipos o cruzar handles entre dominios.
#[derive(Debug)]
pub(crate) struct HandleTable {
    next_non_gpu_id: i64,
    entries: BTreeMap<i64, HostHandle>,
}

impl Default for HandleTable {
    fn default() -> Self {
        Self::new()
    }
}

impl HandleTable {
    pub(crate) const fn new() -> Self {
        Self {
            next_non_gpu_id: NON_GPU_ID_BASE,
            entries: BTreeMap::new(),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn contains(&self, id: i64) -> bool {
        self.entries.contains_key(&id)
    }

    fn alloc_non_gpu(&mut self, entry: HostHandle) -> Result<i64, AbiStatus> {
        let id = self.next_non_gpu_id;
        let next = id.checked_add(1).ok_or(AbiStatus::QuotaExceeded)?;
        self.next_non_gpu_id = next;
        self.entries.insert(id, entry);
        Ok(id)
    }

    pub(crate) fn insert_file(
        &mut self,
        handle: FileHandle,
        rights: FileRights,
    ) -> Result<i64, AbiStatus> {
        self.alloc_non_gpu(HostHandle::File { handle, rights })
    }

    pub(crate) fn insert_dir(
        &mut self,
        handle: DirHandle,
        rights: FileRights,
    ) -> Result<i64, AbiStatus> {
        self.alloc_non_gpu(HostHandle::Dir { handle, rights })
    }

    pub(crate) fn insert_gpu(
        &mut self,
        handle: GpuHandle,
        dep_planes: [GpuHandle; 3],
        readonly: bool,
    ) -> Result<i64, AbiStatus> {
        let id = i64::from(handle.0);
        if id <= 0 {
            return Err(AbiStatus::InvalidArg);
        }
        if let Some(existing) = self.entries.get(&id) {
            if matches!(
                existing,
                HostHandle::Gpu {
                    handle: h,
                    readonly: ro,
                    ..
                } if *h == handle && *ro == readonly
            ) {
                return Ok(id);
            }
            return Err(AbiStatus::Busy);
        }
        self.entries.insert(
            id,
            HostHandle::Gpu {
                handle,
                dep_planes,
                readonly,
            },
        );
        Ok(id)
    }

    pub(crate) fn insert_audio(&mut self, stream: AudioStreamId) -> Result<i64, AbiStatus> {
        self.alloc_non_gpu(HostHandle::Audio(stream))
    }

    pub(crate) fn insert_media(&mut self, handle: u64) -> Result<i64, AbiStatus> {
        if handle == 0 {
            return Err(AbiStatus::InvalidArg);
        }
        self.alloc_non_gpu(HostHandle::Media(handle))
    }

    pub(crate) fn insert_ws(&mut self, channel: WsChannelId) -> Result<i64, AbiStatus> {
        self.alloc_non_gpu(HostHandle::Ws(channel))
    }

    pub(crate) fn insert_local_listener(
        &mut self,
        listener: LocalListenerId,
    ) -> Result<i64, AbiStatus> {
        self.alloc_non_gpu(HostHandle::LocalListener(listener))
    }

    pub(crate) fn insert_local_conn(&mut self, conn: LocalConnId) -> Result<i64, AbiStatus> {
        self.alloc_non_gpu(HostHandle::LocalConn(conn))
    }

    pub(crate) fn get_file(&self, id: i64) -> Option<(FileHandle, FileRights)> {
        match self.entries.get(&id)? {
            HostHandle::File { handle, rights } => Some((*handle, *rights)),
            _ => None,
        }
    }

    pub(crate) fn get_dir(&self, id: i64) -> Option<(DirHandle, FileRights)> {
        match self.entries.get(&id)? {
            HostHandle::Dir { handle, rights } => Some((*handle, *rights)),
            _ => None,
        }
    }

    pub(crate) fn get_gpu(&self, id: i64) -> Option<(GpuHandle, bool)> {
        match self.entries.get(&id)? {
            HostHandle::Gpu {
                handle, readonly, ..
            } => Some((*handle, *readonly)),
            _ => None,
        }
    }

    pub(crate) fn get_audio(&self, id: i64) -> Option<AudioStreamId> {
        match self.entries.get(&id)? {
            HostHandle::Audio(stream) => Some(*stream),
            _ => None,
        }
    }

    pub(crate) fn get_media(&self, id: i64) -> Option<u64> {
        match self.entries.get(&id)? {
            HostHandle::Media(handle) => Some(*handle),
            _ => None,
        }
    }

    pub(crate) fn get_ws(&self, id: i64) -> Option<WsChannelId> {
        match self.entries.get(&id)? {
            HostHandle::Ws(channel) => Some(*channel),
            _ => None,
        }
    }

    pub(crate) fn get_local_listener(&self, id: i64) -> Option<LocalListenerId> {
        match self.entries.get(&id)? {
            HostHandle::LocalListener(listener) => Some(*listener),
            _ => None,
        }
    }

    pub(crate) fn get_local_conn(&self, id: i64) -> Option<LocalConnId> {
        match self.entries.get(&id)? {
            HostHandle::LocalConn(conn) => Some(*conn),
            _ => None,
        }
    }

    /// Cierra un handle opaco de cualquier dominio validando propiedad y solo-lectura.
    pub(crate) fn close_with_state(st: &mut AbiHostState, id: i64) -> AbiStatus {
        if id <= 0 {
            return AbiStatus::InvalidArg;
        }
        let Some(entry) = st.v1_handles.entries.get(&id).copied() else {
            return AbiStatus::NotFound;
        };
        if matches!(entry, HostHandle::Gpu { readonly: true, .. }) {
            return AbiStatus::PermissionDenied;
        }
        st.v1_handles.entries.remove(&id);
        let session = st.session;
        match entry {
            HostHandle::File { handle, .. } => {
                if let Some(bridge_ptr) = st.fs_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).revoke_file(session, handle) } {
                        Ok(()) => AbiStatus::Ok,
                        Err(e) => super::map_file_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
            HostHandle::Dir { handle, .. } => {
                if let Some(bridge_ptr) = st.fs_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).revoke_dir(session, handle) } {
                        Ok(()) => AbiStatus::Ok,
                        Err(e) => super::map_file_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
            HostHandle::Gpu { handle, .. } => {
                if let Some(bridge_ptr) = st.gpu_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).destroy_handle(session, handle) } {
                        Ok(()) => AbiStatus::Ok,
                        Err(e) => super::map_gpu_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
            HostHandle::Audio(stream) => {
                if let Some(bridge_ptr) = st.audio_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).close_stream(session, stream) } {
                        Ok(()) => AbiStatus::Ok,
                        Err(e) => super::map_audio_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
            HostHandle::Media(handle) => {
                if let Some(bridge_ptr) = st.media_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `media_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).close(session, handle) } {
                        Ok(()) => AbiStatus::Ok,
                        Err(e) => super::map_media_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
            HostHandle::Ws(channel) => {
                if let Some(bridge_ptr) = st.ws_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).close_ws(session, channel) } {
                        Ok(_) => AbiStatus::Ok,
                        Err(e) => super::map_ws_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
            HostHandle::LocalListener(listener) => {
                if let Some(bridge_ptr) = st.local_server_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `local_server_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).close_listener(session, listener) } {
                        Ok(_) => AbiStatus::Ok,
                        Err(e) => super::map_local_server_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
            HostHandle::LocalConn(conn) => {
                if let Some(bridge_ptr) = st.local_server_bridge {
                    // SAFETY: `HostBridgeScope` mantiene válido `local_server_bridge` durante la llamada.
                    match unsafe { (&mut *bridge_ptr).close_conn(session, conn) } {
                        Ok(_) => AbiStatus::Ok,
                        Err(e) => super::map_local_server_err(e),
                    }
                } else {
                    AbiStatus::Unavailable
                }
            }
        }
    }

    /// Revoca y libera todos los recursos registrados en orden inverso (cierre/trap/drop).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn revoke_all(
        &mut self,
        session: SessionId,
        mut gpu: Option<&mut (dyn GpuBridge + '_)>,
        mut audio: Option<&mut (dyn AudioBridge + '_)>,
        mut ws: Option<&mut (dyn WsBridge + '_)>,
        mut fs: Option<&mut (dyn FsBridge + '_)>,
        mut media: Option<&mut (dyn MediaAbiBridge + '_)>,
        mut local_server: Option<&mut (dyn LocalServerBridge + '_)>,
    ) {
        let entries: Vec<HostHandle> = std::mem::take(&mut self.entries)
            .into_values()
            .rev()
            .collect();
        for entry in entries {
            match entry {
                HostHandle::File { handle, .. } => {
                    if let Some(b) = fs.as_deref_mut() {
                        let _ = b.revoke_file(session, handle);
                    }
                }
                HostHandle::Dir { handle, .. } => {
                    if let Some(b) = fs.as_deref_mut() {
                        let _ = b.revoke_dir(session, handle);
                    }
                }
                HostHandle::Gpu {
                    handle,
                    readonly: false,
                    ..
                } => {
                    if let Some(b) = gpu.as_deref_mut() {
                        let _ = b.destroy_handle(session, handle);
                    }
                }
                HostHandle::Gpu { readonly: true, .. } => {}
                HostHandle::Audio(stream) => {
                    if let Some(b) = audio.as_deref_mut() {
                        let _ = b.close_stream(session, stream);
                    }
                }
                HostHandle::Media(handle) => {
                    if let Some(b) = media.as_deref_mut() {
                        let _ = b.close(session, handle);
                    }
                }
                HostHandle::Ws(channel) => {
                    if let Some(b) = ws.as_deref_mut() {
                        let _ = b.close_ws(session, channel);
                    }
                }
                HostHandle::LocalListener(listener) => {
                    if let Some(b) = local_server.as_deref_mut() {
                        let _ = b.close_listener(session, listener);
                    }
                }
                HostHandle::LocalConn(conn) => {
                    if let Some(b) = local_server.as_deref_mut() {
                        let _ = b.close_conn(session, conn);
                    }
                }
            }
        }
    }
}
