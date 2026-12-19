use super::Host;
use super::blocks::HostResourceBridge;
use wasos_protocol::{
    AbiError, AbiEvent, AbiFrameReport, AbiInstanceId, AudioBridge, BlockError, DuplicateProvider,
    GpuBridge, Provider, ResourceBridge, SessionId, SurfaceError, SurfaceId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiStats {
    pub active_instances: usize,
}

#[allow(dead_code)]
pub(crate) trait AbiBackend {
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
    ) -> Result<AbiInstanceId, AbiError>;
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
    ) -> Result<AbiFrameReport, AbiError>;
    fn destroy(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        gpu: Option<&mut dyn GpuBridge>,
        resources: Option<&mut dyn ResourceBridge>,
        audio: Option<&mut dyn AudioBridge>,
    ) -> Result<(), AbiError>;
    fn active_instances(&self) -> usize;
    fn session_instances(&self, owner: SessionId) -> usize;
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
        let nav_binding = self.current_nav_binding(owner);
        let has_nav = !matches!(nav_binding, Err(BlockError::Unavailable));
        let mut abi = self.abi.borrow_mut();
        let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
        let mut gpu = self.gpu.borrow_mut();
        let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
        let mut audio = self.audio.borrow_mut();
        let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
        let mut blocks = self.blocks.borrow_mut();
        if has_nav && let Some((_, blk)) = blocks.as_mut() {
            let mut res_bridge = HostResourceBridge {
                binding: nav_binding,
                blocks: blk.as_mut(),
            };
            backend.spawn(
                owner,
                bytes,
                width,
                height,
                gpu_bridge,
                Some(&mut res_bridge),
                audio_bridge,
            )
        } else {
            backend.spawn(owner, bytes, width, height, gpu_bridge, None, audio_bridge)
        }
    }

    pub fn step_abi_app(
        &self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
    ) -> Result<AbiFrameReport, AbiError> {
        let nav_binding = self.current_nav_binding(caller);
        let has_nav = !matches!(nav_binding, Err(BlockError::Unavailable));
        let mut abi = self.abi.borrow_mut();
        let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
        let mut gpu = self.gpu.borrow_mut();
        let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
        let mut audio = self.audio.borrow_mut();
        let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
        let mut blocks = self.blocks.borrow_mut();
        if has_nav && let Some((_, blk)) = blocks.as_mut() {
            let mut res_bridge = HostResourceBridge {
                binding: nav_binding,
                blocks: blk.as_mut(),
            };
            backend.step_frame(
                caller,
                id,
                dt_ms,
                now_ms,
                events,
                gpu_bridge,
                Some(&mut res_bridge),
                audio_bridge,
            )
        } else {
            backend.step_frame(
                caller,
                id,
                dt_ms,
                now_ms,
                events,
                gpu_bridge,
                None,
                audio_bridge,
            )
        }
    }

    pub fn destroy_abi_app(&self, caller: SessionId, id: AbiInstanceId) -> Result<(), AbiError> {
        let mut abi = self.abi.borrow_mut();
        let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
        let mut gpu = self.gpu.borrow_mut();
        let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
        let mut audio = self.audio.borrow_mut();
        let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
        let mut blocks = self.blocks.borrow_mut();
        if let Some((_, blk)) = blocks.as_mut() {
            let mut res_bridge = HostResourceBridge {
                binding: Err(BlockError::Unavailable),
                blocks: blk.as_mut(),
            };
            backend.destroy(caller, id, gpu_bridge, Some(&mut res_bridge), audio_bridge)
        } else {
            backend.destroy(caller, id, gpu_bridge, None, audio_bridge)
        }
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

        let nav_binding = self.current_nav_binding(session);
        let has_nav = !matches!(nav_binding, Err(BlockError::Unavailable));
        let report = {
            let mut abi = self.abi.borrow_mut();
            let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
            let mut gpu = self.gpu.borrow_mut();
            let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
            let mut audio = self.audio.borrow_mut();
            let audio_bridge = audio.as_mut().map(|(_, b)| b.as_bridge_mut());
            let mut blocks = self.blocks.borrow_mut();
            if has_nav && let Some((_, blk)) = blocks.as_mut() {
                let mut res_bridge = HostResourceBridge {
                    binding: nav_binding,
                    blocks: blk.as_mut(),
                };
                backend.step_frame(
                    session,
                    instance,
                    dt_ms,
                    now_ms,
                    events,
                    gpu_bridge,
                    Some(&mut res_bridge),
                    audio_bridge,
                )?
            } else {
                backend.step_frame(
                    session,
                    instance,
                    dt_ms,
                    now_ms,
                    events,
                    gpu_bridge,
                    None,
                    audio_bridge,
                )?
            }
        };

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
        let Some((id, mut backend)) = self.abi.take() else {
            return false;
        };
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
