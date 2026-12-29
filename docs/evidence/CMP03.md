# Evidencia CMP03

## Propiedad observable

Inferencia LLM local **100 % sandboxed en `.wasm`** (`examples/chat/main.rs` → `www/chat.wasm`, `16 KiB`, `#![no_std]`, cero imports de red/WASI/JS y cero cambios en `crates/*` de producción):

1. Selector nativo controlado por el host (`fs_pick_open(Read)` / `fs_pick_poll`) bajo gesto de usuario.
2. Parser **GGUF v3** embebido en el `.wasm` (lee únicamente la cabecera de hasta `16 KiB` con `fs_read`).
3. Carga directa del tensor de pesos a VRAM mediante `gpu_upload_from_file` (`CMP02`) sin copiar los pesos a la RAM lineal `wasm32`.
4. Cómputo WGSL `@compute` (matvec + argmax) validado por `naga` y ejecutado en `wasos-gpu-child` (`GP07`), con readback del token vía `gpu_read_buffer` (`CMP01`).
5. Ejecución íntegra en modo **`ESTANCO` (`AIR01`)** con **0 bytes salientes**, **0 llamadas a `fetch`/`ws`**, **0 concesiones de red** y liberación completa de VRAM y `FileHandle` al cerrar la pestaña.

## Archivos

- `examples/chat/main.rs` (app `#![no_std]` independiente, solo imports `wasos_v0`).
- `www/chat.wasm` (`16 KiB`, compilado con `examples/build.sh` vía `./dev --remote wasm`).
- `crates/wasos-app/tests/gpu/cmp03_tests.rs` (casos de integración y adversariales).
- `crates/wasos-app/tests/gpu.rs` (registro de `mod cmp03_tests`).
- `SECURITY.md` (enlace a `CMP03` en la fila `GPU y superficies`).
- `ROADMAP_CHECKLIST.md` (cierre de `CMP03` / M49).

## Entorno

- Equipo remoto: Debian/Xeon vía `./dev --remote`.
- Sin cambios en contratos ABI, IPC ni proveedores del host.

## Comandos y resultados

| Comando | Resultado |
|---|---|
| `./dev --remote wasm` | OK — `www/chat.wasm` (`16 KiB`) generado sin errores |
| `./dev --remote case wasos-app cmp03_ --all-features` | OK — `2 passed; 0 failed` (`0.46s`): `cmp03_wasm_llm_compute_in_airgap`, `cmp03_wasm_llm_exfiltration_and_unconsented_file_attack` |
| `cargo fmt -- --check` | OK |
| `python3 scripts/gen-ai-context.py --check` | OK |
| `python3 scripts/test-docs.py` | OK — `4/4` |
| `./dev --remote gate` | OK — `exit 0` (`9m49s`, `sccache` 89.61% hit rate, `wasos_sdk` 7/7) |

## Casos y observación adversarial

- **`cmp03_wasm_llm_compute_in_airgap`**:
  - Arranca `wasos_app::boot_desktop()` con `CountingFetchTransport` y `CountingWsTransport`.
  - Genera un `.gguf` v3 determinista (`tiny-wasos-llm`, `vocab_size = 4`, `dim = 4`, `output.weight` en `F32`).
  - Activa modo **`ESTANCO`** (`EgressMode::Airgap`) y perfil GPU de cómputo (`CMP01`).
  - Frame 1 (clic): `CHAT_MODEL_OK:tiny-wasos-llm`, `active_buffers >= 3`, `active_pipelines >= 1`, `total_vram_bytes > 0`, `presented.is_some()`.
  - Frame 2 (`"hola"` + Enter): `CHAT_REPLY:estanco`.
  - Frame 3 (`"gpuz"` + Enter): `CHAT_REPLY:ok`.
  - Verifica `fetch_calls == 0`, `ws_calls == 0`, `net_grant_count == 0`, `inflight_requests == 0`, `active_channels == 0`.
  - Tras `close_tab`: `total_vram_bytes == 0` y `active_grants == 0`.
- **`cmp03_wasm_llm_exfiltration_and_unconsented_file_attack`**:
  - Concede destino de red previo (`evil.example:443`) y activa **`ESTANCO`** → `net_grant_count` cae a `0` al instante.
  - Frame 1 (sin gesto): `fetch_start == -5`, `ws_open == -5`, `local_listen(7799) < 0`, `fs_pick_open(0) == -9` (`GestureRequired`), `gpu_upload_from_file(999, ...) == -7` (`Revoked`).
  - Frame 2 (con gesto sobre symlink `escape.gguf -> secret.gguf`): `fs_pick_open(0) == -3` (`EscapeDenied` / `O_NOFOLLOW`).
  - Frame 3 (con gesto sobre `secret.gguf`): abre, cierra con `fs_close`, reintenta `gpu_upload_from_file` (`-7`) y reintenta `fetch_start`/`ws_open` (`-5`).
  - Verifica `fetch_calls == 0`, `ws_calls == 0`, `active_grants == 0`, y tras `close_tab`: `total_vram_bytes == 0`.

## Limitaciones y relevo

- `examples/chat/main.rs` es una app de referencia minimalista (`F32`, `vocab_size <= 64`, `dim <= 64`, sin cuantización Q4 ni atención multi-capa) para demostrar el pipeline completo en CI y servir de ejemplo a desarrolladores externos.
- WasOS no incorpora lógica específica de LLM ni `.gguf` en el núcleo; cualquier motor compilable a `wasm32-unknown-unknown` puede usar las mismas primitivas (`fs_pick_open`, `gpu_upload_from_file`, WGSL `@compute`, `gpu_read_buffer`) dentro del sandbox.
- Con `CMP03` queda cerrado el hito **M49** (`CMP01`–`CMP03`).
