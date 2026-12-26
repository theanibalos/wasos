# Evidencia DEV01 · App `.wasm` de referencia de servicio local efímero (`127.0.0.1:7788`)

## Propiedad comprobada

Se añade la aplicación de referencia `#![no_std]` **`examples/devserver/main.rs`** (compilada a `www/devserver.wasm`, ~15 KiB, sin dependencias externas ni WASI) que levanta un **almacén KV HTTP/1.1 efímero en `127.0.0.1:7788`** usando únicamente los imports mínimos de `wasos_v0` (`surface_present`, `input_poll`, `log`, `local_listen`, `local_accept`, `local_recv`, `local_send`, `local_close_conn`, `local_close_listener`), respaldado por `SRV01` y `AIR01`:

- **Cero imports de disco ni red externa:** no importa `fs_*`, `storage_*`, `fetch_*`, `ws_*` ni `nav_request`.
- **Autorización explícita:** al arrancar no enlaza el puerto; solicita `127.0.0.1:7788` y muestra badge ámbar (`ESPERANDO PERMISO`) hasta que el usuario confirma en la barra confiable (`allow_local_port`).
- **Interfaz gráfica en vivo en la misma pestaña:** badge de estado (ámbar esperando permiso, verde escuchando `7788`, rojo bloqueado / `AIR01`), contadores `REQS`, `CLAVES`, `PUT/GET/DEL`, panel del almacén KV en RAM y panel circular de las últimas 8 peticiones HTTP.
- **Cero persistencia al cerrar y liberación inmediata del puerto:** cerrar la pestaña cierra el socket al instante (`TcpListener::bind("127.0.0.1:7788")` vuelve a funcionar de inmediato) y reabrir la app en otra pestaña devuelve `404 Not Found` para las claves previas, sin crear archivos en el directorio de almacenamiento.
- **Integración con el catálogo:** tarjeta `"Dev Server KV"` añadida a `examples/index/main.rs` (`CARDS` de 16 a 17 entradas) para compatibilidad con `infra/test_lab.py`.

## Archivos tocados

- `examples/devserver/main.rs` *(nuevo)* — app KV HTTP/1.1 efímera `#![no_std]` con UI 2D en vivo.
- `examples/index/main.rs` — tarjeta #17 `Dev Server KV` (`/devserver.wasm`).
- `examples/README.md` — entrada de `devserver/` en el catálogo.
- `www/devserver.wasm`, `www/index.wasm` — artefactos recompilados vía `./dev --remote wasm`.
- `crates/wasos-app/tests/net.rs` — pruebas `ephemeral_dev_server_ui` y `ephemeral_dev_server_isolation_attack` (con helpers `dev01_temp_dir`, `dev01_http_exchange`, `dev01_wait_for_port`).
- `SECURITY.md` — actualización de la fila `Red` en `Registro por componente`.
- `ROADMAP_CHECKLIST.md` — cierre de `DEV01` y de la fase M36.

## Entorno

- Destino de compilación y pruebas: **`./dev --remote`** (Debian 13 `x86_64`, Xeon, `sccache` 89.05 % hit rate).
- Proveedor ABI en las pruebas: proceso hijo aislado **`20`** (`install_abi_process`, con verificación explícita de `CLONE_NEWNET` distinto al host en Linux).
- Perfil de cuotas: por defecto (`8 MiB` RAM lineal, `2 MiB` fuel de init, `20 MiB` fuel por frame). No fue necesario ampliar cuotas `ABI04`.

## Comandos exactos y resultados

1. **Compilación de ejemplos Wasm:**
   - `./dev --remote wasm` → `exit 0` (`www/devserver.wasm` ~15 KiB, `www/index.wasm` ~6.5 KiB).
2. **Primer fallo observado (antes de mover el render inicial fuera de `wasos_init`):**
   - `./dev --remote case wasos-app ephemeral_dev_server_ui --test net --all-features` → `FAILED` (`Abi(OutOfFuel)` al dibujar la UI completa dentro de `wasos_init`, que tiene presupuesto de `2_000_000` de fuel).
   - Corrección mínima: `wasos_init` solo fija dimensiones y `st.dirty = true`; el primer `wasos_frame` (`20_000_000` fuel) dibuja la UI. Además se optimizó `draw_text` para escribir píxeles directos cuando `scale == 1`.
3. **Casos específicos de `DEV01`:**
   - `./dev --remote case wasos-app ephemeral_dev_server_ui --test net --all-features` → **`ok`** (`1.32s`, 1 passed, 8 filtered out).
   - `./dev --remote case wasos-app ephemeral_dev_server_isolation_attack --test net --all-features` → **`ok`** (`0.73s`, 1 passed, 8 filtered out).
4. **Puerta acumulativa completa:**
   - `python3 scripts/gen-ai-context.py --check` → `exit 0`.
   - `./dev --remote gate` → **`exit 0`** (`6m46s`; `cargo fmt`, `cargo check --workspace --locked`, `wasos-sdk` host y `wasm32`, `check-build-profiles`, `test-dev`, `test-deps-audit`, `test-fuzz`, `check-release-gate`, `gen-ai-context --check`, 13 tests `browser`, 4 tests `release`, suite completa cacheada del workspace + doc-tests + 2 tests `wasos-sdk`).

## Ataques simulados y observación de contención

En `ephemeral_dev_server_isolation_attack`:
1. **Auditoría estática de `www/devserver.wasm`:** confirmado que no contiene referencias a `fs_pick_open`, `fs_read`, `fs_write`, `storage_get`, `storage_set`, `fetch_start`, `ws_connect` ni `nav_request`.
2. **Peticiones HTTP hostiles por `127.0.0.1:7788`:** `PUT /kv/..%2Fetc%2Fpasswd`, `PUT /kv/../secret`, `GET /etc/passwd` y `TRACE /` devolvieron `400`/`404`/`405` sin afectar el subproceso ni crear archivos en disco.
3. **Activación de Modo Estanco (`AIR01`):** `set_session_airgap(sid, true)` cerró al instante el socket `127.0.0.1:7788` (`active_listeners == 0`, `TcpStream::connect` falló) y `allow_local_port` devolvió `LocalServerError::AirgapBlocked`.
4. **Módulo hostil bajo el mismo origen `local:devserver.wasm`:** intentó `storage_set`, `fs_pick_open(1)` sin gesto, `fs_write(1, ...)` con handle inventado, `fetch_start` a `https://1.1.1.1/` y `local_listen("0.0.0.0", 7788)`. Todos los intentos privilegiados fueron denegados (`fs_pick_open < 0`, `fs_write < 0`, `fetch_start < 0`, `local_listen == -5`), `active_listeners == 0` y el directorio de almacenamiento permaneció vacío (`0` archivos).

## Limitaciones y relevo

- El almacén KV en RAM admite hasta `32` claves (`32 B` clave / `128 B` valor) y una conexión HTTP secuencial a la vez; suficiente como servicio de referencia ligero y determinista.
- El puerto por defecto es fijo (`7788`).
- **Prueba visual interactiva pendiente (opcional):** abrir `./target/wasos-desktop --desktop http://localhost:8080/devserver.wasm` en escritorio local SDL3 y probar con `curl http://127.0.0.1:7788/health` tras aceptar el aviso en la barra confiable.
- **Estado de fase:** con `DEV01` queda completada **M36 (Modo estanco y servicios locales efímeros)**. Próximo paso: decisión del usuario (revisión/commit de los cierres `UX01`–`DEV01`, prueba física SDL3 local, o activación de la siguiente fase).
