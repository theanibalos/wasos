use wasos_protocol::{
    AUDIO_DEFAULT_MAX_SESSION_BUFFER_BYTES, AUDIO_DEFAULT_MAX_STREAMS_PER_SESSION,
    AUDIO_DEFAULT_MAX_TOTAL_BUFFER_BYTES, AUDIO_DEFAULT_MAX_TOTAL_STREAMS,
    AUDIO_DEFAULT_MAX_WRITE_BYTES, AUDIO_DEFAULT_RING_BUFFER_BYTES, AUDIO_DEFAULT_SAMPLE_RATE_HZ,
    AUDIO_MAX_CHANNELS, AUDIO_MAX_SAMPLE_RATE_HZ, AUDIO_MIN_SAMPLE_RATE_HZ, AudioBridge,
    AudioError, AudioFormat, AudioLimits, AudioSampleFormat, AudioStats, AudioStreamId, SessionId,
};

struct DummyAudioBridge {
    next_id: u32,
    closed: usize,
    written_bytes: usize,
    clock: u64,
}

impl AudioBridge for DummyAudioBridge {
    fn open_stream(
        &mut self,
        _session: SessionId,
        _format: AudioFormat,
        _ring_buffer_bytes: usize,
    ) -> Result<AudioStreamId, AudioError> {
        let id = AudioStreamId(self.next_id);
        self.next_id += 1;
        Ok(id)
    }

    fn write_pcm(
        &mut self,
        _session: SessionId,
        stream: AudioStreamId,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        if !stream.is_valid() {
            return Err(AudioError::InvalidHandle);
        }
        self.written_bytes += pcm_bytes.len();
        Ok(pcm_bytes.len())
    }

    fn clock_ms(&self, _session: SessionId, stream: AudioStreamId) -> Result<u64, AudioError> {
        if !stream.is_valid() {
            return Err(AudioError::InvalidHandle);
        }
        Ok(self.clock)
    }

    fn close_stream(
        &mut self,
        _session: SessionId,
        stream: AudioStreamId,
    ) -> Result<(), AudioError> {
        if !stream.is_valid() {
            return Err(AudioError::InvalidHandle);
        }
        self.closed += 1;
        Ok(())
    }
}

