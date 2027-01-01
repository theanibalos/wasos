//! Implementación de `MediaAbiBridge` para los hostcalls `media_*` del guest.

use super::{MediaPlaybackSlot, MediaPlaybackState};
use std::collections::VecDeque;
use wasos_protocol::{
    BlockError, MediaAbiBridge, MediaAbiFrameMeta, MediaAbiInfo, MediaError, MediaFrameLeaseId,
    MediaGeneration, MediaPollStatus, MediaStreamState, MediaTrackKind, NavGeneration, SessionId,
    VerifiedOrigin,
};

pub(in crate::host) struct HostMediaAbiBridge<'a> {
    pub(in crate::host) host: &'a crate::Host,
    pub(in crate::host) binding: Result<(VerifiedOrigin, NavGeneration), BlockError>,
    pub(in crate::host) playback: &'a mut MediaPlaybackState,
}

impl HostMediaAbiBridge<'_> {
    fn resolve_open(&self, session: SessionId, open_handle: u64) -> Result<u64, MediaError> {
        let (owner, pb_id) = self
            .playback
            .open_handles
            .get(&open_handle)
            .copied()
            .ok_or(MediaError::DecoderNotFound)?;
        if owner != session {
            return Err(MediaError::WrongOwner);
        }
        Ok(pb_id)
    }
}

