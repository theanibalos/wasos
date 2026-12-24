# Evidencia IPC04

## Propiedad comprobada

Activación de usuario (ratón `MouseDown` o teclado `KeyDown`) administrada y consumida en el proceso padre una única vez por frame y sesión, compartida entre navegación (`nav_request`), selector de archivos (`fs_pick_open`) y portapapeles (`clipboard_read` / `clipboard_write`).

- Solo el padre arma la activación para `(session, frame)` cuando la sesión posee el foco real (`FocusTarget::Session(session)`) y los eventos entregados en ese turno contienen `MouseDown` o `KeyDown`.
- Cualquier efecto (`fs_pick_open`, `clipboard_read`, `clipboard_write`, `nav_request` o `OP_BRIDGE_ACTIVATION_PROBE`) consume esa única activación compartida para todo el turno.
- En el worker local (`wasos_v0`), `activation_used_in_frame` impide rearmar `user_activated` si llegan varios eventos de entrada en el mismo frame.
- En el canal de subproceso (`ProcessAbiManager` y `Host`), si el padre no entregó un evento de activación en el turno o la activación ya fue consumida, `report.nav_request` se descarta (`None`).
- La guarda RAII `TurnActivationGuard`, los cambios/limpieza de foco, el diálogo del host, el cierre de sesión, `remove_input`, `remove_abi` y `shutdown` limpian la activación pendiente.

## Archivos modificados

- `crates/wasos-worker/src/abi_ipc.rs` (`OP_BRIDGE_ACTIVATION_PROBE`, `AbiTurnActivation`)
- `crates/wasos-worker/src/abi_child.rs` (descarte de `report.nav_request` en `ProcessAbiManager::step_frame_with_dispatcher` cuando el padre no envió `MouseDown`/`KeyDown`)
- `crates/wasos-worker/src/abi/mod.rs`, `crates/wasos-worker/src/abi/surface.rs`, `crates/wasos-worker/src/abi/fs.rs` (`activation_used_in_frame` compartido entre `nav_request`, `fs_pick_open`, `clipboard_read` y `clipboard_write`)
- `crates/wasos-app/src/host/mod.rs` (`TurnActivation`, campo `Host::turn_activation`, limpieza en `shutdown` y `close`)
- `crates/wasos-app/src/host/input.rs` (`HostClipboardBridge` con foco y consumo de `TurnActivation`, `session_has_activation_focus`, limpieza al cambiar/limpiar foco, diálogo o retirar `input`)
- `crates/wasos-app/src/host/fs.rs` (`HostFsBridge::pick_file` y `start_pick_file` consumen `TurnActivation` antes de leer `pending_choices` o registrar `pending_picks`)
- `crates/wasos-app/src/host/abi.rs` (`TurnActivationGuard`, armado en `step_abi_app` y `step_interactive_session_with_events`, verificación sobre `report.nav_request`, limpieza en `spawn_abi_app`, `destroy_abi_app` y `remove_abi`)
- `crates/wasos-app/src/wiring/abi.rs` (`ProcessBridgeDispatcher` con `OP_BRIDGE_ACTIVATION_PROBE` ligado a `TurnActivation`)
- `crates/wasos-app/tests/abi_process.rs` (`abi_parent_activation_once`, `abi_child_forged_gesture_attack` y `activate_tab(tab_a)` en `abi_process_interactive_and_isolation`)
- `crates/wasos-app/tests/fs_abi.rs` (`host.focus_session(s1.id()).unwrap()` en los tests que abren `s1` con `open_session()`)
- `AI_CONTEXT.md` (regenerado tras `cargo fmt`)
- `docs/ENTREGAS.md`, `ROADMAP_CHECKLIST.md`, `SECURITY.md`

## Entorno

- Destino único: `./dev --remote` (Debian/Xeon `wasos-builder`, `rustc 1.99.1`, `24` vCPU, `62` GiB RAM).
- Mapa estructural: `python3 scripts/gen-ai-context.py --check` en verde.

## Fallo previo observado

Antes de implementar `abi_ipc` y `Host::turn_activation`:

- `./dev --remote case wasos-app abi_parent_activation_once --test abi_process --all-features` → exit `101` (`error[E0432]: unresolved imports wasos_worker::abi_ipc::AbiTurnActivation, wasos_worker::abi_ipc::OP_BRIDGE_ACTIVATION_PROBE`).
- `./dev --remote case wasos-app abi_child_forged_gesture_attack --test abi_process --all-features` → exit `101` (mismo error `E0432`).