#[test]
fn audio_types() {
    let limits = AudioLimits::default();
    assert_eq!(limits.min_sample_rate_hz, AUDIO_MIN_SAMPLE_RATE_HZ);
    assert_eq!(limits.max_sample_rate_hz, AUDIO_MAX_SAMPLE_RATE_HZ);
    assert_eq!(limits.max_channels, AUDIO_MAX_CHANNELS);
    assert_eq!(
        limits.max_streams_per_session,
        AUDIO_DEFAULT_MAX_STREAMS_PER_SESSION
    );
    assert_eq!(limits.max_total_streams, AUDIO_DEFAULT_MAX_TOTAL_STREAMS);
    assert_eq!(
        limits.max_ring_buffer_bytes,
        AUDIO_DEFAULT_RING_BUFFER_BYTES
    );
    assert_eq!(
        limits.max_session_buffer_bytes,
        AUDIO_DEFAULT_MAX_SESSION_BUFFER_BYTES
    );
    assert_eq!(
        limits.max_total_buffer_bytes,
        AUDIO_DEFAULT_MAX_TOTAL_BUFFER_BYTES
    );
    assert_eq!(limits.max_write_bytes, AUDIO_DEFAULT_MAX_WRITE_BYTES);

    let custom = AudioLimits::new(16_000, 48_000, 2, 2, 8, 16_384, 32_768, 65_536, 4_096).unwrap();
    assert_eq!(custom.max_write_bytes, 4_096);

    assert!(AudioStreamId(1).is_valid());
    assert!(!AudioStreamId(0).is_valid());

    assert_eq!(
        AudioSampleFormat::from_u32(1),
        Some(AudioSampleFormat::PcmI16)
    );
    assert_eq!(AudioSampleFormat::PcmI16.bytes_per_sample(), 2);
    assert_eq!(AudioSampleFormat::PcmI16.to_u32(), 1);
    assert_eq!(
        AudioSampleFormat::from_u32(2),
        Some(AudioSampleFormat::PcmF32)
    );
    assert_eq!(AudioSampleFormat::PcmF32.bytes_per_sample(), 4);
    assert_eq!(AudioSampleFormat::PcmF32.to_u32(), 2);
    assert_eq!(AudioSampleFormat::from_u32(0), None);
    assert_eq!(AudioSampleFormat::from_u32(99), None);

    let default_fmt = AudioFormat::default();
    assert_eq!(default_fmt.sample_rate_hz, AUDIO_DEFAULT_SAMPLE_RATE_HZ);
    assert_eq!(default_fmt.channels, 2);
    assert_eq!(default_fmt.sample_format, AudioSampleFormat::PcmF32);
    assert_eq!(default_fmt.validate(&limits), Ok(()));
    assert_eq!(default_fmt.bytes_per_frame(), 8);

    let cd_fmt = AudioFormat::new(44_100, 2, AudioSampleFormat::PcmI16).unwrap();
    assert_eq!(cd_fmt.validate(&limits), Ok(()));
    assert_eq!(cd_fmt.bytes_per_frame(), 4);

    let voice_fmt = AudioFormat::new(8_000, 1, AudioSampleFormat::PcmI16).unwrap();
    assert_eq!(voice_fmt.validate(&limits), Ok(()));
    assert_eq!(voice_fmt.bytes_per_frame(), 2);

    let mono_f32 = AudioFormat::new(48_000, 1, AudioSampleFormat::PcmF32).unwrap();
    assert_eq!(mono_f32.bytes_per_frame(), 4);

    // Roundtrip frames <-> bytes
    let bytes = default_fmt.frames_to_bytes(480).unwrap();
    assert_eq!(bytes, 480 * 8);
    assert_eq!(default_fmt.bytes_to_frames(bytes), Ok(480));

    // Conversiones frames <-> ms sin desbordamiento en u64
    assert_eq!(default_fmt.frames_to_ms(48_000), Some(1_000));
    assert_eq!(default_fmt.ms_to_frames(1_000), Some(48_000));
    let large_frames = u64::MAX / 2_000;
    assert_eq!(
        default_fmt.frames_to_ms(large_frames),
        Some(((large_frames as u128) * 1_000 / 48_000) as u64)
    );

    // Validación de stream y escritura
    assert_eq!(limits.validate_stream_config(default_fmt, 4096), Ok(512));
    assert_eq!(limits.validate_write(default_fmt, 1024), Ok(128));
    assert_eq!(limits.validate_write(default_fmt, 0), Ok(0));

    // Estadísticas por defecto en cero
    let stats = AudioStats::default();
    assert_eq!(stats.active_sessions, 0);
    assert_eq!(stats.active_streams, 0);
    assert_eq!(stats.buffered_bytes, 0);
    assert_eq!(stats.total_frames_written, 0);
    assert_eq!(stats.total_frames_played, 0);
    assert_eq!(stats.muted_sessions, 0);
    assert!(!stats.global_muted);

    // Comprobación del trait AudioBridge
    let mut bridge = DummyAudioBridge {
        next_id: 1,
        closed: 0,
        written_bytes: 0,
        clock: 42,
    };
    let sid = SessionId(7);
    let stream = bridge.open_stream(sid, default_fmt, 4096).unwrap();
    assert_eq!(stream, AudioStreamId(1));
    assert_eq!(bridge.write_pcm(sid, stream, &[0u8; 64]), Ok(64));
    assert_eq!(bridge.clock_ms(sid, stream), Ok(42));
    assert_eq!(bridge.close_stream(sid, stream), Ok(()));
    assert_eq!(bridge.written_bytes, 64);
    assert_eq!(bridge.closed, 1);
}

