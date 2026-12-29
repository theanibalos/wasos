# Relevo del gateway WebGPU · 29 de diciembre de 2026

**Solo GW01 cerrado.** El usuario pidió dejar el estado para el siguiente agente. Los cambios están en el árbol de trabajo, incluidos archivos nuevos sin seguimiento. Conservarlos. El usuario quiere probar la candidata antes de decidir si se descarta. Priorizar el núcleo de WebGPU y dejar egui y demás integraciones para después.

**Carga física suspendida por decisión del usuario.** El equipo se congeló durante la tercera pareja AMD y se reinició. La causa es desconocida. No iniciar escritorio, GPU local, benchmarks físicos ni pruebas de ventana. Usar Debian/Xeon con `./dev --remote` y Vulkan por software. El usuario no tiene Intel. Se autorizó avanzar con GP09 abierto, sin dispensar las pruebas de cierre. No certificar 60 FPS ni ausencia de regresiones a partir de lecturas fuera de pantalla.

## Estado verificable

Las casillas aquí describen pasos concretos. Los cierres se rigen por [el checklist activo](../ROADMAP_CHECKLIST.md) y [las fichas GW](ENTREGAS.md#gateway-gpu).

- [x] **GW01**. [Referencia física AMD/NVIDIA y ataque](evidence/GW01.md).
- [x] **GW02**. Un solo formato vigente `0x82` tras GW06. Emisores, ejemplos, corpus y módulos de laboratorio migrados. El lector rechaza formatos anteriores.
- [x] **GW02 (VM)**. Repetida la comparativa controlada de 12 pares sobre `d57eb53` (`8d19357` vs `0x82` + `GW04`) en Debian/Xeon: la regresión de −1,82 % desapareció (sin carga −0,17 % / −0,46 %, con carga CPU +0,37 % / +1,02 % y mejor p95 en 3/4 condiciones; ver [GW02.md](evidence/GW02.md)). Solo queda pendiente la serie física de 5 pares en AMD/NVIDIA cuando se levante la suspensión local.
- [x] **GW03**. Perfil de 20 bytes entregado al iniciar el guest. Pasaron `gw03_session_caps` y `gw03_forged_caps_attack` con dos perfiles, retirada del proveedor y revocación. Ver P/src/gpu.rs, A/src/host/gpu.rs y W/src/abi_child.rs.
- [ ] **GW03**. Contrastar el perfil conservador con las capacidades reales del dispositivo, comprobar el contrato privado de arranque y medir la apertura. No tratar los datos escritos por el guest como autorización.
- [x] **GW04**. Pasaron `gw04_submit_at_limit` con 65 536 bytes y `gw04_oversize_submit_attack` con límite más uno, puntero inválido y cabecera falsa. Préstamo síncrono de memoria no compartida en W/src/abi/gpu.rs. Recepción acotada en W/src/abi_child.rs.
- [ ] **GW04**. Revisar `gw04_session_limit_before_dispatch` y volver a probar Q/src/process.rs tras cambiar la recepción del prefijo. Medir RAM y copias.
- [x] **GW05**. Backend Rust custom de wgpu 30 en `sdk/wgpu-wasos`, workspace opcional. Pasaron `gw05_wgpu_triangle` y `gw05_unsupported_descriptor_attack`. Render básico WGSL con posición y color, un lote, sin JavaScript. No hay conformidad WebGPU completa.
- [ ] **GW05**. Verificar de nuevo tras extraer `triangle/geometry.rs`. El control `gateway-reference` comparte shader y vértices, falta conectarlo al banco de pruebas, comparar píxeles, tamaño, arranque, CPU y viajes IPC. Revisar rechazo de descriptores, recursos destruidos y operaciones entre dispositivos.
- [x] **GW06**. Pasaron `gw06_instanced_scene`, `gw06_instance_overflow_attack` (mismos píxeles con dos dibujos y con dos instancias; un envío de 52 y 43 bytes respectivamente; trabajo acumulado acotado en P/src/gpu.rs) y `gw06_interactive_3d` (15 cubos, clic para invertir giro, 2 peticiones / 915 bytes: `write_buffer` + `submit`).
- [ ] **GW06**. Preparar la demo para el usuario y medir CPU/bytes/frame. El visor `www/scene3d.wasm` usa el transporte nuevo directamente, los cubos sí usan el adaptador.
- [x] **GW07**. Implementados `Gateway::video_planes` y `VideoPlanes` (planos YUV de solo lectura sobre `wasos_sdk::media::video_planes` sin nuevos imports) en `sdk/wgpu-wasos` y propagado `GpuProfile::VIDEO` en el path in-process (`crates/wasos-worker/src/abi/mod.rs`). Verificados `gw07_video_extension_overlay` y `gw07_video_plane_attack` en `crates/wasos-app/tests/player.rs` (guest `sdk/wgpu-wasos/video`).
- [x] **GW08**. Mapeo de pérdida a −12 y callback en el guest implementados. Desacoplado de CMP01 (el caso de caída durante `read_buffer` pasa a CMP01). Verificados `gw08_device_lost_submit_reload` y `gw08_stale_completion_attack` en `crates/wasos-app/tests/gpu/gateway.rs`. Falta medir tiempos en hardware físico.
- [x] **GW08B**. Implementados en `sdk/wgpu-wasos`: bind groups/uniforms (hasta 2×8 entradas con pipelines diferidos cacheados), texturas `Rgba8Unorm`/`R8Unorm`/`Depth32Float` (`create_render_target` para `RENDER_ATTACHMENT`), `write_texture` con buffer sombra, `Sampler`, depth-stencil, layouts de vértices 1–4, `LoadOp::Load` y `push_error_scope`/`pop_error_scope`/`on_uncaptured_error` (solo `DeviceLost` invalida permanentemente). Verificados `gw08b_wgpu_resources_and_error_scope` y `gw08b_wgpu_resource_quota_and_invalid_layout_attack` (guest `sdk/wgpu-wasos/resources`). Soporte de traducción para `egui-wgpu` (stride 20 → layout 4) listo en `sdk/wgpu-wasos`.
- [ ] **GW09**. Bloqueado por upstream (`egui-wgpu 0.38.1`). Aunque compiló con `wgpu/web` y `web-sys/Window`, `egui-wgpu-0.38.1/src/setup.rs:110` llama a `wgpu::web_sys::window()` en `wasm32` e inyecta 7 imports prohibidos (`__wbindgen_externref_xform__*`, `__wbindgen_placeholder__*`, incluido `__wbg___wbindgen_jspi_spawn_poll`) que Wasmtime rechaza correctamente con `ForbiddenImport` (y engorda el `.wasm` a 3,8 MB). Se retiraron `web-compat` y `sdk/wgpu-wasos/ui` para mantener cero `web-sys` en el SDK activo. Reintentar cuando `egui-wgpu` permita compilar en `wasm32` sin `wgpu/web`/`wasm-bindgen`.
- [x] **GW10**. `wasos_sdk::gpu` marcada `#[doc(hidden)]` como transporte interno reservado para `wgpu-wasos` (conservando la presentación CPU `Canvas`/`surface_present` y la compatibilidad interna con `sdk/template-gpu`). Verificados `gw10_current_clients` (`gateway-triangle`, `gateway-scene`, `gateway-resources`, `gateway-video`) y `gw10_retired_protocol_attack`.

P, A, W y Q designan respectivamente los crates wasos-protocol, wasos-app, wasos-worker y wasos-gpu.

## Orden de reanudación

1. Revisar `target/gw-release.log`, `target/gw-core2.log` y `target/gw-core.log`. Este último registró ocho casos aprobados antes de los cambios finales. Los archivos de target son locales y prescindibles para reproducir los casos. No confundir la puerta histórica de GW02 con la candidata.
2. Leer AGENTS.md y el primer ID abierto. Cerrar secuencialmente `GW02` → `GW03` → `GW04` → `GW05` → `GW06` aislando cambios y mediciones por ID antes de pasar a `GW07`, `GW08`, `GW08B`, `GW09` y `GW10`. Ejecutar desde la raíz los comandos siguientes, en serie. Revisar nombres y recuentos en la salida. El filtro `gateway::` compila los módulos en el Debian remoto. Repetir cada filtro individual de la ficha antes del cierre.

```sh
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --remote case wasos-app gateway:: --test gpu --all-features -- --nocapture --test-threads=1
./dev --remote case wasos-app gw02_ --test gpu --all-features -- --nocapture --test-threads=1
./dev --remote case wasos-app remove_gpu --test removal --all-features
./dev --remote gate
```

3. Mantener la candidata separada en `target/gateway-candidate/`. Los cuatro ejecutables previos se copiaron en `previous/`. Comprobar que se restauraron en `target/` después de la compilación. Recuperar del builder los módulos verificados `~/wasos/src/target/gateway-guest/wasm32-unknown-unknown/release/gateway_{triangle,scene}.wasm`. Copiar junto a ellos `www/scene3d.wasm`. No ejecutar la candidata en el equipo local. No publicar ni descartar antes de la prueba del usuario.
4. Comparar rendimiento en VM sin carga y con carga controlada. Mantener pendientes las parejas físicas, la auditoría de superficie de ataque, retirada, arranque CPU y la evidencia por ID según las fichas. No cerrar filas sin la puerta completa. Respetar los cambios ajenos de CMP y LLM.
