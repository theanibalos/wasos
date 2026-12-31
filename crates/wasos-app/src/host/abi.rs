mod aot;
mod interactive;
mod lifecycle;
mod profile;

use super::TurnActivation;
use std::cell::RefCell;
use wasos_protocol::{
    AbiError, AbiEvent, AbiFrameReport, AbiInstanceId, AudioBridge, ClipboardBridge, FetchBridge,
    FsBridge, GpuBridge, LocalServerBridge, MediaAbiBridge, ResourceBridge, SessionId,
    StorageAbiBridge, WsBridge,
};

pub(super) struct TurnActivationGuard<'a>(pub(super) &'a RefCell<TurnActivation>);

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
