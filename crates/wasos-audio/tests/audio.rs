use wasos_audio::{AUDIO_PROVIDER_ID, AudioService, RecordingAudioSink, SystemAudioSink};
use wasos_protocol::{
    AudioBridge, AudioError, AudioFormat, AudioLimits, AudioSampleFormat, AudioStreamId, Provider,
    SessionId,
};

fn pattern_pcm(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| seed.wrapping_add((i & 0xFF) as u8))
        .collect()
}

#[test]
fn audio_pcm_stream_and_clock() {
    let (sink, handle) = RecordingAudioSink::new();
    let mut service = AudioService::with_sink(AudioLimits::default(), Box::new(sink)).unwrap();
    assert_eq!(AUDIO_PROVIDER_ID, 18);
    assert_eq!(service.id(), AUDIO_PROVIDER_ID);

    let session = SessionId(1);
    let format = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmI16).unwrap();
    assert_eq!(format.bytes_per_frame(), 4);

    // Ring buffer de 4800 bytes = 1200 frames = 25 ms a 48 kHz estéreo i16.
    let stream = service.open_stream(session, format, 4_800).unwrap();
    assert!(stream.is_valid());
    assert_eq!(service.buffered_bytes_for_stream(session, stream), Ok(0));
    assert_eq!(service.clock_ms(session, stream), Ok(0));

    // Escribir 480 frames (1920 bytes = 10 ms).
    let pcm1 = pattern_pcm(1_920, 1);
    assert_eq!(service.write_pcm(session, stream, &pcm1), Ok(480));
    assert_eq!(
        service.buffered_bytes_for_stream(session, stream),
        Ok(1_920)
    );
    assert_eq!(service.clock_ms(session, stream), Ok(0));

    // Drenar primeros 240 frames (960 bytes = 5 ms).
    assert_eq!(service.drain_stream(stream, 240), Ok(240));
    assert_eq!(service.clock_ms(session, stream), Ok(5));
    assert_eq!(service.buffered_bytes_for_stream(session, stream), Ok(960));
    let chunks = handle.chunks();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].session, session);
    assert_eq!(chunks[0].stream, stream);
    assert_eq!(chunks[0].format, format);
    assert_eq!(chunks[0].pcm_bytes, pcm1[..960]);

    // Drenar segundos 240 frames (960 bytes = 5 ms -> reloj en 10 ms).
    assert_eq!(service.drain_stream(stream, 240), Ok(240));
    assert_eq!(service.clock_ms(session, stream), Ok(10));
    assert_eq!(service.buffered_bytes_for_stream(session, stream), Ok(0));
    assert_eq!(handle.pcm_for_stream(stream), pcm1);

    // Drenar vacío devuelve 0 y conserva el reloj monotónico.
    assert_eq!(service.drain_stream(stream, 240), Ok(0));
    assert_eq!(service.clock_ms(session, stream), Ok(10));

    // Segundo bloque de 480 frames -> reloj en 20 ms.
    let pcm2 = pattern_pcm(1_920, 90);
    assert_eq!(service.write_pcm(session, stream, &pcm2), Ok(480));
    assert_eq!(service.drain_stream(stream, 480), Ok(480));
    assert_eq!(service.clock_ms(session, stream), Ok(20));
    assert_eq!(handle.total_bytes(), 3_840);

    // Mute por sesión: no emite bytes al sink, pero drena y avanza el reloj.
    service.set_session_muted(session, true);
    assert!(service.is_session_muted(session));
    let muted_pcm = pattern_pcm(1_920, 200);
    assert_eq!(service.write_pcm(session, stream, &muted_pcm), Ok(480));
    assert_eq!(service.drain_stream(stream, 480), Ok(480));
    assert_eq!(service.clock_ms(session, stream), Ok(30));
    assert_eq!(service.buffered_bytes_for_stream(session, stream), Ok(0));
    assert_eq!(handle.total_bytes(), 3_840);

    // Desmutear vuelve a emitir muestras al sink.
    service.set_session_muted(session, false);
    assert!(!service.is_session_muted(session));
    let pcm3 = pattern_pcm(1_920, 55);
    assert_eq!(service.write_pcm(session, stream, &pcm3), Ok(480));
    assert_eq!(service.drain_stream(stream, 480), Ok(480));
    assert_eq!(service.clock_ms(session, stream), Ok(40));
    assert_eq!(handle.total_bytes(), 5_760);

    // Cierre de sesión y parada dejan contadores en cero.
    service.close_session(session);
    let stats = service.stats();
    assert_eq!(stats.active_sessions, 0);
    assert_eq!(stats.active_streams, 0);
    assert_eq!(stats.buffered_bytes, 0);
    assert_eq!(stats.muted_sessions, 0);

    service.stop();
    let stopped = service.stats();
    assert_eq!(stopped.active_sessions, 0);
    assert_eq!(stopped.active_streams, 0);
    assert_eq!(stopped.buffered_bytes, 0);
    assert_eq!(stopped.muted_sessions, 0);
}

