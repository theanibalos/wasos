//! Control de reproducción multimedia, reloj A/V, planos GPU YUV y limpieza.

use super::{
    DecodedAudioFrame, DecodedVideoFrame, MEDIA_PLAYBACK_AUDIO_RING_BYTES,
    MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES, MEDIA_PLAYBACK_MAX_PENDING_VIDEO,
    MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES, MediaPlaybackSlot, MediaPlaybackSnapshot,
    MediaPlaybackStats, MediaSourceGrant,
};
use crate::host::Host;
use std::collections::VecDeque;
use wasos_protocol::{
    AudioFormat, GpuBufferUsage, GpuHandle, GpuPipelineDesc, GpuTextureDesc, GpuTextureFormat,
    GpuVertexLayout, MediaError, MediaGeneration, MediaLimits, MediaPixelFormat, MediaStreamState,
    NavGeneration, SessionId,
};

const WGSL_MEDIA_YUV: &str = "@group(0) @binding(0) var y: texture_2d<f32>; @group(0) @binding(1) var u: texture_2d<f32>; @group(0) @binding(2) var v: texture_2d<f32>; @group(0) @binding(3) var smp: sampler; struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f }; @vertex fn vs_main(@location(0) p: vec3f) -> VOut { var o: VOut; o.pos = vec4f(p, 1.); o.uv = vec2f((p.x + 1.) * 0.5, (1. - p.y) * 0.5); return o; } @fragment fn fs_main(i: VOut) -> @location(0) vec4f { let l = textureSample(y, smp, i.uv).r; let cb = textureSample(u, smp, i.uv).r - 0.5; let cr = textureSample(v, smp, i.uv).r - 0.5; return vec4f(l + 1.402 * cr, l - 0.344136 * cb - 0.714136 * cr, l + 1.772 * cb, 1.); }";
const MEDIA_QUAD_VERTS: [f32; 18] = [
    -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    3.0, -1.0, 0.0, 0.0, 0.0, 0.0, //
    -1.0, 3.0, 0.0, 0.0, 0.0, 0.0, //
];

fn scale_pcm_f32le(bytes: &[u8], volume_pct: u8) -> Vec<u8> {
    if volume_pct >= 100 {
        return bytes.to_vec();
    }
    let gain = (volume_pct as f32) / 100.0;
    let mut out = bytes.to_vec();
    for chunk in out.chunks_exact_mut(4) {
        let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let scaled = if volume_pct == 0 { 0.0 } else { s * gain };
        chunk.copy_from_slice(&scaled.to_le_bytes());
    }
    out
}

