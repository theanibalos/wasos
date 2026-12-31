//! Operaciones multimedia atómicas con dependencias mínimas, sin `&Host` global.

use wasos_protocol::{
    AudioFormat, AudioStreamId, GpuHandle, MediaError, MediaLimits, MediaPixelFormat,
    NavGeneration, SessionId,
};

/// Validación mínima de la generación de navegación vigente para una sesión.
pub trait MediaNavCheck {
    fn validate_nav(&self, session: SessionId, nav_gen: NavGeneration) -> Result<(), MediaError>;
}

/// Asignación y reversión atómica de los tres planos GPU YUV (`R8Unorm`).
pub trait MediaGpuPlaneAllocator {
    fn alloc_yuv_planes(
        &mut self,
        session: SessionId,
        width: u32,
        height: u32,
    ) -> Result<[GpuHandle; 3], MediaError>;

    fn destroy_yuv_planes(&mut self, session: SessionId, handles: [GpuHandle; 3]);
}

/// Apertura mínima de un stream de audio con un anillo acotado.
pub trait MediaAudioStreamOpener {
    fn open_audio_stream(
        &mut self,
        session: SessionId,
        fmt: AudioFormat,
        ring_bytes: usize,
    ) -> Result<AudioStreamId, MediaError>;
}

/// Autorización mínima sobre una referencia opaca de fuente multimedia.
#[allow(dead_code)]
pub trait MediaSourceAuthorizer {
    fn is_source_authorized(&self, session: SessionId, source_handle: u64) -> bool;
}

/// Lectura acotada de un rango de bytes de la fuente multimedia.
pub trait MediaBoundRangeReader {
    fn read_range(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, MediaError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenMediaPlaybackRequest {
    pub session: SessionId,
    pub nav_gen: NavGeneration,
    pub width: u32,
    pub height: u32,
    pub audio_format: Option<AudioFormat>,
    pub ring_bytes: usize,
}

/// Valida navegación y dimensiones, asigna planos YUV y abre el stream de audio.
/// Si falla la apertura de audio tras asignar GPU, libera los tres planos antes de retornar error.
pub fn open_media_playback_op(
    req: OpenMediaPlaybackRequest,
    nav: &dyn MediaNavCheck,
    gpu: &mut dyn MediaGpuPlaneAllocator,
    audio: &mut dyn MediaAudioStreamOpener,
) -> Result<(Option<[GpuHandle; 3]>, Option<AudioStreamId>), MediaError> {
    nav.validate_nav(req.session, req.nav_gen)?;

    let has_video = req.width > 0 || req.height > 0;
    if !has_video && req.audio_format.is_none() {
        return Err(MediaError::InvalidConfig);
    }
    if has_video {
        MediaLimits::default().validate_frame_bytes(
            req.width,
            req.height,
            MediaPixelFormat::Yuv420p,
        )?;
    }

    let plane_handles = if has_video {
        Some(gpu.alloc_yuv_planes(req.session, req.width, req.height)?)
    } else {
        None
    };

    let audio_stream = if let Some(fmt) = req.audio_format {
        match audio.open_audio_stream(req.session, fmt, req.ring_bytes) {
            Ok(stream) => Some(stream),
            Err(err) => {
                if let Some(handles) = plane_handles {
                    gpu.destroy_yuv_planes(req.session, handles);
                }
                return Err(err);
            }
        }
    } else {
        None
    };

    Ok((plane_handles, audio_stream))
}

/// Lee un rango de bytes comprobando la autorización antes y después de leer.
/// Si el permiso fue revocado mientras la lectura estaba en curso, descarta los bytes
/// leídos y devuelve `Err(MediaError::WrongOwner)`.
#[allow(dead_code)]
pub fn read_authorized_media_range_op(
    session: SessionId,
    source_handle: u64,
    offset: u64,
    len: usize,
    authorizer: &dyn MediaSourceAuthorizer,
    reader: &mut dyn MediaBoundRangeReader,
) -> Result<Vec<u8>, MediaError> {
    if !authorizer.is_source_authorized(session, source_handle) {
        return Err(MediaError::WrongOwner);
    }
    let bytes = reader.read_range(offset, len)?;
    if !authorizer.is_source_authorized(session, source_handle) {
        return Err(MediaError::WrongOwner);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use wasos_protocol::AudioSampleFormat;

    struct FakeNav {
        allow: bool,
    }

    impl MediaNavCheck for FakeNav {
        fn validate_nav(
            &self,
            _session: SessionId,
            _nav_gen: NavGeneration,
        ) -> Result<(), MediaError> {
            if self.allow {
                Ok(())
            } else {
                Err(MediaError::StaleGeneration)
            }
        }
    }

    struct FakeGpu {
        allocated: Vec<[GpuHandle; 3]>,
        destroyed: Vec<[GpuHandle; 3]>,
        next_handle: u32,
    }

    impl FakeGpu {
        fn new() -> Self {
            Self {
                allocated: Vec::new(),
                destroyed: Vec::new(),
                next_handle: 1,
            }
        }
    }

    impl MediaGpuPlaneAllocator for FakeGpu {
        fn alloc_yuv_planes(
            &mut self,
            _session: SessionId,
            _width: u32,
            _height: u32,
        ) -> Result<[GpuHandle; 3], MediaError> {
            let y = GpuHandle(self.next_handle);
            let u = GpuHandle(self.next_handle + 1);
            let v = GpuHandle(self.next_handle + 2);
            self.next_handle += 3;
            let triple = [y, u, v];
            self.allocated.push(triple);
            Ok(triple)
        }

        fn destroy_yuv_planes(&mut self, _session: SessionId, handles: [GpuHandle; 3]) {
            self.destroyed.push(handles);
        }
    }

    struct FakeAudio {
        fail: Option<MediaError>,
        opened: u32,
    }

    impl MediaAudioStreamOpener for FakeAudio {
        fn open_audio_stream(
            &mut self,
            _session: SessionId,
            _fmt: AudioFormat,
            _ring_bytes: usize,
        ) -> Result<AudioStreamId, MediaError> {
            if let Some(err) = self.fail {
                return Err(err);
            }
            self.opened += 1;
            Ok(AudioStreamId(self.opened))
        }
    }

    struct ToggleAuthorizer<'a> {
        authorized: &'a Cell<bool>,
    }

    impl MediaSourceAuthorizer for ToggleAuthorizer<'_> {
        fn is_source_authorized(&self, _session: SessionId, _source_handle: u64) -> bool {
            self.authorized.get()
        }
    }

    struct RevokingReader<'a> {
        authorized: &'a Cell<bool>,
        payload: Vec<u8>,
        read_count: usize,
        revoke_during_read: bool,
    }

