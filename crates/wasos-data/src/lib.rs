//! Plano de datos fuera del bus de WasOS.

use std::collections::BTreeMap;
use std::hint::black_box;
use wasos_protocol::{
    BufferError, BufferHandle, BufferRange, BufferRights, DataPlaneLimits, LeaseId, Provider,
    SessionId,
};

pub const DATA_PLANE_PROVIDER_ID: u64 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferState {
    Mutable,
    Sealed,
}

struct BufferSlot {
    owner: SessionId,
    rights: BufferRights,
    state: BufferState,
    active_leases: usize,
    data: Vec<u8>,
}

struct BufferEntry {
    generation: u64,
    slot: Option<BufferSlot>,
}

struct LeaseRecord {
    borrower: SessionId,
    handle: BufferHandle,
}

/// Gestor acotado de buffers por propietario fuera del bus de control.
pub struct DataPlane {
    limits: DataPlaneLimits,
    entries: Vec<BufferEntry>,
    active_buffers: usize,
    total_bytes: usize,
    session_bytes: BTreeMap<u64, usize>,
    next_lease_id: u64,
    leases: BTreeMap<u64, LeaseRecord>,
}

impl Default for DataPlane {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for DataPlane {
    fn id(&self) -> u64 {
        DATA_PLANE_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl DataPlane {
    pub fn new() -> Self {
        Self {
            limits: DataPlaneLimits::default(),
            entries: Vec::new(),
            active_buffers: 0,
            total_bytes: 0,
            session_bytes: BTreeMap::new(),
            next_lease_id: 1,
            leases: BTreeMap::new(),
        }
    }

    pub fn with_limits(limits: DataPlaneLimits) -> Result<Self, BufferError> {
        let validated = DataPlaneLimits::new(
            limits.max_buffers,
            limits.max_buffer_bytes,
            limits.max_session_bytes,
            limits.max_total_bytes,
        )?;
        Ok(Self {
            limits: validated,
            entries: Vec::new(),
            active_buffers: 0,
            total_bytes: 0,
            session_bytes: BTreeMap::new(),
            next_lease_id: 1,
            leases: BTreeMap::new(),
        })
    }

    pub fn limits(&self) -> DataPlaneLimits {
        self.limits
    }

    pub fn active_buffers(&self) -> usize {
        self.active_buffers
    }

    pub fn active_leases(&self) -> usize {
        self.leases.len()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn session_bytes(&self, owner: SessionId) -> usize {
        self.session_bytes.get(&owner.0).copied().unwrap_or(0)
    }

    pub fn capacity(&self, owner: SessionId, handle: BufferHandle) -> Result<usize, BufferError> {
        let slot = self.slot_for_owner(owner, handle)?;
        Ok(slot.data.len())
    }

    pub fn state(
        &self,
        caller: SessionId,
        handle: BufferHandle,
    ) -> Result<BufferState, BufferError> {
        let slot = self.slot_for_owner(caller, handle)?;
        Ok(slot.state)
    }

    pub fn allocate(
        &mut self,
        owner: SessionId,
        size: usize,
        rights: BufferRights,
    ) -> Result<BufferHandle, BufferError> {
        if size == 0 {
            return Err(BufferError::InvalidSize);
        }
        if size > self.limits.max_buffer_bytes || self.active_buffers >= self.limits.max_buffers {
            return Err(BufferError::QuotaExceeded);
        }

        let current_session = self.session_bytes(owner);
        let next_session = current_session
            .checked_add(size)
            .ok_or(BufferError::QuotaExceeded)?;
        if next_session > self.limits.max_session_bytes {
            return Err(BufferError::QuotaExceeded);
        }

        let next_total = self
            .total_bytes
            .checked_add(size)
            .ok_or(BufferError::QuotaExceeded)?;
        if next_total > self.limits.max_total_bytes {
            return Err(BufferError::QuotaExceeded);
        }

        let (index, generation) = self.acquire_entry()?;
        let data = vec![0u8; size];
        self.entries[index].slot = Some(BufferSlot {
            owner,
            rights,
            state: BufferState::Mutable,
            active_leases: 0,
            data,
        });
        self.active_buffers += 1;
        self.total_bytes = next_total;
        self.session_bytes.insert(owner.0, next_session);

        Ok(BufferHandle {
            id: (index as u64) + 1,
            generation,
        })
    }

    pub fn write(
        &mut self,
        caller: SessionId,
        handle: BufferHandle,
        offset: usize,
        src: &[u8],
    ) -> Result<(), BufferError> {
        let slot = self.slot_for_owner_mut(caller, handle)?;
        if slot.state == BufferState::Sealed {
            return Err(BufferError::Sealed);
        }
        if !slot.rights.can_write() {
            return Err(BufferError::ReadOnly);
        }
        let checked = BufferRange::checked(offset, src.len(), slot.data.len())?;
        let end = checked.end().ok_or(BufferError::OutOfBounds)?;
        slot.data[checked.offset..end].copy_from_slice(src);
        Ok(())
    }

    pub fn read(
        &self,
        caller: SessionId,
        handle: BufferHandle,
        range: BufferRange,
    ) -> Result<&[u8], BufferError> {
        let slot = self.slot_for_owner(caller, handle)?;
        if !slot.rights.can_read() {
            return Err(BufferError::WrongOwner);
        }
        slice_checked(&slot.data, range)
    }

    pub fn seal(&mut self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError> {
        let slot = self.slot_for_owner_mut(caller, handle)?;
        if slot.state == BufferState::Sealed {
            return Err(BufferError::Sealed);
        }
        slot.state = BufferState::Sealed;
        Ok(())
    }

    pub fn lease(
        &mut self,
        owner: SessionId,
        handle: BufferHandle,
        borrower: SessionId,
    ) -> Result<LeaseId, BufferError> {
        let index = self.validate_handle_index(owner, handle)?;
        let slot = self.entries[index]
            .slot
            .as_ref()
            .ok_or(BufferError::StaleHandle)?;
        if slot.state != BufferState::Sealed {
            return Err(BufferError::NotSealed);
        }
        let next_active = slot
            .active_leases
            .checked_add(1)
            .ok_or(BufferError::QuotaExceeded)?;
        let next_id = self
            .next_lease_id
            .checked_add(1)
            .ok_or(BufferError::QuotaExceeded)?;

        let lease_id = LeaseId(self.next_lease_id);
        self.next_lease_id = next_id;
        if let Some(slot_mut) = self.entries[index].slot.as_mut() {
            slot_mut.active_leases = next_active;
        }
        self.leases
            .insert(lease_id.0, LeaseRecord { borrower, handle });
        Ok(lease_id)
    }

    pub fn lease_capacity(
        &self,
        borrower: SessionId,
        lease: LeaseId,
    ) -> Result<usize, BufferError> {
        let slot = self.slot_for_lease(borrower, lease)?;
        Ok(slot.data.len())
    }

    pub fn read_lease(
        &self,
        borrower: SessionId,
        lease: LeaseId,
        range: BufferRange,
    ) -> Result<&[u8], BufferError> {
        let slot = self.slot_for_lease(borrower, lease)?;
        slice_checked(&slot.data, range)
    }

    pub fn return_lease(&mut self, borrower: SessionId, lease: LeaseId) -> Result<(), BufferError> {
        let record = self.leases.get(&lease.0).ok_or(BufferError::InvalidLease)?;
        if record.borrower != borrower {
            return Err(BufferError::WrongOwner);
        }
        let record = self
            .leases
            .remove(&lease.0)
            .ok_or(BufferError::InvalidLease)?;
        if let Some(index) = self.active_slot_index(record.handle)
            && let Some(slot) = self.entries[index].slot.as_mut()
        {
            slot.active_leases = slot.active_leases.saturating_sub(1);
        }
        Ok(())
    }

    pub fn free(&mut self, caller: SessionId, handle: BufferHandle) -> Result<(), BufferError> {
        let index = self.validate_handle_index(caller, handle)?;
        if self.entries[index]
            .slot
            .as_ref()
            .is_some_and(|slot| slot.active_leases > 0)
        {
            return Err(BufferError::ActiveLeases);
        }

        let entry = &mut self.entries[index];
        let mut slot = entry.slot.take().ok_or(BufferError::StaleHandle)?;
        let size = slot.data.len();
        slot.data.fill(0);
        black_box(&slot.data);

        entry.generation = entry.generation.saturating_add(1);
        self.active_buffers -= 1;
        self.total_bytes -= size;
        match self.session_bytes.get_mut(&slot.owner.0) {
            Some(used) if *used > size => *used -= size,
            Some(_) => {
                self.session_bytes.remove(&slot.owner.0);
            }
            None => {}
        }
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        let borrowed: Vec<(u64, BufferHandle)> = self
            .leases
            .iter()
            .filter(|(_, record)| record.borrower == session)
            .map(|(&lease_id, record)| (lease_id, record.handle))
            .collect();
        for (lease_id, handle) in borrowed {
            self.leases.remove(&lease_id);
            if let Some(index) = self.active_slot_index(handle)
                && let Some(slot) = self.entries[index].slot.as_mut()
            {
                slot.active_leases = slot.active_leases.saturating_sub(1);
            }
        }

        for index in 0..self.entries.len() {
            let owned = self.entries[index]
                .slot
                .as_ref()
                .is_some_and(|slot| slot.owner == session);
            if !owned {
                continue;
            }
            let generation = self.entries[index].generation;
            let handle = BufferHandle {
                id: (index as u64) + 1,
                generation,
            };
            self.leases.retain(|_, record| record.handle != handle);
            if let Some(mut slot) = self.entries[index].slot.take() {
                let size = slot.data.len();
                slot.data.fill(0);
                black_box(&slot.data);
                self.entries[index].generation = generation.saturating_add(1);
                self.active_buffers = self.active_buffers.saturating_sub(1);
                self.total_bytes = self.total_bytes.saturating_sub(size);
            }
        }
        self.session_bytes.remove(&session.0);
    }

    pub fn clear_all(&mut self) {
        self.leases.clear();
        for entry in &mut self.entries {
            if let Some(mut slot) = entry.slot.take() {
                slot.data.fill(0);
                black_box(&slot.data);
                entry.generation = entry.generation.saturating_add(1);
            }
        }
        self.active_buffers = 0;
        self.total_bytes = 0;
        self.session_bytes.clear();
    }

    fn acquire_entry(&mut self) -> Result<(usize, u64), BufferError> {
        if let Some((index, entry)) = self
            .entries
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.slot.is_none() && entry.generation < u64::MAX)
        {
            return Ok((index, entry.generation));
        }
        if self.entries.len() >= self.limits.max_buffers {
            return Err(BufferError::QuotaExceeded);
        }
        let index = self.entries.len();
        self.entries.push(BufferEntry {
            generation: 1,
            slot: None,
        });
        Ok((index, 1))
    }

    fn active_slot_index(&self, handle: BufferHandle) -> Option<usize> {
        let raw_index = handle.id.checked_sub(1)?;
        let index = usize::try_from(raw_index).ok()?;
        let entry = self.entries.get(index)?;
        if entry.generation != handle.generation || entry.slot.is_none() {
            return None;
        }
        Some(index)
    }

    fn validate_handle_index(
        &self,
        caller: SessionId,
        handle: BufferHandle,
    ) -> Result<usize, BufferError> {
        let index = self
            .active_slot_index(handle)
            .ok_or(BufferError::StaleHandle)?;
        let slot = self.entries[index]
            .slot
            .as_ref()
            .ok_or(BufferError::StaleHandle)?;
        if slot.owner != caller {
            return Err(BufferError::WrongOwner);
        }
        Ok(index)
    }

    fn slot_for_owner(
        &self,
        caller: SessionId,
        handle: BufferHandle,
    ) -> Result<&BufferSlot, BufferError> {
        let index = self.validate_handle_index(caller, handle)?;
        self.entries[index]
            .slot
            .as_ref()
            .ok_or(BufferError::StaleHandle)
    }

    fn slot_for_owner_mut(
        &mut self,
        caller: SessionId,
        handle: BufferHandle,
    ) -> Result<&mut BufferSlot, BufferError> {
        let index = self.validate_handle_index(caller, handle)?;
        self.entries[index]
            .slot
            .as_mut()
            .ok_or(BufferError::StaleHandle)
    }

    fn slot_for_lease(
        &self,
        borrower: SessionId,
        lease: LeaseId,
    ) -> Result<&BufferSlot, BufferError> {
        let record = self.leases.get(&lease.0).ok_or(BufferError::InvalidLease)?;
        if record.borrower != borrower {
            return Err(BufferError::WrongOwner);
        }
        let index = self
            .active_slot_index(record.handle)
            .ok_or(BufferError::StaleHandle)?;
        let slot = self.entries[index]
            .slot
            .as_ref()
            .ok_or(BufferError::StaleHandle)?;
        if slot.state != BufferState::Sealed {
            return Err(BufferError::NotSealed);
        }
        Ok(slot)
    }
}

fn slice_checked(data: &[u8], range: BufferRange) -> Result<&[u8], BufferError> {
    let checked = BufferRange::checked(range.offset, range.len, data.len())?;
    let end = checked.end().ok_or(BufferError::OutOfBounds)?;
    Ok(&data[checked.offset..end])
}
