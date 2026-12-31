use std::time::{Duration, Instant};
use wasos_protocol::{
    ABI_DEFAULT_FRAME_MS, GpuCommand, GpuError, GpuHandle, GpuLimits, GpuTurnUsage,
    decode_gpu_commands,
};

#[derive(Default)]
pub(crate) struct GpuTurn {
    transfers: usize,
    transfer_time: Duration,
    usage: GpuTurnUsage,
    media_handles: Vec<GpuHandle>,
}

impl GpuTurn {
    pub(crate) const MAX_TRANSFERS: usize = 512;
    pub(crate) const TRANSFER_TIME: Duration =
        Duration::from_millis(ABI_DEFAULT_FRAME_MS as u64 / 2);

    pub(crate) fn with_media_handles(media_handles: Vec<GpuHandle>) -> Self {
        Self {
            media_handles,
            ..Default::default()
        }
    }

    #[allow(dead_code)]
    pub(crate) fn transfers(&self) -> usize {
        self.transfers
    }

    #[allow(dead_code)]
    pub(crate) fn transfer_time(&self) -> Duration {
        self.transfer_time
    }

    pub(crate) fn record_usage(&mut self, next: GpuTurnUsage) {
        self.usage = next;
    }

    // Medir solo el tiempo de puente. La cancelación y la destrucción siguen
    // disponibles al agotar el turno. Nunca interrumpimos una llamada en curso.
    pub(crate) fn transfer<T>(
        &mut self,
        operation: impl FnOnce() -> Result<T, GpuError>,
    ) -> Result<T, GpuError> {
        if self.transfers >= Self::MAX_TRANSFERS || self.transfer_time >= Self::TRANSFER_TIME {
            return Err(GpuError::QuotaExceeded);
        }
        self.transfers += 1;
        let start = Instant::now();
        let result = operation();
        self.transfer_time = self.transfer_time.saturating_add(start.elapsed());
        result
    }

    pub(crate) fn require_mutable(&self, handle: GpuHandle) -> Result<(), GpuError> {
        if self.media_handles.contains(&handle) {
            return Err(GpuError::PermissionDenied);
        }
        Ok(())
    }

    pub(crate) fn after_batch(
        &self,
        bytes: &[u8],
        limits: &GpuLimits,
    ) -> Result<GpuTurnUsage, GpuError> {
        let next = self.usage.after_batch(bytes, limits)?;
        if !self.media_handles.is_empty() {
            for command in decode_gpu_commands(bytes, limits)? {
                match command {
                    GpuCommand::BeginRenderPassOffscreen { color, depth, .. } => {
                        self.require_mutable(color)?;
                        self.require_mutable(depth)?;
                    }
                    GpuCommand::SetPipeline(handle) | GpuCommand::SetComputePipeline(handle) => {
                        self.require_mutable(handle)?;
                    }
                    GpuCommand::SetVertexBuffer { buffer, .. }
                    | GpuCommand::SetIndexBuffer { buffer }
                    | GpuCommand::SetUniformBuffer { buffer, .. } => {
                        self.require_mutable(buffer)?;
                    }
                    _ => {}
                }
            }
        }
        Ok(next)
    }

    #[cfg(test)]
    pub(crate) fn set_transfers_for_test(&mut self, transfers: usize) {
        self.transfers = transfers;
    }

    #[cfg(test)]
    pub(crate) fn set_transfer_time_for_test(&mut self, transfer_time: Duration) {
        self.transfer_time = transfer_time;
    }
}
