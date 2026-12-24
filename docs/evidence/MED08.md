# Evidencia · MED08

- **ID**: `MED08` (M30, antes de M31)
- **Propiedad comprobada**: Reproducción de vídeo 4K (`3840×2160`, ~11,9 MiB/frame YUV420p) con transporte acotado por memoria compartida (`memfd` sellado con `F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_SEAL`, mapeado `PROT_READ` en el host) entre `wasos-media-helper` y el host, soporte de códecs HEVC (H.265) y AV1, e inicialización opcional de decodificación por hardware (VA-API / NVDEC / Vulkan Video) con *fallback* limpio a CPU bajo el mismo filtro `seccomp-bpf`.
- **Entorno**: destino remoto `./dev --remote` (`wasos-builder`, Debian/Xeon, 24 CPUs, 62 GiB RAM, `rustc 1.99.1`, FFmpeg 7.1.6 con `x265 4.1` y `SVT-AV1 v2.3.0`).

## Archivos modificados

- [crates/wasos-protocol/src/media.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-protocol/src/media.rs): añadida variante `MediaCodec::Hevc` en `MediaTrackKind::Video` (mantenidos `MEDIA_MAX_FRAME_WIDTH = 3840`, `MEDIA_MAX_FRAME_HEIGHT = 2160`, `MEDIA_MAX_FRAME_BYTES = 32 MiB`, `MEDIA_MAX_PACKET_BYTES = 4 MiB`).
- [crates/wasos-protocol/tests/media.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-protocol/tests/media.rs): actualizado el `match` exhaustivo de `MediaCodec` con `MediaCodec::Hevc`.
- [crates/wasos-media/src/protocol.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-media/src/protocol.rs): `TAG_VIDEO_FRAME_SHM_OK = 25`, `decode_codec` `7 => MediaCodec::Hevc`, `decode_video_open_ok` con `shm_capacity_bytes`, `decode_video_frame_shm_ok` (cabecera exacta de 112 B, validación previa de dimensiones/planos/cuota y snapshot seguro desde `&shm_slice[..capacity_bytes]`), `MEDIA_HELPER_MAX_SOURCE_READS = 4096` y `MEDIA_HELPER_MAX_TOTAL_SOURCE_BYTES = 128 MiB`.
- [crates/wasos-media/src/transport.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-media/src/transport.rs): `ShmRegion` en Linux (`memfd_create`, `ftruncate`, `F_ADD_SEALS`, `mmap PROT_READ`), duplicación `dup2` a `MEDIA_SHM_FD = 3` en `pre_exec`, recepción de `TAG_VIDEO_FRAME_SHM_OK` y liberación en `close_and_reap` / `kill_and_reap`.
- [crates/wasos-media/src/lib.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-media/src/lib.rs): reexportación de `TAG_VIDEO_FRAME_SHM_OK` y paso de `self.limits.max_frame_bytes` a `HelperProcess::spawn_and_handshake`.
- [crates/wasos-media/helper/wasos_media_helper.c](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-media/helper/wasos_media_helper.c): `TAG_VIDEO_FRAME_SHM_OK`, `CODEC_HEVC`, `RLIMIT_AS = 1024 MiB`, `RLIMIT_CPU = 60 s` (conservando `RLIMIT_CORE = 0`, `RLIMIT_NOFILE = 16`, `RLIMIT_FSIZE = 0`, `PR_SET_NO_NEW_PRIVS = 1` y el mismo filtro `seccomp-bpf`), `try_init_hwaccel` (VA-API / CUDA-NVDEC / Vulkan Video) con *fallback* CPU, soporte de `AV_PIX_FMT_YUV420P`/`YUVJ420P`/`NV12`, y escritura en `MEDIA_SHM_FD` cuando está presente.
- [crates/wasos-app/src/host/media/mod.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-app/src/host/media/mod.rs): `MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES = 48 * 1024 * 1024`.
- [crates/wasos-app/src/host/media/fixture.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-app/src/host/media/fixture.rs): aceptación de `MediaCodec::H264 | MediaCodec::Hevc | MediaCodec::Vp9 | MediaCodec::Av1` y estimación real de bytes por frame en `pump_fixture_for_playback`.
- [crates/wasos-app/tests/player.rs](file:///home/anibalos/Documents/experimentos/wasos/crates/wasos-app/tests/player.rs): pruebas `media_4k_playback` y `media_4k_oversize_attack`.
- [SECURITY.md](file:///home/anibalos/Documents/experimentos/wasos/SECURITY.md), [ROADMAP_CHECKLIST.md](file:///home/anibalos/Documents/experimentos/wasos/ROADMAP_CHECKLIST.md), [AI_CONTEXT.md](file:///home/anibalos/Documents/experimentos/wasos/AI_CONTEXT.md).

## Comandos exactos y resultados

```sh
python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check
# exit 0

./dev --remote case wasos-protocol media --test media
# test media_contract_valid ... ok
# test media_invalid_frame_lease ... ok
# test media_track_frame_cycle ... ok
# test malformed_media_and_quota_rejected ... ok
# test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

./dev --remote case wasos-app media_4k_playback --test player --all-features
# build-media-helper: /home/anibalos/wasos/target/wasos-media-helper
# (incluye probe + decodificación de HEVC libx265 y AV1 libsvtav1)
# test mp4_fixture_tests::media_4k_playback ... ok
# test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 17 filtered out; finished in 2.21s

./dev --remote case wasos-app media_4k_oversize_attack --test player --all-features
# test mp4_fixture_tests::media_4k_oversize_attack ... ok
# test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 17 filtered out; finished in 1.37s

./dev --remote case wasos-app remove_media --test removal --all-features
# test remove_media ... ok
# test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 18 filtered out; finished in 89.83s

./dev --remote gate
# exit 0 (Duration: 6m7s) — check, perfiles, scripts, browser, test del workspace y doc-tests en verde
```

## Ataques simulados y observación

1. **Vídeo sobre límite de contrato (`4096×2160` > `3840×2160`)**: `media_open_mp4_fixture` rechazó con `InvalidDimensions`/`QuotaExceeded`; `active_playbacks == 0`, `active_helpers == 0` y `total_vram_bytes == 0`.
2. **Flujo 4K truncado/corrupto**: `media_open_mp4_fixture` rechazó limpiamente sin agotar memoria ni dejar hijos vivos (`active_playbacks == 0`, `active_helpers == 0`, `total_vram_bytes == 0`).
3. **Auxiliar malicioso sobre `TAG_VIDEO_FRAME_SHM_OK`**:
   - `capacity_bytes = 64 MiB` (`> 32 MiB`) rechazado con `MediaError::QuotaExceeded` antes de copiar píxeles y proceso recogido (`active_helpers == 0`).
   - Planos Y/U solapados rechazados con `MediaError::InvalidRange` antes de copiar píxeles y proceso recogido (`active_helpers == 0`).
4. **Recuperación posterior**: tras los ataques, una sesión limpia abrió un MP4 válido, cerró y dejó `active_playbacks == 0`, `active_helpers == 0`, `total_vram_bytes == 0` y `live_children().is_empty()`.

## Incidencias durante la verificación

- Primer intento de `media_4k_playback`: `render_audio_mix` no existe en `Host`; se sustituyó por `step_abi_app` + `audio_drain_all(1_920)` (el mismo patrón de `local_mp4_fixture_playback`).
- Primer y segundo intento de `media_4k_oversize_attack`: dos typos en el `struct.pack`/`struct.unpack` del mock Python (`<QQIIIIIQQQII` → `<QQIIIIQQQII` y `_, tag, _, corr, plen` → `_, _, tag, _, corr, plen`). Corregidos y verificado en verde.
- `rustfmt` invocado inicialmente sin `--edition 2024`; se re-formateó con `rustfmt --edition 2024` y `./dev --remote gate` pasó con exit 0.

## Limitaciones y relevo

- En `wasos-builder` no hay GPU física para ejercitar VA-API/NVDEC/Vulkan Video; se verificó el camino de *fallback* limpio a CPU bajo `seccomp-bpf`.
- Las 4 advertencias preexistentes de `rustls::crypto::ring::default_provider` en `wasos-https` siguen cubiertas por `TLS01`.
- Las bibliotecas FFmpeg de Debian/Xeon son compilaciones GPL no redistribuibles (`DEP01`/`REL01`).
- **Próximo ID habilitado**: `IPC01` (Fase M31 · Autoridad y transporte entre padre e hijo). Bloqueos físicos vigentes: `OS05` (sin mando SDL3) y `UX01` (sin segundo equipo).
