# CMP01 · Readback acotado `read_buffer` y perfil de cómputo WGSL

Cerrado (29 de diciembre de 2026) — verificado en Debian/Xeon sobre el proveedor GPU aislado `22` (`wasos-gpu-child`).

## Propiedad observable

Sobre el subconjunto de cómputo `GP07` (`Storage`, `BindGroup`, `ComputePipeline`, `DispatchWorkgroups` validados por `naga`), añadir lectura acotada `read_buffer` (GPU → `.wasm`) y un perfil de cuotas de cómputo consentido por el host (`GpuLimits::compute_profile()`), sin añadir APIs específicas de LLM ni librerías nativas de inferencia en WasOS.

## Archivos modificados

- Contrato (`0` deps, `0` `unsafe`): `crates/wasos-protocol/src/gpu.rs` (`GPU_MAX_READBACK_BYTES = 4 MiB`, `GPU_COMPUTE_MAX_*`, `GpuLimits::compute_profile()`, `GpuBridge::read_buffer`).
- Proveedor GPU aislado (`22`):
  - `crates/wasos-gpu/src/bridge.rs`: `COPY_SRC` en buffers `Storage`; `GpuService::read_buffer` valida titularidad, tipo y rango **antes** de vaciar pases de cómputo pendientes de la sesión, copia al staging buffer `MAP_READ | COPY_DST` y espera con `wgpu::PollType::Wait` acotado por `watchdog_timeout_ms`.
  - `crates/wasos-gpu/src/process.rs`: `OP_READ_BUFFER = 25`, validación previa a IPC y comprobación `self.failed` (`DeviceUnavailable`) tras caída del hijo.
- Worker ABI / host / SDK:
  - `crates/wasos-worker/src/abi/gpu.rs` y `validate.rs`: hostcall `wasos_v0::gpu_read_buffer(handle, offset, dst_ptr, len) -> i32` (alineado a 4 B, `<= 4 MiB`, OOB `-2`, cuota `-4`, otro dueño `-5`, caída `-12`).
  - `crates/wasos-worker/src/abi_ipc.rs` y `abi_child.rs`: `OP_BRIDGE_GPU_READ_BUFFER = 0x080D`.
  - `crates/wasos-app/src/wiring/abi.rs` y `src/host/gpu.rs`: `Host::enable_session_compute_gpu_profile`.
  - `sdk/wasos-sdk/src/{raw,lib}.rs`: helper interno `wasos_sdk::gpu::read_buffer`.
- Pruebas: `crates/wasos-protocol/tests/gpu.rs` (`cmp01_compute_profile_limits`) y `crates/wasos-app/tests/gpu/cmp01_tests.rs` (`cmp01_wgsl_compute_pipeline_and_readback`, `cmp01_compute_oob_workgroup_timeout_and_crash_attack`).

## Verificación remota (Debian/Xeon)

- `cmp01_compute_profile_limits`: **1/1 OK** (`0,00 s`).
- `cmp01_wgsl_compute_pipeline_and_readback` y `cmp01_compute_oob_workgroup_timeout_and_crash_attack`: **2/2 OK** (`0,40 s`).
  - Caso válido: `.wasm` sobre proveedor `22` ejecuta `@compute` (`out[i] = in[i] * 3 + 7`), lee `[10, 13, 16, 19]` vía `gpu_read_buffer` y libera `0` bytes de VRAM al cerrar.
  - Ataques: desalineación, OOB, `> 4 MiB`, buffer `Vertex`, handle de otra sesión (`PermissionDenied`), exceso de `workgroups` (`QuotaExceeded`), caída de `wasos-gpu-child` (`DeviceUnavailable`) con recuperación limpia y `0` VRAM residual, **cero fuga de VRAM entre sesiones** tras `close_session` (`0xDEAD_BEEF` → solo ceros) y **frontera `.wasm` hostil** (`dst_ptr` negativo, OOB 64 KiB, overflow `i32::MAX`, `len > 4 MiB`, handle tras `gpu_destroy`).
- `python3 scripts/gen-ai-context.py --check`, `gpu_feature --no-default-features`, `remove_gpu` y `./dev --remote gate`: aprobados.

## Limitaciones y relevo

- `CMP01` no añade todavía subida directa desde archivo (`FileHandle → GPU`), que corresponde a **`CMP02`**.
- `read_buffer` copia síncronamente hasta `4 MiB` alineados a 4 bytes; la cuota de sesión ampliada (`2 GiB` VRAM / `256 MiB` buffer / `4 GiB` global) solo puede activarla el host con consentimiento explícito.