#[test]
fn audio_quota_and_isolation_attack() {
    let limits = AudioLimits::new(8_000, 48_000, 2, 2, 3, 256, 384, 512, 128).unwrap();
    let (sink, handle) = RecordingAudioSink::new();
    let mut service = AudioService::with_sink(limits, Box::new(sink)).unwrap();
    let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmI16).unwrap();

    let session_a = SessionId(10);
    let session_b = SessionId(20);

    // Cuota de streams por sesión y global.
    let a1 = service.open_stream(session_a, fmt, 128).unwrap();
    let a2 = service.open_stream(session_a, fmt, 128).unwrap();
    assert_eq!(
        service.open_stream(session_a, fmt, 128),
        Err(AudioError::QuotaExceeded)
    );
    let b1 = service.open_stream(session_b, fmt, 128).unwrap();
    assert_eq!(
        service.open_stream(session_b, fmt, 128),
        Err(AudioError::QuotaExceeded)
    );

    // Cuota de reserva de buffer por sesión y global.
    assert_eq!(service.close_stream(session_a, a2), Ok(()));
    assert_eq!(service.close_stream(session_a, a1), Ok(()));
    // session_a tiene 0 reservado, session_b tiene 128 (total 128 de 512).
    let a_big = service.open_stream(session_a, fmt, 256).unwrap();
    assert_eq!(
        service.open_stream(session_a, fmt, 132),
        Err(AudioError::QuotaExceeded)
    );
    // global: session_a=256, session_b=128 (total=384 de 512); +132 => 516 > 512.
    assert_eq!(
        service.open_stream(SessionId(30), fmt, 132),
        Err(AudioError::QuotaExceeded)
    );

    // Cuota de escritura, alineación y buffer lleno sin corrupción.
    assert_eq!(
        service.write_pcm(session_a, a_big, &[0u8; 132]),
        Err(AudioError::QuotaExceeded)
    );
    assert_eq!(
        service.write_pcm(session_a, a_big, &[1u8; 3]),
        Err(AudioError::MisalignedPcm)
    );
    let fill1 = pattern_pcm(128, 10);
    let fill2 = pattern_pcm(128, 140);
    assert_eq!(service.write_pcm(session_a, a_big, &fill1), Ok(32));
    assert_eq!(service.write_pcm(session_a, a_big, &fill2), Ok(32));
    assert_eq!(
        service.write_pcm(session_a, a_big, &[99u8; 4]),
        Err(AudioError::BufferFull)
    );
    assert_eq!(service.buffered_bytes_for_stream(session_a, a_big), Ok(256));

    // Aislamiento de handles y ownership entre sesiones.
    assert_eq!(
        service.write_pcm(session_b, a_big, &[0u8; 4]),
        Err(AudioError::WrongOwner)
    );
    assert_eq!(
        service.clock_ms(session_b, a_big),
        Err(AudioError::WrongOwner)
    );
    assert_eq!(
        service.close_stream(session_b, a_big),
        Err(AudioError::WrongOwner)
    );
    assert_eq!(
        service.write_pcm(session_a, AudioStreamId(0), &[0u8; 4]),
        Err(AudioError::InvalidHandle)
    );
    assert_eq!(
        service.clock_ms(session_a, AudioStreamId(999)),
        Err(AudioError::StreamNotFound)
    );

    // Mute por sesión no afecta ni mezcla con la otra sesión.
    let pcm_b = pattern_pcm(64, 7);
    assert_eq!(service.write_pcm(session_b, b1, &pcm_b), Ok(16));
    service.set_session_muted(session_a, true);
    assert_eq!(service.drain_all(64), Ok(80));
    assert_eq!(handle.pcm_for_session(session_a), Vec::<u8>::new());
    assert_eq!(handle.pcm_for_session(session_b), pcm_b);
    assert_eq!(service.frames_played(session_a, a_big), Ok(64));
    assert_eq!(service.frames_played(session_b, b1), Ok(16));

    // Cerrar sesión A libera sus recursos y cuotas sin afectar sesión B.
    service.set_session_muted(session_a, false);
    service.close_session(session_a);
    assert_eq!(service.session_stream_count(session_a), 0);
    assert_eq!(service.session_reserved_bytes(session_a), 0);
    assert_eq!(service.session_stream_count(session_b), 1);
    assert_eq!(service.session_reserved_bytes(session_b), 128);
    assert_eq!(service.frames_played(session_b, b1), Ok(16));

    // Mute global silencia ambas sesiones.
    let a_new = service.open_stream(session_a, fmt, 128).unwrap();
    let before = handle.total_bytes();
    service.set_global_muted(true);
    assert!(service.is_global_muted());
    assert_eq!(
        service.write_pcm(session_a, a_new, &pattern_pcm(32, 3)),
        Ok(8)
    );
    assert_eq!(service.write_pcm(session_b, b1, &pattern_pcm(32, 5)), Ok(8));
    assert_eq!(service.drain_all(16), Ok(16));
    assert_eq!(handle.total_bytes(), before);
    assert_eq!(service.stats().global_muted, true);
}

