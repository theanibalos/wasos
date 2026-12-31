# CMP04 · Techo dinámico de VRAM en perfil GPU Compute

## Propiedad verificada

Al iniciar el dispositivo Vulkan dentro de `--gpu-child` (Linux), WasOS consulta los heaps `VK_MEMORY_HEAP_DEVICE_LOCAL_BIT` (acotados con `VK_EXT_memory_budget` cuando la extensión está disponible) y calcula un techo dinámico del **85 %** de la VRAM física para el perfil GPU Compute consentido (`Ctrl+Shift+G`), reservando el ~15 % restante para escritorio/compositor y ampliando `max_buffers_per_session` (`1024` / `2048`) para modelos `>16 GiB`. Si el adaptador es `CPU`/`llvmpipe`, no expone presupuesto o está fuera de Linux, devuelve `0` y aplica el fallback seguro `GpuLimits::compute_profile()` (`16 GiB`). La VRAM física **no** se agrega a `GpuDeviceCaps` ni se expone al guest.

## Archivos modificados

- `crates/wasos-protocol/src/gpu/limits.rs`: constantes `GPU_COMPUTE_VRAM_BUDGET_PERCENT`, `GPU_COMPUTE_MIN_SESSION_VRAM_BYTES`, `GPU_COMPUTE_ABSOLUTE_MAX_SESSION_VRAM_BYTES`, `GPU_COMPUTE_ABSOLUTE_MAX_TOTAL_VRAM_BYTES` y `GpuLimits::compute_profile_for_vram(physical_vram_bytes)`.
- `crates/wasos-protocol/tests/gpu.rs`: casos `cmp04_dynamic_compute_profile_scales_to_vram` y `cmp04_dynamic_compute_profile_bounds_and_fallback_attack`.
- `crates/wasos-gpu/src/lib.rs`: `physical_vram_bytes` en `GpuDeviceState`, `query_vulkan_device_local_vram_bytes` (reutilizando `ash` ya presente en `Cargo.toml`) y `GpuService::physical_vram_bytes`.
- `crates/wasos-gpu/src/process/child.rs` y `crates/wasos-gpu/src/process.rs`: extensión retrocompatible de `OP_QUERY_CAPS` (+8 bytes LE al final solo entre host y `--gpu-child`, limpiada en `reset_tracking()`).
- `crates/wasos-app/src/host/gpu.rs` y `crates/wasos-app/src/wiring/gpu.rs`: `physical_vram_bytes()`, `gpu_physical_vram_bytes()`, `compute_gpu_session_vram_bytes()` y `enable_session_compute_gpu_profile` usando el techo dinámico.
- `crates/wasos-display/src/overlay.rs`, `crates/wasos-display/src/lib.rs`, `crates/wasos-display/src/sdl.rs`, `crates/wasos-display/tests/ux_suite.rs`, `crates/wasos-app/src/desktop/modals.rs`, `crates/wasos-app/src/desktop/mod.rs`: `compute_gpu_vram_bytes` en `SecurityPopoverSpec` y `format_compute_vram_bytes` para mostrar el límite real en `Ctrl+I` y en la alerta de `Ctrl+Shift+G`.
- `crates/wasos-app/tests/gpu/cmp01_tests.rs`: alineación de la aserción preexistente del handle destruido (`-5` = `PermissionDenied`, código real devuelto por `gpu_dispatch.rs` en el path aislado).
- `AI_CONTEXT.md`: regenerado con `python3 scripts/gen-ai-context.py`.

## Entorno

- Local Linux (`x86_64`), Wayland, Vulkan (`radv` AMD Radeon / NVIDIA GTX 1650).
- Sin nuevas dependencias ni cambios en `Cargo.lock`.

## Comandos y resultados

- `cargo test -p wasos-protocol --test gpu cmp04` → `2 passed; 0 failed` (`cmp04_dynamic_compute_profile_scales_to_vram`, `cmp04_dynamic_compute_profile_bounds_and_fallback_attack`).
- `cargo test -p wasos-gpu --lib -- texture_tests readback::tests sandbox::tests` → `6 passed; 0 failed`.
- `cargo test -p wasos-display --test ux_suite` → `17 passed; 0 failed`.
- `cargo test -p wasos-app --all-features --test gpu cmp01 -- --test-threads=1` → `4 passed; 0 failed` (`cmp01_compute_oob_workgroup_timeout_and_crash_attack`, `cmp01_wgsl_compute_pipeline_and_readback`, `gq01_ordered_submissions`, `gq01_queue_full_attack`).
- `cargo test -p wasos-app --all-features --test gpu -- --test-threads=1 cmp02 cmp03 gq02` → `7 passed; 0 failed`.
- `python3 scripts/gen-ai-context.py --check` → `OK`.
- `./dev --local check` → `OK` (`cargo fmt`, workspace, perfiles, arquitectura, enlaces, deps-audit y fuzz harness).

## Ataque y observación

- **Overflow / valores extremos (`u64::MAX`) y VRAM diminuta (`1 MiB`)**: cálculo en `u128` sin *panic*, acotado a `[512 MiB, 64 GiB]` en 64 bits (`max_total_vram_bytes >= max_session_vram_bytes` siempre).
- **Adaptador sin presupuesto (`0` / `llvmpipe`)**: fallback seguro a `GpuLimits::compute_profile()` (`16 GiB`).
- **Handle destruido tras `gpu_destroy`**: `gpu_dispatch.rs` rechaza con `PermissionDenied` (`-5`) antes de enviar IPC a `--gpu-child` (*fail-closed*).
- **Aislamiento del guest**: `GpuDeviceCaps` conserva 32 bytes sin incluir VRAM física.

## Regresión y limitaciones

- No se ejecutó todavía `./dev --remote gate` ni una prueba con una GPU física de `>16 GiB` (la lógica `>16 GiB` / `32 GiB` se verifica en `cmp04_dynamic_compute_profile_scales_to_vram`).
- `create_buffer` sigue pendiente de revisión respecto a `wgpu::ErrorFilter::OutOfMemory` equivalente al de `create_texture`.

## Relevo

- `M49 · Cómputo GPU genérico` queda cerrado (`CMP01`–`CMP04`).
- Siguiente trabajo de alto impacto: experimento de fricción con IA (`wasos-sdk` vs Vite/Web) o validaciones `STAB01`–`STAB02` / `REL07`–`REL10`.
