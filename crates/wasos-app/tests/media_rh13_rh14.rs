//! Pruebas de RH13 (ganancia fuera del host) y RH14 (previsualización YUV fuera del host multimedia).

#[cfg(feature = "media")]
fn f32le_bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

#[cfg(feature = "media")]
fn bytes_to_f32le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

#[cfg(feature = "media")]
#[test]
fn media_gain_reference() {
    let base = [-1.0_f32, -0.5, 0.0, 0.25, 0.75, 1.0];

    // 0%: silencio exacto.
    let mut buf = f32le_bytes(&base);
    wasos_media::pcm::scale_pcm_f32le_in_place(&mut buf, 0);
    assert_eq!(bytes_to_f32le(&buf), vec![0.0_f32; base.len()]);

    // 50%: coincidencia exacta con referencia matemática f32.
    let mut buf = f32le_bytes(&base);
    wasos_media::pcm::scale_pcm_f32le_in_place(&mut buf, 50);
    let expected: Vec<f32> = base.iter().map(|s| s * (50.0_f32 / 100.0)).collect();
    assert_eq!(bytes_to_f32le(&buf), expected);

    // 100%: sin alteración.
    let mut buf = f32le_bytes(&base);
    let original = buf.clone();
    wasos_media::pcm::scale_pcm_f32le_in_place(&mut buf, 100);
    assert_eq!(buf, original);

    // >100%: sin alteración.
    let mut buf = f32le_bytes(&base);
    wasos_media::pcm::scale_pcm_f32le_in_place(&mut buf, 150);
    assert_eq!(buf, original);
}

#[cfg(all(feature = "media", feature = "audio"))]
#[test]
fn media_mute_neighbor_unchanged() {
    use wasos_app::{DecodedAudioFrame, Host};
    use wasos_protocol::{
        AudioFormat, AudioLimits, AudioSampleFormat, MediaAudioFrame, MediaBufferLease,
        MediaDecoderId, MediaFrameLeaseId, MediaGeneration, MediaTrackId, NavGeneration, SessionId,
    };

    let host = Host::default();
    let (sink, recorded) = wasos_audio::RecordingAudioSink::new();
    host.install_audio_with_sink(AudioLimits::default(), Box::new(sink))
        .unwrap();
    host.install_media().unwrap();

    let s1 = SessionId(11);
    let s2 = SessionId(22);
    let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmF32).unwrap();
    let pb1 = host
        .media_playback_open(s1, NavGeneration(0), 0, 0, Some(fmt))
        .unwrap();
    let pb2 = host
        .media_playback_open(s2, NavGeneration(0), 0, 0, Some(fmt))
        .unwrap();

    host.media_playback_set_volume(s1, pb1, 0).unwrap();

    let samples = [0.5_f32, -0.5, 0.25, -0.25, 0.75, -0.75, 1.0, -1.0];
    let pcm = f32le_bytes(&samples);
    let make_chunk = |session: SessionId, lease_id: u64| DecodedAudioFrame {
        meta: MediaAudioFrame {
            lease: MediaBufferLease::new(
                MediaFrameLeaseId(lease_id),
                session,
                MediaDecoderId(lease_id),
                MediaGeneration(1),
                MediaTrackId(1),
                pcm.len(),
            )
            .unwrap(),
            format: fmt,
            frame_count: (samples.len() / 2) as u32,
            offset_bytes: 0,
            byte_len: pcm.len(),
            pts: 0,
            pts_ms: 0,
            duration_ticks: 0,
        },
        data: pcm.clone(),
    };

    host.media_playback_submit_audio(
        s1,
        pb1,
        MediaGeneration(1),
        NavGeneration(0),
        make_chunk(s1, 1),
    )
    .unwrap();
    host.media_playback_submit_audio(
        s2,
        pb2,
        MediaGeneration(1),
        NavGeneration(0),
        make_chunk(s2, 2),
    )
    .unwrap();

    host.media_playback_tick(s1, pb1).unwrap();
    host.media_playback_tick(s2, pb2).unwrap();
    host.audio_drain_all(samples.len()).unwrap();

    let out1 = bytes_to_f32le(&recorded.pcm_for_session(s1));
    let out2 = bytes_to_f32le(&recorded.pcm_for_session(s2));
    assert_eq!(out1.len(), samples.len());
    assert_eq!(out2.len(), samples.len());
    assert!(out1.iter().all(|&s| s == 0.0), "s1 debe quedar en silencio");
    assert_eq!(out2, samples, "s2 no debe verse afectada al silenciar s1");
}

