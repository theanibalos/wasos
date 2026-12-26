# SRV01 · Servicios locales efímeros en `127.0.0.1` (`>= 1024`)

## Propiedad comprobada

Las aplicaciones Wasm aisladas pueden solicitar un servicio TCP efímero estrictamente en `127.0.0.1:<puerto>` con `puerto >= 1024`. El **host** exige confirmación explícita en la barra confiable (`chrome`) antes de enlazar el socket, mantiene el `TcpListener` fuera del subproceso hijo (`CLONE_NEWNET`) y reenvía conexiones acotadas por IPC v1 (`OP_BRIDGE_LOCAL_*`). Cerrar la pestaña/sesión, navegar o activar **Modo Estanco** (`AIR01`) cierra el socket al instante y revoca el consentimiento de forma *fail-closed*.

## Archivos tocados

- Contrato (`wasos-protocol`, 0 deps, 0 `unsafe`):
  - `crates/wasos-protocol/src/net.rs` (`LOCAL_PORT_MIN`, `LocalBindAddr`, `LocalListenerId`, `LocalConnId`, `LocalServerError`, `LocalServerLimits`, `LocalServerStats`, `LocalServerAcceptPoll`, `LocalServerRecvPoll`, `LocalServerBridge`)
  - `crates/wasos-protocol/tests/net.rs` (`local_bind_addr_and_limits`)
- Proveedor (`wasos-net`, sin deps externas nuevas):
  - `crates/wasos-net/src/loopback.rs` *(nuevo)* (`LoopbackServer` no bloqueante con cuotas y cierre por sesión/generación)
  - `crates/wasos-net/src/lib.rs` (integración en `NetService` y cierre en `close_session`/`clear_all`)
- ABI `wasos_v0` e IPC v1 (`wasos-worker`):
  - `crates/wasos-worker/src/abi/validate.rs` (6 imports permitidos: `local_listen`, `local_accept`, `local_recv`, `local_send`, `local_close_conn`, `local_close_listener`)
  - `crates/wasos-worker/src/abi/net.rs` (hostcalls y validación de memoria guest)
  - `crates/wasos-worker/src/abi/mod.rs` y `crates/wasos-worker/src/abi/manager.rs` (estado, `HostBridgeScope::drop` y limpieza al destruir)
  - `crates/wasos-worker/src/abi_ipc.rs` (`OP_BRIDGE_LOCAL_*` `0x0B00..=0x0B05`, codecs de error)
  - `crates/wasos-worker/src/abi_child.rs` (`ChildLocalServerBridge`)
- Host, wiring y escritorio (`wasos-app`):
  - `crates/wasos-app/src/host/mod.rs` (`pending_local_port_requests`)
  - `crates/wasos-app/src/host/net.rs` (`HostLocalServerBridge`, API pública, gancho *fail-closed* en `set_session_airgap`)
  - `crates/wasos-app/src/host/nav.rs` (invalidación en `host_navigate`, `nav_reload`, `nav_back`, `nav_forward`)
  - `crates/wasos-app/src/host/abi.rs` (conexión de `LocalServerBridge` en `step_frame` y `destroy`)
  - `crates/wasos-app/src/wiring/net.rs` y `crates/wasos-app/src/wiring/abi.rs` (despacho IPC y limpieza de `ProcessInstanceResources`)
  - `crates/wasos-app/src/desktop/mod.rs` y `crates/wasos-app/src/desktop/loader.rs` (`PendingHostConfirm::LocalPort`, confirmación en barra confiable y etiqueta `[127.0.0.1:<puerto>]`)
- Pruebas y mapa vivo:
  - `crates/wasos-app/tests/net.rs` (`local_port_loopback_roundtrip`, `local_port_bind_escape_attack`)
  - `crates/wasos-app/tests/removal.rs` (`remove_net` verifica `LocalServerError::Unavailable`)
  - `AI_CONTEXT.md`

## Entorno

- Destino: `./dev --remote` (Debian 13 `x86_64`, `sccache`).

## Comandos exactos y resultados

- `python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → `exit 0`
- `./dev --remote case wasos-protocol local_bind_addr_and_limits --test net` → `ok` (`1 passed; 0 failed`, `0.00s`)
- `./dev --remote build` → `exit 0` (reconstrucción de `wasos-app` y `wasos-abi-child`)
- `./dev --remote case wasos-app local_port_loopback_roundtrip --test net --all-features` → `ok` (`1 passed; 0 failed`, `0.07s`)
- `./dev --remote case wasos-app local_port_bind_escape_attack --test net --all-features` → `ok` (`1 passed; 0 failed`, `0.38s`)
- `./dev --remote case wasos-app remove_net --test removal --all-features` → `ok` (`1 passed; 0 failed`, `114.04s`)
- `./dev --remote gate` → `exit 0` (`7m10s`, workspace completo, `wasos-sdk`, `deps-audit`, `fuzz`, 19 pruebas de retirada y doc-tests)

## Ataque simulado y observación

- **Escape de interfaz y puertos privilegiados:** `local_port_bind_escape_attack` intentó enlazar `0.0.0.0`, `::`, `::1`, `localhost`, `192.168.1.1` y los puertos `0`, `80`, `443`, `1023` desde una app Wasm aislada. Todos devolvieron `-5` (`ForbiddenBindHost` / `ForbiddenPort`) sin encolar solicitud de consentimiento ni crear listeners. `allow_local_port` también rechazó `80` y `1023` con `ForbiddenPort`.
- **Falta de consentimiento:** `127.0.0.1:<puerto >= 1024>` sin aprobación devolvió `-13` (`ConsentRequired`), dejó `active_listeners == 0` y las conexiones locales fueron rechazadas.
- **Modo Estanco (`AIR01`):** con listener activo, `set_session_airgap(sid, true)` cerró el socket al instante (`active_listeners == 0`), rechazó `allow_local_port` (`AirgapBlocked`) y `local_listen` (`-5`). Desactivar `AIR01` no restauró el consentimiento previo (`-13`).
- **Navegación y cierre:** `host_navigate` y `close_tab` liberaron el socket al instante permitiendo volver a enlazar `TcpListener::bind(("127.0.0.1", port))`.
- **Aislamiento de red del hijo:** `local_port_loopback_roundtrip` comprobó `/proc/<child_pid>/ns/net != /proc/self/ns/net` (`CLONE_NEWNET`) mientras el host atendió la petición real `PING-WASOS` → `PONG:PING-WASOS`.

## Limitaciones y próximo ID habilitado

- El reenvío está acotado por polling en el bucle de frames (`LOCAL_SERVER_MAX_CHUNK_BYTES = 32 KiB`, máximo `2` listeners/sesión y `8` globales, `8` conexiones/listener y `32` globales); las confirmaciones interactivas en el escritorio SDL3 local aún no se han ensayado manualmente con una app real.
- Próximo ID habilitado en M36: **`DEV01`**.
