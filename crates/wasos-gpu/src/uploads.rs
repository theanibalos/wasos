//! Crédito de subidas retenido hasta el callback, incluso al cerrar la sesión.
use super::*;
type Batch = BTreeMap<u64, usize>;

#[derive(Default)]
pub(super) struct Uploads {
    used: Batch,
    total: usize,
    queued: Batch,
    queued_bytes: usize,
    finished: Arc<std::sync::Mutex<Vec<Batch>>>,
}

impl Uploads {
    fn fits(&self, id: u64, bytes: usize, limit: usize, global: usize) -> bool {
        bytes <= limit.saturating_sub(self.used.get(&id).copied().unwrap_or(0))
            && bytes <= global.saturating_sub(self.total)
    }

    fn charge(&mut self, id: u64, bytes: usize) {
        *self.used.entry(id).or_default() += bytes;
        *self.queued.entry(id).or_default() += bytes;
        self.total += bytes;
        self.queued_bytes += bytes;
    }

    fn reap(&mut self) {
        for batch in self.finished.lock().unwrap().drain(..) {
            for (id, bytes) in batch {
                self.total -= bytes;
                let used = self.used.get_mut(&id).unwrap();
                *used -= bytes;
                if *used == 0 {
                    self.used.remove(&id);
                }
            }
        }
    }

    pub(super) fn flush(&mut self, queue: &wgpu::Queue) {
        if self.queued_bytes == 0 {
            return;
        }
        queue.submit([]);
        self.submitted(queue);
    }

    // Reutilizar el envío normal de la aplicación sin forzar otra entrega.
    pub(super) fn submitted(&mut self, queue: &wgpu::Queue) {
        if self.queued_bytes == 0 {
            return;
        }
        self.reap();
        let charges = std::mem::take(&mut self.queued);
        self.queued_bytes = 0;
        let finished = self.finished.clone();
        queue.on_submitted_work_done(move || finished.lock().unwrap().push(charges));
    }

    pub(super) fn reserve(
        &mut self,
        state: &GpuDeviceState,
        session: SessionId,
        bytes: usize,
        limit: usize,
        global: usize,
    ) -> Result<(), GpuError> {
        let charge = bytes.max(limit.div_ceil(512).min(64 * 1024));
        if charge > limit || charge > global {
            return Err(GpuError::QuotaExceeded);
        }
        let id = session.0;
        if self.queued_bytes >= (limit / 4).clamp(1, 4 << 20)
            || !self.fits(id, charge, limit, global)
        {
            self.flush(&state.queue);
            state
                .device
                .poll(wgpu::PollType::Poll)
                .map_err(|_| GpuError::RenderFailed)?;
            self.reap();
            if !self.fits(id, charge, limit, global) {
                return Err(GpuError::QuotaExceeded);
            }
        }
        self.charge(id, charge);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_credit_real_queue() {
        use wasos_protocol::GpuBridge;
        let mut service = GpuService::new();
        let owner = SessionId(1);
        let buffer = service
            .create_buffer(owner, GpuBufferUsage::Storage, 16)
            .unwrap();
        service.write_buffer(owner, buffer, 0, &[42; 16]).unwrap();
        assert!(service.uploads.total >= 16);
        assert_eq!(service.read_buffer(owner, buffer, 0, 16).unwrap(), [42; 16]);
        service.uploads.reap();
        assert_eq!(service.uploads.total, 0);
        assert!(service.uploads.used.is_empty());
    }

    #[test]
    fn upload_credit_session_progress() {
        let mut uploads = Uploads::default();
        uploads.charge(1, 64);
        let batch = std::mem::take(&mut uploads.queued);
        uploads.queued_bytes = 0;
        uploads.charge(2, 32);
        uploads.reap();
        assert!(!uploads.fits(1, 1, 64, 128));
        assert!(uploads.fits(2, 32, 64, 128));
        uploads.finished.lock().unwrap().push(batch);
        uploads.reap();
        assert_eq!(uploads.total, 32);
        assert!(uploads.fits(1, 64, 64, 128));
        assert_eq!(uploads.used[&2], 32);
    }

    #[test]
    fn upload_credit_overflow_attack() {
        let mut uploads = Uploads::default();
        uploads.charge(1, 64);
        assert!(!uploads.fits(2, 65, 128, 128));
        assert!(!uploads.fits(1, usize::MAX, usize::MAX, usize::MAX));
        assert!(!uploads.fits(1, 1, 32, 128));
        assert_eq!(uploads.total, 64);
        assert_eq!(uploads.used.len(), 1);
    }
}