impl MediaAbiBridge for HostMediaAbiBridge<'_> {
    fn open(&mut self, session: SessionId, source_handle: u64) -> Result<u64, MediaError> {
        let grant = self
            .playback
            .sources
            .get(&source_handle)
            .copied()
            .ok_or(MediaError::InvalidLease)?;
        if grant.revoked || grant.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if let Ok((_, cur_gen)) = &self.binding
            && grant.nav_generation.0 != 0
            && grant.nav_generation != *cur_gen
        {
            return Err(MediaError::StaleGeneration);
        }
        if !self.playback.slots.contains_key(&grant.playback_id) {
            return Err(MediaError::DecoderNotFound);
        }
        let open_id = self.playback.next_open_token;
        self.playback.next_open_token = self.playback.next_open_token.checked_add(1).unwrap_or(1);
        self.playback
            .open_handles
            .insert(open_id, (session, grant.playback_id));
        Ok(open_id)
    }

    fn open_file(
        &mut self,
        session: SessionId,
        file: wasos_protocol::FileHandle,
    ) -> Result<u64, MediaError> {
        const MAX_OPEN_MEDIA_SLOTS_PER_SESSION: usize = 4;
        const MAX_OPEN_MEDIA_SLOTS_TOTAL: usize = 16;

        let nav_gen = match &self.binding {
            Ok((_, g)) => *g,
            Err(BlockError::Unavailable) => NavGeneration(0),
            Err(_) => return Err(MediaError::StaleGeneration),
        };
        let session_count = self
            .playback
            .slots
            .values()
            .filter(|s| s.owner == session)
            .count();
        if session_count >= MAX_OPEN_MEDIA_SLOTS_PER_SESSION
            || self.playback.slots.len() >= MAX_OPEN_MEDIA_SLOTS_TOTAL
        {
            return Err(MediaError::QuotaExceeded);
        }
        let pb_id = self.playback.next_id;
        self.playback.next_id = self.playback.next_id.checked_add(1).unwrap_or(1);
        let open_id = self.playback.next_open_token;
        self.playback.next_open_token = self.playback.next_open_token.checked_add(1).unwrap_or(1);
        self.playback.slots.insert(
            pb_id,
            MediaPlaybackSlot {
                owner: session,
                state: MediaStreamState::Opening,
                generation: MediaGeneration(1),
                nav_generation: nav_gen,
                position_ms: 0,
                clock_ms: 0,
                paused: false,
                volume_pct: 100,
                width: 0,
                height: 0,
                duration_ms: None,
                audio_format: None,
                audio_stream: None,
                plane_handles: None,
                preview_handles: None,
                guest_renders_video: false,
                fixture: None,
                last_presented_pts_ms: None,
                pending_video: VecDeque::new(),
                pending_video_bytes: 0,
                pending_audio: VecDeque::new(),
                pending_audio_bytes: 0,
                frames_presented: 0,
                frames_dropped_late: 0,
                stale_outputs_rejected: 0,
                video_bytes_copied: 0,
                audio_bytes_copied: 0,
                guest_lease: None,
                last_leased_pts_ms: None,
                next_guest_lease_id: 1,
                remote: None,
                hls: None,
                source_file: Some(file),
            },
        );
        self.playback.open_handles.insert(open_id, (session, pb_id));
        self.playback
            .dirty_opens
            .push((pb_id, session, nav_gen, file));
        Ok(open_id)
    }

    fn open_url(&mut self, session: SessionId, url: &str) -> Result<u64, MediaError> {
        const MAX_OPEN_MEDIA_SLOTS_PER_SESSION: usize = 4;
        const MAX_OPEN_MEDIA_SLOTS_TOTAL: usize = 16;

        let (origin, nav_gen) = self
            .binding
            .as_ref()
            .map_err(|_| MediaError::StaleGeneration)?;
        let nav_gen = *nav_gen;
        super::streaming::authorize_url(
            self.host.public_enabled(session, nav_gen),
            origin,
            self.host.session_egress_mode(session),
            url,
        )?;
        if self.host.net.borrow().is_none() || self.host.https.borrow().is_none() {
            return Err(MediaError::Unavailable);
        }
        if self.playback.dirty_url_opens.len() >= 16 {
            return Err(MediaError::QuotaExceeded);
        }
        let session_count = self
            .playback
            .slots
            .values()
            .filter(|s| s.owner == session)
            .count();
        if session_count >= MAX_OPEN_MEDIA_SLOTS_PER_SESSION
            || self.playback.slots.len() >= MAX_OPEN_MEDIA_SLOTS_TOTAL
        {
            return Err(MediaError::QuotaExceeded);
        }
        let pb_id = self.playback.next_id;
        self.playback.next_id = self.playback.next_id.checked_add(1).unwrap_or(1);
        let open_id = self.playback.next_open_token;
        self.playback.next_open_token = self.playback.next_open_token.checked_add(1).unwrap_or(1);
        self.playback.slots.insert(
            pb_id,
            MediaPlaybackSlot {
                owner: session,
                state: MediaStreamState::Opening,
                generation: MediaGeneration(1),
                nav_generation: nav_gen,
                position_ms: 0,
                clock_ms: 0,
                paused: false,
                volume_pct: 100,
                width: 0,
                height: 0,
                duration_ms: None,
                audio_format: None,
                audio_stream: None,
                plane_handles: None,
                preview_handles: None,
                guest_renders_video: false,
                fixture: None,
                last_presented_pts_ms: None,
                pending_video: VecDeque::new(),
                pending_video_bytes: 0,
                pending_audio: VecDeque::new(),
                pending_audio_bytes: 0,
                frames_presented: 0,
                frames_dropped_late: 0,
                stale_outputs_rejected: 0,
                video_bytes_copied: 0,
                audio_bytes_copied: 0,
                guest_lease: None,
                last_leased_pts_ms: None,
                next_guest_lease_id: 1,
                remote: None,
                hls: None,
                source_file: None,
            },
        );
        self.playback.open_handles.insert(open_id, (session, pb_id));
        self.playback
            .dirty_url_opens
            .push((pb_id, session, nav_gen, url.to_owned()));
        Ok(open_id)
    }

    fn decode_image(
        &mut self,
        session: SessionId,
        encoded: &[u8],
        w: u32,
        h: u32,
    ) -> Result<(u32, u32, Vec<u8>), MediaError> {
        let media = self.host.media.borrow();
        let decoder = media.as_ref().ok_or(MediaError::Unavailable)?.1.as_ref();
        super::images::decode(&mut self.playback.images, session, decoder, encoded, w, h)
    }

    fn info(&self, session: SessionId, handle: u64) -> Result<MediaAbiInfo, MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.state == MediaStreamState::Failed {
            return Err(MediaError::Unsupported);
        }
        let (sample_rate_hz, channels) = slot
            .audio_format
            .map_or((0, 0), |f| (f.sample_rate_hz, f.channels as u32));
        Ok(MediaAbiInfo {
            state: slot.state,
            has_video: slot.plane_handles.is_some(),
            has_audio: slot.audio_format.is_some(),
            eof: slot.state == MediaStreamState::Ended,
            width: slot.width,
            height: slot.height,
            sample_rate_hz,
            channels,
            position_ms: slot.clock_ms,
            duration_ms: slot.duration_ms,
            generation: slot.generation,
        })
    }

    fn set_paused(
        &mut self,
        session: SessionId,
        handle: u64,
        paused: bool,
    ) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.state == MediaStreamState::Opening {
            slot.paused = paused;
            return Ok(());
        }
        if slot.paused != paused {
            slot.position_ms = slot.clock_ms;
            self.playback.dirty_pauses.push((pb_id, paused));
        }
        slot.paused = paused;
        slot.state = if paused {
            MediaStreamState::Paused
        } else {
            MediaStreamState::Playing
        };
        Ok(())
    }

    fn video_planes(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<Option<wasos_protocol::MediaAbiVideoPlanes>, MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.state == MediaStreamState::Failed {
            return Err(MediaError::Unsupported);
        }
        if slot.state == MediaStreamState::Opening {
            return Ok(None);
        }
        let Some([y, u, v]) = slot.plane_handles else {
            return Err(MediaError::InvalidState);
        };
        slot.guest_renders_video = true;
        if let Some(preview) = slot.preview_handles.take() {
            self.playback
                .dirty_preview_releases
                .push((session, preview));
        }
        Ok(Some(wasos_protocol::MediaAbiVideoPlanes {
            y_handle: y.0,
            u_handle: u.0,
            v_handle: v.0,
            width: slot.width,
            height: slot.height,
        }))
    }

    fn set_volume(
        &mut self,
        session: SessionId,
        handle: u64,
        volume_pct: u8,
    ) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        slot.volume_pct = volume_pct.min(100);
        Ok(())
    }

    fn seek(
        &mut self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
    ) -> Result<MediaGeneration, MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.hls.is_some() {
            return Err(MediaError::Unsupported);
        }
        if slot.state == MediaStreamState::Opening {
            return Err(MediaError::InvalidState);
        }
        slot.generation = slot.generation.next();
        slot.position_ms = position_ms;
        slot.clock_ms = position_ms;
        slot.last_presented_pts_ms = None;
        slot.last_leased_pts_ms = None;
        slot.guest_lease = None;
        slot.pending_video.clear();
        slot.pending_video_bytes = 0;
        slot.pending_audio.clear();
        slot.pending_audio_bytes = 0;
        slot.state = if slot.paused {
            MediaStreamState::Paused
        } else {
            MediaStreamState::Playing
        };
        let next_gen = slot.generation;
        if !self.playback.dirty_seeks.contains(&pb_id) {
            self.playback.dirty_seeks.push(pb_id);
        }
        Ok(next_gen)
    }

    fn poll_frame(
        &mut self,
        session: SessionId,
        handle: u64,
    ) -> Result<MediaAbiFrameMeta, MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.state == MediaStreamState::Failed {
            return Err(MediaError::Unsupported);
        }
        if slot.state == MediaStreamState::Opening {
            return Ok(MediaAbiFrameMeta {
                lease_id: MediaFrameLeaseId(0),
                pts_ms: 0,
                generation: slot.generation,
                kind: MediaTrackKind::Video,
                status: MediaPollStatus::Pending,
            });
        }
        if slot.state == MediaStreamState::Ended {
            return Ok(MediaAbiFrameMeta {
                lease_id: MediaFrameLeaseId(0),
                pts_ms: slot.clock_ms,
                generation: slot.generation,
                kind: MediaTrackKind::Video,
                status: MediaPollStatus::Eof,
            });
        }
        if slot.guest_lease.is_none()
            && let Some(pts_ms) = slot.last_presented_pts_ms
            && slot.last_leased_pts_ms != Some(pts_ms)
        {
            let lease_id = MediaFrameLeaseId(slot.next_guest_lease_id);
            slot.next_guest_lease_id = slot.next_guest_lease_id.wrapping_add(1).max(1);
            slot.guest_lease = Some((lease_id, slot.generation));
            slot.last_leased_pts_ms = Some(pts_ms);
            return Ok(MediaAbiFrameMeta {
                lease_id,
                pts_ms,
                generation: slot.generation,
                kind: MediaTrackKind::Video,
                status: MediaPollStatus::Ready,
            });
        }
        Ok(MediaAbiFrameMeta {
            lease_id: MediaFrameLeaseId(0),
            pts_ms: slot.clock_ms,
            generation: slot.generation,
            kind: MediaTrackKind::Video,
            status: MediaPollStatus::Pending,
        })
    }

    fn release_frame(
        &mut self,
        session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        let slot = self
            .playback
            .slots
            .get_mut(&pb_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if generation != slot.generation {
            return Err(MediaError::StaleGeneration);
        }
        let Some((active_id, active_gen)) = slot.guest_lease else {
            return Err(MediaError::LeaseAlreadyReleased);
        };
        if active_gen != generation {
            return Err(MediaError::StaleGeneration);
        }
        if active_id != lease_id {
            return Err(MediaError::InvalidLease);
        }
        slot.guest_lease = None;
        Ok(())
    }

    fn close(&mut self, session: SessionId, handle: u64) -> Result<(), MediaError> {
        let pb_id = self.resolve_open(session, handle)?;
        self.playback.open_handles.remove(&handle);
        if let Some(removed) = self.playback.slots.remove(&pb_id) {
            self.playback.dirty_closes.push(removed);
        }
        Ok(())
    }
}
