# Evidencia MED03 — Decodificación H.264 acotada a planos YUV420p con marcas de presentación

## Propiedad comprobada

Sobre el auxiliar aislado de [MED02](MED02.md) se añadió la decodificación H.264 de un solo hilo (`thread_count = 1`, `thread_type = 0`, compatible con `seccomp-bpf` sin `clone`) hacia un búfer reutilizable acotado con planos YUV420p explícitos, marcas de presentación (`pts`, `pts_ms`, `duration_ticks`) y control explícito de préstamo/liberación antes de reutilizar espacio.

- **Apertura validada antes de reservar (`TAG_OPEN_VIDEO` → `TAG_VIDEO_OPEN_OK`):**
  - El auxiliar abre el MP4 exclusivamente por rangos autorizados (`AVIOContext`, `protocol_whitelist=none`, `enable_drefs=0`) y localiza la pista H.264.
  - Comprueba dimensiones (`> 0`, pares, `<= max_width`, `<= max_height`), tamaño calculado `yuv420p_frame_bytes` en `u64` sin desbordamiento (`<= max_frame_bytes` y `112 + frame_bytes <= max_payload`) **antes** de llamar a `avcodec_open2` o reservar `out_buf`.
  - Si falla, devuelve `HELPER_ERR_DIMENSIONS` (`MediaError::InvalidDimensions`) o `HELPER_ERR_QUOTA` (`MediaError::QuotaExceeded`).
- **Decodificación, reordenamiento y vaciado (`TAG_NEXT_VIDEO_FRAME` → `TAG_VIDEO_FRAME_OK` / `TAG_VIDEO_EOF`):**
  - Maneja `AVERROR(EAGAIN)`, reordenamiento de B-frames (`best_effort_timestamp`) y vaciado final enviando `avcodec_send_packet(dec_ctx, NULL)` hasta `AVERROR_EOF`.
  - Valida en cada frame que el formato sea `AV_PIX_FMT_YUV420P`, que `width`/`height` sigan coincidiendo con lo negociado y los límites, y que `linesize[p]` sea válido (`>= row_bytes`), copiando fila a fila respetando stride.
  - El padre (`decode_video_frame_ok`) valida cabecera (`112` bytes LE), `MediaFrameLeaseId`, `MediaGeneration`, pista, formato, dimensiones, suma/disposición/no-solapamiento de los 3 planos (`MediaVideoFrame::validate`) y cuota **antes** de consumir los píxeles. Recorta la cabecera reutilizando el búfer ya validado.
- **Liberación explícita antes de reutilizar (`TAG_RELEASE_VIDEO_FRAME` → `TAG_RELEASE_OK`):**
  - Tanto el padre (`MediaService::next_video_frame`) como el auxiliar rechazan solicitar un nuevo frame mientras el préstamo anterior siga activo (`Err(MediaError::BufferFull)`).
  - Se rechazan doble devolución (`LeaseAlreadyReleased`), generación caducada (`StaleGeneration`), propietario ajeno (`WrongOwner`) e ID inválido (`InvalidLease`).
- **Sin audio ni cambios en SDL:** `wasos-desktop` sigue sin enlazar `libav*` ni `libswresample`.

## Archivos tocados

- `crates/wasos-media/helper/wasos_media_helper.c`: `VideoSession`, `handle_open_video`, `handle_next_video_frame`, `handle_release_video_frame`, `yuv420p_frame_bytes`, `ticks_to_ms` y `HELPER_ERR_DIMENSIONS`.
- `crates/wasos-media/src/{protocol,transport,lib}.rs`: `TAG_OPEN_VIDEO`..`TAG_RELEASE_OK`, `VideoStreamInfo`, `DecodedVideoFrame`, `VideoFramePoll`, `decode_video_open_ok`, `decode_video_frame_ok`, `encode_open_video`, `encode_release_video`, `serve_source_read` y métodos `open_h264_video`/`next_video_frame`/`release_video_frame` con seguimiento de préstamo por sesión.
- `crates/wasos-app/src/{host/media.rs,host/mod.rs,wiring/media.rs,lib.rs}`: exposición de `VideoStreamInfo`, `DecodedVideoFrame`, `VideoFramePoll` y `Host::media_{open_h264_video,next_video_frame,release_video_frame}` manteniendo `host/` desacoplado de `wasos-media`.
- `crates/wasos-app/tests/media.rs`: `media_h264_known_frames`, `media_h264_bad_dimensions` y modos maliciosos/stride en el auxiliar simulado.
- `docs/evidence/MED03.md`, `SECURITY.md` y `ROADMAP_CHECKLIST.md`.
- Intactos: `crates/wasos-protocol`, `crates/wasos-kernel`, `Cargo.toml`, `Cargo.lock` (0 dependencias nuevas), `AI_CONTEXT.md` (sin deriva), SDL/escritorio y `OPEN_QUESTIONS.md`.

## Entorno

- **Remoto Debian 13 (trixie, x86_64)** mediante `./dev --remote` (`target/med03-remote-gate.log`).
- FFmpeg de desarrollo: `7:7.1.6-0+deb13u1` (`libavformat.so.61`, `libavcodec.so.61`, `libavutil.so.59`).
- Aislamiento de bibliotecas verificado tras `./dev --remote build`:
  - `ldd target/wasos-desktop | grep -E "libav|libswresample"` → vacío (`DESKTOP_LIBAV=NONE`).
  - `ldd target/wasos-media-helper | grep -E "libav|libswresample"` → solo `libavformat.so.61`, `libavcodec.so.61` y `libavutil.so.59`.