    impl MediaBoundRangeReader for RevokingReader<'_> {
        fn read_range(&mut self, _offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
            self.read_count += 1;
            if self.revoke_during_read {
                self.authorized.set(false);
            }
            Ok(self.payload.iter().copied().take(len).collect())
        }
    }

    #[test]
    fn media_op_minimal_deps() {
        let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
        let req = OpenMediaPlaybackRequest {
            session: SessionId(7),
            nav_gen: NavGeneration(1),
            width: 320,
            height: 240,
            audio_format: Some(fmt),
            ring_bytes: 16 * 1024,
        };
        let nav = FakeNav { allow: true };
        let mut gpu = FakeGpu::new();
        let mut audio = FakeAudio {
            fail: None,
            opened: 0,
        };

        let (planes, stream) = open_media_playback_op(req, &nav, &mut gpu, &mut audio).unwrap();
        assert_eq!(planes, Some([GpuHandle(1), GpuHandle(2), GpuHandle(3)]));
        assert_eq!(stream, Some(AudioStreamId(1)));
        assert!(gpu.destroyed.is_empty());

        // Si audio falla tras asignar GPU, los tres planos se destruyen.
        let mut audio_fail = FakeAudio {
            fail: Some(MediaError::QuotaExceeded),
            opened: 0,
        };
        let err = open_media_playback_op(req, &nav, &mut gpu, &mut audio_fail).unwrap_err();
        assert_eq!(err, MediaError::QuotaExceeded);
        assert_eq!(
            gpu.destroyed,
            vec![[GpuHandle(4), GpuHandle(5), GpuHandle(6)]]
        );
    }

    #[test]
    fn media_op_revoked_without_host_access() {
        let authorized = Cell::new(true);
        let auth = ToggleAuthorizer {
            authorized: &authorized,
        };

        // Lectura válida mientras está autorizado.
        let mut ok_reader = RevokingReader {
            authorized: &authorized,
            payload: b"abcdef".to_vec(),
            read_count: 0,
            revoke_during_read: false,
        };
        let bytes =
            read_authorized_media_range_op(SessionId(1), 42, 0, 4, &auth, &mut ok_reader).unwrap();
        assert_eq!(bytes, b"abcd");
        assert_eq!(ok_reader.read_count, 1);

        // Si se revoca durante la lectura, no se entregan bytes.
        let mut mid_revoke_reader = RevokingReader {
            authorized: &authorized,
            payload: b"secret".to_vec(),
            read_count: 0,
            revoke_during_read: true,
        };
        let err =
            read_authorized_media_range_op(SessionId(1), 42, 0, 6, &auth, &mut mid_revoke_reader)
                .unwrap_err();
        assert_eq!(err, MediaError::WrongOwner);
        assert_eq!(mid_revoke_reader.read_count, 1);

        // Ya revocado: ni siquiera se invoca el lector.
        let mut post_revoke_reader = RevokingReader {
            authorized: &authorized,
            payload: b"never".to_vec(),
            read_count: 0,
            revoke_during_read: false,
        };
        let err =
            read_authorized_media_range_op(SessionId(1), 42, 0, 5, &auth, &mut post_revoke_reader)
                .unwrap_err();
        assert_eq!(err, MediaError::WrongOwner);
        assert_eq!(post_revoke_reader.read_count, 0);
    }
}
