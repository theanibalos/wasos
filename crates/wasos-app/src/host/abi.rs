use super::Host;
use super::blocks::HostResourceBridge;
use super::fs::HostFsBridge;
use super::input::HostClipboardBridge;
use super::net::{HostFetchBridge, HostWsBridge};
use wasos_protocol::{
    AbiError, AbiEvent, AbiFrameReport, AbiInstanceId, AudioBridge, BlockError, ClipboardBridge,
    DuplicateProvider, FetchBridge, FsBridge, GpuBridge, Provider, ResourceBridge, SessionId,
    SurfaceError, SurfaceId, WsBridge,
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
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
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
        fetch: Option<&mut dyn FetchBridge>,
        ws: Option<&mut dyn WsBridge>,
        fs: Option<&mut dyn FsBridge>,
        clipboard: Option<&mut dyn ClipboardBridge>,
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
    ) -> Result<(), AbiError>;
    fn active_instances(&self) -> usize;
    fn session_instances(&self, owner: SessionId) -> usize;
    fn child_pid(&self, _caller: SessionId, _id: AbiInstanceId) -> Option<u32> {
        None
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
        let default_transport = self.https_fetch_transport();
        let default_ws_transport = self.https_ws_transport();
        let has_net = self.net.borrow().is_some();
        let mut abi = self.abi.borrow_mut();
        let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
        let mut gpu = self.gpu.borrow_mut();
        let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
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
            default_transport,
            net: &self.net,
        });
        let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
        let mut ws_holder = (has_nav && has_net).then(|| HostWsBridge {
            binding: nav_binding.clone(),
            default_transport: default_ws_transport,
            net: &self.net,
        });
        let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
        let mut fs = self.fs.borrow_mut();
        let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
            binding: nav_binding,
            fs: b.as_mut(),
            picker: &self.fs_picker,
        });
        let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
        let mut input = self.input.borrow_mut();
        let mut clipboard_holder = input
            .as_mut()
            .map(|(_, b)| HostClipboardBridge { input: b.as_mut() });
        let clipboard_bridge = clipboard_holder
            .as_mut()
            .map(|c| c as &mut dyn ClipboardBridge);
        backend.spawn(
            owner,
            bytes,
            width,
            height,
            gpu_bridge,
            res_bridge,
            audio_bridge,
            fetch_bridge,
            ws_bridge,
            fs_bridge,
            clipboard_bridge,
        )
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
        let default_transport = self.https_fetch_transport();
        let default_ws_transport = self.https_ws_transport();
        let has_net = self.net.borrow().is_some();
        let mut abi = self.abi.borrow_mut();
        let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
        let mut gpu = self.gpu.borrow_mut();
        let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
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
            default_transport,
            net: &self.net,
        });
        let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
        let mut ws_holder = (has_nav && has_net).then(|| HostWsBridge {
            binding: nav_binding.clone(),
            default_transport: default_ws_transport,
            net: &self.net,
        });
        let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
        let mut fs = self.fs.borrow_mut();
        let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
            binding: nav_binding,
            fs: b.as_mut(),
            picker: &self.fs_picker,
        });
        let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
        let mut input = self.input.borrow_mut();
        let mut clipboard_holder = input
            .as_mut()
            .map(|(_, b)| HostClipboardBridge { input: b.as_mut() });
        let clipboard_bridge = clipboard_holder
            .as_mut()
            .map(|c| c as &mut dyn ClipboardBridge);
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
        )
    }

    pub fn destroy_abi_app(&self, caller: SessionId, id: AbiInstanceId) -> Result<(), AbiError> {
        let has_net = self.net.borrow().is_some();
        let mut abi = self.abi.borrow_mut();
        let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
        let mut gpu = self.gpu.borrow_mut();
        let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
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
            default_transport: None,
            net: &self.net,
        });
        let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
        let mut ws_holder = has_net.then(|| HostWsBridge {
            binding: Err(BlockError::Unavailable),
            default_transport: None,
            net: &self.net,
        });
        let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
        let mut fs = self.fs.borrow_mut();
        let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
            binding: Err(BlockError::Unavailable),
            fs: b.as_mut(),
            picker: &self.fs_picker,
        });
        let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
        backend.destroy(
            caller,
            id,
            gpu_bridge,
            res_bridge,
            audio_bridge,
            fetch_bridge,
            ws_bridge,
            fs_bridge,
        )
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
        let default_transport = self.https_fetch_transport();
        let default_ws_transport = self.https_ws_transport();
        let has_net = self.net.borrow().is_some();
        let report = {
            let mut abi = self.abi.borrow_mut();
            let (_, backend) = abi.as_mut().ok_or(AbiError::Unavailable)?;
            let mut gpu = self.gpu.borrow_mut();
            let gpu_bridge = gpu.as_mut().map(|(_, b)| b.as_bridge_mut());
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
                default_transport,
                net: &self.net,
            });
            let fetch_bridge = fetch_holder.as_mut().map(|f| f as &mut dyn FetchBridge);
            let mut ws_holder = (has_nav && has_net).then(|| HostWsBridge {
                binding: nav_binding.clone(),
                default_transport: default_ws_transport,
                net: &self.net,
            });
            let ws_bridge = ws_holder.as_mut().map(|w| w as &mut dyn WsBridge);
            let mut fs = self.fs.borrow_mut();
            let mut fs_holder = fs.as_mut().map(|(_, b)| HostFsBridge {
                binding: nav_binding,
                fs: b.as_mut(),
                picker: &self.fs_picker,
            });
            let fs_bridge = fs_holder.as_mut().map(|f| f as &mut dyn FsBridge);
            let mut input = self.input.borrow_mut();
            let mut clipboard_holder = input
                .as_mut()
                .map(|(_, b)| HostClipboardBridge { input: b.as_mut() });
            let clipboard_bridge = clipboard_holder
                .as_mut()
                .map(|c| c as &mut dyn ClipboardBridge);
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
            )?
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
