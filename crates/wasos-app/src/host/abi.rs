use super::blocks::HostResourceBridge;
use super::fs::HostFsBridge;
use super::input::HostClipboardBridge;
use super::media::HostMediaAbiBridge;
use super::net::{HostFetchBridge, HostLocalServerBridge, HostWsBridge};
use super::storage::HostStorageAbiBridge;
use super::{Host, InstanceNavBinding, TurnActivation};
use std::cell::RefCell;
use wasos_protocol::{
    AbiError, AbiEvent, AbiFrameReport, AbiInstanceId, AudioBridge, BlockError, ClipboardBridge,
    DuplicateProvider, FetchBridge, FsBridge, GpuBridge, LocalServerBridge, MediaAbiBridge,
    NavGeneration, Provider, ResourceBridge, SessionId, StorageAbiBridge, SurfaceError, SurfaceId,
    VerifiedOrigin, WsBridge,
};

struct TurnActivationGuard<'a>(&'a RefCell<TurnActivation>);

impl Drop for TurnActivationGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut act) = self.0.try_borrow_mut() {
            act.clear();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiStats {
    pub active_instances: usize,
}

#[allow(dead_code)]
pub(crate) trait AbiBackend {
    #[allow(clippy::too_many_arguments)]
    fn spawn_with_limits_and_aot(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<wasos_protocol::AbiLimits>,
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
    ) -> Result<(AbiInstanceId, Option<Vec<u8>>, bool), AbiError>;
    #[allow(clippy::too_many_arguments)]
    fn spawn_with_limits(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
        limits_override: Option<wasos_protocol::AbiLimits>,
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
        let (id, _, _) = self.spawn_with_limits_and_aot(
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
    fn aot_engine_fingerprint(
        &self,
        limits_override: Option<wasos_protocol::AbiLimits>,
    ) -> Result<[u8; 32], AbiError>;
    #[allow(clippy::too_many_arguments)]
    fn spawn(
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
        self.spawn_with_limits(
            owner, bytes, width, height, None, gpu, resources, audio, fetch, ws, fs, clipboard,
            media, storage,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn step_frame(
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
        activation: &RefCell<TurnActivation>,
    ) -> Result<AbiFrameReport, AbiError>;
    #[allow(clippy::too_many_arguments)]
    fn destroy(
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
    ) -> Result<(), AbiError>;
    fn limits(&self) -> wasos_protocol::AbiLimits;
    fn set_gamepad_states(&mut self, _states: [wasos_protocol::GamepadSnapshot; 4]) {}
    fn active_instances(&self) -> usize;
    fn session_instances(&self, owner: SessionId) -> usize;
    fn child_pid(&self, _caller: SessionId, _id: AbiInstanceId) -> Option<u32> {
        None
    }
    fn reclaim_shared_slots(&self, _caller: SessionId, _id: AbiInstanceId) -> bool {
        false
    }
    fn close_session(&mut self, session: SessionId);
    fn clear_all(&mut self);
}

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_abi_backend(
        &self,
        backend: Box<dyn AbiBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.abi.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.abi.replace(Some((id, backend)));
        Ok(())
    }

    pub fn abi_limits(&self) -> Result<wasos_protocol::AbiLimits, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(backend.limits())
    }

    pub fn abi_aot_engine_fingerprint(
        &self,
        session: Option<SessionId>,
    ) -> Result<[u8; 32], AbiError> {
        let limits_override = match session {
            Some(s) => {
                if !self.sessions.borrow().contains_key(&s.0) {
                    return Err(AbiError::WrongOwner);
                }
                self.session_abi_limits.borrow().get(&s.0).copied()
            }
            None => None,
        };
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        backend.aot_engine_fingerprint(limits_override)
    }

    pub fn session_abi_limits(
        &self,
        session: SessionId,
    ) -> Result<wasos_protocol::AbiLimits, AbiError> {
        let base = self.abi_limits()?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(AbiError::WrongOwner);
        }
        Ok(self
            .session_abi_limits
            .borrow()
            .get(&session.0)
            .copied()
            .unwrap_or(base))
    }

    /// Concede explícitamente el perfil pesado (`256 MiB`–`1 GiB` RAM, `32 MiB` `.wasm`)
    /// para una sesión viva bajo decisión del host/usuario.
    pub fn grant_session_heavy_profile(
        &self,
        session: SessionId,
        custom_memory_bytes: Option<usize>,
    ) -> Result<wasos_protocol::AbiLimits, AbiError> {
        if self.abi.borrow().is_none() {
            return Err(AbiError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(AbiError::WrongOwner);
        }
        let mut limits = wasos_protocol::AbiLimits::heavy_app_profile();
        if let Some(mem) = custom_memory_bytes {
            limits = limits.with_max_memory_bytes(mem)?;
        }
        limits = limits.validate()?;
        self.session_abi_limits
            .borrow_mut()
            .insert(session.0, limits);
        if self.has_gpu_backend() {
            let _ = self
                .grant_session_gpu_limits(session, wasos_protocol::GpuLimits::heavy_app_profile());
        }
        Ok(limits)
    }

    /// Activa o desactiva explícitamente `wasi-lite` (8 funciones sin autoridad ambiental)
    /// únicamente para la sesión indicada. Por defecto permanece en `false` y se revoca
    /// al cambiar de origen (`revoke_session_abi_profile`).
    pub fn set_session_wasi_lite(
        &self,
        session: SessionId,
        enabled: bool,
    ) -> Result<wasos_protocol::AbiLimits, AbiError> {
        if self.abi.borrow().is_none() {
            return Err(AbiError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(AbiError::WrongOwner);
        }
        let current = self.session_abi_limits(session)?;
        let updated = current.with_wasi_lite(enabled).validate()?;
        self.session_abi_limits
            .borrow_mut()
            .insert(session.0, updated);
        Ok(updated)
    }

    pub fn revoke_session_abi_profile(&self, session: SessionId) {
        self.session_abi_limits.borrow_mut().remove(&session.0);
        self.revoke_session_gpu_limits(session);
    }

    pub fn abi_stats(&self) -> Result<AbiStats, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(AbiStats {
            active_instances: backend.active_instances(),
        })
    }

    pub fn abi_session_instances(&self, session: SessionId) -> Result<usize, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(backend.session_instances(session))
    }

    pub fn abi_child_pid(
        &self,
        caller: SessionId,
        id: AbiInstanceId,
    ) -> Result<Option<u32>, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(backend.child_pid(caller, id))
    }

