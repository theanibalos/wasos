# MUS01 · Reproducción AAC de solo audio en M4A sin texturas ni GPU

## Propiedad comprobada y alcance

Se validó y completó la ruta de reproducción de solo audio (**M4A / AAC**) reutilizando el decodificador nativo aislado de `wasos-media-helper` y el mismo módulo `player.wasm`, sin reservar texturas GPU ni requerir el proveedor `gpu`:

- **Transición de estado en reproducción sin vídeo (`crates/wasos-app/src/host/media.rs`):**
  - En `media_playback_tick`, cuando `slot.plane_handles.is_none()` y `slot.state == MediaStreamState::Ready`, al escribir PCM o avanzar el reloj (`copied_audio > 0 || audio_clock > position_ms`) se transiciona a `MediaStreamState::Playing`.
- **Pausa/reanudación sin pérdida de muestras en fixtures (`crates/wasos-app/src/host/media.rs`):**
  - En `apply_playback_pause_audio`, al pausar se cierra inmediatamente el stream `wasos-audio` (silencio instantáneo); al reanudar (`!paused && has_fixture`), se reabre el auxiliar sobre el mismo descriptor autorizado en `position_ms` (`reopen_fixture_for_seek`) para no perder los ~680 ms del anillo de audio descartados durante la pausa.
- **Presentación mínima sin GPU en `player.wasm` (`examples/player/main.rs`, `www/player.wasm`):**
  - `wasos_init` cierra `media_handle` si quedó abierto y reinicia `media_pos_ms`/`media_eof`.
  - En `PHASE_MP4`, se lee `flags` de `MediaAbiInfo` (offset `4`, `MEDIA_INFO_FLAG_HAS_VIDEO = 1`). Si `!has_video`, se dibuja un color de estado sólido mediante `present_solid` (sin llamadas GPU): verde azulado en reproducción, ámbar en pausa y gris azulado al finalizar.
- **Pruebas en `crates/wasos-app/tests/player.rs`:**
  - `generate_mus01_m4a`: genera una muestra controlada M4A AAC estéreo a `48 kHz` de `2 s` con `ffmpeg`.
  - `local_audio_only_playback`: ejecuta el flujo completo **con GPU y sin GPU (`host.remove_gpu()`)**. Comprueba `(width, height) == (0, 0)`, `active_plane_textures == 0`, `total_vram_bytes == 0`, transición a `Playing`, pausa (cierre inmediato de stream y cero escrituras nuevas), reanudación hasta `MediaStreamState::Ended`, drenado final con `clock_ms >= 1800`, `>= 85 000` muestras escritas y reproducidas, y liberación completa al cerrar.
  - `local_audio_only_revoked`: revoca la concesión (`media_revoke_source`) a mitad de reproducción y comprueba parada inmediata (`active_playbacks == 0`, `active_audio_streams == 0`, `active_streams == 0`, `active_helpers == 0`, `total_vram_bytes == 0`) y cero muestras nuevas en `tab1`, manteniendo viva y presentando la pestaña vecina `tab2`.

Archivos tocados:
- `crates/wasos-app/src/host/media.rs`
- `examples/player/main.rs`, `www/player.wasm`
- `crates/wasos-app/tests/player.rs`
- `AI_CONTEXT.md`, `SECURITY.md`, `ROADMAP_CHECKLIST.md`, `docs/evidence/MUS01.md`

## Entorno, comandos exactos y resultados

Destino: **`./dev --remote`** (Debian 13 en el Xeon).

```sh
# 1. Observación previa del fallo (antes del parche)
./dev --remote case wasos-app local_audio_only_playback --test player --all-features -- --nocapture
# -> FAILED: audio-only no pasó a Playing (state: Ready, clock_ms: 300, plane_handles: None)

# 2. Tras añadir transición a Playing y color sólido sin GPU (antes de reabrir fixture al reanudar)
cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check
./dev --remote wasm
./dev --remote case wasos-app local_audio_only_playback --test player --all-features -- --nocapture
# -> FAILED: reloj PCM insuficiente (without_gpu=false): 666 ms

# 3. Tras reabrir fixture en position_ms al reanudar y drenar anillo en prueba
./dev --remote case wasos-app local_audio_only_playback --test player --all-features -- --nocapture
./dev --remote case wasos-app local_audio_only_revoked --test player --all-features -- --nocapture
./dev --remote case wasos-app local_mp4_ --test player --all-features
python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check
set -o pipefail && ./dev --remote gate 2>&1 | tee target/mus01-remote-gate.log
```

Resultados:
- `local_audio_only_playback ... ok` (`1.68s`, con y sin GPU).
- `local_audio_only_revoked ... ok` (`1.50s`).
- `local_mp4_fixture_playback`, `local_mp4_playback`, `local_mp4_fixture_revoked`, `local_mp4_seek_close_attack ... ok` (`4 passed; 0 failed`, `5.38s`).
- `./dev --remote gate` (`target/mus01-remote-gate.log`, duración `5m54s`): código `0`.
  - `BuildProfiles`: `2` pruebas en `0.325s`.
  - `Workflow`: `5` pruebas en `0.103s`.
  - `browser`: `9 passed; 0 failed` (`2.51s`).
  - `ai_context_up_to_date_and_boundaries ... ok`.
  - `remove_audio ... ok`, `remove_media ... ok`.
  - Total acumulado: **`251 passed; 0 failed; 0 ignored`** en `141` bloques `test result: ok.`.
  - Sin advertencias nuevas (solo las 4 `deprecated` preexistentes de `rustls::crypto::ring::default_provider` en `wasos-https`).

## Ataques simulados y contención observada

- **Revocación durante reproducción de solo audio:** `media_revoke_source` destruye de inmediato el playback, el stream PCM en `wasos-audio` y el proceso auxiliar `wasos-media-helper`; las siguientes iteraciones no escriben nuevas muestras ni afectan a la pestaña vecina.
- **Sin GPU:** `host.remove_gpu()` confirma que el camino M4A/AAC no intenta crear texturas ni pipelines ni reserva VRAM.
- **Ausencia de fugas:** `active_playbacks`, `active_plane_textures`, `active_audio_streams`, `active_streams`, `active_helpers`, `total_vram_bytes` en `0` y `live_children()` vacío tras cierre y apagado.

## Verificación física confirmada (`voice-sample-96kbps.m4a`)

Recompilado el escritorio local con `./dev build` (`1.37s`) usando `www/player.wasm` y `target/wasos-media-helper`, y ejecutado:

```sh
./target/wasos-desktop --desktop www/player.wasm --media-fixture /home/anibalos/Downloads/voice-sample-96kbps.m4a
```

El usuario confirmó físicamente que **funciona perfecto**.

## Limitaciones y próximo ID

- MP3 y listas de reproducción permanecen en espera (`docs/ENTREGAS.md#mus01`).
- **M27 completada.** Siguiente fase activa: **M28 · Aplicaciones y archivos locales**. Próximo ID habilitado: **`KV01`** (no iniciado en este encargo).