#[cfg(feature = "gpu")]
mod gpu_mock {
    use std::collections::BTreeMap;
    use wasos_protocol::{
        GpuBindGroupEntry, GpuBridge, GpuBufferUsage, GpuError, GpuHandle, GpuPipelineDesc,
        GpuTextureDesc, SessionId,
    };

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum ResourceKind {
        Shader(String),
        Buffer {
            usage: GpuBufferUsage,
            size: usize,
            data: Vec<u8>,
        },
        Texture(GpuTextureDesc),
        TexturePipeline {
            desc: GpuPipelineDesc,
            planes: Vec<GpuHandle>,
        },
    }

    pub struct RecordingGpuBridge {
        next_handle: u32,
        pub resources: BTreeMap<u32, (SessionId, ResourceKind)>,
        pub submitted: Vec<(SessionId, Vec<u8>)>,
        pub created_count: usize,
        pub destroyed_count: usize,
        pub vram_bytes: usize,
    }

    impl Default for RecordingGpuBridge {
        fn default() -> Self {
            Self {
                next_handle: 1,
                resources: BTreeMap::new(),
                submitted: Vec::new(),
                created_count: 0,
                destroyed_count: 0,
                vram_bytes: 0,
            }
        }
    }

    impl RecordingGpuBridge {
        fn alloc(&mut self, session: SessionId, kind: ResourceKind) -> GpuHandle {
            let id = self.next_handle;
            self.next_handle += 1;
            self.created_count += 1;
            self.resources.insert(id, (session, kind));
            GpuHandle(id)
        }
    }

    impl GpuBridge for RecordingGpuBridge {
        fn create_buffer(
            &mut self,
            session: SessionId,
            usage: GpuBufferUsage,
            size: usize,
        ) -> Result<GpuHandle, GpuError> {
            self.vram_bytes += size;
            Ok(self.alloc(
                session,
                ResourceKind::Buffer {
                    usage,
                    size,
                    data: vec![0; size],
                },
            ))
        }

        fn write_buffer(
            &mut self,
            session: SessionId,
            handle: GpuHandle,
            offset: usize,
            data: &[u8],
        ) -> Result<(), GpuError> {
            let Some((owner, ResourceKind::Buffer { data: dst, .. })) =
                self.resources.get_mut(&handle.0)
            else {
                return Err(GpuError::InvalidHandle);
            };
            if *owner != session {
                return Err(GpuError::PermissionDenied);
            }
            let end = offset
                .checked_add(data.len())
                .ok_or(GpuError::InvalidArgument)?;
            let slice = dst.get_mut(offset..end).ok_or(GpuError::InvalidArgument)?;
            slice.copy_from_slice(data);
            Ok(())
        }

        fn create_texture(
            &mut self,
            session: SessionId,
            desc: GpuTextureDesc,
        ) -> Result<GpuHandle, GpuError> {
            self.vram_bytes += (desc.width as usize) * (desc.height as usize);
            Ok(self.alloc(session, ResourceKind::Texture(desc)))
        }

        fn write_texture(
            &mut self,
            _session: SessionId,
            _handle: GpuHandle,
            _bytes_per_row: u32,
            _data: &[u8],
        ) -> Result<(), GpuError> {
            Ok(())
        }

        fn create_texture_pipeline(
            &mut self,
            session: SessionId,
            desc: GpuPipelineDesc,
            planes: &[GpuHandle],
        ) -> Result<GpuHandle, GpuError> {
            match self.resources.get(&desc.shader.0) {
                Some((owner, ResourceKind::Shader(_))) if *owner == session => {}
                Some(_) => return Err(GpuError::PermissionDenied),
                None => return Err(GpuError::InvalidHandle),
            }
            for plane in planes {
                match self.resources.get(&plane.0) {
                    Some((owner, ResourceKind::Texture(_))) if *owner == session => {}
                    Some(_) => return Err(GpuError::PermissionDenied),
                    None => return Err(GpuError::InvalidHandle),
                }
            }
            Ok(self.alloc(
                session,
                ResourceKind::TexturePipeline {
                    desc,
                    planes: planes.to_vec(),
                },
            ))
        }

