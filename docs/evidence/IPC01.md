# Evidencia IPC01 — Enmarcado RPC v1 padre↔hijo para `wasos_v0`

## Propiedad comprobada

El canal IPC entre el proceso padre (`ProcessAbiManager`) y el subproceso aislado (`run_abi_child_stdio`) usa un enmarcado binario v1 con cabecera fija little-endian de 20 bytes que define versión, clase (`Control` vs `BulkData`), tipo (`HostCommand`, `HostReply`, `BridgeCall`, `BridgeReply`), operación, flags reservados, identificador de correlación no nulo y longitud de payload, con errores tipados y validación completa antes de leer o reservar memoria para el payload.

## Archivos tocados

- `crates/wasos-worker/src/abi_ipc.rs` (nuevo): constantes `ABI_IPC_VERSION`, `ABI_IPC_HEADER_BYTES` (`20`), `MAX_ABI_IPC_BYTES` (`8 MiB`), `MAX_ABI_CONTROL_PAYLOAD_BYTES` (`64 KiB`), `MAX_ABI_BULK_PAYLOAD_BYTES` (`8 MiB - 20 B`), códigos `OP_*` / `OP_REP_*`, enums `AbiRpcClass` y `AbiRpcKind`, `AbiIpcError`, `AbiRpcHeader` (`encode`/`decode` sin asignar memoria) y `AbiRpcFrame` (`encode`/`decode`/`write_to`/`read_from`).
- `crates/wasos-worker/src/lib.rs`: exporta `pub mod abi_ipc;` y re-exporta `MAX_ABI_IPC_BYTES` desde `abi_ipc`.
- `crates/wasos-worker/src/abi_child.rs`: sustituye el antiguo encabezado de 5 bytes por `AbiRpcFrame`; añade `next_corr` en `ChildProcess` (incremento con `checked_add`), exige `HostCommand` en `serve_abi_stdio` y `HostReply` con correlación coincidente en `ChildProcess::exchange`; actualiza los tests unitarios internos `abi_child_spawn_step_roundtrip` y `abi_child_sandboxed_roundtrip`.
- `crates/wasos-worker/tests/abi_ipc.rs` (nuevo): casos `abi_rpc_roundtrip` y `abi_rpc_malformed_attack`.
- `docs/ENTREGAS.md`: ficha `### IPC01` en `## M31`.
- `SECURITY.md`: enlace `[IPC01](docs/evidence/IPC01.md)` en la fila `Navegación y ABI`.
- `ROADMAP_CHECKLIST.md`: `IPC01` marcado `[x]` y cabecera actualizada a `IPC02`.

## Entorno

- **Remoto (`--remote`)**: Debian/Xeon (`wasos-builder`, `rustc 1.99.1`, 24 vCPU, `62 GiB` RAM).

## Comandos exactos y resultados

| Comando | Resultado |
| --- | --- |
| `./dev --remote case wasos-worker abi_rpc_roundtrip --test abi_ipc` (fallo previo) | exit 101 (`E0432: unresolved import wasos_worker::abi_ipc`) |
| `./dev --remote case wasos-worker abi_rpc_roundtrip --test abi_ipc` | exit 0 (**1 passed**: `abi_rpc_roundtrip`, `0.00s`) |
| `./dev --remote case wasos-worker abi_rpc_malformed_attack --test abi_ipc` | exit 0 (**1 passed**: `abi_rpc_malformed_attack`, `0.00s`) |
| `./dev --remote case wasos-worker abi_child --lib` | exit 0 (**2 passed**: `abi_child::tests::abi_child_spawn_step_roundtrip`, `abi_child::tests::abi_child_sandboxed_roundtrip`, `0.03s`) |
| `./dev --remote case wasos-app abi_process --test abi_process --all-features` | exit 0 (**2 passed**: `abi_process_interactive_and_isolation`, `abi_process_crash_quota_and_recovery_attack`, `0.17s`) |
| `python3 scripts/gen-ai-context.py --check` | exit 0 |
| `./dev --remote case wasos-app remove_abi --test removal --all-features` | exit 0 (**1 passed**: `remove_abi`, `89.75s`) |
| `./dev --remote gate` (intento 1, previo a `cargo fmt`) | exit 1 (diff de formato en `wasos-worker`) |
| `cargo fmt -p wasos-worker && ./dev --remote gate` | exit 0 (`6m7s`; `check`, `build-profiles`, `workflow`, `browser` 13/13, regresión del workspace y `abi_ipc` 2/2 en verde) |

Nota: persisten los 4 warnings preexistentes de `rustls::crypto::ring::default_provider` en `wasos-https` (asignados a `TLS01`).

## Ataques simulados y observación de contención

1. **Versión, clase, tipo, flags y correlación inválidos** (`abi_rpc_malformed_attack`):
   - Versiones `0` y `2` → `Err(AbiIpcError::UnsupportedVersion(_))`.
   - Clases `0` y `3` → `Err(AbiIpcError::InvalidClass(_))`.
   - Tipos `0` y `5` → `Err(AbiIpcError::InvalidKind(_))`.
   - `flags = 1` → `Err(AbiIpcError::InvalidFlags(1))`.
   - `correlation_id = 0` → `Err(AbiIpcError::InvalidCorrelation)`.
2. **Longitud maliciosa antes de reservar ni leer payload**:
   - Trama `Control` con `payload_len = MAX_ABI_CONTROL_PAYLOAD_BYTES + 1` leída desde `GuardedHeaderReader` → `Err(AbiIpcError::ControlPayloadTooLarge { .. })` con `bytes_read == 20` (no intentó leer payload ni reservar).
   - Tramas `BulkData` con `payload_len = u32::MAX` y `payload_len = MAX_ABI_IPC_BYTES` → `Err(AbiIpcError::FrameTooLarge { .. })` con `bytes_read == 20`.
3. **Truncado y bytes sobrantes**:
   - Cabeceras de 5 y 19 bytes → `Err(AbiIpcError::Truncated)` en `decode` y `read_from` (distinguiendo EOF limpio en byte 0 → `Ok(None)`).
   - Payload truncado (declara 16 B, entrega 10 B) → `Err(AbiIpcError::Truncated)`.
   - Trama válida con 1 byte extra → `Err(AbiIpcError::TrailingBytes(1))`.
4. **Respuesta desajustada en `ProcessAbiManager`**:
   - `ChildProcess::exchange` comprueba `kind == HostReply` y `correlation_id == expected_corr`; en caso contrario falla y el gestor mata y recoge al hijo.

## Limitaciones y próximo ID habilitado

- `IPC01` define el enmarcado y la correlación básica, pero `ChildProcess::exchange` sigue escribiendo en el pipe antes de `recv_timeout` (sin plazo absoluto de escritura/lectura/cierre); eso se resuelve en **`IPC02`**.
- Los mensajes `BridgeCall`/`BridgeReply` ya están definidos en el enmarcado v1, pero su despacho durante `spawn`/`step` se implementa en **`IPC03`** y la activación de gestos en el padre en **`IPC04`**.
- **Siguiente ID habilitado:** **`IPC02`**.
