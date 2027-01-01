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
    SurfaceError, SurfaceId, WsBridge,
};

impl Host {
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
                    instance: instance,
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
}
