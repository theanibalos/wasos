//! Pruebas de integración RH26: operaciones atómicas sin `&Host` global en `host/media` y `host/browser`.
//!
//! Nota: `mod host` es privado en `wasos-app/src/lib.rs`, por lo que los traits y
//! funciones puras de `host::media::ops` y `host::browser::ops` se prueban directamente
//! con dobles mínimos en sus módulos `#[cfg(test)]`. Este archivo verifica la propiedad
//! observable equivalente a través de la API pública de `Host`.

#[test]
fn media_op_minimal_deps() {
    #[cfg(all(feature = "media", feature = "audio"))]
    {
        use wasos_app::Host;
        use wasos_protocol::{AudioFormat, AudioSampleFormat, NavGeneration, SessionId};

        let host = Host::default();
        host.install_audio().unwrap();
        host.install_media().unwrap();

        let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        // Solo audio: no requiere GPU ni ningún otro backend de los 18 del host.
        let pb_id = host
            .media_playback_open(SessionId(1), NavGeneration(0), 0, 0, Some(fmt))
            .unwrap();
        let snap = host.media_playback_info(SessionId(1), pb_id).unwrap();
        assert_eq!(snap.plane_handles, None);
        assert!(snap.audio_stream.is_some());
    }
}

#[test]
fn media_op_revoked_without_host_access() {
    #[cfg(all(feature = "media", feature = "audio"))]
    {
        use wasos_app::Host;
        use wasos_protocol::{
            AudioFormat, AudioSampleFormat, MediaError, NavGeneration, SessionId,
        };

        let host = Host::default();
        host.install_audio().unwrap();
        host.install_media().unwrap();

        let session = SessionId(2);
        let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let pb_id = host
            .media_playback_open(session, NavGeneration(0), 0, 0, Some(fmt))
            .unwrap();
        let grant = host
            .media_grant_source(session, NavGeneration(0), pb_id)
            .unwrap();
        assert!(host.media_revoke_source(session, grant));
        assert!(!host.media_revoke_source(SessionId(99), grant));
        assert_eq!(
            host.media_playback_info(session, pb_id).unwrap_err(),
            MediaError::DecoderNotFound
        );
    }
}
