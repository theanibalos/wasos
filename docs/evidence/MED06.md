# MED06 · Reproducción MP4 local con pausa, volumen, búsqueda, pantalla completa y cierre

## Propiedad comprobada y alcance

Se amplió la reproducción directa de MP4 locales en el host, el escritorio y `player.wasm` manteniendo `WASAV01` sin proveedor `media` y sin modificar `wasos-protocol`, `wasos-worker`, `wasos-media` ni el auxiliar C:

- **Control de volumen por reproducción (`crates/wasos-app/src/host/media.rs`):**
  - Añadido `volume_pct: u8` (`0..=100`, por defecto `100`) en `MediaPlaybackSlot` y `MediaPlaybackSnapshot`.
  - Añadido `Host::media_playback_set_volume(session, handle, volume_pct)` con comprobación de propietario (`WrongOwner`).
  - `scale_pcm_f32le` aplica ganancia antes de escribir en `wasos-audio` cuando `volume_pct < 100`.
- **Búsqueda (`seek`) adelante y atrás en archivos MP4 (`crates/wasos-app/src/host/media.rs`):**
  - Añadido `Host::reopen_fixture_for_seek(session, pb_id, position_ms)` que cierra y recoge el proceso auxiliar previo, abre una sesión auxiliar nueva sobre el mismo descriptor autorizado (`Rc<RefCell<File>>`, sin nuevas rutas ni acceso al sistema de archivos) y fija `skip_video_until_ms` / `skip_audio_until_ms`.
  - `pump_fixture_for_playback` descarta y libera inmediatamente (`media_release_*_frame`) los frames/bloques con `pts_ms < target_ms` para no retener búferes ni presentar salida anterior tras buscar.
  - Conectado tanto en `Host::media_playback_seek` como en `Host::drain_media_abi_dirty` (para `media_seek` desde el guest).
- **Pantalla completa en escritorio (`crates/wasos-display/src/sdl.rs`, `crates/wasos-app/src/desktop.rs`):**
  - Añadidos `is_fullscreen`, `set_fullscreen` y `toggle_fullscreen` en `SdlWindow` mediante `SDL_SetWindowFullscreen`.
  - Atajo `F11` (`SDLK_F11 = 0x4000_0044`) en `desktop.rs` para alternar pantalla completa preservando el estado y alertas del host.
- **Controles de búsqueda en `player.wasm` (`examples/player/main.rs`, `www/player.wasm`):**
  - Importado `media_seek(handle, position_ms)`.
  - Lectura de `position_ms` desde `MediaAbiInfo` (offset `24`).
  - Flechas izquierda/derecha (`-5000 ms` / `+5000 ms`) en `PHASE_MP4`, conservando `Space`/`P`/clic para pausa/reanudación y la ruta `WASAV01` cuando `media_open(1) < 0`.
- **Pruebas en `crates/wasos-app/tests/player.rs`:**
  - `local_mp4_playback`: verifica resolución `1280x720`, avance de reloj PCM, pausa/reanudación, volumen (`50%`, `0%`, `100%`), búsqueda adelante (`1500 ms`) y atrás (`0 ms`), métricas y liberación completa al cerrar.
  - `local_mp4_seek_close_attack`: avanza generación en `seek`, rechaza audio atrasado de generación anterior (`StaleGeneration`), incrementa `stale_outputs_rejected`, cierra la pestaña inmediatamente tras un segundo `seek` y comprueba cero playbacks, texturas, streams de audio, VRAM, helpers e hijos vivos.

Archivos tocados:
- `crates/wasos-app/src/host/media.rs`
- `crates/wasos-display/src/sdl.rs`
- `crates/wasos-app/src/desktop.rs`
- `examples/player/main.rs`, `www/player.wasm`
- `crates/wasos-app/tests/player.rs`
- `AI_CONTEXT.md`, `SECURITY.md`, `ROADMAP_CHECKLIST.md`, `docs/evidence/MED06.md`

## Entorno, comandos exactos y resultados

Destino: **`./dev --remote`** (Debian 13 en el Xeon). Mapa regenerado localmente con `python3 scripts/gen-ai-context.py` (`--check` código `0`).

```sh
cargo fmt --all
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --remote wasm
./dev --remote case wasos-app local_mp4_playback --test player --all-features -- --nocapture
./dev --remote case wasos-app local_mp4_seek_close_attack --test player --all-features
./dev --remote case wasos-app lab_player_ --test player --all-features
mkdir -p target && ./dev --remote gate 2>&1 | tee target/med06-remote-gate.log
```

