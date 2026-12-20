# Evidencia MED04A — Coordinación en `Host` de reloj PCM, planos YUV `R8Unorm` e invalidación por búsqueda/navegación

## Propiedad comprobada

Se conectó el proveedor opcional `wasos-media` (21) con `wasos-audio`, `wasos-gpu` y `wasos-nav` directamente dentro de `Host` (`crates/wasos-app/src/host/media.rs`) antes de exponer la API `wasos_v0` al guest (`MED05`):

- **Separación de control y datos, colas acotadas y contabilidad de copias:**
  - Las órdenes de control (`open`, `set_paused`, `seek`, `tick`, `info`, `close`) nunca transportan píxeles ni muestras PCM.
  - Los planos Y, U, V se crean como texturas `GpuTextureFormat::R8Unorm` y se actualizan únicamente al presentar un frame vencido (`write_texture` sin copia extra cuando `stride == row_bytes`, empaquetado acotado cuando hay relleno).
  - Colas acotadas: `MEDIA_PLAYBACK_MAX_PENDING_VIDEO = 4` frames (`<= 8 MiB`) y `MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES = 64 KiB` (más anillo de `256 KiB` en `wasos-audio`).
  - Se registran `video_bytes_copied`, `audio_bytes_copied`, `frames_presented`, `frames_dropped_late` y `stale_outputs_rejected` en `MediaPlaybackSnapshot` y `MediaPlaybackStats`.
- **Selección por reloj real de muestras PCM (`audio_drain_stream` → `clock_ms`):**
  - Con el reloj detenido (`0 ms`) o en pausa (`paused == true`), la imagen presentada permanece sin subidas adicionales.
  - Al avanzar el reloj PCM, se descartan frames vencidos intermedios (`frames_dropped_late`) y se presenta únicamente el **último** frame cuyo `pts_ms <= clock_ms`.
- **Invalidación atómica por búsqueda, navegación y retirada de proveedores:**
  - `media_playback_seek` avanza `MediaGeneration`, vacía colas de vídeo y audio anteriores, cierra el stream PCM antiguo y abre uno nuevo limpio para descartar audio pendiente.
  - `invalidate_media_generation` (enganchada en `host_navigate`, `nav_reload`, `nav_back` y `nav_forward`) destruye las 3 texturas GPU, cierra el stream PCM y rechaza cualquier salida tardía (`StaleGeneration` / `DecoderNotFound`).
  - `remove_audio`, `remove_gpu` y `remove_media` limpian referencias en `MediaPlaybackState` sin pánicos ni fugas.

## Archivos tocados

- `crates/wasos-app/src/host/media.rs`: `MediaPlaybackState`, `MediaPlaybackSlot`, `MediaPlaybackSnapshot`, `MediaPlaybackStats` y métodos `Host::media_playback_{open,set_paused,seek,submit_video,submit_audio,tick,info,stats,close}`, `invalidate_media_generation`, `detach_media_{audio,gpu}`, `close_media_playbacks_for_session`, `clear_media_playbacks` y `upload_yuv_planes`.
- `crates/wasos-app/src/host/{mod,nav,audio,gpu}.rs` y `crates/wasos-app/src/lib.rs`: integración de estado en `Host`, enganche de invalidación en navegación, limpieza en `close`/`shutdown` y en `remove_{media,audio,gpu}`, y re-exportación de `MediaPlaybackSnapshot`/`MediaPlaybackStats`.
- `crates/wasos-app/tests/media.rs`: `playback_tests::media_host_clock_and_planes` y `playback_tests::media_host_stale_output` (con reloj PCM real e integración con un frame H.264 real del auxiliar `wasos-media-helper`).
- `AI_CONTEXT.md`: regenerado (`python3 scripts/gen-ai-context.py --check` exit `0`).
- `docs/evidence/MED04A.md`, `SECURITY.md` y `ROADMAP_CHECKLIST.md`.
- Intactos: `crates/wasos-protocol`, `crates/wasos-kernel`, `crates/wasos-media`, `crates/wasos-audio`, `crates/wasos-gpu`, `Cargo.toml`, `Cargo.lock` (0 dependencias nuevas), `wiring/mod.rs` y `OPEN_QUESTIONS.md`.

## Entorno

- **Remoto Debian 13 (trixie, x86_64)** mediante `./dev --remote` (`target/med04a-remote-gate.log`).
- Enlace dinámico verificado tras `./dev --remote build`: `DESKTOP_LIBAV=NONE` (`wasos-desktop` no enlaza `libav*` ni `libswresample`).

## Comandos exactos y resultados

1. **Observación previa en rojo (antes de implementar):**
   - `./dev --remote case wasos-app media_host_ --test media --all-features` → exit `101` (`E0599`: 40 errores por ausencia de métodos `media_playback_*` en `Host`).
