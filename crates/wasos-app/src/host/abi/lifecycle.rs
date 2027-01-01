use super::super::Host;
use super::super::blocks::HostResourceBridge;
use super::super::fs::HostFsBridge;
use super::super::input::HostClipboardBridge;
use super::super::media::HostMediaAbiBridge;
use super::super::net::{HostFetchBridge, HostLocalServerBridge, HostWsBridge};
use super::super::storage::HostStorageAbiBridge;
use super::TurnActivationGuard;
use wasos_protocol::{
    AbiError, AbiEvent, AbiFrameReport, AbiInstanceId, BlockError, ClipboardBridge, FetchBridge,
    FsBridge, LocalServerBridge, MediaAbiBridge, ResourceBridge, SessionId, StorageAbiBridge,
    WsBridge,
};

impl Host {
    pub(in crate::host) fn spawn_abi_app_provisional(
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
                host: self,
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
                host: self,
                binding: nav_binding.clone(),
                playback: &mut media_pb,
            });
            let media_bridge = media_holder.as_mut().map(|m| m as &mut dyn MediaAbiBridge);
            let mut storage = self.storage.borrow_mut();
            let mut ephemeral = self.ephemeral_storage.borrow_mut();
            let mut storage_holder = if has_nav {
                storage.as_mut().map(|(_, b)| HostStorageAbiBridge {
                    binding: nav_binding.clone(),
                    instance: id,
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
                host: self,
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
            self.storage_clear_ephemeral_instance(caller, id);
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
}