    pub fn reclaim_abi_app_shared_slots(&self, caller: SessionId, id: AbiInstanceId) -> bool {
        let abi = self.abi.borrow();
        let Some((_, backend)) = abi.as_ref() else {
            return false;
        };
        backend.reclaim_shared_slots(caller, id)
    }

    pub(super) fn bind_instance_nav(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
    ) {
        self.nav_instances.borrow_mut().bindings.insert(
            (session.0, instance.0),
            InstanceNavBinding { origin, generation },
        );
    }

    fn verified_nav_binding_for_instance(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
    ) -> Result<Result<(VerifiedOrigin, NavGeneration), BlockError>, AbiError> {
        if self
            .nav_instances
            .borrow()
            .provisional_sessions
            .contains(&session.0)
        {
            return Err(AbiError::WrongOwner);
        }
        let bound = self
            .nav_instances
            .borrow()
            .bindings
            .get(&(session.0, instance.0))
            .cloned();
        if let Some(binding) = bound {
            self.verify_nav_binding(session, &binding.origin, binding.generation)
                .map_err(|_| AbiError::WrongOwner)?;
            Ok(Ok((binding.origin, binding.generation)))
        } else {
            Ok(self.current_nav_binding(session))
        }
    }

    pub(super) fn spawn_abi_app_provisional(
        &self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
    ) -> Result<AbiInstanceId, AbiError> {
        if self.abi.borrow().is_none() {
            return Err(AbiError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(AbiError::WrongOwner);
        }
        let limits_override = self.session_abi_limits.borrow().get(&owner.0).copied();
        let aot_lookup = self.lookup_aot_artifact(bytes, limits_override);
        let (aot_enabled, aot_fp, precompiled) = match aot_lookup {
            Some((fp, pre)) => (true, Some(fp), pre),
            None => (false, None, None),
        };
        let res = {
            let mut abi = self.abi.borrow_mut();
            let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
            let mut gpu = self.gpu.borrow_mut();
            let gpu_bridge = gpu
                .as_mut()
                .map(|(_, b)| b.begin_gpu_turn(self.media_playback.borrow().gpu_handles(owner)));
            let mut audio = self.audio.borrow_mut();
            let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
            // Durante init provisional se deniegan todos los puentes ligados a origen/sesión
            // (recursos verificados, fetch, ws, fs, portapapeles y almacenamiento) hasta confirmar navegación.
            backend.spawn_with_limits_and_aot(
                owner,
                bytes,
                width,
                height,
                limits_override,
                precompiled.as_deref(),
                aot_enabled,
                gpu_bridge,
                None,
                audio_bridge,
                None,
                None,
                None,
                None,
                None,
                None,
            )
        };
        self.finish_aot_spawn(bytes, aot_fp, precompiled.is_some(), res)
    }

    fn lookup_aot_artifact(
        &self,
        bytes: &[u8],
        limits_override: Option<wasos_protocol::AbiLimits>,
    ) -> Option<([u8; 32], Option<Vec<u8>>)> {
        let aot_enabled = self
            .cache
            .borrow()
            .as_ref()
            .is_some_and(|(_, c)| c.aot_enabled());
        if !aot_enabled {
            return None;
        }
        let fp = self
            .abi
            .borrow()
            .as_ref()
            .and_then(|(_, b)| b.aot_engine_fingerprint(limits_override).ok())?;
        let pre = self
            .cache
            .borrow_mut()
            .as_mut()
            .and_then(|(_, c)| c.aot_get(bytes, fp));
        Some((fp, pre))
    }

    pub fn has_aot_artifact(
        &self,
        bytes: &[u8],
        limits_override: Option<wasos_protocol::AbiLimits>,
    ) -> bool {
        self.lookup_aot_artifact(bytes, limits_override)
            .is_some_and(|(_, pre)| pre.is_some())
    }

    pub fn store_aot_artifact(
        &self,
        bytes: &[u8],
        limits_override: Option<wasos_protocol::AbiLimits>,
        artifact: &[u8],
    ) -> Result<(), wasos_protocol::CacheError> {
        let fp = self
            .abi
            .borrow()
            .as_ref()
            .ok_or(wasos_protocol::CacheError::Unavailable)?
            .1
            .aot_engine_fingerprint(limits_override)
            .map_err(|_| wasos_protocol::CacheError::Unavailable)?;
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache
            .as_mut()
            .ok_or(wasos_protocol::CacheError::Unavailable)?;
        backend.aot_put(bytes, fp, artifact).map(|_| ())
    }

    fn finish_aot_spawn(
        &self,
        bytes: &[u8],
        aot_fp: Option<[u8; 32]>,
        had_precompiled: bool,
        res: Result<(AbiInstanceId, Option<Vec<u8>>, bool), AbiError>,
    ) -> Result<AbiInstanceId, AbiError> {
        let (id, captured_aot, aot_used) = res?;
        if let Some(fp) = aot_fp {
            if let Ok(mut cache) = self.cache.try_borrow_mut()
                && let Some((_, backend)) = cache.as_mut()
            {
                if had_precompiled && !aot_used {
                    backend.aot_invalidate(bytes, fp);
                }
                if let Some(artifact) = captured_aot {
                    let _ = backend.aot_put(bytes, fp, &artifact);
                }
            }
        }
        Ok(id)
    }

    pub fn spawn_abi_app(
        &self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
    ) -> Result<AbiInstanceId, AbiError> {
        if self.abi.borrow().is_none() {
            return Err(AbiError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&owner.0) {
            return Err(AbiError::WrongOwner);
        }
        if self
            .nav_instances
            .borrow()
            .provisional_sessions
            .contains(&owner.0)
        {
            return Err(AbiError::WrongOwner);
        }
        let nav_binding = self.current_nav_binding(owner);
        let has_nav = !matches!(nav_binding, Err(BlockError::Unavailable));
        let default_transport = self.https_fetch_transport();
        let default_ws_transport = self.https_ws_transport();
        let has_net = self.net.borrow().is_some();
        let egress_mode = self.session_egress_mode(owner);
        let has_media = self.media.borrow().is_some();
        self.turn_activation.borrow_mut().clear();
        let limits_override = self.session_abi_limits.borrow().get(&owner.0).copied();
        let aot_lookup = self.lookup_aot_artifact(bytes, limits_override);
        let (aot_enabled, aot_fp, precompiled) = match aot_lookup {
            Some((fp, pre)) => (true, Some(fp), pre),
            None => (false, None, None),
        };
        let res = {
            let mut abi = self.abi.borrow_mut();
            let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
            let mut gpu = self.gpu.borrow_mut();
            let gpu_bridge = gpu
                .as_mut()
                .map(|(_, b)| b.begin_gpu_turn(self.media_playback.borrow().gpu_handles(owner)));
            let mut audio = self.audio.borrow_mut();
            let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
            let mut blocks = self.blocks.borrow_mut();
            let mut res_holder = if has_nav {
                blocks.as_mut().map(|(_, blk)| HostResourceBridge {
                    binding: nav_binding.clone(),
                    blocks: blk.as_mut(),
                })
            } else {
                None
            };
            let res_bridge = res_holder.as_mut().map(|r| r as &mut dyn ResourceBridge);
            let mut fetch_holder = (has_nav && has_net).then(|| HostFetchBridge {
                binding: nav_binding.clone(),
                egress_mode,
                default_transport,
                net: &self.net,
            });
            let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
            let mut ws_holder = (has_nav && has_net).then(|| HostWsBridge {
                binding: nav_binding.clone(),
                egress_mode,
                default_transport: default_ws_transport,
                net: &self.net,
            });
            let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
            let mut fs = self.fs.borrow_mut();
            let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
                binding: nav_binding.clone(),
                instance: None,
                fs: b.as_mut(),
                picker: &self.fs_picker,
                activation: &self.turn_activation,
            });
            let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
            let mut input = self.input.borrow_mut();
            let mut clipboard_holder = input.as_mut().map(|(_, b)| HostClipboardBridge {
                input: b.as_mut(),
                activation: &self.turn_activation,
            });
            let clipboard_bridge = clipboard_holder
                .as_mut()
                .map(|c| c as &mut dyn ClipboardBridge);
            let mut media_pb = self.media_playback.borrow_mut();
            let mut media_holder = has_media.then(|| HostMediaAbiBridge {
                binding: nav_binding,
                playback: &mut media_pb,
            });
            let media_bridge = media_holder.as_mut().map(|m| m as &mut dyn MediaAbiBridge);
            backend.spawn_with_limits_and_aot(
                owner,
                bytes,
                width,
                height,
                limits_override,
                precompiled.as_deref(),
                aot_enabled,
                gpu_bridge,
                res_bridge,
                audio_bridge,
                fetch_bridge,
                ws_bridge,
                fs_bridge,
                clipboard_bridge,
                media_bridge,
                None,
            )
        };
        self.drain_media_abi_dirty();
        self.finish_aot_spawn(bytes, aot_fp, precompiled.is_some(), res)
    }

