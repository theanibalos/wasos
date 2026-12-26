use std::collections::VecDeque;
use wasos_protocol::{
    AUDIO_MAX_CHANNELS, AudioFormat, AudioSampleFormat, MEDIA_ABI_EOF, MEDIA_ABI_ERR_BAD_HANDLE,
    MEDIA_ABI_ERR_BAD_STATE, MEDIA_ABI_ERR_INVALID_ARG, MEDIA_ABI_ERR_QUOTA,
    MEDIA_ABI_ERR_STALE_GEN, MEDIA_ABI_ERR_UNAVAILABLE, MEDIA_ABI_FRAME_META_BYTES,
    MEDIA_ABI_INFO_BYTES, MEDIA_ABI_OK, MEDIA_ABI_PENDING, MEDIA_ABI_VERSION,
    MEDIA_DURATION_UNKNOWN, MEDIA_MAX_CODEC_EXTRA_BYTES, MEDIA_MAX_DECODERS_PER_SESSION,
    MEDIA_MAX_DECODERS_TOTAL, MEDIA_MAX_FRAME_BYTES, MEDIA_MAX_FRAME_HEIGHT, MEDIA_MAX_FRAME_WIDTH,
    MEDIA_MAX_LEASES_PER_SESSION, MEDIA_MAX_LEASES_TOTAL, MEDIA_MAX_OUTPUTS_PER_POLL,
    MEDIA_MAX_PACKET_BYTES, MEDIA_MAX_TRACKS_PER_SOURCE, MediaAbiFrameMeta, MediaAbiInfo,
    MediaAudioConfig, MediaAudioFrame, MediaBridge, MediaBufferLease, MediaCodec,
    MediaContainerFormat, MediaControlBridge, MediaDecodedMeta, MediaDecoderId, MediaError,
    MediaFrameLeaseId, MediaGeneration, MediaLimits, MediaOutputFrame, MediaPacketHeader,
    MediaPacketMeta, MediaPixelFormat, MediaPlaneLayout, MediaPlaybackInfo, MediaPollResult,
    MediaPollStatus, MediaSeekRequest, MediaStreamState, MediaSubmitStatus, MediaTimeBase,
    MediaTrackConfig, MediaTrackId, MediaTrackInfo, MediaTrackKind, MediaTrackLimits,
    MediaVideoConfig, MediaVideoFrame, SessionId,
};

struct StubMediaBridge {
    next_id: u64,
    active: Vec<(SessionId, MediaDecoderId, MediaCodec)>,
    limits: MediaLimits,
}

impl MediaBridge for StubMediaBridge {
    fn open_decoder(
        &mut self,
        session: SessionId,
        codec: MediaCodec,
    ) -> Result<MediaDecoderId, MediaError> {
        if self.active.len() >= self.limits.max_decoders_total {
            return Err(MediaError::QuotaExceeded);
        }
        let session_count = self.active.iter().filter(|(s, _, _)| *s == session).count();
        if session_count >= self.limits.max_decoders_per_session {
            return Err(MediaError::QuotaExceeded);
        }
        let id = MediaDecoderId(self.next_id);
        self.next_id += 1;
        self.active.push((session, id, codec));
        Ok(id)
    }