Resultados:
- `local_mp4_playback ... ok` (`2.38s`):
  ```text
  MED06 metrics: 1280x720 frames=26 dropped=0 drift_ms=0 video_bytes=35942400 audio_bytes=1064960 clock_ms=166
  ```
- `local_mp4_seek_close_attack ... ok` (`1.81s`).
- `lab_player_missing_resource` + `lab_player_visible ... ok` (`2 passed`, `0.69s`).
- `./dev --remote gate` (`target/med06-remote-gate.log`, duración `6m11s`): código `0`.
  - `BuildProfiles`: `2` pruebas en `0.311s`.
  - `Workflow`: `5` pruebas en `0.102s`.
  - `remove_fs`, `remove_gpu`, `remove_display`, `remove_audio`, `remove_media`: todos `ok`.
  - Total acumulado: **`251 passed; 0 failed; 0 ignored`** en `141` bloques `test result: ok.`.
  - Sin advertencias nuevas (solo las `deprecated` preexistentes de `rustls::crypto::ring::default_provider` en `wasos-https`).

## Ataques simulados y contención observada

- **Salida atrasada tras `seek`:** `media_playback_seek` incrementa `MediaGeneration`, reemplaza el stream de audio, reinicia el auxiliar sobre el mismo descriptor y rechaza paquetes de generaciones previas (`MediaError::StaleGeneration`) contabilizando `stale_outputs_rejected`.
- **Descarte y liberación durante `seek`:** frames y bloques anteriores al `target_ms` se liberan de inmediato en el auxiliar (`media_release_*_frame`).
- **Cierre durante `seek`:** al cerrar la pestaña inmediatamente tras `media_playback_seek(2000)`, todos los contadores (`active_playbacks`, `active_plane_textures`, `active_audio_streams`, `pending_video_frames`, `pending_audio_bytes`, `active_streams`, `total_vram_bytes`, `active_helpers`) quedan en `0` y no queda ningún proceso hijo vivo.

## Verificación física confirmada (`hamster.mp4`)

Durante la prueba física local con `./target/wasos-desktop --desktop www/player.wasm --media-fixture /home/anibalos/Videos/hamster.mp4` se detectaron y corrigieron 4 fallos reales:

1. **Teclado sin respuesta (`crates/wasos-display/src/layout.rs`, `examples/player/main.rs`, `crates/wasos-app/src/desktop.rs`):** `map_scancode` no mapeaba `Space`, `P`, `M` ni `F11`, y mapeaba las flechas a `1`/`2`. Se añadieron los scancodes y se ajustó `player.wasm` y el atajo `M` de silencio.
2. **Audio residual al pausar y salto al reanudar (`crates/wasos-app/src/host/media.rs`):** `media_playback_set_paused` y `HostMediaAbiBridge::set_paused` ahora fijan `position_ms = clock_ms` y cierran inmediatamente el stream `wasos-audio` al pausar (`dirty_pauses`), abriendo uno nuevo desde `0` al reanudar.
3. **Reinicio al terminar (`examples/player/main.rs`):** en `PHASE_MP4` con `media_eof`, `Espacio`/`P`/clic llaman a `media_seek(0)` y reanudan.
4. **Recompilación y validación local:** `cargo fmt --all && python3 scripts/gen-ai-context.py && ./dev wasm && ./dev build && ./dev case wasos-app local_mp4_ --test player --all-features` → `4 passed; 0 failed` (`4.99s`).

Tras estos arreglos, el usuario confirmó físicamente con `hamster.mp4` que **la imagen y el sonido se ven y escuchan bien y que todos los controles de teclado funcionan**. (Pendiente re-ejecutar `./dev --remote gate` tras este parche de usabilidad.)

## Limitaciones y próximo ID

- La prueba automática usa la muestra controlada `MED00` de 3 s a `1280x720` (`30 fps`, AAC `48 kHz`); la verificación física de 60 s con destellos/tonos sincronizados, archivo grande y pantalla completa interactiva desde selector nativo (`./dev run` en escritorio local) queda recomendada como comprobación manual adicional antes de prometer rendimiento (`VIDEO_LOCAL.md`).
- El `seek` por reapertura de auxiliar (`reopen_fixture_for_seek`) es sencillo y seguro, pero re-decodifica desde el principio del archivo; para archivos largos se podrá sustituir por un comando `SEEK` en el protocolo de `wasos-media-helper` cuando haga falta.
- Próximo ID habilitado: **`MUS01`** (reproducción AAC de solo audio en M4A sin texturas ni GPU). No iniciado en este encargo.
