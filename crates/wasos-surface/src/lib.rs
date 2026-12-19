//! Superficies gráficas RGBA con inicialización diferida de WasOS.

use std::collections::BTreeMap;
use std::hint::black_box;
use wasos_protocol::{
    ColorRgba, DrawCommand, Provider, SessionId, SurfaceError, SurfaceId, SurfaceLimits,
};

pub const SURFACE_PROVIDER_ID: u64 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceState {
    Uninitialized,
    Ready,
}

struct SurfaceRecord {
    owner: SessionId,
    width: u32,
    height: u32,
    frame_seq: u64,
    framebuffer: Option<Vec<u8>>,
}

/// Gestor de superficies RGBA con reserva diferida y presupuesto acotado.
pub struct SurfaceManager {
    limits: SurfaceLimits,
    next_id: u64,
    surfaces: BTreeMap<u64, SurfaceRecord>,
    allocated_bytes: usize,
}

impl Default for SurfaceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for SurfaceManager {
    fn id(&self) -> u64 {
        SURFACE_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl SurfaceManager {
    pub fn new() -> Self {
        Self {
            limits: SurfaceLimits::default(),
            next_id: 1,
            surfaces: BTreeMap::new(),
            allocated_bytes: 0,
        }
    }

    pub fn with_limits(limits: SurfaceLimits) -> Result<Self, SurfaceError> {
        let validated = SurfaceLimits::new(
            limits.max_surfaces,
            limits.max_width,
            limits.max_height,
            limits.max_pixels_per_surface,
            limits.max_total_bytes,
            limits.max_commands_per_frame,
        )?;
        Ok(Self {
            limits: validated,
            next_id: 1,
            surfaces: BTreeMap::new(),
            allocated_bytes: 0,
        })
    }

    pub fn limits(&self) -> SurfaceLimits {
        self.limits
    }

    pub fn active_surfaces(&self) -> usize {
        self.surfaces.len()
    }

    pub fn allocated_bytes(&self) -> usize {
        self.allocated_bytes
    }

    pub fn create(
        &mut self,
        owner: SessionId,
        width: u32,
        height: u32,
    ) -> Result<SurfaceId, SurfaceError> {
        if self.surfaces.len() >= self.limits.max_surfaces {
            return Err(SurfaceError::BudgetExceeded);
        }
        let _ = self.limits.validate_dimensions(width, height)?;
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(SurfaceError::BudgetExceeded)?;
        let id = SurfaceId(self.next_id);
        self.next_id = next_id;
        self.surfaces.insert(
            id.0,
            SurfaceRecord {
                owner,
                width,
                height,
                frame_seq: 0,
                framebuffer: None,
            },
        );
        Ok(id)
    }

    pub fn state(&self, caller: SessionId, id: SurfaceId) -> Result<SurfaceState, SurfaceError> {
        let record = self.record_for_owner(caller, id)?;
        Ok(match record.framebuffer {
            Some(_) => SurfaceState::Ready,
            None => SurfaceState::Uninitialized,
        })
    }

    pub fn frame_seq(&self, caller: SessionId, id: SurfaceId) -> Result<u64, SurfaceError> {
        Ok(self.record_for_owner(caller, id)?.frame_seq)
    }

    pub fn dimensions(&self, caller: SessionId, id: SurfaceId) -> Result<(u32, u32), SurfaceError> {
        let record = self.record_for_owner(caller, id)?;
        Ok((record.width, record.height))
    }

    pub fn framebuffer(
        &self,
        caller: SessionId,
        id: SurfaceId,
    ) -> Result<Option<&[u8]>, SurfaceError> {
        let record = self.record_for_owner(caller, id)?;
        Ok(record.framebuffer.as_deref())
    }

    pub fn resize(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), SurfaceError> {
        let _ = self.record_for_owner(caller, id)?;
        let _ = self.limits.validate_dimensions(width, height)?;
        let record = self
            .surfaces
            .get_mut(&id.0)
            .ok_or(SurfaceError::SurfaceNotFound)?;
        release_record_buffer(record, &mut self.allocated_bytes);
        record.width = width;
        record.height = height;
        Ok(())
    }

    pub fn present(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        commands: &[DrawCommand],
    ) -> Result<u64, SurfaceError> {
        if commands.len() > self.limits.max_commands_per_frame {
            let _ = self.record_for_owner(caller, id)?;
            return Err(SurfaceError::TooManyCommands);
        }
        let (width, height, needs_alloc) = {
            let record = self.record_for_owner(caller, id)?;
            (record.width, record.height, record.framebuffer.is_none())
        };
        for &cmd in commands {
            validate_command(cmd, width, height)?;
        }

        if needs_alloc {
            let bytes = self.limits.validate_dimensions(width, height)?;
            self.alloc_framebuffer(id, bytes)?;
        }

        let record = self
            .surfaces
            .get_mut(&id.0)
            .ok_or(SurfaceError::SurfaceNotFound)?;
        let fb = record
            .framebuffer
            .as_mut()
            .ok_or(SurfaceError::SurfaceNotFound)?;
        for &cmd in commands {
            apply_command(fb, width, cmd);
        }
        record.frame_seq = record.frame_seq.saturating_add(1);
        Ok(record.frame_seq)
    }

    pub fn present_rgba(
        &mut self,
        caller: SessionId,
        id: SurfaceId,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<u64, SurfaceError> {
        let (rec_w, rec_h, needs_alloc) = {
            let record = self.record_for_owner(caller, id)?;
            (record.width, record.height, record.framebuffer.is_none())
        };
        if width != rec_w || height != rec_h {
            return Err(SurfaceError::InvalidDimensions);
        }
        let expected_bytes = self.limits.validate_dimensions(width, height)?;
        if rgba.len() != expected_bytes {
            return Err(SurfaceError::InvalidCommand);
        }

        if needs_alloc {
            self.alloc_framebuffer(id, expected_bytes)?;
        }

        let record = self
            .surfaces
            .get_mut(&id.0)
            .ok_or(SurfaceError::SurfaceNotFound)?;
        let fb = record
            .framebuffer
            .as_mut()
            .ok_or(SurfaceError::SurfaceNotFound)?;
        fb.copy_from_slice(rgba);
        record.frame_seq = record.frame_seq.saturating_add(1);
        Ok(record.frame_seq)
    }

    fn alloc_framebuffer(&mut self, id: SurfaceId, bytes: usize) -> Result<(), SurfaceError> {
        let next_total = self
            .allocated_bytes
            .checked_add(bytes)
            .ok_or(SurfaceError::BudgetExceeded)?;
        if next_total > self.limits.max_total_bytes {
            return Err(SurfaceError::BudgetExceeded);
        }
        let buf = vec![0u8; bytes];
        let record = self
            .surfaces
            .get_mut(&id.0)
            .ok_or(SurfaceError::SurfaceNotFound)?;
        record.framebuffer = Some(buf);
        self.allocated_bytes = next_total;
        Ok(())
    }

    pub fn pixel(
        &self,
        caller: SessionId,
        id: SurfaceId,
        x: u32,
        y: u32,
    ) -> Result<Option<ColorRgba>, SurfaceError> {
        let record = self.record_for_owner(caller, id)?;
        if x >= record.width || y >= record.height {
            return Err(SurfaceError::InvalidCommand);
        }
        let Some(fb) = record.framebuffer.as_ref() else {
            return Ok(None);
        };
        let idx = ((y as usize) * (record.width as usize) + (x as usize)) * 4;
        Ok(Some(ColorRgba::new(
            fb[idx],
            fb[idx + 1],
            fb[idx + 2],
            fb[idx + 3],
        )))
    }

    pub fn destroy(&mut self, caller: SessionId, id: SurfaceId) -> Result<(), SurfaceError> {
        let _ = self.record_for_owner(caller, id)?;
        if let Some(mut record) = self.surfaces.remove(&id.0) {
            release_record_buffer(&mut record, &mut self.allocated_bytes);
        }
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        let doomed: Vec<u64> = self
            .surfaces
            .iter()
            .filter(|(_, record)| record.owner == session)
            .map(|(&id, _)| id)
            .collect();
        for id in doomed {
            if let Some(mut record) = self.surfaces.remove(&id) {
                release_record_buffer(&mut record, &mut self.allocated_bytes);
            }
        }
    }

    pub fn clear_all(&mut self) {
        for mut record in std::mem::take(&mut self.surfaces).into_values() {
            release_record_buffer(&mut record, &mut self.allocated_bytes);
        }
        self.allocated_bytes = 0;
    }

    fn record_for_owner(
        &self,
        caller: SessionId,
        id: SurfaceId,
    ) -> Result<&SurfaceRecord, SurfaceError> {
        let record = self
            .surfaces
            .get(&id.0)
            .ok_or(SurfaceError::SurfaceNotFound)?;
        if record.owner != caller {
            return Err(SurfaceError::WrongOwner);
        }
        Ok(record)
    }
}

fn release_record_buffer(record: &mut SurfaceRecord, allocated_bytes: &mut usize) {
    if let Some(mut buf) = record.framebuffer.take() {
        let bytes = buf.len();
        buf.fill(0);
        black_box(&buf);
        *allocated_bytes = allocated_bytes.saturating_sub(bytes);
    }
}

fn validate_command(cmd: DrawCommand, width: u32, height: u32) -> Result<(), SurfaceError> {
    match cmd {
        DrawCommand::Clear(_) => Ok(()),
        DrawCommand::FillRect { rect, .. } => {
            if rect.width == 0 || rect.height == 0 {
                return Err(SurfaceError::InvalidCommand);
            }
            let Some(right) = rect.x.checked_add(rect.width) else {
                return Err(SurfaceError::InvalidCommand);
            };
            let Some(bottom) = rect.y.checked_add(rect.height) else {
                return Err(SurfaceError::InvalidCommand);
            };
            if right > width || bottom > height {
                return Err(SurfaceError::InvalidCommand);
            }
            Ok(())
        }
    }
}

fn apply_command(fb: &mut [u8], surface_width: u32, cmd: DrawCommand) {
    match cmd {
        DrawCommand::Clear(color) => {
            let rgba = color.to_bytes();
            for px in fb.chunks_exact_mut(4) {
                px.copy_from_slice(&rgba);
            }
        }
        DrawCommand::FillRect { rect, color } => {
            let rgba = color.to_bytes();
            let stride = surface_width as usize;
            let x0 = rect.x as usize;
            let x1 = x0 + rect.width as usize;
            for row in (rect.y as usize)..(rect.y as usize + rect.height as usize) {
                let start = (row * stride + x0) * 4;
                let end = (row * stride + x1) * 4;
                for px in fb[start..end].chunks_exact_mut(4) {
                    px.copy_from_slice(&rgba);
                }
            }
        }
    }
}