    fn decode_packet(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        header: MediaPacketHeader,
        payload: &[u8],
    ) -> Result<MediaDecodedMeta, MediaError> {
        let Some((owner, _, codec)) = self.active.iter().find(|(_, id, _)| *id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if *owner != session {
            return Err(MediaError::WrongOwner);
        }
        header.validate(&self.limits)?;
        if header.byte_len != payload.len() {
            return Err(MediaError::InvalidPacket);
        }
        let (w, h, fmt) = match codec {
            MediaCodec::Av1 | MediaCodec::Vp9 | MediaCodec::H264 | MediaCodec::Hevc => {
                (64, 64, MediaPixelFormat::Yuv420p)
            }
            MediaCodec::Opus | MediaCodec::Aac | MediaCodec::Mp3 => {
                (0, 0, MediaPixelFormat::PcmF32)
            }
        };
        let meta = match fmt {
            MediaPixelFormat::PcmF32 => MediaDecodedMeta::new(w, h, fmt, header.pts_ms, 1024),
            _ => MediaDecodedMeta::new(w, h, fmt, header.pts_ms, 64 * 64 * 3 / 2),
        }?;
        meta.validate(&self.limits)?;
        Ok(meta)
    }

    fn close_decoder(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<(), MediaError> {
        let Some(pos) = self.active.iter().position(|(_, id, _)| *id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if self.active[pos].0 != session {
            return Err(MediaError::WrongOwner);
        }
        self.active.remove(pos);
        Ok(())
    }

    fn close_session(&mut self, session: SessionId) {
        self.active.retain(|(s, _, _)| *s != session);
    }
}

#[test]
fn media_contract_valid() {
    assert_eq!(MEDIA_MAX_PACKET_BYTES, 4 * 1024 * 1024);
    assert_eq!(MEDIA_MAX_FRAME_WIDTH, 3840);
    assert_eq!(MEDIA_MAX_FRAME_HEIGHT, 2160);
    assert_eq!(MEDIA_MAX_FRAME_BYTES, 32 * 1024 * 1024);
    assert_eq!(MEDIA_MAX_DECODERS_PER_SESSION, 2);
    assert_eq!(MEDIA_MAX_DECODERS_TOTAL, 4);

    let limits = MediaLimits::default();
    assert_eq!(limits.validate_packet_len(1), Ok(()));
    assert_eq!(limits.validate_packet_len(MEDIA_MAX_PACKET_BYTES), Ok(()));
    assert_eq!(
        limits.validate_frame_bytes(1920, 1080, MediaPixelFormat::Yuv420p),
        Ok(1920 * 1080 * 3 / 2)
    );
    assert_eq!(
        limits.validate_frame_bytes(1280, 720, MediaPixelFormat::Rgba8),
        Ok(1280 * 720 * 4)
    );
    assert_eq!(
        limits.validate_frame_bytes(3840, 2160, MediaPixelFormat::Yuv420p),
        Ok(3840 * 2160 * 3 / 2)
    );

    let mut bridge = StubMediaBridge {
        next_id: 1,
        active: Vec::new(),
        limits,
    };
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let d1 = bridge.open_decoder(s1, MediaCodec::Av1).unwrap();
    let d2 = bridge.open_decoder(s1, MediaCodec::Opus).unwrap();
    assert_ne!(d1, d2);

    let video_hdr = MediaPacketHeader::new(33, true, 4, &limits).unwrap();
    let meta = bridge
        .decode_packet(s1, d1, video_hdr, &[0, 1, 2, 3])
        .unwrap();
    assert_eq!(meta.format, MediaPixelFormat::Yuv420p);
    assert_eq!(meta.pts_ms, 33);

    let audio_hdr = MediaPacketHeader::new(40, false, 2, &limits).unwrap();
    let ameta = bridge.decode_packet(s1, d2, audio_hdr, &[9, 8]).unwrap();
    assert_eq!(ameta.format, MediaPixelFormat::PcmF32);
    assert_eq!(ameta.byte_len, 1024);

    let d3 = bridge.open_decoder(s2, MediaCodec::Vp9).unwrap();
    bridge.close_decoder(s1, d1).unwrap();
    bridge.close_session(s1);
    assert_eq!(bridge.active.len(), 1);
    assert_eq!(bridge.active[0].1, d3);
}

#[test]
fn malformed_media_and_quota_rejected() {
    assert_eq!(
        MediaLimits::new(0, 4, 1024, 64, 64, 4096),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaLimits::new(3, 2, 1024, 64, 64, 4096),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaLimits::new(1, 2, 0, 64, 64, 4096),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaLimits::new(1, 2, MEDIA_MAX_PACKET_BYTES + 1, 64, 64, 4096),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaLimits::new(1, 2, 1024, MEDIA_MAX_FRAME_WIDTH + 1, 64, 4096),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaLimits::new(1, 2, 1024, 64, MEDIA_MAX_FRAME_HEIGHT + 1, 4096),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaLimits::new(1, 2, 1024, 64, 64, MEDIA_MAX_FRAME_BYTES + 1),
        Err(MediaError::InvalidLimits)
    );

    let limits = MediaLimits::default();
    assert_eq!(
        limits.validate_packet_len(0),
        Err(MediaError::InvalidPacket)
    );
    assert_eq!(
        limits.validate_packet_len(MEDIA_MAX_PACKET_BYTES + 1),
        Err(MediaError::InvalidPacket)
    );
    assert_eq!(
        limits.validate_frame_bytes(0, 64, MediaPixelFormat::Rgba8),
        Err(MediaError::InvalidDimensions)
    );
    assert_eq!(
        limits.validate_frame_bytes(3840, 2160, MediaPixelFormat::Rgba8),
        Ok(3840 * 2160 * 4)
    );
    let tight = MediaLimits::new(1, 2, 1024, 3840, 2160, 1920 * 1080 * 4).unwrap();
    assert_eq!(
        tight.validate_frame_bytes(3840, 2160, MediaPixelFormat::Rgba8),
        Err(MediaError::QuotaExceeded)
    );
    assert_eq!(
        limits.validate_frame_bytes(3841, 64, MediaPixelFormat::Yuv420p),
        Err(MediaError::InvalidDimensions)
    );
    assert_eq!(
        limits.validate_frame_bytes(64, 64, MediaPixelFormat::PcmF32),
        Err(MediaError::InvalidDimensions)
    );
    assert_eq!(
        MediaDecodedMeta::new(64, 64, MediaPixelFormat::Rgba8, 0, 128),
        Err(MediaError::InvalidDimensions)
    );
    assert_eq!(
        MediaDecodedMeta::new(0, 0, MediaPixelFormat::PcmF32, 0, 0),
        Err(MediaError::InvalidPacket)
    );
    assert_eq!(
        MediaDecodedMeta::new(0, 0, MediaPixelFormat::PcmF32, 0, 1023),
        Err(MediaError::InvalidPacket)
    );
    // Dimensiones impares no válidas para YUV420p (submuestreo 4:2:0)
    assert_eq!(
        limits.validate_frame_bytes(63, 64, MediaPixelFormat::Yuv420p),
        Err(MediaError::InvalidDimensions)
    );

    let mut bridge = StubMediaBridge {
        next_id: 1,
        active: Vec::new(),
        limits,
    };
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let d1 = bridge.open_decoder(s1, MediaCodec::H264).unwrap();
    let _d2 = bridge.open_decoder(s1, MediaCodec::Aac).unwrap();
    assert_eq!(
        bridge.open_decoder(s1, MediaCodec::Av1),
        Err(MediaError::QuotaExceeded)
    );

    // Suplantación de propietario y desajuste payload vs cabecera
    let hdr = MediaPacketHeader::new(10, true, 4, &limits).unwrap();
    assert_eq!(
        bridge.decode_packet(s2, d1, hdr, &[0, 1, 2, 3]),
        Err(MediaError::WrongOwner)
    );
    assert_eq!(bridge.close_decoder(s2, d1), Err(MediaError::WrongOwner));
    assert_eq!(
        bridge.decode_packet(s1, d1, hdr, &[0, 1]),
        Err(MediaError::InvalidPacket)
    );
    assert_eq!(
        bridge.decode_packet(s1, MediaDecoderId(99), hdr, &[0, 1, 2, 3]),
        Err(MediaError::DecoderNotFound)
    );
}

#[derive(Clone, Copy, Debug)]
struct LeaseSlot {
    id: MediaFrameLeaseId,
    session: SessionId,
    decoder: MediaDecoderId,
    generation: MediaGeneration,
    released: bool,
}

struct DecoderSlot {
    id: MediaDecoderId,
    owner: SessionId,
    track: MediaTrackInfo,
    state: MediaStreamState,
    generation: MediaGeneration,
    position_ms: u64,
    reorder_buf: Vec<MediaPacketMeta>,
    ready_outputs: VecDeque<MediaOutputFrame>,
    eof_delivered: bool,
}

struct StubMediaControlBridge {
    next_decoder_id: u64,
    next_lease_id: u64,
    limits: MediaLimits,
    track_limits: MediaTrackLimits,
    decoders: Vec<DecoderSlot>,
    leases: Vec<LeaseSlot>,
    available: bool,
}

impl StubMediaControlBridge {
    fn new(limits: MediaLimits, track_limits: MediaTrackLimits) -> Self {
        Self {
            next_decoder_id: 1,
            next_lease_id: 1,
            limits,
            track_limits,
            decoders: Vec::new(),
            leases: Vec::new(),
            available: true,
        }
    }

    fn active_lease_count(&self) -> usize {
        self.leases.iter().filter(|l| !l.released).count()
    }

    fn active_session_leases(&self, session: SessionId) -> usize {
        self.leases
            .iter()
            .filter(|l| !l.released && l.session == session)
            .count()
    }

    fn mint_output(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        generation: MediaGeneration,
        track: &MediaTrackInfo,
        meta: MediaPacketMeta,
    ) -> Result<MediaOutputFrame, MediaError> {
        if self.active_lease_count() >= self.track_limits.max_leases_total {
            return Err(MediaError::QuotaExceeded);
        }
        if self.active_session_leases(session) >= self.track_limits.max_leases_per_session {
            return Err(MediaError::QuotaExceeded);
        }
        let lease_id = MediaFrameLeaseId(self.next_lease_id);
        self.next_lease_id += 1;

        let pts_ms = track
            .time_base
            .ticks_to_ms(meta.pts.max(0) as u64)
            .ok_or(MediaError::InvalidTimeBase)?;

        let frame = match track.config {
            MediaTrackConfig::Video(vcfg) => {
                // Strides alineados mayores que ancho para comprobar el contrato.
                let y_stride = (vcfg.width as usize) + 64;
                let uv_width = (vcfg.width as usize) / 2;
                let uv_height = vcfg.height / 2;
                let uv_stride = uv_width + 32;
                let y_bytes = y_stride * (vcfg.height as usize);
                let uv_bytes = uv_stride * (uv_height as usize);
                let u_off = y_bytes;
                let v_off = y_bytes + uv_bytes;
                let capacity = v_off + uv_bytes;
                let lease = MediaBufferLease::new(
                    lease_id, session, decoder, generation, track.id, capacity,
                )?;
                let planes = [
                    MediaPlaneLayout::new(0, y_stride, vcfg.width as usize, vcfg.height)?,
                    MediaPlaneLayout::new(u_off, uv_stride, uv_width, uv_height)?,
                    MediaPlaneLayout::new(v_off, uv_stride, uv_width, uv_height)?,
                ];
                let vframe = MediaVideoFrame::new(
                    lease,
                    vcfg.pixel_format,
                    vcfg.width,
                    vcfg.height,
                    meta.pts,
                    pts_ms,
                    meta.duration_ticks,
                    3,
                    planes,
                    &self.limits,
                )?;
                MediaOutputFrame::Video(vframe)
            }
            MediaTrackConfig::Audio(acfg) => {
                let frames = 1024u32;
                let byte_len = (frames as usize) * acfg.format.bytes_per_frame();
                let lease = MediaBufferLease::new(
                    lease_id, session, decoder, generation, track.id, byte_len,
                )?;
                let aframe = MediaAudioFrame::new(
                    lease,
                    acfg.format,
                    frames,
                    0,
                    byte_len,
                    meta.pts,
                    pts_ms,
                    meta.duration_ticks,
                    &self.limits,
                )?;
                MediaOutputFrame::Audio(aframe)
            }
        };

        self.leases.push(LeaseSlot {
            id: lease_id,
            session,
            decoder,
            generation,
            released: false,
        });
        Ok(frame)
    }

    fn flush_sorted_reorder(&mut self, idx: usize) -> Result<usize, MediaError> {
        let mut buffered = std::mem::take(&mut self.decoders[idx].reorder_buf);
        buffered.sort_by_key(|m| m.pts);
        let owner = self.decoders[idx].owner;
        let decoder_id = self.decoders[idx].id;
        let generation = self.decoders[idx].generation;
        let track = self.decoders[idx].track;
        let count = buffered.len();
        for pkt in buffered {
            let out = self.mint_output(owner, decoder_id, generation, &track, pkt)?;
            self.decoders[idx].ready_outputs.push_back(out);
        }
        Ok(count)
    }
}

impl MediaControlBridge for StubMediaControlBridge {
    fn open_track_decoder(
        &mut self,
        session: SessionId,
        track: MediaTrackInfo,
    ) -> Result<MediaDecoderId, MediaError> {
        if !self.available {
            return Err(MediaError::Unavailable);
        }
        track.validate(&self.limits, &self.track_limits)?;
        if self.decoders.len() >= self.limits.max_decoders_total {
            return Err(MediaError::QuotaExceeded);
        }
        let session_count = self.decoders.iter().filter(|d| d.owner == session).count();
        if session_count >= self.limits.max_decoders_per_session {
            return Err(MediaError::QuotaExceeded);
        }
        let id = MediaDecoderId(self.next_decoder_id);
        self.next_decoder_id += 1;
        self.decoders.push(DecoderSlot {
            id,
            owner: session,
            track,
            state: MediaStreamState::Ready,
            generation: MediaGeneration(1),
            position_ms: 0,
            reorder_buf: Vec::new(),
            ready_outputs: VecDeque::new(),
            eof_delivered: false,
        });
        Ok(id)
    }

    fn submit_packet(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        meta: MediaPacketMeta,
        payload: &[u8],
    ) -> Result<MediaSubmitStatus, MediaError> {
        let Some(idx) = self.decoders.iter().position(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if self.decoders[idx].owner != session {
            return Err(MediaError::WrongOwner);
        }
        if matches!(
            self.decoders[idx].state,
            MediaStreamState::Draining | MediaStreamState::Ended | MediaStreamState::Closed
        ) {
            return Err(MediaError::InvalidState);
        }
        meta.validate(&self.limits)?;
        if meta.track != self.decoders[idx].track.id {
            return Err(MediaError::InvalidTrack);
        }
        if meta.byte_len != payload.len() {
            return Err(MediaError::InvalidPacket);
        }
        if self.decoders[idx].ready_outputs.len() >= self.track_limits.max_pending_outputs {
            return Err(MediaError::BufferFull);
        }
        if self.decoders[idx].state == MediaStreamState::Ready {
            self.decoders[idx].state = MediaStreamState::Playing;
        }
        match self.decoders[idx].track.kind {
            MediaTrackKind::Video => {
                // Simula reordenamiento B-frame: retiene hasta 2 paquetes antes de emitir.
                self.decoders[idx].reorder_buf.push(meta);
                if self.decoders[idx].reorder_buf.len() < 3 {
                    return Ok(MediaSubmitStatus::NeedMoreInput);
                }
                if self.decoders[idx].ready_outputs.len() + self.decoders[idx].reorder_buf.len()
                    > self.track_limits.max_pending_outputs
                {
                    return Err(MediaError::BufferFull);
                }
                self.flush_sorted_reorder(idx)?;
                Ok(MediaSubmitStatus::OutputPending)
            }
            MediaTrackKind::Audio => {
                // Un paquete AAC produce dos bloques PCM en el doble de ensayo.
                if self.decoders[idx].ready_outputs.len() + 2
                    > self.track_limits.max_pending_outputs
                {
                    return Err(MediaError::BufferFull);
                }
                let owner = self.decoders[idx].owner;
                let generation = self.decoders[idx].generation;
                let track = self.decoders[idx].track;
                let mut second = meta;
                second.pts = meta.pts.saturating_add(1024);
                let out1 = self.mint_output(owner, decoder, generation, &track, meta)?;
                let out2 = self.mint_output(owner, decoder, generation, &track, second)?;
                self.decoders[idx].ready_outputs.push_back(out1);
                self.decoders[idx].ready_outputs.push_back(out2);
                Ok(MediaSubmitStatus::OutputPending)
            }
        }
    }

    fn drain(&mut self, session: SessionId, decoder: MediaDecoderId) -> Result<(), MediaError> {
        let Some(idx) = self.decoders.iter().position(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if self.decoders[idx].owner != session {
            return Err(MediaError::WrongOwner);
        }
        if matches!(
            self.decoders[idx].state,
            MediaStreamState::Closed | MediaStreamState::Failed
        ) {
            return Err(MediaError::InvalidState);
        }
        self.decoders[idx].state = MediaStreamState::Draining;
        self.flush_sorted_reorder(idx)?;
        Ok(())
    }

    fn poll_output(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaPollResult, MediaError> {
        let Some(slot) = self.decoders.iter_mut().find(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if let Some(frame) = slot.ready_outputs.pop_front() {
            slot.position_ms = frame.pts_ms();
            return Ok(MediaPollResult::Frame(frame));
        }
        if slot.state == MediaStreamState::Draining && !slot.eof_delivered {
            slot.eof_delivered = true;
            slot.state = MediaStreamState::Ended;
            return Ok(MediaPollResult::EndOfStream);
        }
        if slot.state == MediaStreamState::Ended {
            return Ok(MediaPollResult::EndOfStream);
        }
        Ok(MediaPollResult::Pending)
    }

    fn release_frame(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        if !lease_id.is_valid() {
            return Err(MediaError::InvalidLease);
        }
        let Some(dec) = self.decoders.iter().find(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if dec.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let current_gen = dec.generation;
        let Some(lease) = self.leases.iter_mut().find(|l| l.id == lease_id) else {
            return Err(MediaError::LeaseExpired);
        };
        if lease.session != session {
            return Err(MediaError::WrongOwner);
        }
        if lease.decoder != decoder {
            return Err(MediaError::InvalidLease);
        }
        if lease.generation != generation || lease.generation != current_gen {
            return Err(MediaError::StaleGeneration);
        }
        if lease.released {
            return Err(MediaError::LeaseAlreadyReleased);
        }
        lease.released = true;
        Ok(())
    }

    fn seek(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        request: MediaSeekRequest,
    ) -> Result<MediaGeneration, MediaError> {
        let Some(slot) = self.decoders.iter_mut().find(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if let Some(duration_ticks) = slot.track.duration_ticks {
            let duration_ms = slot
                .track
                .time_base
                .ticks_to_ms(duration_ticks)
                .ok_or(MediaError::InvalidTimeBase)?;
            if request.position_ms > duration_ms {
                return Err(MediaError::InvalidRange);
            }
        }
        slot.generation = slot.generation.next();
        slot.position_ms = request.position_ms;
        slot.reorder_buf.clear();
        slot.ready_outputs.clear();
        slot.eof_delivered = false;
        slot.state = MediaStreamState::Ready;
        let new_gen = slot.generation;
        for lease in &mut self.leases {
            if lease.decoder == decoder && lease.generation != new_gen {
                lease.released = true;
            }
        }
        Ok(new_gen)
    }

    fn pause(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaStreamState, MediaError> {
        let Some(slot) = self.decoders.iter_mut().find(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if !matches!(
            slot.state,
            MediaStreamState::Ready | MediaStreamState::Playing | MediaStreamState::Paused
        ) {
            return Err(MediaError::InvalidState);
        }
        slot.state = MediaStreamState::Paused;
        Ok(slot.state)
    }

    fn resume(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaStreamState, MediaError> {
        let Some(slot) = self.decoders.iter_mut().find(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        if !matches!(
            slot.state,
            MediaStreamState::Ready | MediaStreamState::Paused | MediaStreamState::Playing
        ) {
            return Err(MediaError::InvalidState);
        }
        slot.state = MediaStreamState::Playing;
        Ok(slot.state)
    }

    fn playback_info(
        &self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<MediaPlaybackInfo, MediaError> {
        let Some(slot) = self.decoders.iter().find(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if slot.owner != session {
            return Err(MediaError::WrongOwner);
        }
        let duration_ms = match slot.track.duration_ticks {
            Some(ticks) => slot.track.time_base.ticks_to_ms(ticks),
            None => None,
        };
        let (video_track, audio_track) = match slot.track.kind {
            MediaTrackKind::Video => (Some(slot.track.id), None),
            MediaTrackKind::Audio => (None, Some(slot.track.id)),
        };
        let active_leases = self
            .leases
            .iter()
            .filter(|l| !l.released && l.decoder == decoder)
            .count();
        Ok(MediaPlaybackInfo {
            state: slot.state,
            generation: slot.generation,
            position_ms: slot.position_ms,
            duration_ms,
            video_track,
            audio_track,
            active_leases,
            pending_outputs: slot.ready_outputs.len(),
        })
    }

    fn close_decoder(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
    ) -> Result<(), MediaError> {
        let Some(pos) = self.decoders.iter().position(|d| d.id == decoder) else {
            return Err(MediaError::DecoderNotFound);
        };
        if self.decoders[pos].owner != session {
            return Err(MediaError::WrongOwner);
        }
        self.decoders.remove(pos);
        self.leases.retain(|l| l.decoder != decoder);
        Ok(())
    }

    fn close_session(&mut self, session: SessionId) {
        self.decoders.retain(|d| d.owner != session);
        self.leases.retain(|l| l.session != session);
    }
}

fn mp4_video_track() -> MediaTrackInfo {
    let time_base = MediaTimeBase::new(1, 30).unwrap();
    let vcfg = MediaVideoConfig::new(
        MediaCodec::H264,
        1280,
        720,
        MediaPixelFormat::Yuv420p,
        time_base,
        48,
        &MediaLimits::default(),
        &MediaTrackLimits::default(),
    )
    .unwrap();
    MediaTrackInfo::new(
        MediaTrackId(1),
        MediaContainerFormat::Mp4,
        Some(90),
        MediaTrackConfig::Video(vcfg),
    )
    .unwrap()
}

fn mp4_audio_track() -> MediaTrackInfo {
    let time_base = MediaTimeBase::new(1, 48_000).unwrap();
    let fmt = AudioFormat::new(48_000, AUDIO_MAX_CHANNELS, AudioSampleFormat::PcmF32).unwrap();
    let acfg = MediaAudioConfig::new(
        MediaCodec::Aac,
        fmt,
        time_base,
        2,
        &MediaTrackLimits::default(),
    )
    .unwrap();
    MediaTrackInfo::new(
        MediaTrackId(2),
        MediaContainerFormat::Mp4,
        Some(144_000),
        MediaTrackConfig::Audio(acfg),
    )
    .unwrap()
}

#[test]
fn media_track_frame_cycle() {
    assert_eq!(MEDIA_MAX_TRACKS_PER_SOURCE, 8);
    assert_eq!(MEDIA_MAX_CODEC_EXTRA_BYTES, 64 * 1024);
    assert_eq!(MEDIA_MAX_OUTPUTS_PER_POLL, 8);
    assert_eq!(MEDIA_MAX_LEASES_PER_SESSION, 16);
    assert_eq!(MEDIA_MAX_LEASES_TOTAL, 32);
    assert_eq!(MEDIA_ABI_VERSION, 1);
    assert_eq!(MEDIA_ABI_INFO_BYTES, 48);
    assert_eq!(MEDIA_ABI_FRAME_META_BYTES, 32);

    let limits = MediaLimits::default();
    let track_limits = MediaTrackLimits::default();
    let mut bridge = StubMediaControlBridge::new(limits, track_limits);
    let s1 = SessionId(10);

    // Sin proveedor disponible debe fallar con código explícito.
    bridge.available = false;
    assert_eq!(
        bridge.open_track_decoder(s1, mp4_video_track()),
        Err(MediaError::Unavailable)
    );
    assert_eq!(
        MediaError::Unavailable.to_abi_code(),
        MEDIA_ABI_ERR_UNAVAILABLE
    );
    bridge.available = true;

    let vtrack = mp4_video_track();
    let atrack = mp4_audio_track();
    let vd = bridge.open_track_decoder(s1, vtrack).unwrap();
    let ad = bridge.open_track_decoder(s1, atrack).unwrap();
    assert_ne!(vd, ad);

    // Paquetes H.264 con reordenamiento B-frame: dts != pts y sin salida inmediata.
    let p0 = MediaPacketMeta::new(vtrack.id, 2, 0, 1, true, 4, &limits).unwrap();
    let p1 = MediaPacketMeta::new(vtrack.id, 0, 1, 1, false, 4, &limits).unwrap();
    let p2 = MediaPacketMeta::new(vtrack.id, 1, 2, 1, false, 4, &limits).unwrap();
    assert_eq!(
        bridge.submit_packet(s1, vd, p0, &[1, 2, 3, 4]),
        Ok(MediaSubmitStatus::NeedMoreInput)
    );
    assert_eq!(bridge.poll_output(s1, vd), Ok(MediaPollResult::Pending));
    assert_eq!(
        bridge.submit_packet(s1, vd, p1, &[5, 6, 7, 8]),
        Ok(MediaSubmitStatus::NeedMoreInput)
    );
    assert_eq!(
        bridge.submit_packet(s1, vd, p2, &[9, 10, 11, 12]),
        Ok(MediaSubmitStatus::OutputPending)
    );

    // Las tres salidas salen en orden de presentación (pts 0, 1, 2) con stride alineado.
    let mut observed_pts = Vec::new();
    for _ in 0..3 {
        let MediaPollResult::Frame(MediaOutputFrame::Video(frame)) =
            bridge.poll_output(s1, vd).unwrap()
        else {
            panic!("se esperaba frame de vídeo");
        };
        assert_eq!(frame.format, MediaPixelFormat::Yuv420p);
        assert_eq!(frame.width, 1280);
        assert_eq!(frame.height, 720);
        assert_eq!(frame.plane_count, 3);
        assert_eq!(frame.planes[0].stride_bytes, 1280 + 64);
        assert_eq!(frame.planes[1].stride_bytes, 640 + 32);
        assert_eq!(frame.planes[2].stride_bytes, 640 + 32);
        frame.validate(&limits).unwrap();
        observed_pts.push(frame.pts);
        bridge
            .release_frame(s1, vd, frame.lease.id, frame.lease.generation)
            .unwrap();
    }
    assert_eq!(observed_pts, vec![0, 1, 2]);
    assert_eq!(bridge.poll_output(s1, vd), Ok(MediaPollResult::Pending));

    // Pausa y reanudación.
    assert_eq!(bridge.pause(s1, vd), Ok(MediaStreamState::Paused));
    assert_eq!(bridge.resume(s1, vd), Ok(MediaStreamState::Playing));

    // Paquete retenido + drenado al finalizar -> entrega diferida y EOF.
    let p3 = MediaPacketMeta::new(vtrack.id, 3, 3, 1, false, 4, &limits).unwrap();
    assert_eq!(
        bridge.submit_packet(s1, vd, p3, &[13, 14, 15, 16]),
        Ok(MediaSubmitStatus::NeedMoreInput)
    );
    bridge.drain(s1, vd).unwrap();
    assert_eq!(
        bridge.playback_info(s1, vd).unwrap().state,
        MediaStreamState::Draining
    );
    let MediaPollResult::Frame(MediaOutputFrame::Video(tail)) = bridge.poll_output(s1, vd).unwrap()
    else {
        panic!("se esperaba frame drenado");
    };
    assert_eq!(tail.pts, 3);
    assert_eq!(tail.pts_ms, 100);
    bridge
        .release_frame(s1, vd, tail.lease.id, tail.lease.generation)
        .unwrap();
    assert_eq!(bridge.poll_output(s1, vd), Ok(MediaPollResult::EndOfStream));
    assert_eq!(
        bridge.playback_info(s1, vd).unwrap().state,
        MediaStreamState::Ended
    );

    // Múltiples salidas PCM por un único paquete AAC con frecuencia y canales validados.
    let a0 = MediaPacketMeta::new(atrack.id, 0, 0, 1024, true, 2, &limits).unwrap();
    assert_eq!(
        bridge.submit_packet(s1, ad, a0, &[0xaa, 0xbb]),
        Ok(MediaSubmitStatus::OutputPending)
    );
    for expected_pts in [0i64, 1024i64] {
        let MediaPollResult::Frame(MediaOutputFrame::Audio(aframe)) =
            bridge.poll_output(s1, ad).unwrap()
        else {
            panic!("se esperaba frame de audio");
        };
        assert_eq!(aframe.format.sample_rate_hz, 48_000);
        assert_eq!(aframe.format.channels, 2);
        assert_eq!(aframe.format.sample_format, AudioSampleFormat::PcmF32);
        assert_eq!(aframe.frame_count, 1024);
        assert_eq!(aframe.pts, expected_pts);
        aframe.validate(&limits).unwrap();
        bridge
            .release_frame(s1, ad, aframe.lease.id, aframe.lease.generation)
            .unwrap();
    }

    // Búsqueda válida avanza la generación y deja cero leases activos.
    let g2 = bridge
        .seek(
            s1,
            vd,
            MediaSeekRequest {
                position_ms: 1_500,
                accurate: true,
            },
        )
        .unwrap();
    assert_eq!(g2, MediaGeneration(2));
    let info = bridge.playback_info(s1, vd).unwrap();
    assert_eq!(info.generation, MediaGeneration(2));
    assert_eq!(info.position_ms, 1_500);
    assert_eq!(info.duration_ms, Some(3_000));
    assert_eq!(info.active_leases, 0);

    // Contrato de control del guest para MED05 (ancho fijo LE, cero punteros nativos).
    let abi_info = MediaAbiInfo {
        state: info.state,
        has_video: true,
        has_audio: true,
        eof: false,
        width: 1280,
        height: 720,
        sample_rate_hz: 48_000,
        channels: 2,
        position_ms: info.position_ms,
        duration_ms: info.duration_ms,
        generation: info.generation,
    };
    let encoded_info = abi_info.encode();
    assert_eq!(encoded_info.len(), MEDIA_ABI_INFO_BYTES);
    assert_eq!(MediaAbiInfo::decode(&encoded_info), Ok(abi_info));

    let abi_info_unknown_dur = MediaAbiInfo {
        duration_ms: None,
        ..abi_info
    };
    let enc_unknown = abi_info_unknown_dur.encode();
    assert_eq!(
        u64::from_le_bytes(enc_unknown[32..40].try_into().unwrap()),
        MEDIA_DURATION_UNKNOWN
    );
    assert_eq!(MediaAbiInfo::decode(&enc_unknown), Ok(abi_info_unknown_dur));

    let abi_meta = MediaAbiFrameMeta {
        lease_id: MediaFrameLeaseId(42),
        pts_ms: 100,
        generation: MediaGeneration(2),
        kind: MediaTrackKind::Video,
        status: MediaPollStatus::Ready,
    };
    let encoded_meta = abi_meta.encode();
    assert_eq!(encoded_meta.len(), MEDIA_ABI_FRAME_META_BYTES);
    assert_eq!(MediaAbiFrameMeta::decode(&encoded_meta), Ok(abi_meta));
    assert_eq!(MEDIA_ABI_OK, 0);
    assert_eq!(MEDIA_ABI_PENDING, 1);
    assert_eq!(MEDIA_ABI_EOF, 2);

    bridge.close_decoder(s1, vd).unwrap();
    bridge.close_session(s1);
    assert_eq!(bridge.active_lease_count(), 0);
    assert!(bridge.decoders.is_empty());
}

#[test]
fn media_invalid_frame_lease() {
    let limits = MediaLimits::default();
    let track_limits = MediaTrackLimits::default();

    // Base temporal inválida y overflow.
    assert_eq!(MediaTimeBase::new(0, 30), Err(MediaError::InvalidTimeBase));
    assert_eq!(MediaTimeBase::new(1, 0), Err(MediaError::InvalidTimeBase));
    let huge_tb = MediaTimeBase::new(u32::MAX, 1).unwrap();
    assert_eq!(huge_tb.ticks_to_ms(u64::MAX), None);

    // Límites de pista inválidos.
    assert_eq!(
        MediaTrackLimits::new(0, 64, 1, 1, 1),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaTrackLimits::new(1, MEDIA_MAX_CODEC_EXTRA_BYTES + 1, 1, 1, 1),
        Err(MediaError::InvalidLimits)
    );
    assert_eq!(
        MediaTrackLimits::new(1, 64, 1, 4, 2),
        Err(MediaError::InvalidLimits)
    );

    // Configuración de códec/pista incoherente o fuera de límites.
    let tb = MediaTimeBase::new(1, 30).unwrap();
    assert_eq!(
        MediaVideoConfig::new(
            MediaCodec::Aac,
            1280,
            720,
            MediaPixelFormat::Yuv420p,
            tb,
            0,
            &limits,
            &track_limits,
        ),
        Err(MediaError::InvalidCodec)
    );
    assert_eq!(
        MediaVideoConfig::new(
            MediaCodec::H264,
            1279,
            720,
            MediaPixelFormat::Yuv420p,
            tb,
            0,
            &limits,
            &track_limits,
        ),
        Err(MediaError::InvalidDimensions)
    );
    assert_eq!(
        MediaVideoConfig::new(
            MediaCodec::H264,
            1280,
            720,
            MediaPixelFormat::Yuv420p,
            tb,
            MEDIA_MAX_CODEC_EXTRA_BYTES + 1,
            &limits,
            &track_limits,
        ),
        Err(MediaError::InvalidConfig)
    );
    let audio_fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
    assert_eq!(
        MediaAudioConfig::new(MediaCodec::H264, audio_fmt, tb, 0, &track_limits),
        Err(MediaError::InvalidCodec)
    );
    assert_eq!(
        MediaPacketMeta::new(MediaTrackId(0), 0, 0, 1, true, 4, &limits),
        Err(MediaError::InvalidTrack)
    );
    assert_eq!(
        MediaPacketMeta::new(MediaTrackId(1), 0, 0, 1, true, 0, &limits),
        Err(MediaError::InvalidPacket)
    );

    // Stride menor que fila, overflow y planos solapados.
    assert_eq!(
        MediaPlaneLayout::new(0, 63, 64, 64),
        Err(MediaError::InvalidRange)
    );
    assert_eq!(
        MediaPlaneLayout::new(usize::MAX - 4, 64, 64, 64).and_then(|p| p.validate_within(1024)),
        Err(MediaError::InvalidRange)
    );
    let bad_lease = MediaBufferLease::new(
        MediaFrameLeaseId(1),
        SessionId(1),
        MediaDecoderId(1),
        MediaGeneration(1),
        MediaTrackId(1),
        1024,
    )
    .unwrap();
    let overlapping_planes = [
        MediaPlaneLayout::new(0, 16, 16, 16).unwrap(),
        MediaPlaneLayout::new(128, 8, 8, 8).unwrap(),
        MediaPlaneLayout::new(320, 8, 8, 8).unwrap(),
    ];
    assert_eq!(
        MediaVideoFrame::new(
            bad_lease,
            MediaPixelFormat::Yuv420p,
            16,
            16,
            0,
            0,
            1,
            3,
            overlapping_planes,
            &limits,
        ),
        Err(MediaError::InvalidRange)
    );
    assert_eq!(
        MediaAudioFrame::new(
            bad_lease,
            audio_fmt,
            128,
            0,
            128 * 8 - 1,
            0,
            0,
            128,
            &limits,
        ),
        Err(MediaError::InvalidPacket)
    );
    assert_eq!(
        MediaAudioFrame::new(bad_lease, audio_fmt, 200, 0, 200 * 8, 0, 0, 200, &limits),
        Err(MediaError::InvalidRange)
    );
    assert_eq!(
        MediaBufferLease::new(
            MediaFrameLeaseId(0),
            SessionId(1),
            MediaDecoderId(1),
            MediaGeneration(1),
            MediaTrackId(1),
            64,
        ),
        Err(MediaError::InvalidLease)
    );

    // Ciclo adversarial de leases: doble devolución, sesión ajena, generación caducada, cuota.
    let tight_tracks = MediaTrackLimits::new(2, 64, 4, 3, 4).unwrap();
    let mut bridge = StubMediaControlBridge::new(limits, tight_tracks);
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let vtrack = mp4_video_track();
    let vd = bridge.open_track_decoder(s1, vtrack).unwrap();
    let _other = bridge.open_track_decoder(s2, vtrack).unwrap();

    // Búsqueda fuera de duración rechazada.
    assert_eq!(
        bridge.seek(
            s1,
            vd,
            MediaSeekRequest {
                position_ms: 3_001,
                accurate: true,
            },
        ),
        Err(MediaError::InvalidRange)
    );

    for i in 0..3 {
        let pkt = MediaPacketMeta::new(vtrack.id, i, i, 1, i == 0, 4, &limits).unwrap();
        let _ = bridge.submit_packet(s1, vd, pkt, &[1, 2, 3, 4]).unwrap();
    }
    let MediaPollResult::Frame(MediaOutputFrame::Video(f1)) = bridge.poll_output(s1, vd).unwrap()
    else {
        panic!("se esperaba frame f1");
    };
    let MediaPollResult::Frame(MediaOutputFrame::Video(f2)) = bridge.poll_output(s1, vd).unwrap()
    else {
        panic!("se esperaba frame f2");
    };

    // Sesión ajena, ID cero, ID inexistente y doble liberación.
    assert_eq!(
        bridge.release_frame(s2, vd, f1.lease.id, f1.lease.generation),
        Err(MediaError::WrongOwner)
    );
    assert_eq!(
        bridge.release_frame(s1, vd, MediaFrameLeaseId(0), f1.lease.generation),
        Err(MediaError::InvalidLease)
    );
    assert_eq!(
        bridge.release_frame(s1, vd, MediaFrameLeaseId(999), f1.lease.generation),
        Err(MediaError::LeaseExpired)
    );
    bridge
        .release_frame(s1, vd, f1.lease.id, f1.lease.generation)
        .unwrap();
    assert_eq!(
        bridge.release_frame(s1, vd, f1.lease.id, f1.lease.generation),
        Err(MediaError::LeaseAlreadyReleased)
    );

    // Seek invalida el frame f2 pendiente de generación anterior.
    let old_gen = f2.lease.generation;
    let new_gen = bridge
        .seek(
            s1,
            vd,
            MediaSeekRequest {
                position_ms: 0,
                accurate: false,
            },
        )
        .unwrap();
    assert_ne!(old_gen, new_gen);
    assert_eq!(
        bridge.release_frame(s1, vd, f2.lease.id, old_gen),
        Err(MediaError::StaleGeneration)
    );

    // Enviar tras drain() se rechaza con InvalidState.
    bridge.drain(s1, vd).unwrap();
    let late_pkt = MediaPacketMeta::new(vtrack.id, 10, 10, 1, false, 4, &limits).unwrap();
    assert_eq!(
        bridge.submit_packet(s1, vd, late_pkt, &[0, 0, 0, 0]),
        Err(MediaError::InvalidState)
    );

    // Cuota de leases agotada en sesión y recuperación tras cierre.
    let atrack = mp4_audio_track();
    let ad = bridge.open_track_decoder(s1, atrack).unwrap();
    let apkt = MediaPacketMeta::new(atrack.id, 0, 0, 1024, true, 2, &limits).unwrap();
    bridge.submit_packet(s1, ad, apkt, &[1, 2]).unwrap();
    assert_eq!(
        bridge.submit_packet(s1, ad, apkt, &[1, 2]),
        Err(MediaError::QuotaExceeded)
    );
    bridge.close_session(s1);
    assert_eq!(bridge.active_lease_count(), 0);

    // Tramas ABI corruptas rechazadas antes de confiar en ellas.
    let mut bad_info = [0u8; MEDIA_ABI_INFO_BYTES];
    bad_info[0..4].copy_from_slice(&99u32.to_le_bytes());
    assert_eq!(
        MediaAbiInfo::decode(&bad_info),
        Err(MediaError::InvalidState)
    );
    let mut bad_meta = [0u8; MEDIA_ABI_FRAME_META_BYTES];
    bad_meta[24..28].copy_from_slice(&1u32.to_le_bytes()); // Video
    bad_meta[28..32].copy_from_slice(&1u32.to_le_bytes()); // Ready pero lease_id == 0
    assert_eq!(
        MediaAbiFrameMeta::decode(&bad_meta),
        Err(MediaError::InvalidLease)
    );

    // Mapeo de errores a códigos negativos de ABI guest.
    assert_eq!(
        MediaError::InvalidRange.to_abi_code(),
        MEDIA_ABI_ERR_INVALID_ARG
    );
    assert_eq!(
        MediaError::InvalidLease.to_abi_code(),
        MEDIA_ABI_ERR_BAD_HANDLE
    );
    assert_eq!(
        MediaError::StaleGeneration.to_abi_code(),
        MEDIA_ABI_ERR_STALE_GEN
    );
    assert_eq!(MediaError::QuotaExceeded.to_abi_code(), MEDIA_ABI_ERR_QUOTA);
    assert_eq!(
        MediaError::InvalidState.to_abi_code(),
        MEDIA_ABI_ERR_BAD_STATE
    );
}
