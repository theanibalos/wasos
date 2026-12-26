# Evidencia IPC03 — Despacho correlacionado `BridgeCall`/`BridgeReply` durante `spawn` y `step`

## Propiedad comprobada

El padre (`ProcessAbiManager` y `ProcessAbiAdapter`) despacha llamadas `BridgeCall`/`BridgeReply` originadas por el subproceso durante `spawn` y `step` bajo el mismo plazo absoluto (`Instant`) de la orden activa, derivando el `SessionId` del dueño de la instancia, exigiendo correlación estrictamente creciente, acotando llamadas y bytes acumulados por turno, y limpiando recursos tras error fatal o caída.

## Archivos tocados

- `crates/wasos-worker/src/abi_ipc.rs`: añade `OP_BRIDGE_PROBE`, `OP_BRIDGE_UNAVAILABLE`, `BRIDGE_STATUS_*`, `AbiRpcTurnLimits`, `AbiBridgeOutcome` (`encode_reply_payload`/`decode_reply_payload`) y el trait `AbiRpcDispatcher`.
- `crates/wasos-worker/src/abi_child.rs`: añade `rpc_limits` / `with_rpc_limits`, `last_bridge_corr` en `ChildProcess`, `exchange_with_dispatcher`, `spawn_with_dispatcher` y `step_frame_with_dispatcher`.
- `crates/wasos-app/src/wiring/abi.rs`: añade `ProcessBridgeDispatcher` (ausencia tipada `Unavailable` lista para conectar `BR01–BR09`) y enruta `ProcessAbiAdapter::{spawn,step_frame}` a través de `*_with_dispatcher`.
- `crates/wasos-app/src/host/abi.rs`: en `destroy_abi_app`, limpia `fs_picker` y `nav_instances` también cuando `backend.destroy` devuelve `Err(AbiError::InstanceNotFound)` para un `caller` registrado en `self.sessions`.
- `crates/wasos-worker/tests/abi_ipc.rs`: añade `abi_rpc_init_frame_destroy` y `abi_rpc_replay_flood_attack`.
- `AI_CONTEXT.md`: regenerado con `python3 scripts/gen-ai-context.py`.
- `docs/ENTREGAS.md`: ficha `### IPC03` en `## M31`.
- `SECURITY.md`: enlace `[IPC03](docs/evidence/IPC03.md)` en la fila `Navegación y ABI`.
- `ROADMAP_CHECKLIST.md`: `IPC03` marcado `[x]` y cabecera actualizada a `IPC04`.

## Entorno

- **Remoto (`--remote`)**: Debian/Xeon (`wasos-builder`, `rustc 1.99.1`, 24 vCPU, `62 GiB` RAM).

## Comandos exactos y resultados

| Comando | Resultado |
| --- | --- |
| `./dev --remote case wasos-worker abi_rpc_init_frame_destroy --test abi_ipc` (fallo previo) | exit `101` (`E0432: unresolved imports` en `wasos_worker::abi_ipc`) |
| `./dev --remote case wasos-worker abi_rpc_init_frame_destroy --test abi_ipc` | exit `0` (**1 passed**, `0.02s`) |
| `./dev --remote case wasos-worker abi_rpc_replay_flood_attack --test abi_ipc` | exit `0` (**1 passed**, `0.24s`) |
| `./dev --remote case wasos-worker abi_rpc --test abi_ipc` | exit `0` (**6 passed**, `0.93s`) |
| `./dev --remote case wasos-worker abi_child --lib` | exit `0` (**2 passed**, `0.03s`) |
| `./dev --remote case wasos-app abi_process --test abi_process --all-features` | exit `0` (**2 passed**, `0.15s`) |
| `./dev --remote case wasos-app remove_abi --test removal --all-features` | exit `0` (**1 passed**, `89.62s`) |
| `./dev --remote gate` (intento 1, previo a regenerar `AI_CONTEXT.md` tras `cargo fmt`) | exit `1` (deriva de líneas en `wiring/abi.rs`: `252` vs `258`) |
| `python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check && ./dev --remote gate` | exit `0` (`6m6s`; `abi_ipc` **6/6** en `0.93s` y `ai_context` **2/2**) |

Nota: persisten los 4 warnings preexistentes de `rustls::crypto::ring::default_provider` en `wasos-https` (asignados a `TLS01`).

## Ataques simulados y observación de contención

1. **Replay de `correlation_id` entre `spawn` y `step`** (`abi_rpc_replay_flood_attack`):
   - El hijo reutiliza `corr=100` en `OP_STEP`. Resultado: `Err(AbiError::ExecutionFailed)`, el dispatcher solo ve 1 llamada, `active_instances() == 0` y PID recogido.
2. **Respuesta `HostReply` con correlación ajena** (`abi_rpc_replay_flood_attack`):
   - El hijo responde `OP_REP_FRAME_OK` con `correlation_id = 9999`. Resultado: `Err(AbiError::ExecutionFailed)`, `active_instances() == 0` y PID recogido.
3. **Exceso de llamadas y bytes acumulados por turno** (`abi_rpc_replay_flood_attack`):
   - Con `max_calls_per_turn = 3`, un hijo que envía 5 llamadas corta tras la 3.ª con `Err(AbiError::ExecutionFailed)`.
   - Con `max_bytes_per_turn = 64`, dos llamadas de 40 B cortan antes de despachar la 2.ª con `Err(AbiError::ExecutionFailed)`.
   - Ambos retiran la instancia y recogen el PID.
4. **Goteo lento intentando reiniciar el plazo absoluto** (`abi_rpc_replay_flood_attack`):
   - Con `frame_timeout = 180ms` y `max_calls_per_turn = 100`, un hijo que envía 1 `BridgeCall` cada `50ms` (6 veces = `300ms`) corta en `< 600ms` con `Err(AbiError::ExecutionFailed)`, `active_instances() == 0` y PID recogido.

## Limitaciones y próximo ID habilitado

- `ProcessBridgeDispatcher` devuelve actualmente `AbiBridgeOutcome::Unavailable` (ausencia tipada); la conexión real de cada dominio (`resources`, `audio`, `fetch`, `ws`, `fs`, `clipboard`, `gpu`, `media`, `storage`) llega en `BR01–BR09`.
- La activación única de ratón/teclado validada en el padre se implementa en **`IPC04`**.
- **Siguiente ID habilitado:** **`IPC04`**.
