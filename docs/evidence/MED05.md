# Evidencia MED05 — Exposición de control `media_*` en `wasos_v0` local

## Propiedad comprobada

Se expusieron en el modo local de `wasos_v0` las 7 primitivas de control documentadas en [MED01](MED01.md) sobre la coordinación de [MED04A](MED04A.md), sin rutas de archivo, sin URLs y sin copiar píxeles ni muestras PCM por el canal de órdenes Wasm:

- **Contrato (`crates/wasos-protocol/src/media.rs`):** nuevo trait `MediaAbiBridge` (`open`, `info`, `set_paused`, `seek`, `poll_frame`, `release_frame`, `close`) sin dependencias ni `unsafe`.
- **Validación y ejecución (`crates/wasos-worker/src/abi.rs`):**
  - Imports registrados en `ValidatedAbiModule::parse` y enlazados en `AbiInstance::instantiate_with_media`:
    - `media_open(i64) -> i64`
    - `media_info(i64, i32, i32) -> i32` (`MediaAbiInfo`, `48` bytes LE)
    - `media_set_paused(i64, i32) -> i32`
    - `media_seek(i64, i64) -> i32`
    - `media_poll_frame(i64, i32, i32) -> i32` (`MediaAbiFrameMeta`, `32` bytes LE)
    - `media_release_frame(i64, i64, i64) -> i32`
    - `media_close(i64) -> i32`
  - Comprobación de límites de memoria lineal antes de escribir (`MEDIA_ABI_ERR_OOB`, `MEDIA_ABI_ERR_INVALID_ARG`).
  - Seguimiento por instancia (`owned_media_handles`): impide usar handles ajenos o tras `media_close`, y cierra automáticamente todos los handles al fallar `wasos_init` o destruir la instancia.
  - Ausencia de proveedor devuelve `MEDIA_ABI_ERR_UNAVAILABLE` (`-7`).
  - La ruta en proceso separado del invitado sigue delegada a `BR08`.
- **Coordinación `Host` sin aliasing de `RefCell` (`crates/wasos-app/src/host/{media,abi}.rs`, `wiring/abi.rs`):**
  - `HostMediaAbiBridge` opera únicamente sobre `MediaPlaybackState` (`sources`, `open_handles`, `dirty_seeks`, `dirty_closes`) durante `step_frame` y `spawn`.
  - Antes de `step_frame` se sincronizan los playbacks de la sesión (`sync_session_media_playbacks`: reloj PCM real y subida de planos `R8Unorm`); al terminar se drenan `dirty_seeks` (reinicio de stream PCM) y `dirty_closes` (destrucción de texturas GPU y cierre de audio).
  - `Host::media_grant_source` y `Host::media_revoke_source` autorizan/revocan referencias opacas ligadas a `(SessionId, NavGeneration, playback_id)`; nunca se aceptan rutas de memoria lineal del guest.

## Archivos tocados

- `crates/wasos-protocol/src/media.rs`: trait `MediaAbiBridge`.
- `crates/wasos-worker/src/abi.rs`: validación y enlazado de los 7 imports `media_*`, `owned_media_handles`, `HostBridgeScope`, `instantiate_with_media`, `step_frame_with_media`, `destroy_bridge_resources_with_media` y `spawn_with_media_bridge` / `step_frame_with_media_bridge` / `destroy_with_media_bridge`.
- `crates/wasos-app/src/host/media.rs`: `MediaSourceGrant`, `HostMediaAbiBridge`, `media_grant_source`, `media_revoke_source`, `sync_session_media_playbacks`, `drain_media_abi_dirty` y limpieza en navegación/sesión/shutdown.
- `crates/wasos-app/src/host/abi.rs` y `crates/wasos-app/src/wiring/abi.rs`: paso de `media_bridge` en `spawn_abi_app`, `step_abi_app`, `step_interactive_session_with_events` y `destroy_abi_app` (`spawn_abi_app_provisional` mantiene `None`; `ProcessAbiAdapter` ignora `_media` hasta `BR08`).
- `crates/wasos-app/tests/media.rs`: `wasm_media_tests::wasm_media_texture_clock` y `wasm_media_tests::wasm_media_foreign_frame`.
- `AI_CONTEXT.md`: regenerado (`python3 scripts/gen-ai-context.py --check` exit `0`).
- `docs/evidence/MED05.md`, `SECURITY.md` y `ROADMAP_CHECKLIST.md`.
- Intactos: `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-kernel`, `crates/wasos-media`, `crates/wasos-audio`, `crates/wasos-gpu`, `Cargo.toml`, `Cargo.lock` (0 dependencias nuevas), `wiring/mod.rs` y `OPEN_QUESTIONS.md`.

## Entorno

- **Remoto Debian 13 (trixie, x86_64)** mediante `./dev --remote` (`target/med05-remote-gate.log`).
- Enlace dinámico verificado tras `./dev --remote build`: `DESKTOP_LIBAV=NONE`.

## Comandos exactos y resultados

1. **Observación previa en rojo (antes de implementar):**
   - `./dev --remote case wasos-app wasm_media_ --test media --all-features` → exit `101` (`E0599`: 4 errores por ausencia de `media_grant_source`/`media_revoke_source`).