        fn create_render_target(
            &mut self,
            _session: SessionId,
            _desc: GpuTextureDesc,
        ) -> Result<GpuHandle, GpuError> {
            Err(GpuError::Unavailable)
        }

        fn create_bind_group(
            &mut self,
            _session: SessionId,
            _entries: &[GpuBindGroupEntry],
        ) -> Result<GpuHandle, GpuError> {
            Err(GpuError::Unavailable)
        }

        fn create_bind_group_pipeline(
            &mut self,
            _session: SessionId,
            _desc: GpuPipelineDesc,
            _bind_groups: &[GpuHandle],
        ) -> Result<GpuHandle, GpuError> {
            Err(GpuError::Unavailable)
        }

        fn create_compute_pipeline(
            &mut self,
            _session: SessionId,
            _shader: GpuHandle,
            _entry_point: &str,
            _bind_groups: &[GpuHandle],
        ) -> Result<GpuHandle, GpuError> {
            Err(GpuError::Unavailable)
        }

        fn create_shader(&mut self, session: SessionId, wgsl: &str) -> Result<GpuHandle, GpuError> {
            Ok(self.alloc(session, ResourceKind::Shader(wgsl.to_owned())))
        }

        fn create_pipeline(
            &mut self,
            _session: SessionId,
            _desc: GpuPipelineDesc,
        ) -> Result<GpuHandle, GpuError> {
            Err(GpuError::Unavailable)
        }

        fn submit_commands(
            &mut self,
            session: SessionId,
            cmd_bytes: &[u8],
        ) -> Result<(), GpuError> {
            self.submitted.push((session, cmd_bytes.to_vec()));
            Ok(())
        }

        fn read_buffer(
            &mut self,
            _session: SessionId,
            _handle: GpuHandle,
            _offset: usize,
            _len: usize,
        ) -> Result<Vec<u8>, GpuError> {
            Err(GpuError::Unavailable)
        }

        fn destroy_handle(
            &mut self,
            session: SessionId,
            handle: GpuHandle,
        ) -> Result<(), GpuError> {
            let Some((owner, _)) = self.resources.get(&handle.0) else {
                return Err(GpuError::InvalidHandle);
            };
            if *owner != session {
                return Err(GpuError::PermissionDenied);
            }
            let (_, kind) = self.resources.remove(&handle.0).unwrap();
            self.destroyed_count += 1;
            match kind {
                ResourceKind::Buffer { size, .. } => {
                    self.vram_bytes = self.vram_bytes.saturating_sub(size);
                }
                ResourceKind::Texture(desc) => {
                    self.vram_bytes = self
                        .vram_bytes
                        .saturating_sub((desc.width as usize) * (desc.height as usize));
                }
                _ => {}
            }
            Ok(())
        }
    }
}

