# Evidencia IPC02 — Plazo absoluto en escritura, lectura y cierre sobre tuberías IPC

## Propiedad comprobada

Todas las operaciones del canal padre↔hijo de `ProcessAbiManager` (`exchange` de escritura+lectura y `shutdown_graceful` de cierre+recogida) comparten un único plazo absoluto (`Instant`), usando tuberías `stdin`/`stdout` en modo `O_NONBLOCK` con `libc::poll` y sin hilo lector dedicado por instancia. Ante un hijo que deja de leer, envía fragmentos parciales o ignora `OP_DESTROY`, el padre retorna error o termina el cierre en tiempo acotado, recoge el PID y mantiene intactas las demás instancias sin fugas de hilos.

## Archivos tocados

- `crates/wasos-worker/src/abi_child.rs`: elimina el hilo `"wasos-abi-ipc"` y `mpsc::Receiver`; añade `set_nonblocking`, `poll_fd`, `write_all_deadline`, `read_exact_deadline`, `write_frame_deadline` y `read_frame_deadline` (con `#[cfg(all(target_os = "linux", target_arch = "x86_64"))]` y respaldo portátil); actualiza `ChildProcess::spawn`, `exchange`, `kill_and_wait` y `shutdown_graceful` para compartir `deadline: Instant` y recoger siempre el PID.
- `crates/wasos-worker/tests/abi_ipc.rs`: añade `abi_rpc_deadline_progress` y `abi_rpc_stalled_pipe_attack` (con `CHILD_TEST_LOCK` para evitar interferencia entre pruebas paralelas que inspeccionan `/proc/self`).
- `docs/ENTREGAS.md`: ficha `### IPC02` en `## M31`.
- `SECURITY.md`: enlace `[IPC02](docs/evidence/IPC02.md)` en la fila `Navegación y ABI`.
- `ROADMAP_CHECKLIST.md`: `IPC02` marcado `[x]` y cabecera actualizada a `IPC03`.

## Entorno

- **Remoto (`--remote`)**: Debian/Xeon (`wasos-builder`, `rustc 1.99.1`, 24 vCPU, `62 GiB` RAM).

## Comandos exactos y resultados

| Comando | Resultado |
| --- | --- |
| `timeout 8s ./dev --remote case wasos-worker abi_rpc_stalled_pipe_attack --test abi_ipc` (fallo previo) | exit `124` (bloqueo en escritura síncrona antes de `recv_timeout`) |
| `./dev --remote case wasos-worker abi_rpc_deadline_progress --test abi_ipc` | exit `0` (**1 passed**, `0.18s`) |
| `./dev --remote case wasos-worker abi_rpc_stalled_pipe_attack --test abi_ipc` | exit `0` (**1 passed**, `0.48s`) |
| `./dev --remote case wasos-worker abi_rpc_roundtrip --test abi_ipc` | exit `0` (**1 passed**, `0.00s`) |
| `./dev --remote case wasos-worker abi_rpc_malformed_attack --test abi_ipc` | exit `0` (**1 passed**, `0.00s`) |
| `./dev --remote case wasos-worker abi_child --lib` | exit `0` (**2 passed**, `0.03s`) |
| `./dev --remote case wasos-app abi_process --test abi_process --all-features` | exit `0` (**2 passed**, `0.15s`) |
| `python3 scripts/gen-ai-context.py --check` | exit `0` |
| `./dev --remote case wasos-app remove_abi --test removal --all-features` | exit `0` (**1 passed**, `89.03s`) |
| `./dev --remote gate` (intento 1, previo a `CHILD_TEST_LOCK`) | exit `101` (`abi_rpc_stalled_pipe_attack` detectó hijo del test paralelo en `live_children()`) |
| `./dev --remote case wasos-worker abi_rpc --test abi_ipc && ./dev --remote gate` | exit `0` (`abi_ipc` **4/4** en `0.66s`; `gate` completo en `5m46s`) |

Nota: persisten los 4 warnings preexistentes de `rustls::crypto::ring::default_provider` en `wasos-https` (asignados a `TLS01`).

## Ataques simulados y observación de contención

1. **Bloqueo de escritura con pipe lleno** (`abi_rpc_stalled_pipe_attack`):
   - Hijo `"/bin/sh" -c "exec sleep 30"` que nunca lee `stdin`; `spawn` con módulo válido de `> 256 KiB` (`> 64 KiB` de búfer de pipe Linux) y `spawn_timeout = 150ms`.
   - Antes: hang indefinido (`exit 124` a los `8s`). Después: `Err(AbiError::ExecutionFailed)` en `< 1s`, `active_instances() == 0` y ningún hijo vivo.
2. **Fragmento parcial en lectura** (`abi_rpc_stalled_pipe_attack` y `abi_rpc_deadline_progress`):
   - Hijo que escribe solo 8 bytes de cabecera y duerme `30s`.
   - Resultado: `Err(AbiError::ExecutionFailed)` en `< 1s`, instancia retirada, PID recogido y la instancia sana vecina sigue ejecutando `step_frame` con `Ok`.
3. **Cierre colgado en `destroy`** (`abi_rpc_stalled_pipe_attack`):
   - Hijo que ignora `OP_DESTROY` sin cerrar `stdout` y duerme `30s`.
   - Resultado: `destroy` retorna en `< 1s`, cierra extremos, mata y recoge el PID (`active_instances() == 0`).
4. **Cero fuga de hilos**:
   - `process_thread_count()` al final `<= threads_before`.

## Limitaciones y próximo ID habilitado

- El respaldo no-Linux x86_64 solo comprueba `deadline` antes de la llamada de E/S; el perfil de producción objetivo con `poll` + `O_NONBLOCK` es Linux `x86_64`.
- El despacho de llamadas correlacionadas `BridgeCall`/`BridgeReply` durante `spawn` y `step` se implementa en **`IPC03`** y la activación de gestos en el padre en **`IPC04`**.
- **Siguiente ID habilitado:** **`IPC03`**.
