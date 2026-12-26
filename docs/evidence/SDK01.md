# Evidencia · SDK01

## Propiedad comprobada

Adaptador reutilizable `egui-wasos` implementado exclusivamente del lado del guest (`#![no_std]`, cero dependencias externas, sin `eframe`, sin `wasm-bindgen`, sin WASI y sin cambios en el binario del host ni en `wasos-protocol`/`wasos-kernel`/`wasos-gpu`/`wasos-worker`) sobre `wasos_v0`, traduciendo:

- `input_poll` y `time_now_ms` (`RawInput`)
- `gpu_*` con `alpha_blend`, `SetScissorRect` y `LineList` (`GPU04`)
- Selector de archivos no bloqueante `fs_pick_open`/`fs_pick_poll`/`fs_pick_cancel`/`fs_read`/`fs_close` (`FilePicker`, nunca invocado en `wasos_init`)
- Contexto de UI inmediata `EguiWasos` (`panel`, `button`, `checkbox`, `slider`, `encode_overlay`)

La retirada del adaptador consiste únicamente en borrar `examples/egui_demo/` y `www/egui_demo.wasm`, sin tocar el host.

## Archivos tocados

- `examples/egui_demo/egui_wasos.rs`: adaptador guest reutilizable sobre `wasos_v0`.
- `examples/egui_demo/main.rs`: demo de panel interactivo translúcido recortado con `SetScissorRect` sobre un viewport 3D con aristas wireframe (`LineList`) en la misma pestaña.
- `www/egui_demo.wasm`: artefacto compilado en remoto.
- `crates/wasos-app/tests/gpu.rs`: módulo `sdk01_tests` con `egui_wasos_panel_and_3d_viewport` y `egui_wasos_isolation_attack`.
- `docs/DESARROLLO.md`: lista actualizada de demos en `examples/` y subsección sobre `egui-wasos` y su retirada.
- `docs/GUIA_APPS.md`: enlace corregido a `crates/wasos-worker/src/abi/validate.rs`, nota de `ABI04` (hasta `256 MiB` bajo perfil host), flags `GPU04` + `SetScissorRect`, `media_set_volume` y `media_video_planes`.
- `SECURITY.md`: registro actualizado con `ABI04`, `GPU04`, `media_video_planes`, `SDK01` y unificación de filas `Almacenamiento`/`Storage`.
- `ROADMAP_CHECKLIST.md`: cabecera actualizada a fase activa M30 y cierre de `SDK01`.

### Correcciones incidentales en pruebas preexistentes

- `crates/wasos-protocol/tests/media.rs`: añadido `MediaCodec::Mp3` al `match` no exhaustivo en el doble de prueba (introducido al añadir MP3 en `wasos-protocol/src/media.rs`).
- `crates/wasos-app/tests/bootstrap.rs`: actualizadas rutas obsoletas `desktop.rs` → `desktop/mod.rs` y `desktop/loader.rs` tras la refactorización modular.
- `crates/wasos-app/tests/removal.rs`: actualizado `remove_display` para borrar el directorio `src/desktop` en lugar del antiguo archivo `src/desktop.rs`.

## Entorno

- Destino de compilación y pruebas: **`./dev --remote`** (Debian/Xeon, Rust 1.99.1).
- Verificación de mapa arquitectónico: `python3 scripts/gen-ai-context.py --check`.

## Comandos exactos y resultados

```sh
./dev --remote wasm                                                        # exit 0 (generó www/egui_demo.wasm)
python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check  # exit 0
./dev --remote check                                                       # exit 0
./dev --remote case wasos-app egui_wasos_panel_and_3d_viewport --test gpu --all-features  # PASS (1.08s)
./dev --remote case wasos-app egui_wasos_isolation_attack --test gpu --all-features       # PASS (0.42s)
./dev --remote case wasos-app remove_gpu --test removal --all-features                    # PASS (70.65s)
./dev --remote case wasos-app remove_abi --test removal --all-features                    # PASS (88.70s)
./dev --remote gate                                                        # exit 101 en la primera corrida completa únicamente por las 3 rutas obsoletas de desktop.rs en bootstrap.rs (2) y removal.rs (remove_display); resto de la suite en verde (incl. browser 13/13, worker 25/25, removal 18/19, todos los doc-tests)
./dev --remote check                                                       # exit 0 tras corregir bootstrap.rs y removal.rs
./dev --remote case wasos-app desktop_and_serve_extracted_without_cfg --test bootstrap    # PASS (0.00s)
./dev --remote case wasos-app wiring_modules_per_provider --test bootstrap                # PASS (0.00s)
./dev --remote case wasos-app remove_display --test removal --all-features                # PASS (89.44s)
```

*Warnings preexistentes no modificados:* 4 avisos de obsolescencia de `rustls::crypto::ring::default_provider` en `crates/wasos-https` (rastreados en `TLS01`).

## Ataques simulados y observación

1. **Imports fuera de `wasos_v0` (`egui_wasos_isolation_attack`)**:
   - Se inspeccionó la sección de imports (ID `2`) de `www/egui_demo.wasm`: todos los módulos importados son exclusivamente `"wasos_v0"` (cero `wasi_*`, cero `env`, cero `wbg`/`wasm-bindgen`).
   - Se intentó instanciar módulos que importan `wasi_snapshot_preview1::fd_read`, `wbg::__wbindgen_throw` y `env::abort`: los tres fueron rechazados antes de `wasos_init` con `AbiError::ForbiddenImport`.
2. **Autoridad ambiental de archivos (`egui_wasos_isolation_attack`)**:
   - Un guest que llama `fs_pick_open(0)` sin gesto de usuario recibió `-9` (denegado) sin afectar la pestaña activa de `egui_demo`, y al cerrar ambas sesiones `total_vram_bytes == 0`.
3. **Interacción panel + viewport 3D (`egui_wasos_panel_and_3d_viewport`)**:
   - Frame 1 presentó geometría 3D sólida + aristas verdes (`LineList`) en la zona derecha y panel translúcido en la izquierda.
   - Un clic en el botón de wireframe (`x=64, y=36`) alternó `show_wireframe` y eliminó las aristas verdes del frame siguiente (`img1 != img2`), liberando toda la VRAM al cerrar la pestaña (`total_vram_bytes == 0`).

## Limitaciones y relevo

- `egui-wasos` actual es una base mínima `#![no_std]` sobre `wasos_v0` sin dependencias ni texto vectorizado (no enlaza todavía el crate completo `egui` de upstream); demuestra el contrato completo de entrada, reloj, *alpha blending*, `SetScissorRect`, `LineList` y selector de archivos sin acoplar el host.
- **Próximo ID habilitado (sin bloqueo físico)**: **`MED08`** (reproducción de vídeo 4K con `memfd`/shm, HEVC/AV1 y decodificación por hardware con *fallback* por CPU, antes de M31). `UX01` (M30) y `OS05` (M29) permanecen bloqueados físicamente.