## Comandos exactos y resultados

1. `./dev --remote case wasos-app abi_parent_activation_once --test abi_process --all-features`
   - `abi_parent_activation_once ... ok` (`1 passed; 0 failed; 0 ignored; 0.13s`).
   - Verifica en un mismo frame con `KeyDown + MouseDown` que solo el primer efecto prospera: turno 1 (`fs_pick_open` → `["1", "-9", "-9", "-4"]`, `nav_request == None`, `active_grants == 1`, portapapeles `"inicial"`), turno 2 (`clipboard_write` → `["5", "-9", "-4"]`, `nav_request == None`, cola intacta), turno 3 (`nav_request` → `["1", "-9", "-9"]`, `Some(SameOrigin("/destino", Push))`, cola intacta); y con proveedor `20` (`install_abi_process`), `nav_request` prospera con foco + `MouseDown` y devuelve `None` en el turno siguiente.
2. `./dev --remote case wasos-app abi_child_forged_gesture_attack --test abi_process --all-features`
   - `abi_child_forged_gesture_attack ... ok` (`1 passed; 0 failed; 0 ignored; 0.08s`).
3. `./dev --remote case wasos-app abi_process --test abi_process --all-features`
   - `abi_process_interactive_and_isolation ... ok`, `abi_process_crash_quota_and_recovery_attack ... ok` (`2 passed; 0 failed; 0.14s`).
4. `./dev --remote case wasos-app fs_abi --test fs_abi --all-features`
   - `10 passed; 0 failed; 0 ignored; 1.38s`.
5. `./dev --remote case wasos-worker abi_rpc --test abi_ipc`
   - `6 passed; 0 failed; 0 ignored; 0.94s`.
6. `./dev --remote case wasos-app remove_abi --test removal --all-features`
   - `remove_abi ... ok` (`1 passed; 0 failed; 0 ignored; 88.67s`).
7. `cargo fmt && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check`
   - Exit `0`.
8. `./dev --remote gate`
   - Exit `0` (`6m2s`). Regresión completa del workspace y doc-tests en verde (solo los 4 avisos preexistentes de `rustls::crypto::ring::default_provider`, cubiertos por `TLS01`).

## Ataque simulado y observación

- **Inventar gesto**: un subproceso Python hostil (`ProcessAbiManager`) envía `BridgeCall(OP_BRIDGE_ACTIVATION_PROBE)` y devuelve `OP_REP_FRAME_OK` con `nav_request = "/forged"` en un turno sin eventos y en otro con solo `MouseMove`. El padre responde `BRIDGE_STATUS_DENIED` y descarta `nav_request` (`None`).
- **Reutilizar turno**: en un turno con foco + `MouseDown`, el hijo envía dos `OP_BRIDGE_ACTIVATION_PROBE` y añade `nav_request = "/forged"`. Solo el primero recibe `OK`; el segundo recibe `DENIED` y `nav_request` queda en `None`. En el turno siguiente sin gesto, recibe `DENIED` y `None`.
- **Pérdida de foco**: en el hijo Python con `focused = false` (incluso con `MouseDown`), el padre responde `DENIED` y devuelve `nav_request == None`. En `Host` real, al activar otra pestaña (`tab_b`), limpiar foco (`clear_input_focus`) o entrar en diálogo del host (`enter_host_dialog`), `fs_pick_open`, `clipboard_read`/`clipboard_write` y `nav_request` producen cero efectos (`active_grants == 0`, cola intacta, portapapeles `"protegido"`, `nav_request == None`).
- Todos los procesos hijos se recogen limpiamente (`live_children().is_empty()`).

## Limitaciones y próximo ID habilitado

- Los 4 avisos de deprecación de `rustls::crypto::ring::default_provider` en `wasos-https` se mantienen sin silenciar (cubiertos por `TLS01`).
- La paridad completa de puentes en el subproceso hijo (`resources`, `audio`, `fetch`, `ws`, `fs`, `clipboard`, `gpu`, `media`, `storage`) queda pendiente para `BR01–09`.
- **Próximo ID habilitado**: `DEP01`.