## Comandos exactos y resultados

1. **Observación previa en rojo (antes de implementar):**
   - `./dev --remote case wasos-app media_h264_ --test media --all-features` → exit `101` (`E0425`, `E0433`, `E0599`: 28 errores por ausencia de APIs `media_open_h264_video` / `media_next_video_frame` / `media_release_video_frame` / `VideoFramePoll` / `DecodedVideoFrame`).
2. **Formato y mapa de arquitectura:**
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
3. **Casos de `MED03` y regresión `media` en Debian:**
   - `./dev --remote case wasos-app media_h264_known_frames --test media --all-features` → `ok` (`1.76s`).
   - `./dev --remote case wasos-app media_h264_bad_dimensions --test media --all-features` → `ok` (`1.10s`).
   - `./dev --remote case wasos-app media_child_ --test media --all-features` → `ok` (`2 passed`, `1.44s`).
   - `./dev --remote case wasos-app media_helper_ --test media --all-features` → `ok` (`2 passed`, `0.94s`).
   - `./dev --remote case wasos-app media_feature --test media --all-features` → `ok` (`0.98s`).
   - `./dev --remote case wasos-app media_feature --test media --no-default-features` → `ok` (`0.00s`).
4. **Compilación remota y enlace dinámico:**
   - `./dev --remote build` → exit `0` (`build-media-helper: /home/anibalos/wasos/target/wasos-media-helper`).
   - `DESKTOP_LIBAV=NONE`.
5. **Puerta acumulativa en Debian (`target/med03-remote-gate.log`, duración `5m55s`):**
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2` (`0.280s`).
   - `Workflow`: `5/5` (`0.094s`).
   - `tests/ai_context.rs`: `2 passed; 0 failed; 0 ignored` (`0.81s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.19s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`8.66s`).
   - `tests/removal.rs`: `19 passed; 0 failed; 0 ignored` (`327.04s`, incluyendo `remove_media ... ok`).
   - `media_feature` (dentro de `gate`): `ok`.
   - Total acumulado en `gate`: `246 passed; 0 failed; 0 ignored` en `140` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Comparación con muestra conocida y orden de presentación (`media_h264_known_frames`):**
  - Muestra MP4 sintética de `3 s` (`1280x720@30fps` H.264 `yuv420p` + AAC `48 kHz` estéreo, receta exacta de [MED00](MED00.md)): `90` frames emitidos tras vaciar el decodificador, `PTS` estrictamente creciente, coincidencia byte a byte de los frames `0`, `45` y `89` contra referencia externa decodificada con `ffmpeg -xerror` del mismo archivo (los 3 frames son distintos entre sí).
  - Control de préstamo: segundo `media_next_video_frame` sin liberar → `Err(MediaError::BufferFull)`; propietario ajeno → `Err(MediaError::WrongOwner)`; generación caducada → `Err(MediaError::StaleGeneration)`; doble devolución → `Err(MediaError::LeaseAlreadyReleased)`.
  - Variante con B-frames (`-bf 2`, `320x240@30fps`, `1 s`): `30` frames emitidos en orden `PTS` estrictamente creciente y coincidencia byte a byte de frames `0`, `15` y `29`.
  - Cero hijos vivos al cerrar.
- **Dimensiones inválidas, planos solapados, cabecera gigante y stride relleno (`media_h264_bad_dimensions`):**
  - Vídeo real `1920x1080` contra límite `1280x720` → rechazado en `open` antes de abrir el decodificador (`InvalidDimensions`/`QuotaExceeded`).
  - Auxiliares maliciosos en `open` (`3840x2160` sobre cuota `720p`, ancho impar `1281x720`) → `Err(MediaError::InvalidDimensions)`.
  - Auxiliar con cabecera de frame `u32::MAX × u32::MAX` y payload de 24 bytes → `Err(MediaError::InvalidDimensions)` sin reservar según la cabecera.
  - Auxiliar con planos `U`/`V` solapados → `Err(MediaError::InvalidRange)`.
  - Auxiliar que declara `payload_len = 100 MiB` → `Err(MediaError::QuotaExceeded)` antes de reservar.
  - Auxiliar con stride relleno válido (`4x4` con `Y=8, U=4, V=4`) → aceptado y empaquetado respetando stride.
  - La sesión vecina sana continúa decodificando sus `30` frames tras todos los fallos; tras cerrar, el lease devuelto falla con `DecoderNotFound` y quedan `0` hijos vivos.

## Limitaciones, bloqueos y próximo ID habilitado

- `MED03` decodifica únicamente H.264 `yuv420p` de un solo hilo; no decodifica audio AAC (`MED04`) ni integra reloj/texturas/SDL (`MED04A`/`MED05`/`MED05A`).
- La comparación en `media_h264_known_frames` contrasta el auxiliar contra `ffmpeg -xerror` sobre el **mismo** MP4 generado en Debian `7.1.6` (para evitar falsos positivos por diferencias menores entre el codificador `libx264` local y el de Debian); los hashes absolutos de [MED00](MED00.md) corresponden a `ffmpeg n9.1`.
- Sin cambios en la revisión de empaquetado/licencia pendiente de `MPK01` (build Debian GPL).
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED04`** (`wasos-media`, `A`).