impl Host {
    pub fn media_playback_open(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        width: u32,
        height: u32,
        audio_format: Option<AudioFormat>,
    ) -> Result<u64, MediaError> {
        if !self.has_media_backend() {
            return Err(MediaError::Unavailable);
        }
        if nav_gen.0 != 0 && self.nav.borrow().is_some() {
            self.nav_validate_generation(session, nav_gen)
                .map_err(|_| MediaError::StaleGeneration)?;
        }
        let has_video = width > 0 || height > 0;
        if !has_video && audio_format.is_none() {
            return Err(MediaError::InvalidConfig);
        }
        if has_video {
            MediaLimits::default().validate_frame_bytes(
                width,
                height,
                MediaPixelFormat::Yuv420p,
            )?;
        }

        let plane_handles = if has_video {
            let mut gpu = self.gpu.borrow_mut();
            let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
            let bridge = backend.as_bridge_mut();
            let y_desc = GpuTextureDesc {
                width,
                height,
                format: GpuTextureFormat::R8Unorm,
            };
            let uv_desc = GpuTextureDesc {
                width: width / 2,
                height: height / 2,
                format: GpuTextureFormat::R8Unorm,
            };
            let y = bridge
                .create_texture(session, y_desc)
                .map_err(|_| MediaError::QuotaExceeded)?;
            let u = match bridge.create_texture(session, uv_desc) {
                Ok(h) => h,
                Err(_) => {
                    let _ = bridge.destroy_handle(session, y);
                    return Err(MediaError::QuotaExceeded);
                }
            };
            let v = match bridge.create_texture(session, uv_desc) {
                Ok(h) => h,
                Err(_) => {
                    let _ = bridge.destroy_handle(session, y);
                    let _ = bridge.destroy_handle(session, u);
                    return Err(MediaError::QuotaExceeded);
                }
            };
            Some([y, u, v])
        } else {
            None
        };

        let audio_stream = if let Some(fmt) = audio_format {
            let mut audio = self.audio.borrow_mut();
            let Some((_, backend)) = audio.as_mut() else {
                drop(audio);
                if let Some(handles) = plane_handles {
                    self.destroy_plane_handles(session, handles);
                }
                return Err(MediaError::Unavailable);
            };
            match backend
                .as_bridge_mut()
                .open_stream(session, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
            {
                Ok(stream) => Some(stream),
                Err(_) => {
                    drop(audio);
                    if let Some(handles) = plane_handles {
                        self.destroy_plane_handles(session, handles);
                    }
                    return Err(MediaError::QuotaExceeded);
                }
            }
        } else {
            None
        };

        let mut pb = self.media_playback.borrow_mut();
        let id = pb.next_id;
        pb.next_id = pb.next_id.checked_add(1).unwrap_or(1);
        pb.slots.insert(
            id,
            MediaPlaybackSlot {
                owner: session,
                state: MediaStreamState::Ready,
                generation: MediaGeneration(1),
                nav_generation: nav_gen,
                position_ms: 0,
                clock_ms: 0,
                paused: false,
                volume_pct: 100,
                width,
                height,
                duration_ms: None,
                audio_format,
                audio_stream,
                plane_handles,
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
                source_file: None,
            },
        );
        Ok(id)
    }

    pub fn media_playback_set_paused(
        &self,
        session: SessionId,
        handle: u64,
        paused: bool,
    ) -> Result<(), MediaError> {
        let changed = {
            let mut pb = self.media_playback.borrow_mut();
            let slot = pb
                .slots
                .get_mut(&handle)
                .ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            let changed = slot.paused != paused;
            if changed {
                slot.position_ms = slot.clock_ms;
            }
            slot.paused = paused;
            slot.state = if paused {
                MediaStreamState::Paused
            } else {
                MediaStreamState::Playing
            };
            changed
        };
        if changed {
            self.apply_playback_pause_audio(handle, paused);
        }
        Ok(())
    }

    fn apply_playback_pause_audio(&self, pb_id: u64, paused: bool) {
        let (owner, fmt, old_stream, position_ms, has_fixture) = {
            let pb = self.media_playback.borrow();
            let Some(slot) = pb.slots.get(&pb_id) else {
                return;
            };
            (
                slot.owner,
                slot.audio_format,
                slot.audio_stream,
                slot.position_ms,
                slot.fixture.is_some(),
            )
        };
        let Some(fmt) = fmt else {
            return;
        };
        let new_stream = if paused {
            if let Some(old) = old_stream
                && let Ok(mut audio) = self.audio.try_borrow_mut()
                && let Some((_, backend)) = audio.as_mut()
            {
                let _ = backend.as_bridge_mut().close_stream(owner, old);
            }
            None
        } else {
            let mut audio = self.audio.borrow_mut();
            if let Some((_, backend)) = audio.as_mut() {
                let bridge = backend.as_bridge_mut();
                if let Some(old) = old_stream {
                    let _ = bridge.close_stream(owner, old);
                }
                bridge
                    .open_stream(owner, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
                    .ok()
            } else {
                None
            }
        };
        if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id) {
            slot.audio_stream = new_stream;
        }
        if !paused && has_fixture {
            let _ = self.reopen_fixture_for_seek(owner, pb_id, position_ms);
        }
    }

    pub fn media_playback_set_volume(
        &self,
        session: SessionId,
        handle: u64,
        volume_pct: u8,
    ) -> Result<(), MediaError> {
        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get_mut(&handle)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        slot.volume_pct = volume_pct.min(100);
        Ok(())
    }

    pub fn media_playback_seek(
        &self,
        session: SessionId,
        handle: u64,
        position_ms: u64,
    ) -> Result<MediaGeneration, MediaError> {
        let (audio_format, old_stream) = {
            let pb = self.media_playback.borrow();
            let slot = pb.slots.get(&handle).ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            (slot.audio_format, slot.audio_stream)
        };

        let new_stream = if let Some(fmt) = audio_format {
            let mut audio = self.audio.borrow_mut();
            if let Some((_, backend)) = audio.as_mut() {
                let bridge = backend.as_bridge_mut();
                if let Some(old) = old_stream {
                    let _ = bridge.close_stream(session, old);
                }
                Some(
                    bridge
                        .open_stream(session, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
                        .map_err(|_| MediaError::QuotaExceeded)?,
                )
            } else {
                None
            }
        } else {
            None
        };

        let (new_gen, has_fixture) = {
            let mut pb = self.media_playback.borrow_mut();
            let slot = pb
                .slots
                .get_mut(&handle)
                .ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            slot.generation = slot.generation.next();
            slot.position_ms = position_ms;
            slot.clock_ms = position_ms;
            slot.audio_stream = new_stream;
            slot.last_presented_pts_ms = None;
            slot.pending_video.clear();
            slot.pending_video_bytes = 0;
            slot.pending_audio.clear();
            slot.pending_audio_bytes = 0;
            slot.state = if slot.paused {
                MediaStreamState::Paused
            } else {
                MediaStreamState::Playing
            };
            (slot.generation, slot.fixture.is_some())
        };
        if has_fixture {
            self.reopen_fixture_for_seek(session, handle, position_ms)?;
        }
        Ok(new_gen)
    }

    pub fn media_playback_submit_video(
        &self,
        session: SessionId,
        handle: u64,
        generation: MediaGeneration,
        nav_gen: NavGeneration,
        frame: DecodedVideoFrame,
    ) -> Result<(), MediaError> {
        frame.meta.validate(&MediaLimits::default())?;
        if frame.meta.format != MediaPixelFormat::Yuv420p {
            return Err(MediaError::Unsupported);
        }
        if frame.data.len() != frame.meta.lease.capacity_bytes {
            return Err(MediaError::InvalidRange);
        }

        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get_mut(&handle)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if generation != slot.generation || nav_gen != slot.nav_generation {
            slot.stale_outputs_rejected = slot.stale_outputs_rejected.saturating_add(1);
            return Err(MediaError::StaleGeneration);
        }
        if slot.width != frame.meta.width || slot.height != frame.meta.height {
            return Err(MediaError::InvalidDimensions);
        }
        if slot.pending_video.len() >= MEDIA_PLAYBACK_MAX_PENDING_VIDEO {
            return Err(MediaError::BufferFull);
        }
        let next_bytes = slot
            .pending_video_bytes
            .checked_add(frame.data.len())
            .ok_or(MediaError::BufferFull)?;
        if next_bytes > MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES {
            return Err(MediaError::BufferFull);
        }
        slot.pending_video_bytes = next_bytes;
        let pts_ms = frame.meta.pts_ms;
        let insert_at = slot
            .pending_video
            .iter()
            .position(|existing| existing.meta.pts_ms > pts_ms)
            .unwrap_or(slot.pending_video.len());
        slot.pending_video.insert(insert_at, frame);
        Ok(())
    }

    pub fn media_playback_submit_audio(
        &self,
        session: SessionId,
        handle: u64,
        generation: MediaGeneration,
        nav_gen: NavGeneration,
        chunk: DecodedAudioFrame,
    ) -> Result<(), MediaError> {
        chunk.meta.validate(&MediaLimits::default())?;
        if chunk.data.len() != chunk.meta.byte_len {
            return Err(MediaError::InvalidPacket);
        }

        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get_mut(&handle)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if generation != slot.generation || nav_gen != slot.nav_generation {
            slot.stale_outputs_rejected = slot.stale_outputs_rejected.saturating_add(1);
            return Err(MediaError::StaleGeneration);
        }
        if slot.audio_format != Some(chunk.meta.format) {
            return Err(MediaError::InvalidConfig);
        }
        let next_bytes = slot
            .pending_audio_bytes
            .checked_add(chunk.data.len())
            .ok_or(MediaError::BufferFull)?;
        if next_bytes > MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES {
            return Err(MediaError::BufferFull);
        }
        slot.pending_audio_bytes = next_bytes;
        slot.pending_audio.push_back(chunk.data);
        Ok(())
    }

    pub fn media_playback_tick(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<MediaPlaybackSnapshot, MediaError> {
        let (paused, nav_gen, position_ms, audio_stream, plane_handles) = {
            let pb = self.media_playback.borrow();
            let slot = pb.slots.get(&handle).ok_or(MediaError::DecoderNotFound)?;
            if slot.owner != session {
                return Err(MediaError::WrongOwner);
            }
            (
                slot.paused,
                slot.nav_generation,
                slot.position_ms,
                slot.audio_stream,
                slot.plane_handles,
            )
        };

        if nav_gen.0 != 0
            && self.nav.borrow().is_some()
            && self.nav_validate_generation(session, nav_gen).is_err()
        {
            let _ = self.media_playback_close(session, handle);
            return Err(MediaError::StaleGeneration);
        }

        if paused {
            return self.media_playback_info(session, handle);
        }

        // Volcar audio pendiente al anillo acotado y leer el reloj real de muestras PCM.
        let mut copied_audio = 0u64;
        let mut audio_clock = position_ms;
        if let Some(stream) = audio_stream {
            let (bpf, volume_pct, mut chunks) = {
                let mut pb = self.media_playback.borrow_mut();
                let slot = pb
                    .slots
                    .get_mut(&handle)
                    .ok_or(MediaError::DecoderNotFound)?;
                let bpf = slot.audio_format.map_or(1, |f| f.bytes_per_frame());
                let volume_pct = slot.volume_pct;
                let taken = std::mem::take(&mut slot.pending_audio);
                slot.pending_audio_bytes = 0;
                (bpf, volume_pct, taken)
            };
            let mut kept = VecDeque::new();
            let mut kept_bytes = 0usize;
            if let Some((_, backend)) = self.audio.borrow_mut().as_mut() {
                let bridge = backend.as_bridge_mut();
                while let Some(pcm) = chunks.pop_front() {
                    if !kept.is_empty() {
                        kept_bytes += pcm.len();
                        kept.push_back(pcm);
                        continue;
                    }
                    let out = if volume_pct < 100 {
                        scale_pcm_f32le(&pcm, volume_pct)
                    } else {
                        pcm.clone()
                    };
                    match bridge.write_pcm(session, stream, &out) {
                        Ok(written_frames) => {
                            let written_bytes = written_frames.saturating_mul(bpf).min(pcm.len());
                            copied_audio = copied_audio.saturating_add(written_bytes as u64);
                            if written_bytes < pcm.len() {
                                let rem = pcm[written_bytes..].to_vec();
                                kept_bytes += rem.len();
                                kept.push_back(rem);
                            }
                        }
                        Err(_) => {
                            kept_bytes += pcm.len();
                            kept.push_back(pcm);
                        }
                    }
                }
                if let Ok(ms) = bridge.clock_ms(session, stream) {
                    audio_clock = position_ms.saturating_add(ms);
                }
            } else {
                for pcm in chunks {
                    kept_bytes += pcm.len();
                    kept.push_back(pcm);
                }
            }
            let mut pb = self.media_playback.borrow_mut();
            if let Some(slot) = pb.slots.get_mut(&handle) {
                // Reinsertar los fragmentos que no cupieron respetando orden FIFO.
                for prev in slot.pending_audio.drain(..) {
                    kept_bytes += prev.len();
                    kept.push_back(prev);
                }
                slot.pending_audio = kept;
                slot.pending_audio_bytes = kept_bytes;
                slot.audio_bytes_copied = slot.audio_bytes_copied.saturating_add(copied_audio);
                slot.clock_ms = audio_clock;
                if slot.plane_handles.is_none()
                    && slot.state == MediaStreamState::Ready
                    && (copied_audio > 0 || audio_clock > position_ms)
                {
                    slot.state = MediaStreamState::Playing;
                }
            }
        }

        // Elegir el último frame cuyo `pts_ms` ya llegó según el reloj PCM.
        let (due_frame, dropped) = {
            let mut pb = self.media_playback.borrow_mut();
            let slot = pb
                .slots
                .get_mut(&handle)
                .ok_or(MediaError::DecoderNotFound)?;
            let mut due: Option<DecodedVideoFrame> = None;
            let mut dropped = 0u64;
            while let Some(front) = slot.pending_video.front() {
                if front.meta.pts_ms > slot.clock_ms {
                    break;
                }
                let next = slot.pending_video.pop_front().unwrap();
                slot.pending_video_bytes = slot.pending_video_bytes.saturating_sub(next.data.len());
                if due.is_some() {
                    dropped = dropped.saturating_add(1);
                }
                due = Some(next);
            }
            slot.frames_dropped_late = slot.frames_dropped_late.saturating_add(dropped);
            (due, dropped)
        };
        let _ = dropped;

        if let (Some(frame), Some(handles)) = (due_frame, plane_handles) {
            let copied = self.upload_yuv_planes(session, handles, &frame)?;
            let mut pb = self.media_playback.borrow_mut();
            if let Some(slot) = pb.slots.get_mut(&handle) {
                slot.last_presented_pts_ms = Some(frame.meta.pts_ms);
                slot.frames_presented = slot.frames_presented.saturating_add(1);
                slot.video_bytes_copied = slot.video_bytes_copied.saturating_add(copied as u64);
                slot.state = MediaStreamState::Playing;
            }
        }

        let preview = self
            .media_playback
            .borrow()
            .slots
            .get(&handle)
            .and_then(|s| {
                (!s.guest_renders_video)
                    .then_some(())
                    .and(s.last_presented_pts_ms)
                    .and(s.preview_handles)
            });
        if let Some([_shader, vbuf, pipeline]) = preview {
            let _ = self.submit_media_preview(session, pipeline, vbuf);
        }

        self.media_playback_info(session, handle)
    }

    pub fn media_playback_info(
        &self,
        session: SessionId,
        handle: u64,
    ) -> Result<MediaPlaybackSnapshot, MediaError> {
        let pb = self.media_playback.borrow();
        let slot = pb.slots.get(&handle).ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        Ok(slot.snapshot())
    }

    pub fn media_playback_stats(&self) -> MediaPlaybackStats {
        self.media_playback.borrow().stats()
    }

    /// Concede al guest una referencia opaca a un playback ya autorizado por el host.
    pub fn media_grant_source(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        playback_id: u64,
    ) -> Result<u64, MediaError> {
        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get(&playback_id)
            .ok_or(MediaError::DecoderNotFound)?;
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if slot.nav_generation != nav_gen {
            return Err(MediaError::StaleGeneration);
        }
        let token = pb.next_source_token;
        pb.next_source_token = pb.next_source_token.checked_add(1).unwrap_or(1);
        pb.sources.insert(
            token,
            MediaSourceGrant {
                owner: session,
                nav_generation: nav_gen,
                playback_id,
                revoked: false,
            },
        );
        Ok(token)
    }

    pub fn media_revoke_source(&self, session: SessionId, source_handle: u64) -> bool {
        let playback_to_close = {
            let mut pb = self.media_playback.borrow_mut();
            let Some(grant) = pb.sources.get_mut(&source_handle) else {
                return false;
            };
            if grant.owner != session {
                return false;
            }
            grant.revoked = true;
            let pb_id = grant.playback_id;
            pb.open_handles
                .retain(|_, (owner, id)| !(*owner == session && *id == pb_id));
            pb.slots.remove(&pb_id)
        };
        if let Some(slot) = playback_to_close {
            self.release_playback_resources(slot);
        }
        true
    }

    pub fn media_has_active_gpu_playback(&self, session: SessionId) -> bool {
        self.media_playback.borrow().slots.values().any(|s| {
            s.owner == session
                && !s.guest_renders_video
                && s.preview_handles.is_some()
                && s.last_presented_pts_ms.is_some()
        })
    }

    pub fn media_active_presented_frames(&self, session: SessionId) -> u64 {
        self.media_playback
            .borrow()
            .slots
            .values()
            .filter(|s| s.owner == session && !s.guest_renders_video && s.preview_handles.is_some())
            .fold(0u64, |acc, s| acc.saturating_add(s.frames_presented))
    }

    pub fn media_has_active_playback(&self, session: SessionId) -> bool {
        self.media_playback
            .borrow()
            .slots
            .values()
            .any(|s| s.owner == session && s.state == MediaStreamState::Playing)
    }

    pub fn media_active_video_dimensions(&self, session: SessionId) -> Option<(u32, u32)> {
        self.media_playback.borrow().slots.values().find_map(|s| {
            (s.owner == session
                && !s.guest_renders_video
                && s.preview_handles.is_some()
                && s.last_presented_pts_ms.is_some()
                && s.width > 0
                && s.height > 0)
                .then_some((s.width, s.height))
        })
    }

    /// Abre una muestra MP4 local de laboratorio en solo lectura para la sesión indicada,
    /// lanza el auxiliar nativo confinado, conecta los planos YUV `R8Unorm` con un pipeline
    /// del host y concede una referencia opaca al guest (`(playback_id, source_token)`).

    pub(super) fn create_media_preview_pipeline(
        &self,
        session: SessionId,
        planes: [GpuHandle; 3],
    ) -> Result<[GpuHandle; 3], MediaError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
        let bridge = backend.as_bridge_mut();
        let shader = bridge
            .create_shader(session, WGSL_MEDIA_YUV)
            .map_err(|_| MediaError::Crashed)?;
        let vbytes: Vec<u8> = MEDIA_QUAD_VERTS
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let vbuf = match bridge.create_buffer(session, GpuBufferUsage::Vertex, vbytes.len()) {
            Ok(h) => h,
            Err(_) => {
                let _ = bridge.destroy_handle(session, shader);
                return Err(MediaError::QuotaExceeded);
            }
        };
        if bridge.write_buffer(session, vbuf, 0, &vbytes).is_err() {
            let _ = bridge.destroy_handle(session, vbuf);
            let _ = bridge.destroy_handle(session, shader);
            return Err(MediaError::Crashed);
        }
        let desc = GpuPipelineDesc {
            shader,
            vertex_layout: GpuVertexLayout::Pos3Color3,
            depth_test: false,
            cull_back: false,
            alpha_blend: false,
            line_list: false,
        };
        let pipeline = match bridge.create_texture_pipeline(session, desc, &planes) {
            Ok(h) => h,
            Err(_) => {
                let _ = bridge.destroy_handle(session, vbuf);
                let _ = bridge.destroy_handle(session, shader);
                return Err(MediaError::Crashed);
            }
        };
        Ok([shader, vbuf, pipeline])
    }

    pub(super) fn submit_media_preview(
        &self,
        session: SessionId,
        pipeline: GpuHandle,
        vbuf: GpuHandle,
    ) -> Result<(), MediaError> {
        let mut cmds = [0u8; 23];
        cmds[0] = 2; // SetPipeline
        cmds[1..5].copy_from_slice(&pipeline.0.to_le_bytes());
        cmds[5] = 3; // SetVertexBuffer
        cmds[6..10].copy_from_slice(&0u32.to_le_bytes());
        cmds[10..14].copy_from_slice(&vbuf.0.to_le_bytes());
        cmds[14] = 6; // Draw
        cmds[15..19].copy_from_slice(&3u32.to_le_bytes());
        cmds[19..23].copy_from_slice(&0u32.to_le_bytes());
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
        backend
            .as_bridge_mut()
            .submit_commands(session, &cmds)
            .map_err(|_| MediaError::Crashed)
    }

    pub(in crate::host) fn revoke_media_for_file(&self, handle: wasos_protocol::FileHandle) {
        let removed_slots = {
            let mut pb = self.media_playback.borrow_mut();
            let doomed: Vec<u64> = pb
                .slots
                .iter()
                .filter_map(|(&id, slot)| (slot.source_file == Some(handle)).then_some(id))
                .collect();
            pb.dirty_opens.retain(|(_, _, _, fh)| *fh != handle);
            if doomed.is_empty() {
                return;
            }
            pb.open_handles.retain(|_, (_, pid)| !doomed.contains(pid));
            let mut slots = Vec::with_capacity(doomed.len());
            for id in doomed {
                if let Some(slot) = pb.slots.remove(&id) {
                    slots.push(slot);
                }
            }
            slots
        };
        for slot in removed_slots {
            self.release_playback_resources(slot);
        }
    }

    pub(in crate::host) fn drain_media_abi_dirty(&self) {
        let revoked_files = std::mem::take(&mut self.fs_picker.borrow_mut().revoked_files);
        for fh in revoked_files {
            self.revoke_media_for_file(fh);
        }
        let (closes, opens, seeks, pauses, preview_releases) = {
            let mut pb = self.media_playback.borrow_mut();
            (
                std::mem::take(&mut pb.dirty_closes),
                std::mem::take(&mut pb.dirty_opens),
                std::mem::take(&mut pb.dirty_seeks),
                std::mem::take(&mut pb.dirty_pauses),
                std::mem::take(&mut pb.dirty_preview_releases),
            )
        };
        for (owner, [shader, vbuf, pipeline]) in preview_releases {
            self.destroy_plane_handles(owner, [pipeline, vbuf, shader]);
        }
        for slot in closes {
            self.release_playback_resources(slot);
        }
        let async_open = self.media_playback.borrow().async_media_open;
        if async_open && !opens.is_empty() {
            for (pb_id, session, nav_gen, file_handle) in opens {
                let still_opening = self
                    .media_playback
                    .borrow()
                    .slots
                    .get(&pb_id)
                    .is_some_and(|s| s.owner == session && s.state == MediaStreamState::Opening);
                if !still_opening {
                    continue;
                }
                // Desacoplar el sondeo inicial del descriptor del hilo SDL (UI01):
                // si el archivo no existe o el helper no responde, el fallo no bloquea la ventana.
                let pinned = self
                    .open_fs_pinned_read_for_nav(session, nav_gen, file_handle)
                    .map_err(|_| MediaError::WrongOwner);
                match pinned {
                    Ok((file, file_len)) if file_len > 0 => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        drop(file);
                        let _ = std::thread::Builder::new()
                            .name("wasos-media-open".to_owned())
                            .spawn(move || {
                                let _ = tx.send(Ok(()));
                            });
                        self.media_playback
                            .borrow_mut()
                            .pending_async_opens
                            .push((pb_id, session, rx));
                    }
                    _ => {
                        if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id)
                            && slot.owner == session
                        {
                            slot.state = MediaStreamState::Failed;
                        }
                    }
                }
                let _ = self.open_picked_file_into_slot(pb_id, session, nav_gen, file_handle);
            }
        } else {
            for (pb_id, session, nav_gen, file_handle) in opens {
                let still_opening = self
                    .media_playback
                    .borrow()
                    .slots
                    .get(&pb_id)
                    .is_some_and(|s| s.owner == session && s.state == MediaStreamState::Opening);
                if !still_opening {
                    continue;
                }
                if self
                    .open_picked_file_into_slot(pb_id, session, nav_gen, file_handle)
                    .is_err()
                    && let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id)
                    && slot.owner == session
                {
                    slot.state = MediaStreamState::Failed;
                }
            }
        }
        for (pb_id, paused) in pauses {
            self.apply_playback_pause_audio(pb_id, paused);
        }
        for pb_id in seeks {
            let (owner, fmt, old_stream, position_ms, has_fixture) = {
                let pb = self.media_playback.borrow();
                let Some(slot) = pb.slots.get(&pb_id) else {
                    continue;
                };
                (
                    slot.owner,
                    slot.audio_format,
                    slot.audio_stream,
                    slot.position_ms,
                    slot.fixture.is_some(),
                )
            };
            if let Some(fmt) = fmt {
                let new_stream = {
                    let mut audio = self.audio.borrow_mut();
                    if let Some((_, backend)) = audio.as_mut() {
                        let bridge = backend.as_bridge_mut();
                        if let Some(old) = old_stream {
                            let _ = bridge.close_stream(owner, old);
                        }
                        bridge
                            .open_stream(owner, fmt, MEDIA_PLAYBACK_AUDIO_RING_BYTES)
                            .ok()
                    } else {
                        None
                    }
                };
                if let Some(slot) = self.media_playback.borrow_mut().slots.get_mut(&pb_id) {
                    slot.audio_stream = new_stream;
                }
            }
            if has_fixture {
                let _ = self.reopen_fixture_for_seek(owner, pb_id, position_ms);
            }
        }
    }

    pub fn media_playback_close(&self, session: SessionId, handle: u64) -> Result<(), MediaError> {
        let slot = {
            let mut pb = self.media_playback.borrow_mut();
            let Some(existing) = pb.slots.get(&handle) else {
                return Err(MediaError::DecoderNotFound);
            };
            if existing.owner != session {
                return Err(MediaError::WrongOwner);
            }
            pb.slots.remove(&handle).unwrap()
        };
        self.release_playback_resources(slot);
        Ok(())
    }

    pub(in crate::host) fn invalidate_media_generation(
        &self,
        session: SessionId,
        new_gen: NavGeneration,
    ) {
        let stale: Vec<MediaPlaybackSlot> = {
            let mut pb = self.media_playback.borrow_mut();
            pb.sources
                .retain(|_, g| !(g.owner == session && g.nav_generation != new_gen));
            let ids: Vec<u64> = pb
                .slots
                .iter()
                .filter(|(_, s)| s.owner == session && s.nav_generation != new_gen)
                .map(|(id, _)| *id)
                .collect();
            pb.open_handles
                .retain(|_, (owner, id)| !(*owner == session && ids.contains(id)));
            ids.into_iter()
                .filter_map(|id| pb.slots.remove(&id))
                .collect()
        };
        for slot in stale {
            self.release_playback_resources(slot);
        }
    }

    pub(in crate::host) fn detach_media_audio(&self) {
        if let Ok(mut pb) = self.media_playback.try_borrow_mut() {
            for slot in pb.slots.values_mut() {
                slot.audio_stream = None;
                slot.pending_audio.clear();
                slot.pending_audio_bytes = 0;
            }
        }
    }

    pub(in crate::host) fn detach_media_gpu(&self) {
        if let Ok(mut pb) = self.media_playback.try_borrow_mut() {
            for slot in pb.slots.values_mut() {
                slot.plane_handles = None;
                slot.preview_handles = None;
                slot.pending_video.clear();
                slot.pending_video_bytes = 0;
            }
        }
    }

    pub(in crate::host) fn close_media_playbacks_for_session(&self, session: SessionId) {
        let removed: Vec<MediaPlaybackSlot> = match self.media_playback.try_borrow_mut() {
            Ok(mut pb) => {
                pb.sources.retain(|_, g| g.owner != session);
                pb.open_handles.retain(|_, (owner, _)| *owner != session);
                let ids: Vec<u64> = pb
                    .slots
                    .iter()
                    .filter(|(_, s)| s.owner == session)
                    .map(|(id, _)| *id)
                    .collect();
                ids.into_iter()
                    .filter_map(|id| pb.slots.remove(&id))
                    .collect()
            }
            Err(_) => Vec::new(),
        };
        for slot in removed {
            self.release_playback_resources(slot);
        }
    }

    pub(in crate::host) fn clear_media_playbacks(&self) {
        let removed: Vec<MediaPlaybackSlot> = match self.media_playback.try_borrow_mut() {
            Ok(mut pb) => {
                pb.sources.clear();
                pb.open_handles.clear();
                pb.dirty_seeks.clear();
                pb.dirty_opens.clear();
                pb.dirty_pauses.clear();
                pb.dirty_preview_releases.clear();
                let mut all: Vec<MediaPlaybackSlot> = std::mem::take(&mut pb.dirty_closes);
                all.extend(std::mem::take(&mut pb.slots).into_values());
                all
            }
            Err(_) => Vec::new(),
        };
        for slot in removed {
            self.release_playback_resources(slot);
        }
    }

    pub(super) fn upload_yuv_planes(
        &self,
        session: SessionId,
        handles: [GpuHandle; 3],
        frame: &DecodedVideoFrame,
    ) -> Result<usize, MediaError> {
        let mut gpu = self.gpu.borrow_mut();
        let (_, backend) = gpu.as_mut().ok_or(MediaError::Unavailable)?;
        let bridge = backend.as_bridge_mut();
        let mut total_copied = 0usize;
        for (i, handle) in handles.into_iter().enumerate() {
            let layout = frame.meta.planes[i];
            if layout.stride_bytes == layout.row_bytes {
                let span = layout.byte_span().ok_or(MediaError::InvalidRange)?;
                let end = layout
                    .offset_bytes
                    .checked_add(span)
                    .ok_or(MediaError::InvalidRange)?;
                let slice = frame
                    .data
                    .get(layout.offset_bytes..end)
                    .ok_or(MediaError::InvalidRange)?;
                bridge
                    .write_texture(session, handle, layout.row_bytes as u32, slice)
                    .map_err(|_| MediaError::Crashed)?;
                total_copied = total_copied.saturating_add(slice.len());
            } else {
                let packed_len = layout
                    .row_bytes
                    .checked_mul(layout.rows as usize)
                    .ok_or(MediaError::InvalidRange)?;
                let mut packed = Vec::with_capacity(packed_len);
                for r in 0..layout.rows as usize {
                    let start = layout
                        .offset_bytes
                        .checked_add(
                            r.checked_mul(layout.stride_bytes)
                                .ok_or(MediaError::InvalidRange)?,
                        )
                        .ok_or(MediaError::InvalidRange)?;
                    let end = start
                        .checked_add(layout.row_bytes)
                        .ok_or(MediaError::InvalidRange)?;
                    let row = frame.data.get(start..end).ok_or(MediaError::InvalidRange)?;
                    packed.extend_from_slice(row);
                }
                bridge
                    .write_texture(session, handle, layout.row_bytes as u32, &packed)
                    .map_err(|_| MediaError::Crashed)?;
                total_copied = total_copied.saturating_add(packed.len());
            }
        }
        Ok(total_copied)
    }

    pub(super) fn destroy_plane_handles(&self, session: SessionId, handles: [GpuHandle; 3]) {
        if let Ok(mut gpu) = self.gpu.try_borrow_mut()
            && let Some((_, backend)) = gpu.as_mut()
        {
            let bridge = backend.as_bridge_mut();
            for h in handles {
                let _ = bridge.destroy_handle(session, h);
            }
        }
    }

    pub(super) fn release_playback_resources(&self, slot: MediaPlaybackSlot) {
        if let Some([shader, vbuf, pipeline]) = slot.preview_handles {
            self.destroy_plane_handles(slot.owner, [pipeline, vbuf, shader]);
        }
        if let Some(handles) = slot.plane_handles {
            self.destroy_plane_handles(slot.owner, handles);
        }
        if let Some(stream) = slot.audio_stream
            && let Ok(mut audio) = self.audio.try_borrow_mut()
            && let Some((_, backend)) = audio.as_mut()
        {
            let _ = backend.as_bridge_mut().close_stream(slot.owner, stream);
        }
        if let Some(fixture) = slot.fixture
            && let Ok(mut media) = self.media.try_borrow_mut()
            && let Some((_, backend)) = media.as_mut()
        {
            let _ = backend.close_helper_session(slot.owner, fixture.helper_handle);
        }
    }
}
