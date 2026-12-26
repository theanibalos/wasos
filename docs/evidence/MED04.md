# Evidencia MED04 — Decodificación AAC a PCM `f32` intercalado con contrapresión acotada

## Propiedad comprobada

Sobre el auxiliar aislado de [MED02](MED02.md) y [MED03](MED03.md) se añadió la decodificación AAC monohilo (`thread_count = 1`, `thread_type = 0`, compatible con `seccomp-bpf` sin `clone`) con conversión mediante `libswresample` a PCM `f32le` intercalado (`48 kHz`, estéreo por defecto o formato compatible validado por `AudioFormat`/`AudioLimits`), control explícito de préstamo/liberación y cola acotada en el padre con contrapresión real.

- **Apertura validada (`TAG_OPEN_AUDIO` → `TAG_AUDIO_OPEN_OK`):**
  - El auxiliar abre el MP4 exclusivamente por rangos autorizados (`AVIOContext`, `protocol_whitelist=none`, `enable_drefs=0`), localiza la pista AAC, valida frecuencia (`8..=96 kHz`) y canales (`1..=2`), inicializa `AVCodecContext` (`thread_count = 1`) y `SwrContext` hacia `AV_SAMPLE_FMT_FLT` intercalado.
  - `encode_open_audio` fija un techo de bloque `<= min(max_queued_bytes, 16 KiB)` alineado a `bytes_per_frame`; `decode_audio_open_ok` comprueba coincidencia exacta de `AudioFormat`, pista, alineación y cuota antes de aceptar el flujo.
- **Decodificación, vaciado y validación estricta (`TAG_NEXT_AUDIO_FRAME` → `TAG_AUDIO_FRAME_OK` / `TAG_AUDIO_EOF`):**
  - Gestiona `AVERROR(EAGAIN)`, vaciado del decodificador (`avcodec_send_packet(..., NULL)`) y vaciado de `swr_convert(..., NULL, 0)` al EOF sin perder muestras finales ni exceder `max_out_frames` por chunk.
  - El padre (`decode_audio_frame_ok`) valida cabecera (`64` bytes LE), préstamo, generación, pista, frecuencia, canales, `AudioSampleFormat::PcmF32`, alineación (`MediaAudioFrame::validate`), cuota y **finitud de cada muestra `f32`** (rechaza `NaN`/`Inf` con `MediaError::InvalidPacket`).
- **Cola acotada y contrapresión (`pump_audio_queue` / `pop_audio_queue` / `audio_queue_stats`):**
  - Si el consumidor se detiene y `queued_bytes + max_chunk_bytes > max_queued_bytes`, `pump_audio_queue` devuelve `Err(MediaError::BufferFull)` **sin pedir más trabajo al auxiliar**.
  - Registra `queued_chunks`, `queued_bytes`, `max_queued_bytes`, `peak_in_flight_bytes`, `active_lease` y `helper_requests` sin tocar el mezclador global (`wasos-audio`).
- **Aislamiento de bibliotecas:** `wasos-desktop` sigue sin enlazar `libav*` ni `libswresample`. Solo `wasos-media-helper` añade `libswresample.so.5`.

## Archivos tocados

- `scripts/build-media-helper.sh`: añade `libswresample` a `pkgs`.
- `crates/wasos-media/helper/wasos_media_helper.c`: `AudioSession`, `audio_session_close`, `handle_open_audio`, `send_audio_chunk`, `handle_next_audio_frame`, `handle_release_audio_frame` y `TAG_OPEN_AUDIO`..`TAG_RELEASE_AUDIO_FRAME` (reutiliza `TAG_RELEASE_OK`).
- `crates/wasos-media/src/{protocol,transport,lib}.rs`: `AudioStreamInfo`, `DecodedAudioFrame`, `AudioFramePoll`, `AudioQueueStats`, `encode_open_audio`, `decode_audio_open_ok`, `encode_release_audio`, `decode_audio_frame_ok` y métodos `open_aac_audio`/`next_audio_frame`/`release_audio_frame`/`pump_audio_queue`/`pop_audio_queue`/`audio_queue_stats`.
- `crates/wasos-app/src/{host/media.rs,host/mod.rs,wiring/media.rs,lib.rs}`: exposición de `AudioStreamInfo`, `DecodedAudioFrame`, `AudioFramePoll`, `AudioQueueStats` y métodos `Host::media_*` manteniendo `host/` desacoplado de `wasos-media`.
- `crates/wasos-app/tests/media.rs`: `media_aac_known_samples`, `media_aac_queue_attack` y modos simulados `audio-bad-nan`/`audio-wrong-rate`.
- `docs/evidence/MED04.md`, `SECURITY.md` y `ROADMAP_CHECKLIST.md`.
- Intactos: `crates/wasos-protocol`, `crates/wasos-kernel`, `crates/wasos-audio`, `Cargo.toml`, `Cargo.lock` (0 dependencias nuevas), `AI_CONTEXT.md` (sin deriva), SDL/escritorio y `OPEN_QUESTIONS.md`.

## Entorno

- **Remoto Debian 13 (trixie, x86_64)** mediante `./dev --remote` (`target/med04-remote-gate.log`).
- FFmpeg de desarrollo: `7:7.1.6-0+deb13u1` (`libavformat.so.61`, `libavcodec.so.61`, `libavutil.so.59`, `libswresample.so.5`).
- Enlace dinámico verificado tras `./dev --remote build`:
  - `ldd target/wasos-desktop | grep -E "libav|libswresample"` → vacío (`DESKTOP_LIBAV=NONE`).
  - `ldd target/wasos-media-helper | grep -E "libav|libswresample"` → solo `libavformat.so.61`, `libavcodec.so.61`, `libavutil.so.59` y `libswresample.so.5`.