#[test]
fn malformed_audio_config() {
    // Límites inválidos
    let invalid_limits = [
        // min_sample_rate_hz == 0 o < AUDIO_MIN_SAMPLE_RATE_HZ
        AudioLimits::new(0, 48_000, 2, 2, 8, 16_384, 32_768, 65_536, 4_096),
        AudioLimits::new(
            AUDIO_MIN_SAMPLE_RATE_HZ - 1,
            48_000,
            2,
            2,
            8,
            16_384,
            32_768,
            65_536,
            4_096,
        ),
        // max_sample_rate_hz > AUDIO_MAX_SAMPLE_RATE_HZ o min > max
        AudioLimits::new(
            8_000,
            AUDIO_MAX_SAMPLE_RATE_HZ + 1,
            2,
            2,
            8,
            16_384,
            32_768,
            65_536,
            4_096,
        ),
        AudioLimits::new(48_000, 16_000, 2, 2, 8, 16_384, 32_768, 65_536, 4_096),
        // max_channels == 0 o > AUDIO_MAX_CHANNELS
        AudioLimits::new(8_000, 48_000, 0, 2, 8, 16_384, 32_768, 65_536, 4_096),
        AudioLimits::new(
            8_000,
            48_000,
            AUDIO_MAX_CHANNELS + 1,
            2,
            8,
            16_384,
            32_768,
            65_536,
            4_096,
        ),
        // Streams inválidos
        AudioLimits::new(8_000, 48_000, 2, 0, 8, 16_384, 32_768, 65_536, 4_096),
        AudioLimits::new(8_000, 48_000, 2, 2, 0, 16_384, 32_768, 65_536, 4_096),
        AudioLimits::new(8_000, 48_000, 2, 9, 8, 16_384, 32_768, 65_536, 4_096),
        // Buffers inválidos
        AudioLimits::new(8_000, 48_000, 2, 2, 8, 0, 32_768, 65_536, 4_096),
        AudioLimits::new(8_000, 48_000, 2, 2, 8, 16_384, 32_768, 65_536, 0),
        AudioLimits::new(8_000, 48_000, 2, 2, 8, 16_384, 32_768, 65_536, 16_385),
        AudioLimits::new(8_000, 48_000, 2, 2, 8, 32_769, 32_768, 65_536, 4_096),
        AudioLimits::new(8_000, 48_000, 2, 2, 8, 16_384, 65_537, 65_536, 4_096),
    ];
    for result in invalid_limits {
        assert_eq!(result, Err(AudioError::InvalidLimits));
    }

    // Formatos inválidos por frecuencia o canales
    for bad_rate in [0, 7_999, 96_001, u32::MAX] {
        assert_eq!(
            AudioFormat::new(bad_rate, 2, AudioSampleFormat::PcmF32),
            Err(AudioError::InvalidFormat)
        );
    }
    for bad_channels in [0, 3, u8::MAX] {
        assert_eq!(
            AudioFormat::new(48_000, bad_channels, AudioSampleFormat::PcmF32),
            Err(AudioError::InvalidFormat)
        );
    }

    // Formato válido globalmente rechazado por límites más estrechos
    let narrow_rate =
        AudioLimits::new(8_000, 48_000, 2, 2, 8, 16_384, 32_768, 65_536, 4_096).unwrap();
    let narrow_ch =
        AudioLimits::new(8_000, 96_000, 1, 2, 8, 16_384, 32_768, 65_536, 4_096).unwrap();
    let hi_res = AudioFormat::new(96_000, 2, AudioSampleFormat::PcmF32).unwrap();
    assert_eq!(
        hi_res.validate(&narrow_rate),
        Err(AudioError::InvalidFormat)
    );
    assert_eq!(hi_res.validate(&narrow_ch), Err(AudioError::InvalidFormat));

    // Tamaños fuera de cuota o desalineados
    let limits = AudioLimits::default();
    let fmt = AudioFormat::default();
    assert_eq!(
        limits.validate_stream_config(fmt, 0),
        Err(AudioError::InvalidArgument)
    );
    assert_eq!(
        limits.validate_stream_config(fmt, limits.max_ring_buffer_bytes + 8),
        Err(AudioError::QuotaExceeded)
    );
    assert_eq!(
        limits.validate_stream_config(fmt, 10),
        Err(AudioError::MisalignedPcm)
    );
    assert_eq!(
        limits.validate_write(fmt, limits.max_write_bytes + 8),
        Err(AudioError::QuotaExceeded)
    );
    assert_eq!(
        limits.validate_write(fmt, 3),
        Err(AudioError::MisalignedPcm)
    );

    // Desbordamientos y división entre cero
    assert_eq!(fmt.frames_to_bytes(usize::MAX), None);
    let zero_rate = AudioFormat {
        sample_rate_hz: 0,
        channels: 2,
        sample_format: AudioSampleFormat::PcmF32,
    };
    assert_eq!(zero_rate.frames_to_ms(48_000), None);
    let zero_ch = AudioFormat {
        sample_rate_hz: 48_000,
        channels: 0,
        sample_format: AudioSampleFormat::PcmF32,
    };
    assert_eq!(zero_ch.bytes_to_frames(8), Err(AudioError::InvalidFormat));
    assert_eq!(fmt.ms_to_frames(u64::MAX), None);
}