2. **Defecto real detectado y corregido en la primera ejecución:**
   - `AudioBridge::write_pcm` devuelve *frames* escritos (`4 800`), no *bytes* (`38 400`); `media_host_clock_and_planes` detectó el desajuste (`left: 4800, right: 38400`). Corregido multiplicando por `AudioFormat::bytes_per_frame()` en `host/media.rs`.
3. **Formato y mapa de arquitectura:**
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
   - *(En el primer intento de `gate`, `ai_context.rs` detectó la deriva de 2 líneas `1110 -> 1112` en `host/media.rs` tras la corrección; se regeneró `AI_CONTEXT.md` y se relanzó `gate`.)*
4. **Casos de `MED04A` y regresión `media` en Debian:**
   - `./dev --remote case wasos-app media_host_clock_and_planes --test media --all-features` → `ok` (`0.82s`).
   - `./dev --remote case wasos-app media_host_stale_output --test media --all-features` → `ok` (`0.07s`).
   - `./dev --remote case wasos-app media_aac_ --test media --all-features` → `ok` (`2 passed`, `1.54s`).
   - `./dev --remote case wasos-app media_h264_ --test media --all-features` → `ok` (`2 passed`, `2.40s`).
   - `./dev --remote case wasos-app media_child_ --test media --all-features` → `ok` (`2 passed`, `1.55s`).
   - `./dev --remote case wasos-app media_helper_ --test media --all-features` → `ok` (`2 passed`, `0.95s`).
   - `./dev --remote case wasos-app media_feature --test media --all-features` → `ok` (`1.28s`).
   - `./dev --remote case wasos-app media_feature --test media --no-default-features` → `ok` (`0.00s`).
5. **Compilación remota y enlace dinámico:**
   - `./dev --remote build` → exit `0` (`DESKTOP_LIBAV=NONE`).
6. **Puerta acumulativa en Debian (`target/med04a-remote-gate.log`, duración `5m47s`):**
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2` (`0.283s`).
   - `Workflow`: `5/5` (`0.094s`).
   - `tests/ai_context.rs`: `2 passed; 0 failed; 0 ignored` (`0.83s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.25s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`12.97s`).
   - `tests/removal.rs`: `19 passed; 0 failed; 0 ignored` (`317.37s`, incluyendo `remove_audio ... ok`, `remove_gpu ... ok` y `remove_media ... ok`).
   - `media_feature` (dentro de `gate`): `ok`.
   - Total acumulado en `gate`: `246 passed; 0 failed; 0 ignored` en `140` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Reloj PCM detenido/avanzado, salto de frames tardíos, pausa y cuotas (`media_host_clock_and_planes`):**
  - Aislamiento entre sesiones: `s2` no puede consultar el playback de `s1` (`Err(MediaError::WrongOwner)`).
  - Cola de vídeo acotada: un quinto frame sobre `max = 4` devuelve `Err(MediaError::BufferFull)`.
  - Reloj en `0 ms`: presenta solo frame `0` (`frames_presented = 1`, `video_bytes_copied = 6144`, `audio_bytes_copied = 38400`); repetir tick no avanza ni vuelve a copiar.
  - Al drenar `1 600` muestras (`33 ms`) presenta frame `33 ms`; al drenar `3 200` más (`100 ms`) descarta frame `66 ms` (`frames_dropped_late = 1`) y presenta frame `100 ms`.
  - En pausa la imagen permanece aunque llegue un frame vencido.
  - Integración con frame real H.264 del auxiliar nativo (`64x64`) completada; al cerrar, `active_playbacks = 0`, `active_plane_textures = 0`, `active_audio_streams = 0`, `total_vram_bytes = 0` y `active_streams = 0`.
- **Salidas tardías tras búsqueda, navegación y retirada de proveedores (`media_host_stale_output`):**
  - Buscar (`1 500 ms`) avanza `generation` (`1 -> 2`), vacía colas de vídeo y audio y sustituye el stream PCM. Salidas tardías de `gen = 1` (vídeo y audio) rechazadas con `Err(MediaError::StaleGeneration)` (`stale_outputs_rejected = 2`).
  - Navegar (`/a -> /b`) invalida el playback inmediatamente (`active_playbacks = 0`, `total_vram_bytes = 0`, `active_streams = 0`); envíos y ticks tardíos devuelven `Err(MediaError::DecoderNotFound)`.
  - Retirar `audio`, `gpu` y `media` limpia todo sin fugas ni pánicos; reabrir devuelve `Err(MediaError::Unavailable)`.

## Limitaciones, bloqueos y próximo ID habilitado

- `MED04A` coordina la reproducción desde `Host`; la exposición de `media_*` a módulos Wasm locales corresponde a `MED05` y la reproducción directa de MP4 en la ventana SDL a `MED05A`.
- Sin cambios en la revisión de empaquetado/licencia pendiente de `MPK01` (build Debian GPL).
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED05`** (`W`, `A`, `P`, `Q`).
