# GW08B · Recursos y errores en `wgpu-wasos`

Cerrado (29 de diciembre de 2026) — verificado en Debian/Xeon y hardware físico AMD Radeon / NVIDIA GTX 1650.

## Propiedad y archivos

Ampliar `sdk/wgpu-wasos` sobre el protocolo binario vigente `0x82` (sin nuevos imports ni cambios de host) para cubrir los recursos gráficos habituales de WebGPU y sustituir el fallo permanente al primer error por ámbitos de error recuperables.

- Adaptador: `sdk/wgpu-wasos/src/lib.rs`, `sdk/wgpu-wasos/src/dispatch.rs`.
  - **Errores recuperables:** `push_error_scope` / `pop_error_scope` / `on_uncaptured_error`; `device_lost` sigue siendo fatal y `last_error` se puede limpiar con `Gateway::clear_error()`.
  - **Texturas y subida:** `Rgba8Unorm`, `R8Unorm` y `Depth32Float` (`create_render_target` para `RENDER_ATTACHMENT`), `destroy` y `write_texture` con buffer sombra para sub-regiones.
  - **Bindings y layouts:** `Sampler`, `BindGroupLayout`, `PipelineLayout` y `BindGroup` (hasta 2 grupos × 8 entradas) con pipelines diferidos cacheados; layouts de vértices 1–4 (`Pos3Color3`, `Pos3Normal3Color3`, `Pos3Uv2`, `Pos3Normal3Uv2`), `depth_stencil` (`Depth32Float`) y `LoadOp::Load`.
  - **Cero `web-sys`:** el `Cargo.toml` activo no habilita `wgpu/web` ni arrastra `wasm-bindgen`.
- Guest: `sdk/wgpu-wasos/resources/` (`gateway-resources`, `105 957` bytes).
- Tests: `crates/wasos-app/tests/gpu/gateway.rs` (`gw08b_wgpu_resources_and_error_scope`, `gw08b_wgpu_resource_quota_and_invalid_layout_attack`).

## Verificación remota (Debian/Xeon)

- `gw08b_wgpu_resources_and_error_scope`: captura un error `Validation` en `push_error_scope`, comprueba que el dispositivo sigue sano (`Ok(())`), crea uniform buffer, textura `Rgba8Unorm` con subida completa y sub-región `1×1`, `Sampler`, dos `BindGroup`, `Depth32Float` y pipeline `Pos3Uv2`, verifica píxeles verdes y libera `0` bytes de VRAM al cerrar.
- `gw08b_wgpu_resource_quota_and_invalid_layout_attack`: verifica rechazo limpio sin envíos ni fugas de VRAM.
- `remove_gpu` y `./dev --remote gate`: aprobados.

## Limitaciones y relevo

- `write_texture` mantiene un buffer sombra en RAM del guest porque `gpu_write_texture` sube la textura completa; añadir sub-rectángulos al transporte reduciría RAM/IPC en atlas grandes.
- El techo de 256 instancias en `0x82` se conserva por ahora.
- **Nota sobre `GW09`:** `egui-wgpu 0.38.1` llama a `wgpu::web_sys::window()` en `wasm32` (`setup.rs:110`) e inyecta 7 imports `__wbindgen_*` que Wasmtime rechaza con `ForbiddenImport`. Se retiraron `web-compat` y `sdk/wgpu-wasos/ui` para mantener cero `web-sys` en el SDK activo.

## Verificación física local (29 de diciembre de 2026)

- **AMD Radeon** (`radeon_icd.json`, `target/gw-local-amd-short.log`): `gw02_` **3/3**, `gw01_` **2/2**, `gateway::` **16/16**, `gpu_window_desktop_apps` **1/1**.
- **NVIDIA GTX 1650** (`nvidia_icd.json`, `target/gw-local-nvidia-short.log`): `gw02_` **3/3**, `gw01_` **2/2**, `gateway::` **16/16**, `gpu_window_desktop_apps` **1/1**.
- Serie física sostenida de **5 pares × 60 s** sin cuelgues ni regresiones en [GW02](GW02.md).
