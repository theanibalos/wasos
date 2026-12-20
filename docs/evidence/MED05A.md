# Evidencia MED05A — Primera reproducción directa de MP4 H.264 + AAC en `player.wasm`

> **Estado:** Cerrado (`[x]`). Suite automatizada en verde y verificación física visual y audible confirmada por el usuario en la ventana SDL3 local.

## Propiedad comprobada

Se conectó la opción explícita de laboratorio `--desktop www/player.wasm --media-fixture <archivo.mp4>` sin Nginx, sin `WASAV01` intermedio, sin red y sin reproductor externo:

- **Concesión de laboratorio en solo lectura (`crates/wasos-app/src/host/media.rs`):**
  - `Host::media_open_mp4_fixture(session, nav_gen, mp4_path, helper_path)` abre únicamente ese archivo en solo lectura (`File::open`), valida la ruta del auxiliar `wasos-media-helper` (junto al ejecutable del escritorio), configura `timeout = 10 s` y `max_payload_bytes = 2 MiB`, inspecciona pistas H.264 + AAC y abre ambos decodificadores sobre el auxiliar confinado.
  - Crea las 3 texturas `R8Unorm` (`Y`, `U`, `V`), el stream PCM `48 kHz` estéreo en `wasos-audio` y un pipeline YUV→RGB en `wasos-gpu` (`WGSL_MEDIA_YUV`), concediendo al guest únicamente una referencia opaca (`media_open(1)`).
  - `sync_session_media_playbacks` bombea bloques AAC y frames H.264 respetando las colas acotadas, avanza el reloj por muestras PCM reales, sube los planos vencidos y marca `MediaStreamState::Ended` al drenar ambas pistas.
  - `Host::media_revoke_source` revoca la concesión a mitad de reproducción, cierra inmediatamente el proceso auxiliar, destruye texturas y pipeline GPU (`total_vram_bytes = 0`) y cierra el stream PCM (`active_streams = 0`) sin afectar a otras pestañas.
- **Compatibilidad `WASAV01` (`examples/player/main.rs`):**
  - En `PHASE_INIT`, `player.wasm` intenta `media_open(1)`. Si hay concesión (`> 0`), entra en `PHASE_MP4` (control por `media_info`, `media_set_paused`, `media_poll_frame`, `media_release_frame`, `media_close`, sin copiar píxeles a memoria lineal).
  - Si no se pasó `--media-fixture` o falta el proveedor `media`, `media_open(1)` devuelve error negativo y `player.wasm` continúa intacto por el flujo `AV03`/`LAB02` (`WASAV01`).
- **Escritorio y CLI (`crates/wasos-app/src/{desktop.rs,main.rs,wiring/mod.rs,lib.rs}`):**
  - `main.rs` acepta `--desktop [url|app.wasm] [--media-fixture <archivo.mp4>]`.
  - `desktop.rs` llama a `host.media_open_mp4_fixture` tras `load_local_into_tab` y presenta con `host.present_gpu_3d` cuando `host.media_has_active_gpu_playback(active.session)` es verdadero.
  - `wiring/mod.rs` mantiene `run_desktop` y añade `run_desktop_with_fixture` (`< 220` líneas).

## Archivos tocados

- `crates/wasos-app/src/host/media.rs`: `MediaFixturePump`, `read_fixture_range`, `media_open_mp4_fixture`, `media_has_active_gpu_playback`, `pump_fixture_for_playback`, `update_fixture_eof_state`, `create_media_preview_pipeline`, `submit_media_preview`, revocación inmediata en `media_revoke_source` y limpieza en `detach_media_gpu` / `release_playback_resources`.
- `examples/player/main.rs` y `www/player.wasm` (recompilado con `./dev wasm`).
- `crates/wasos-app/src/{desktop.rs,main.rs,wiring/mod.rs,lib.rs}`.
- `crates/wasos-app/tests/player.rs`: `mp4_fixture_tests::local_mp4_fixture_playback` y `mp4_fixture_tests::local_mp4_fixture_revoked` (serializados con `CHILD_LOCK` y `OnceLock`).
- `crates/wasos-app/tests/removal.rs`: actualización del texto literal buscado por `remove_display` (`return desktop::run_desktop_window(path, fixture_path);`).
- `docs/evidence/MED05A.md`, `SECURITY.md` y `ROADMAP_CHECKLIST.md` (aún abierto `*(en curso)*`).
- Intactos: `crates/wasos-protocol`, `crates/wasos-worker`, `crates/wasos-media`, `crates/wasos-audio`, `crates/wasos-gpu`, `Cargo.toml`, `Cargo.lock` y `OPEN_QUESTIONS.md`.

## Entorno

- **Equipo local (Linux)** mediante `./dev` / `./dev --local` (requerido por la ficha para `./dev wasm`, `./dev build` y escritorio SDL3 / audio físico).
- FFmpeg local: `n9.1` (`libavformat.so.63`, `libavcodec.so.63`, `libavutil.so.61`, `libswresample.so.7`).
- Enlace dinámico verificado tras `./dev build`:
  - `ldd target/wasos-desktop | grep -E "libav|libswresample"` → vacío (`DESKTOP_LIBAV=NONE`).