#[cfg(feature = "gpu")]
#[test]
fn preview_reference_frame() {
    use gpu_mock::{RecordingGpuBridge, ResourceKind};
    use wasos_protocol::{
        GpuBridge, GpuBufferUsage, GpuCommand, GpuLimits, GpuTextureDesc, GpuTextureFormat,
        GpuVertexLayout, SessionId, decode_gpu_commands,
    };

    // El host multimedia ya no debe definir el shader WGSL de previsualización.
    let playback_src = include_str!("../src/host/media/playback.rs");
    assert!(!playback_src.contains("@vertex"));
    assert!(!playback_src.contains("@fragment"));
    assert!(!playback_src.contains("WGSL_MEDIA_YUV"));

    let session = SessionId(7);
    let mut bridge = RecordingGpuBridge::default();
    let y = bridge
        .create_texture(
            session,
            GpuTextureDesc {
                width: 4,
                height: 4,
                format: GpuTextureFormat::R8Unorm,
            },
        )
        .unwrap();
    let u = bridge
        .create_texture(
            session,
            GpuTextureDesc {
                width: 2,
                height: 2,
                format: GpuTextureFormat::R8Unorm,
            },
        )
        .unwrap();
    let v = bridge
        .create_texture(
            session,
            GpuTextureDesc {
                width: 2,
                height: 2,
                format: GpuTextureFormat::R8Unorm,
            },
        )
        .unwrap();

    let [shader, vbuf, pipeline] =
        wasos_gpu::preview::create_yuv_preview_pipeline(&mut bridge, session, [y, u, v]).unwrap();

    match &bridge.resources.get(&shader.0).unwrap().1 {
        ResourceKind::Shader(wgsl) => {
            assert!(wgsl.contains("@vertex"));
            assert!(wgsl.contains("@fragment"));
        }
        other => panic!("se esperaba shader, recibido {other:?}"),
    }
    match &bridge.resources.get(&vbuf.0).unwrap().1 {
        ResourceKind::Buffer { usage, size, data } => {
            assert_eq!(*usage, GpuBufferUsage::Vertex);
            assert_eq!(*size, 18 * std::mem::size_of::<f32>());
            assert_eq!(data.len(), *size);
        }
        other => panic!("se esperaba buffer de vértices, recibido {other:?}"),
    }
    match &bridge.resources.get(&pipeline.0).unwrap().1 {
        ResourceKind::TexturePipeline { desc, planes } => {
            assert_eq!(desc.shader, shader);
            assert_eq!(desc.vertex_layout, GpuVertexLayout::Pos3Color3);
            assert!(!desc.depth_test && !desc.cull_back && !desc.alpha_blend && !desc.line_list);
            assert_eq!(planes, &[y, u, v]);
        }
        other => panic!("se esperaba pipeline de textura, recibido {other:?}"),
    }

    wasos_gpu::preview::submit_yuv_preview(&mut bridge, session, pipeline, vbuf).unwrap();
    assert_eq!(bridge.submitted.len(), 1);
    assert_eq!(bridge.submitted[0].0, session);
    let cmds = decode_gpu_commands(&bridge.submitted[0].1, &GpuLimits::default()).unwrap();
    assert_eq!(
        cmds,
        vec![
            GpuCommand::SetPipeline(pipeline),
            GpuCommand::SetVertexBuffer {
                slot: 0,
                buffer: vbuf,
            },
            GpuCommand::Draw {
                vertex_count: 3,
                first_vertex: 0,
                first_instance: 0,
                instance_count: 1,
            },
        ]
    );
}

#[cfg(feature = "gpu")]
#[test]
fn preview_revoked_planes() {
    use gpu_mock::RecordingGpuBridge;
    use wasos_protocol::{GpuBridge, GpuError, GpuTextureDesc, GpuTextureFormat, SessionId};

    let owner = SessionId(1);
    let attacker = SessionId(2);
    let mut bridge = RecordingGpuBridge::default();

    let desc = GpuTextureDesc {
        width: 4,
        height: 4,
        format: GpuTextureFormat::R8Unorm,
    };
    let planes = [
        bridge.create_texture(owner, desc).unwrap(),
        bridge.create_texture(owner, desc).unwrap(),
        bridge.create_texture(owner, desc).unwrap(),
    ];
    let vram_with_planes = bridge.vram_bytes;
    let res_with_planes = bridge.resources.len();

    // Planos de otra sesión: falla con PermissionDenied y no fuga shader/vbuf ni VRAM.
    let err = wasos_gpu::preview::create_yuv_preview_pipeline(&mut bridge, attacker, planes);
    assert_eq!(err, Err(GpuError::PermissionDenied));
    assert_eq!(bridge.vram_bytes, vram_with_planes);
    assert_eq!(bridge.resources.len(), res_with_planes);

    // Planos destruidos: falla con InvalidHandle y no fuga shader/vbuf ni VRAM.
    for h in planes {
        bridge.destroy_handle(owner, h).unwrap();
    }
    assert_eq!(bridge.vram_bytes, 0);
    assert_eq!(bridge.resources.len(), 0);

    let err = wasos_gpu::preview::create_yuv_preview_pipeline(&mut bridge, owner, planes);
    assert_eq!(err, Err(GpuError::InvalidHandle));
    assert_eq!(bridge.vram_bytes, 0);
    assert_eq!(bridge.resources.len(), 0);
}
