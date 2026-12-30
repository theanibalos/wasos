//! Retirada de lecturas y reutilización de buffers temporales por sesión.

use crate::{GpuDeviceState, GpuService, PendingAsyncRead};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wasos_protocol::{
    GPU_MAX_ASYNC_READ_BYTES_GLOBAL, GPU_MAX_ASYNC_READ_BYTES_PER_SESSION,
    GPU_MAX_ASYNC_READS_GLOBAL, GPU_MAX_ASYNC_READS_PER_SESSION, GpuError, GpuReadStatus,
    SessionId,
};

pub(super) struct RetiringRead {
    read: PendingAsyncRead,
    completed: Arc<AtomicBool>,
}

impl GpuService {
    pub(super) fn retire_read(&mut self, id: u64) {
        let Some(read) = self.pending_reads.remove(&id) else {
            return;
        };
        if read.status.load(Ordering::Acquire) == GpuReadStatus::Ready as u8 {
            read.staging.unmap();
            return;
        }
        // El ID ya no permite entregar datos. Hasta completar el envío, el buffer
        // sigue ocupando cuota incluso si falla el mapeo o se cierra la sesión.
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let completed = Arc::new(AtomicBool::new(false));
        let notify = Arc::clone(&completed);
        state
            .queue
            .on_submitted_work_done(move || notify.store(true, Ordering::Release));
        self.retiring_reads.push(RetiringRead { read, completed });
    }

    pub(super) fn reap_reads(&mut self) {
        if self.retiring_reads.is_empty() {
            return;
        }
        if let Some(state) = &self.state {
            let _ = state.device.poll(wgpu::PollType::Poll);
        }
        self.retiring_reads
            .retain(|entry| !entry.completed.load(Ordering::Acquire));
    }

    pub(super) fn close_reads(&mut self, session: Option<SessionId>) {
        self.read_cache
            .retain(|owner, _| session.is_some_and(|s| s.0 != *owner));
        let ids: Vec<_> = self
            .pending_reads
            .iter()
            .filter(|(_, read)| session.is_none_or(|s| read.owner == s))
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.retire_read(id);
        }
        self.reap_reads();
    }
}

fn check_budget(
    reservations: impl Iterator<Item = (SessionId, usize)>,
    session: SessionId,
    bytes: usize,
) -> Result<(usize, usize), GpuError> {
    let mut total = (0, 0);
    let mut own = (0, 0);
    for (owner, size) in reservations {
        total.0 += 1;
        total.1 += size;
        if owner == session {
            own.0 += 1;
            own.1 += size;
        }
    }
    if own.0 >= GPU_MAX_ASYNC_READS_PER_SESSION
        || total.0 >= GPU_MAX_ASYNC_READS_GLOBAL
        || bytes > GPU_MAX_ASYNC_READ_BYTES_PER_SESSION - own.1
        || bytes > GPU_MAX_ASYNC_READ_BYTES_GLOBAL - total.1
    {
        return Err(GpuError::QuotaExceeded);
    }
    Ok((total.0 + 1, total.1 + bytes))
}

pub(super) fn reserve(
    state: &GpuDeviceState,
    pending: &BTreeMap<u64, PendingAsyncRead>,
    retiring: &[RetiringRead],
    cache: &mut BTreeMap<u64, wgpu::Buffer>,
    session: SessionId,
    bytes: usize,
) -> Result<wgpu::Buffer, GpuError> {
    // Como máximo 32 reservas. Una sola fuente de datos evita desajustes entre
    // los contadores y las lecturas retiradas de una sesión que ya se cerró.
    let reservations = pending
        .values()
        .chain(retiring.iter().map(|r| &r.read))
        .map(|read| (read.owner, read.staging_bytes));
    let (slots, used) = check_budget(reservations, session, bytes)?;
    if let Some(buffer) = cache.remove(&session.0)
        && buffer.size() == bytes as u64
    {
        return Ok(buffer);
    }
    // Un buffer inactivo por sesión, incluido en el límite global de slots y
    // bytes. Descartar los inactivos cuando el trabajo nuevo necesita espacio.
    let cached: usize = cache.values().map(|buffer| buffer.size() as usize).sum();
    if slots + cache.len() > GPU_MAX_ASYNC_READS_GLOBAL
        || used + cached > GPU_MAX_ASYNC_READ_BYTES_GLOBAL
    {
        cache.clear();
    }
    Ok(state.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wasos-readback-async-staging"),
        size: bytes as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }))
}