## Comandos exactos y resultados

1. **Formato, mapa y compilación local:**
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check && ./dev wasm && ./dev build` → exit `0` (`13 s`).
   - `ldd target/wasos-desktop | grep -E "libav|libswresample"` → `DESKTOP_LIBAV=NONE`.
2. **Pruebas de `MED05A`, `LAB02` y `AV03` en local:**
   - `./dev case wasos-app local_mp4_fixture_playback --test player --all-features` → `ok` (`2.77s`).
   - `./dev case wasos-app local_mp4_fixture_revoked --test player --all-features` → `ok` (`2.22s`).
   - `./dev case wasos-app lab_player_ --test player --all-features` → `ok` (`2 passed`, `0.80s`).
   - `cargo test --locked -p wasos-app --all-features --test player` → `6 passed; 0 failed; 0 ignored` (`3.69s`, tras añadir `CHILD_LOCK` y `OnceLock`).
   - `RUST_TEST_THREADS=1 cargo test --locked -p wasos-app --all-features --test media` → `13 passed; 0 failed; 0 ignored` (`5.86s`).
3. **Puerta acumulativa local (`target/med05a-local-gate.log`):**
   - `./dev gate` → `245 passed; 1 failed; 0 ignored` en `140` bloques (`BuildProfiles` `2/2`, `Workflow` `5/5`, `ai_context` `2/2`, `browser` `9/9`, `bootstrap` `8/8`, `removal` `18/19`: `remove_abi`/`remove_audio`/`remove_gpu`/`remove_media` `ok`; único fallo: `remove_display` por cambio de firma `run_desktop_window(path, fixture_path)`).
   - Tras actualizar la línea literal en `crates/wasos-app/tests/removal.rs`:
     - `./dev case wasos-app remove_display --test removal` → `ok` (`87.22s`).
   - *(Cero warnings nuevos; solo los 4 warnings `deprecated` preexistentes en `wasos-https`.)*

## Ataques simulados y contención observada

- **Reproducción completa de la muestra `MED00` sin servidor (`local_mp4_fixture_playback`):**
  - Primer frame presentado (`last_presented_pts_ms == Some(0)`), movimiento real verificado por render offscreen `wasos-gpu` (`64x36`), reloj PCM avanzado (`>= 2_800 ms`), audio real escrito y reproducido (`>= 140_000` frames), `MediaStreamState::Ended` alcanzado.
  - Al cerrar pestaña: `active_playbacks = 0`, `active_plane_textures = 0`, `active_audio_streams = 0`, `active_streams = 0`, `total_vram_bytes = 0`, `active_helpers = 0` y `0` hijos vivos.
- **Revocación a mitad de reproducción con pestaña vecina activa (`local_mp4_fixture_revoked`):**
  - Tras presentar frames y escribir audio, `media_revoke_source` libera inmediatamente helper, texturas GPU y stream PCM (`active_playbacks = 0`, `total_vram_bytes = 0`, `active_streams = 0`, `active_helpers = 0`).
  - Los frames posteriores no escriben más audio en `tab1`, mientras `tab2` sigue presentando sin alteración. `0` hijos vivos al finalizar.

## Verificación física confirmada

Comando ejecutado directamente sin Nginx, sin red, sin `WASAV01` y sin reproductor externo:

```bash
work=$(mktemp -d) && ffmpeg -v error -y -f lavfi -i testsrc2=size=1280x720:rate=30 \
  -f lavfi -i sine=frequency=440:sample_rate=48000 -t 3 \
  -c:v libx264 -threads:v 2 -preset ultrafast -pix_fmt yuv420p \
  -c:a aac -ac 2 "$work/muestra.mp4" && \
./target/wasos-desktop --desktop www/player.wasm --media-fixture "$work/muestra.mp4"
```

- **Resultado observado:** `SAMPLE=/tmp/tmp.3RCY0GSGMO/muestra.mp4`, duración de la ventana `9 s`, salida limpia **`exit 0`**.
- **Confirmación del usuario:** confirmó físicamente que **se vio el vídeo en movimiento** y **se escuchó el tono de `440 Hz`** en la ventana de WasOS.
- Directorio temporal eliminado tras la comprobación.

## Limitaciones y próximo ID habilitado

- `desktop.rs` usa de momento quad a pantalla completa (ajuste de relación de aspecto 16:9, pausa/búsqueda/pantalla completa y selector nativo pertenecen a `OS01`–`OS02`–`MED06`).
- Sin cambios en la revisión de empaquetado/licencia pendiente de `MPK01`.
- Sin bloqueos activos.
- **Próximo ID habilitado:** **`OS01`** (`P/src/fs.rs`, `W`, `A`, `D`).