    pub fn step_abi_app(
        &self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
    ) -> Result<AbiFrameReport, AbiError> {
        let nav_binding = self.verified_nav_binding_for_instance(caller, id)?;
        let has_nav = !matches!(nav_binding, Err(BlockError::Unavailable));
        let default_transport = self.https_fetch_transport();
        let default_ws_transport = self.https_ws_transport();
        let has_net = self.net.borrow().is_some();
        let egress_mode = self.session_egress_mode(caller);
        let has_media = self.media.borrow().is_some();
        if has_media {
            self.sync_session_media_playbacks(caller, dt_ms);
        }
        let focused = self.session_has_activation_focus(caller);
        self.turn_activation
            .borrow_mut()
            .arm(caller, focused, &events);
        let _activation_guard = TurnActivationGuard(&self.turn_activation);
        let mut res = {
            let mut abi = self.abi.borrow_mut();
            let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
            let mut gpu = self.gpu.borrow_mut();
            let gpu_bridge = gpu
                .as_mut()
                .map(|(_, b)| b.begin_gpu_turn(self.media_playback.borrow().gpu_handles(caller)));
            let mut audio = self.audio.borrow_mut();
            let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
            let mut blocks = self.blocks.borrow_mut();
            let mut res_holder = if has_nav {
                blocks.as_mut().map(|(_, blk)| HostResourceBridge {
                    binding: nav_binding.clone(),
                    blocks: blk.as_mut(),
                })
            } else {
                None
            };
            let res_bridge = res_holder.as_mut().map(|r| r as &mut dyn ResourceBridge);
            let mut fetch_holder = (has_nav && has_net).then(|| HostFetchBridge {
                binding: nav_binding.clone(),
                egress_mode,
                default_transport,
                net: &self.net,
            });
            let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
            let mut ws_holder = (has_nav && has_net).then(|| HostWsBridge {
                binding: nav_binding.clone(),
                egress_mode,
                default_transport: default_ws_transport,
                net: &self.net,
            });
            let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
            let mut fs = self.fs.borrow_mut();
            let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
                binding: nav_binding.clone(),
                instance: Some(id),
                fs: b.as_mut(),
                picker: &self.fs_picker,
                activation: &self.turn_activation,
            });
            let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
            let mut input = self.input.borrow_mut();
            let mut clipboard_holder = input.as_mut().map(|(_, b)| HostClipboardBridge {
                input: b.as_mut(),
                activation: &self.turn_activation,
            });
            let clipboard_bridge = clipboard_holder
                .as_mut()
                .map(|c| c as &mut dyn ClipboardBridge);
            let mut media_pb = self.media_playback.borrow_mut();
            let mut media_holder = has_media.then(|| HostMediaAbiBridge {
                binding: nav_binding.clone(),
                playback: &mut media_pb,
            });
            let media_bridge = media_holder.as_mut().map(|m| m as &mut dyn MediaAbiBridge);
            let mut storage = self.storage.borrow_mut();
            let mut ephemeral = self.ephemeral_storage.borrow_mut();
            let mut storage_holder = if has_nav {
                storage.as_mut().map(|(_, b)| HostStorageAbiBridge {
                    binding: nav_binding.clone(),
                    storage: b.as_mut(),
                    ephemeral: &mut ephemeral,
                })
            } else {
                None
            };
            let storage_bridge = storage_holder
                .as_mut()
                .map(|s| s as &mut dyn StorageAbiBridge);
            let mut local_server_holder = (has_nav && has_net).then(|| HostLocalServerBridge {
                binding: nav_binding.clone(),
                egress_mode,
                net: &self.net,
                pending_requests: &self.pending_local_port_requests,
            });
            let local_server_bridge = local_server_holder
                .as_mut()
                .map(|l| l as &mut dyn LocalServerBridge);
            backend.step_frame(
                caller,
                id,
                dt_ms,
                now_ms,
                events,
                gpu_bridge,
                res_bridge,
                audio_bridge,
                fetch_bridge,
                ws_bridge,
                fs_bridge,
                clipboard_bridge,
                media_bridge,
                storage_bridge,
                local_server_bridge,
                &self.turn_activation,
            )
        };
        if let Ok(ref mut report) = res
            && let Some(ref nav_req) = report.nav_request
        {
            let allowed =
                if egress_mode.is_airgap() || !self.turn_activation.borrow_mut().consume(caller) {
                    false
                } else if egress_mode == wasos_protocol::EgressMode::LoopbackOnly {
                    nav_binding
                        .as_ref()
                        .ok()
                        .and_then(|(origin, _)| {
                            self.evaluate_nav_request_for_session(caller, origin, nav_req)
                                .ok()
                        })
                        .is_some()
                } else {
                    true
                };
            if !allowed {
                report.nav_request = None;
            }
        }
        self.drain_media_abi_dirty();
        res
    }

    pub fn destroy_abi_app(&self, caller: SessionId, id: AbiInstanceId) -> Result<(), AbiError> {
        let has_net = self.net.borrow().is_some();
        let has_media = self.media.borrow().is_some();
        let res = {
            let mut abi = self.abi.borrow_mut();
            let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
            let mut gpu = self.gpu.borrow_mut();
            let gpu_bridge = gpu
                .as_mut()
                .map(|(_, b)| b.begin_gpu_turn(self.media_playback.borrow().gpu_handles(caller)));
            let mut audio = self.audio.borrow_mut();
            let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
            let mut blocks = self.blocks.borrow_mut();
            let mut res_holder = blocks.as_mut().map(|(_, blk)| HostResourceBridge {
                binding: Err(BlockError::Unavailable),
                blocks: blk.as_mut(),
            });
            let res_bridge = res_holder.as_mut().map(|r| r as &mut dyn ResourceBridge);
            let mut fetch_holder = has_net.then(|| HostFetchBridge {
                binding: Err(BlockError::Unavailable),
                egress_mode: wasos_protocol::EgressMode::Airgap,
                default_transport: None,
                net: &self.net,
            });
            let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
            let mut ws_holder = has_net.then(|| HostWsBridge {
                binding: Err(BlockError::Unavailable),
                egress_mode: wasos_protocol::EgressMode::Airgap,
                default_transport: None,
                net: &self.net,
            });
            let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
            let mut fs = self.fs.borrow_mut();
            let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
                binding: Err(BlockError::Unavailable),
                instance: Some(id),
                fs: b.as_mut(),
                picker: &self.fs_picker,
                activation: &self.turn_activation,
            });
            let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
            let mut media_pb = self.media_playback.borrow_mut();
            let mut media_holder = has_media.then(|| HostMediaAbiBridge {
                binding: Err(BlockError::Unavailable),
                playback: &mut media_pb,
            });
            let media_bridge = media_holder.as_mut().map(|m| m as &mut dyn MediaAbiBridge);
            let mut local_server_holder = has_net.then(|| HostLocalServerBridge {
                binding: Err(BlockError::Unavailable),
                egress_mode: wasos_protocol::EgressMode::Airgap,
                net: &self.net,
                pending_requests: &self.pending_local_port_requests,
            });
            let local_server_bridge = local_server_holder
                .as_mut()
                .map(|l| l as &mut dyn LocalServerBridge);
            backend.destroy(
                caller,
                id,
                gpu_bridge,
                res_bridge,
                audio_bridge,
                fetch_bridge,
                ws_bridge,
                fs_bridge,
                media_bridge,
                local_server_bridge,
            )
        };
        self.drain_media_abi_dirty();
        let caller_known = self.sessions.borrow().contains_key(&caller.0);
        if res.is_ok() || (caller_known && res == Err(AbiError::InstanceNotFound)) {
            self.fs_picker.borrow_mut().cancel_instance_pick(caller, id);
            self.nav_instances
                .borrow_mut()
                .bindings
                .remove(&(caller.0, id.0));
            let no_remaining_instances = self.abi_session_instances(caller).unwrap_or(0) == 0;
            if !self.media_has_active_gpu_playback(caller)
                && let Some((_, gpu)) = self.gpu.borrow_mut().as_mut()
                && (no_remaining_instances || !gpu.session_has_handles(caller))
            {
                gpu.close_session(caller);
            }
        }
        res
    }

    pub fn step_interactive_session(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
        surface: SurfaceId,
        dt_ms: u32,
        now_ms: u64,
    ) -> Result<AbiFrameReport, AbiError> {
        self.step_interactive_session_with_events(session, instance, surface, dt_ms, now_ms, &[])
    }

    /// Ejecuta un frame de pestaña conteniendo fallos locales: ante cualquier error
    /// distinto de `AbiError::Unavailable` (error global del proveedor), invalida la
    /// referencia de instancia y destruye la app para liberar audio, lecturas, fetch,
    /// WS, archivos, GPU y el vínculo de navegación.
    pub fn step_tab_frame_isolated(
        &self,
        session: SessionId,
        instance: &mut Option<AbiInstanceId>,
        surface: SurfaceId,
        dt_ms: u32,
        now_ms: u64,
        extra_events: &[AbiEvent],
    ) -> Result<Option<AbiFrameReport>, AbiError> {
        let Some(id) = *instance else {
            return Ok(None);
        };
        match self.step_interactive_session_with_events(
            session,
            id,
            surface,
            dt_ms,
            now_ms,
            extra_events,
        ) {
            Ok(report) => Ok(Some(report)),
            Err(AbiError::Unavailable) => Err(AbiError::Unavailable),
            Err(err) => {
                *instance = None;
                let _ = self.destroy_abi_app(session, id);
                Err(err)
            }
        }
    }

    /// Turno de fondo sin ejecutar código guest ni conceder activación.
    #[allow(dead_code)]
    pub(crate) fn advance_pinned_media(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
        dt_ms: u32,
    ) {
        if self.media.borrow().is_some()
            && self.sessions.borrow().contains_key(&session.0)
            && self
                .verified_nav_binding_for_instance(session, instance)
                .is_ok()
        {
            self.sync_session_media_playbacks(session, dt_ms);
        }
    }

    pub fn step_interactive_session_with_events(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
        surface: SurfaceId,
        dt_ms: u32,
        now_ms: u64,
        extra_events: &[AbiEvent],
    ) -> Result<AbiFrameReport, AbiError> {
        if self.abi.borrow().is_none() {
            return Err(AbiError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(AbiError::WrongOwner);
        }

        let mut events = extra_events.to_vec();
        while let Ok(Some(ev)) = self.poll_input(session) {
            events.extend(AbiEvent::from_input_event(&ev));
        }

        let nav_binding = self.verified_nav_binding_for_instance(session, instance)?;
        let has_nav = !matches!(nav_binding, Err(BlockError::Unavailable));
        let default_transport = self.https_fetch_transport();
        let default_ws_transport = self.https_ws_transport();
        let has_net = self.net.borrow().is_some();
        let egress_mode = self.session_egress_mode(session);
        let has_media = self.media.borrow().is_some();
        if has_media {
            self.sync_session_media_playbacks(session, dt_ms);
        }
        let focused = self.session_has_activation_focus(session);
        let gamepads = self.gamepad_states_for(session);
        self.turn_activation
            .borrow_mut()
            .arm(session, focused, &events);
        let _activation_guard = TurnActivationGuard(&self.turn_activation);
        let mut report = {
            let mut abi = self.abi.borrow_mut();
            let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
            backend.set_gamepad_states(gamepads);
            let mut gpu = self.gpu.borrow_mut();
            let gpu_bridge = gpu
                .as_mut()
                .map(|(_, b)| b.begin_gpu_turn(self.media_playback.borrow().gpu_handles(session)));
            let mut audio = self.audio.borrow_mut();
            let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
            let mut blocks = self.blocks.borrow_mut();
            let mut res_holder = if has_nav {
                blocks.as_mut().map(|(_, blk)| HostResourceBridge {
                    binding: nav_binding.clone(),
                    blocks: blk.as_mut(),
                })
            } else {
                None
            };
            let res_bridge = res_holder.as_mut().map(|r| r as &mut dyn ResourceBridge);
            let mut fetch_holder = (has_nav && has_net).then(|| HostFetchBridge {
                binding: nav_binding.clone(),
                egress_mode,
                default_transport,
                net: &self.net,
            });
            let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
            let mut ws_holder = (has_nav && has_net).then(|| HostWsBridge {
                binding: nav_binding.clone(),
                egress_mode,
                default_transport: default_ws_transport,
                net: &self.net,
            });
            let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
            let mut fs = self.fs.borrow_mut();
            let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
                binding: nav_binding.clone(),
                instance: Some(instance),
                fs: b.as_mut(),
                picker: &self.fs_picker,
                activation: &self.turn_activation,
            });
            let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
            let mut input = self.input.borrow_mut();
            let mut clipboard_holder = input.as_mut().map(|(_, b)| HostClipboardBridge {
                input: b.as_mut(),
                activation: &self.turn_activation,
            });
            let clipboard_bridge = clipboard_holder
                .as_mut()
                .map(|c| c as &mut dyn ClipboardBridge);
            let mut media_pb = self.media_playback.borrow_mut();
            let mut media_holder = has_media.then(|| HostMediaAbiBridge {
                binding: nav_binding.clone(),
                playback: &mut media_pb,
            });
            let media_bridge = media_holder.as_mut().map(|m| m as &mut dyn MediaAbiBridge);
            let mut storage = self.storage.borrow_mut();
            let mut ephemeral = self.ephemeral_storage.borrow_mut();
            let mut storage_holder = if has_nav {
                storage.as_mut().map(|(_, b)| HostStorageAbiBridge {
                    binding: nav_binding.clone(),
                    storage: b.as_mut(),
                    ephemeral: &mut ephemeral,
                })
            } else {
                None
            };
            let storage_bridge = storage_holder
                .as_mut()
                .map(|s| s as &mut dyn StorageAbiBridge);
            let mut local_server_holder = (has_nav && has_net).then(|| HostLocalServerBridge {
                binding: nav_binding.clone(),
                egress_mode,
                net: &self.net,
                pending_requests: &self.pending_local_port_requests,
            });
            let local_server_bridge = local_server_holder
                .as_mut()
                .map(|l| l as &mut dyn LocalServerBridge);
            backend.step_frame(
                session,
                instance,
                dt_ms,
                now_ms,
                events,
                gpu_bridge,
                res_bridge,
                audio_bridge,
                fetch_bridge,
                ws_bridge,
                fs_bridge,
                clipboard_bridge,
                media_bridge,
                storage_bridge,
                local_server_bridge,
                &self.turn_activation,
            )?
        };
        if let Some(ref nav_req) = report.nav_request {
            let allowed =
                if egress_mode.is_airgap() || !self.turn_activation.borrow_mut().consume(session) {
                    false
                } else if egress_mode == wasos_protocol::EgressMode::LoopbackOnly {
                    nav_binding
                        .as_ref()
                        .ok()
                        .and_then(|(origin, _)| {
                            self.evaluate_nav_request_for_session(session, origin, nav_req)
                                .ok()
                        })
                        .is_some()
                } else {
                    true
                };
            if !allowed {
                report.nav_request = None;
            }
        }
        self.drain_media_abi_dirty();

        if let Some((width, height, ref rgba)) = report.presented {
            let current_dims =
                self.surface_dimensions(session, surface)
                    .map_err(|err| match err {
                        SurfaceError::WrongOwner => AbiError::WrongOwner,
                        SurfaceError::Unavailable => AbiError::Unavailable,
                        _ => AbiError::InvalidSurfaceDimensions,
                    })?;
            if current_dims != (width, height) {
                self.resize_surface(session, surface, width, height)
                    .map_err(|err| match err {
                        SurfaceError::WrongOwner => AbiError::WrongOwner,
                        SurfaceError::Unavailable => AbiError::Unavailable,
                        _ => AbiError::InvalidSurfaceDimensions,
                    })?;
            }
            self.present_surface_rgba(session, surface, width, height, rgba)
                .map_err(|err| match err {
                    SurfaceError::WrongOwner => AbiError::WrongOwner,
                    SurfaceError::Unavailable => AbiError::Unavailable,
                    _ => AbiError::InvalidSurfaceDimensions,
                })?;
        }

        Ok(report)
    }

    pub fn remove_abi(&self) -> bool {
        self.turn_activation.borrow_mut().clear();
        let Some((id, mut backend)) = self.abi.take() else {
            return false;
        };
        self.nav_instances.borrow_mut().clear_all();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