## Comandos exactos y resultados

1. **Observación previa en rojo (antes de implementar):**
   - `./dev --remote case wasos-app media_aac_ --test media --all-features` → exit `101` (`E0433`, `E0599`: 23 errores por ausencia de APIs de audio en `Host`).
2. **Primera ejecución tras implementar (ajuste de recorte AAC de Debian `7.1.6`):**
   - En Debian `7.1.6`, `ffmpeg -t 3 -c:a aac` produce `144 384` muestras/canal (`288 768` muestras estéreo = `141 * 1024`, relleno de última trama AAC) frente a `144 000` en `ffmpeg n9.1` local. Se ajustó la aserción de referencia en `media_aac_known_samples` al rango `144_000..=145_024` (`3_000..=3_025 ms`), exigiendo además coincidencia exacta de muestras/canal con `ffmpeg -xerror` sobre el mismo archivo.
3. **Formato y mapa de arquitectura:**
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
4. **Casos de `MED04` y regresión `media` en Debian:**
   - `./dev --remote case wasos-app media_aac_known_samples --test media --all-features` → `ok` (`1.24s`).
   - `./dev --remote case wasos-app media_aac_queue_attack --test media --all-features` → `ok` (`0.96s`).
   - `./dev --remote case wasos-app media_h264_ --test media --all-features` → `ok` (`2 passed`, `2.46s`).
   - `./dev --remote case wasos-app media_child_ --test media --all-features` → `ok` (`2 passed`, `1.50s`).
   - `./dev --remote case wasos-app media_helper_ --test media --all-features` → `ok` (`2 passed`, `0.94s`).
   - `./dev --remote case wasos-app media_feature --test media --all-features` → `ok` (`1.07s`).
   - `./dev --remote case wasos-app media_feature --test media --no-default-features` → `ok` (`0.00s`).
5. **Compilación remota y enlace dinámico:**
   - `./dev --remote build` → exit `0` (`DESKTOP_LIBAV=NONE`).
6. **Puerta acumulativa en Debian (`target/med04-remote-gate.log`, duración `5m57s`):**
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2` (`0.282s`).
   - `Workflow`: `5/5` (`0.094s`).
   - `tests/ai_context.rs`: `2 passed; 0 failed; 0 ignored` (`0.80s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.17s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`9.97s`).
   - `tests/removal.rs`: `19 passed; 0 failed; 0 ignored` (`327.47s`, incluyendo `remove_audio ... ok` y `remove_media ... ok`).
   - `media_feature` (dentro de `gate`): `ok`.
   - Total acumulado en `gate`: `246 passed; 0 failed; 0 ignored` en `140` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Muestra AAC conocida, duración, señal y préstamos (`media_aac_known_samples`):**
  - Coincidencia exacta de muestras por canal contra `ffmpeg -xerror` PCM `f32le` (`48 kHz` estéreo, `3_000..=3_025 ms`), `pts_ms` monótono no decreciente, todas las muestras finitas, `RMS > 0.05` (`|dec_rms - ref_rms| < 0.005`), desviación máxima `< 1e-4`.
  - Segundo `media_next_audio_frame` sin liberar → `Err(MediaError::BufferFull)`; propietario ajeno → `Err(MediaError::WrongOwner)`; generación caducada → `Err(MediaError::StaleGeneration)`; doble devolución → `Err(MediaError::LeaseAlreadyReleased)`.
  - Cero hijos vivos al cerrar.
- **Consumidor detenido, `NaN`, frecuencia errónea y cancelación (`media_aac_queue_attack`):**
  - Con `max_queued_bytes = 32 KiB` y consumidor detenido, la cola se estabiliza dentro del límite (`queued_bytes <= 32 KiB`, `peak_in_flight_bytes <= 32 KiB`). 20 reintentos adicionales devuelven `Err(MediaError::BufferFull)` sin incrementar `queued_bytes` ni `helper_requests`.
  - Al reanudar el consumo (`pop`), vuelve a admitirse producción manteniendo `peak_in_flight_bytes <= 32 KiB`.
  - Auxiliar malicioso con muestra `NaN` → `Err(MediaError::InvalidPacket)` e hijo recogido.
  - Auxiliar malicioso con frecuencia `44.1 kHz` cuando se exigió `48 kHz` → `Err(MediaError::InvalidConfig)` e hijo recogido.
  - Cancelar la sesión (`media_close_helper_session`) descarta la cola (`DecoderNotFound`) y recoge todos los procesos (`0` hijos vivos).

## Limitaciones, bloqueos y próximo ID habilitado

- `MED04` no conecta aún con el mezclador global (`wasos-audio`) ni coordina vídeo/audio por reloj PCM (`MED04A`).
- `ffmpeg 7.1.6` en Debian no recorta la última trama parcial AAC de `sine -t 3` (`144 384` frente a `144 000` en `n9.1`); la decodificación del auxiliar coincide muestra a muestra con `ffmpeg -xerror` del mismo archivo.
- Sin cambios en la revisión de empaquetado/licencia pendiente de `MPK01` (build Debian GPL).
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED04A`** (`A/src/host/{media,audio,gpu,nav}.rs` y wiring asociado).