2. **Primera compilación tras implementar:**
   - Detectó llamada faltante a `media_bridge` en `step_interactive_session_with_events` y warning `dead_code` en el wrapper `destroy_bridge_resources`; ambos resueltos.
   - En `wasm_media_texture_clock`, corrección de operador WAT `i32.ge -> i32.ge_s`.
3. **Formato y mapa de arquitectura:**
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
4. **Casos de `MED05` y regresión `media` en Debian:**
   - `./dev --remote case wasos-app wasm_media_texture_clock --test media --all-features` → `ok` (`0.12s`).
   - `./dev --remote case wasos-app wasm_media_foreign_frame --test media --all-features` → `ok` (`0.15s`).
   - `./dev --remote case wasos-app media_host_ --test media --all-features` → `ok` (`2 passed`, `0.85s`).
   - `./dev --remote case wasos-app media_aac_ --test media --all-features` → `ok` (`2 passed`, `1.52s`).
   - `./dev --remote case wasos-app media_h264_ --test media --all-features` → `ok` (`2 passed`, `2.48s`).
   - `./dev --remote case wasos-app media_child_ --test media --all-features` → `ok` (`2 passed`, `1.57s`).
   - `./dev --remote case wasos-app media_helper_ --test media --all-features` → `ok` (`2 passed`, `0.94s`).
   - `./dev --remote case wasos-app media_feature --test media --all-features` → `ok` (`1.19s`).
   - `./dev --remote case wasos-app media_feature --test media --no-default-features` → `ok` (`0.00s`).
5. **Compilación remota y enlace dinámico:**
   - `./dev --remote build` → exit `0` (`DESKTOP_LIBAV=NONE`).
6. **Puerta acumulativa en Debian (`target/med05-remote-gate.log`, duración `6m29s`):**
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2` (`0.275s`).
   - `Workflow`: `5/5` (`0.094s`).
   - `tests/structure.rs` (`wasos-protocol`): `2 passed; 0 failed; 0 ignored` (`0.00s`).
   - `tests/ai_context.rs`: `2 passed; 0 failed; 0 ignored` (`0.81s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.21s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`11.48s`).
   - `tests/removal.rs`: `19 passed; 0 failed; 0 ignored` (`343.06s`, incluyendo `remove_abi`, `remove_audio`, `remove_gpu` y `remove_media` `ok`).
   - `media_feature` (dentro de `gate`): `ok`.
   - Total acumulado en `gate`: `246 passed; 0 failed; 0 ignored` en `140` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Flujo completo opaco con textura y reloj PCM (`wasm_media_texture_clock`):**
  - El módulo WAT abre la fuente concedida con `media_open`, consulta `media_info` (`position_ms = 0`), obtiene frame listo (`pts_ms = 0`), comprueba que un segundo `media_poll_frame` sin liberar devuelve `PENDING`, libera el lease, avanza el reloj PCM real `33 ms` (`1 600` muestras @ `48 kHz`), comprueba `position_ms = 33` y `pts_ms = 33`, pausa, hace `media_seek(500)`, confirma rechazo al liberar el lease caducado y cierra.
  - Al cerrar: `total_vram_bytes = 0`, `active_streams = 0` y `active_playbacks = 0`.
  - Round-trip `MediaAbiInfo`/`MediaAbiFrameMeta` `encode`/`decode` verificado.
- **Referencia ajena, ruta en memoria, OOB, capacidad insuficiente, `STALE_GEN`, cierre, revocación y ausencia (`wasm_media_foreign_frame`):**
  - Sesión 2 intenta abrir `source_handle` de sesión 1 o pasar un puntero de cadena `"/etc/passwd"` → `MEDIA_ABI_ERR_BAD_HANDLE` (`-3`).
  - Sesión 2 intenta `media_info`/`media_poll_frame`/`media_release_frame`/`media_close` sobre handle de sesión 1 → `MEDIA_ABI_ERR_BAD_HANDLE` (`-3`).
  - `out_ptr = 65520` / `-4` → `MEDIA_ABI_ERR_OOB` (`-2`); `out_cap = 8` → `MEDIA_ABI_ERR_INVALID_ARG` (`-1`).
  - `media_release_frame` tras `media_seek` con lease/gen antiguos → `MEDIA_ABI_ERR_STALE_GEN` (`-4`).
  - `media_info`/`media_poll_frame` tras `media_close` → `MEDIA_ABI_ERR_BAD_HANDLE` (`-3`).
  - `media_open` tras `media_revoke_source` → `MEDIA_ABI_ERR_BAD_HANDLE` (`-3`).
  - `media_open` tras `remove_media()` → `MEDIA_ABI_ERR_UNAVAILABLE` (`-7`).

## Limitaciones, bloqueos y próximo ID habilitado

- `MED05` habilita únicamente el modo local de `wasos_v0`; la ruta en proceso separado de la aplicación corresponde a `BR08`.
- `MED05A` conectará una muestra MP4 real de laboratorio en `player.wasm` y en la ventana SDL (verificación visual y audible física local).
- Sin cambios en la revisión de empaquetado/licencia pendiente de `MPK01` (build Debian GPL).
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED05A`** (`examples/player`, `www`, `A/tests`, `A/src/{desktop.rs,main.rs,wiring/mod.rs,lib.rs}`).
