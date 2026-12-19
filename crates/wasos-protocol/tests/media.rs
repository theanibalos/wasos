use wasos_protocol::{
    MEDIA_MAX_DECODERS_PER_SESSION, MEDIA_MAX_DECODERS_TOTAL, MEDIA_MAX_FRAME_BYTES,
    MEDIA_MAX_FRAME_HEIGHT, MEDIA_MAX_FRAME_WIDTH, MEDIA_MAX_PACKET_BYTES, MediaBridge, MediaCodec,
    MediaDecodedMeta, MediaDecoderId, MediaError, MediaLimits, MediaPacketHeader, MediaPixelFormat,
    SessionId,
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
            MediaCodec::Av1 | MediaCodec::Vp9 | MediaCodec::H264 => {
                (64, 64, MediaPixelFormat::Yuv420p)
            }
            MediaCodec::Opus | MediaCodec::Aac => (0, 0, MediaPixelFormat::PcmF32),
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