#[test]
fn audio_system_sink_fallback_or_open() {
    let _sink = SystemAudioSink::open_or_null();

    let mut service = AudioService::with_system_output(AudioLimits::default()).unwrap();
    let session = SessionId(42);
    let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmI16).unwrap();
    let stream = service.open_stream(session, fmt, 4_800).unwrap();

    let pcm = pattern_pcm(1_920, 17);
    assert_eq!(service.write_pcm(session, stream, &pcm), Ok(480));
    assert_eq!(service.drain_stream(stream, 480), Ok(480));
    // La salida real consume la cola desde el callback. La salida nula
    // completa la entrega de inmediato. Ambas deben alcanzar los 480 frames.
    assert_eq!(service.frames_played(session, stream), Ok(480));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    let mut previous = 0;
    loop {
        let clock = service.clock_ms(session, stream).unwrap();
        assert!((previous..=10).contains(&clock));
        if clock == 10 {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "audio detenido");
        previous = clock;
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(service.clock_ms(session, stream), Ok(10));
    assert_eq!(service.buffered_bytes_for_stream(session, stream), Ok(0));

    service.close_session(session);
    assert_eq!(service.stats().active_streams, 0);
}

#[test]
fn audio_system_sink_muted_and_drop_attack() {
    let mut service = AudioService::with_system_output(AudioLimits::default()).unwrap();
    let sid = SessionId(99);
    let fmt_f32 = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
    let fmt_i16 = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmI16).unwrap();

    let s_f32 = service.open_stream(sid, fmt_f32, 4_096).unwrap();
    let s_i16 = service.open_stream(sid, fmt_i16, 4_096).unwrap();

    let mut hostile_f32 = Vec::new();
    for sample in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        100.0,
        -100.0,
        0.25,
        -0.25,
        0.0,
    ] {
        hostile_f32.extend_from_slice(&sample.to_le_bytes());
    }

    // Muteada: no emite muestras, drena limpio y avanza el reloj.
    service.set_session_muted(sid, true);
    assert_eq!(service.write_pcm(sid, s_f32, &hostile_f32), Ok(4));
    assert_eq!(service.write_pcm(sid, s_i16, &pattern_pcm(64, 5)), Ok(16));
    assert_eq!(service.drain_all(64), Ok(20));
    assert_eq!(service.stats().buffered_bytes, 0);
    assert_eq!(service.frames_played(sid, s_f32), Ok(4));
    assert_eq!(service.frames_played(sid, s_i16), Ok(16));

    // Desmuteada: muestras hostiles f32 (NaN/Inf/±100) se sanitizan sin pánico.
    service.set_session_muted(sid, false);
    assert_eq!(service.write_pcm(sid, s_f32, &hostile_f32), Ok(4));
    assert_eq!(service.drain_stream(s_f32, 4), Ok(4));
    assert_eq!(service.stats().buffered_bytes, 0);

    // Cierre de sesión, stop y drop limpian sin bloquear.
    service.close_session(sid);
    service.stop();
    let stats = service.stats();
    assert_eq!(stats.active_sessions, 0);
    assert_eq!(stats.active_streams, 0);
    assert_eq!(stats.buffered_bytes, 0);
    assert_eq!(stats.muted_sessions, 0);
    drop(service);
}