pub(super) fn compact(
    mapped: &[u8],
    layout: Option<(usize, usize, usize)>,
    len: usize,
) -> Result<Vec<u8>, GpuError> {
    let Some((row, stride, height)) = layout else {
        return (mapped.len() == len)
            .then(|| mapped.to_vec())
            .ok_or(GpuError::RenderFailed);
    };
    if row > stride
        || stride == 0
        || stride.checked_mul(height) != Some(mapped.len())
        || row.checked_mul(height) != Some(len)
    {
        return Err(GpuError::RenderFailed);
    }
    if row == stride {
        return Ok(mapped.to_vec());
    }
    let mut out = Vec::with_capacity(len);
    for line in mapped.chunks_exact(stride) {
        out.extend_from_slice(&line[..row]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasos_protocol::{GpuBridge, GpuBufferUsage};

    #[test]
    fn read_retirement_reuses_only_same_session_and_returns_new_bytes() {
        let mut service = GpuService::new();
        let owner = SessionId(1);
        let other = SessionId(2);
        let buffer = service
            .create_buffer(owner, GpuBufferUsage::Storage, 16)
            .unwrap();
        let other_buffer = service
            .create_buffer(other, GpuBufferUsage::Storage, 16)
            .unwrap();
        for bytes in [[0x11; 16], [0x22; 16]] {
            service.write_buffer(owner, buffer, 0, &bytes).unwrap();
            let id = service.read_buffer_start(owner, buffer, 0, 16).unwrap();
            assert!(!service.read_cache.contains_key(&owner.0));
            let other_id = service
                .read_buffer_start(other, other_buffer, 0, 16)
                .unwrap();
            assert_eq!(
                service.read_buffer_cancel(other, id),
                Err(GpuError::PermissionDenied)
            );
            service.read_buffer_cancel(other, other_id).unwrap();
            assert_eq!(
                service.read_buffer_poll(other, other_id),
                Err(GpuError::InvalidHandle)
            );
            let device = &service.state.as_ref().unwrap().device;
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(std::time::Duration::from_secs(2)),
                })
                .unwrap();
            assert_eq!(service.read_buffer_take(owner, id, 16).unwrap(), bytes);
            assert!(service.read_cache.contains_key(&owner.0));
            service.reap_reads();
            assert!(service.retiring_reads.is_empty());
        }
        service.close_session(owner);
        assert!(service.read_cache.is_empty());
    }

    #[test]
    fn read_retirement_keeps_slots_and_bytes_until_completion() {
        let session = SessionId(1);
        let reservations = [(session, 4); GPU_MAX_ASYNC_READS_PER_SESSION];
        assert_eq!(
            check_budget(reservations.into_iter(), session, 4),
            Err(GpuError::QuotaExceeded)
        );
        assert_eq!(
            check_budget(reservations.into_iter().skip(1), session, 4),
            Ok((8, 32))
        );
        let full = [(session, GPU_MAX_ASYNC_READ_BYTES_PER_SESSION)];
        assert_eq!(
            check_budget(full.into_iter(), session, 4),
            Err(GpuError::QuotaExceeded)
        );
        assert!(check_budget(full.into_iter(), SessionId(2), 4).is_ok());
        let global = (0..4).map(|id| (SessionId(id), GPU_MAX_ASYNC_READ_BYTES_PER_SESSION));
        assert_eq!(
            check_budget(global, SessionId(5), 4),
            Err(GpuError::QuotaExceeded)
        );
    }

    #[test]
    fn read_retirement_compacts_only_valid_rows() {
        let data = [1, 2, 3, 99, 4, 5, 6, 99];
        assert_eq!(compact(&data, Some((4, 4, 2)), 8).unwrap(), data);
        assert_eq!(
            compact(&data, Some((3, 4, 2)), 6).unwrap(),
            [1, 2, 3, 4, 5, 6]
        );
        assert!(compact(&data, Some((3, 4, 2)), 8).is_err());
        assert!(compact(&data, Some((5, 4, 2)), 10).is_err());
        assert!(compact(&data, Some((3, usize::MAX, 2)), 6).is_err());
    }
}
