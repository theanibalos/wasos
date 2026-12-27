# GPUSEL01 · Selección explícita de tarjeta gráfica (`--list-gpus` / `--gpu-adapter`)

## Propiedad observable

El operador puede consultar los adaptadores Vulkan disponibles (`wasos-desktop --list-gpus`) y fijar de forma explícita y *fail-closed* qué tarjeta gráfica usa `--gpu-child` mediante `--gpu-adapter <spec>` o `WASOS_GPU_ADAPTER=<spec>` (`auto`, `index:<N>` / `<N>`, `id:<VVVV>:<DDDD>` / `<VVVV>:<DDDD>` de 4–8 dígitos hexadecimales para soportar también vendors Vulkan como Mesa `10005:0000`, o `name:<SUBSTR>`).

- **Autoridad:** exclusivamente el operador/host. Ninguna ABI ni permiso del guest expone nombres, IDs PCI ni selección de adaptador.
- **Fail-closed:** selectores malformados (`bad;rm`, `index:99`, `0000:0000`, `name:`, >64 bytes, caracteres de control, UTF-8 inválido, duplicados) se rechazan antes de abrir SDL o lanzar `--gpu-child` (código `2` / `GpuError::InvalidArgument`). Un selector explícito válido que no coincide con ninguna GPU compatible devuelve `GpuError::DeviceUnavailable` sin *fallback* silencioso a otra tarjeta ni a software.
- **Compatible con `--third-party`:** los proveedores registrados siguen siendo exactamente `[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 19, 20, 21, 22]`.
- **Reenvío seguro al hijo:** `GpuChildProcess::spawn` valida y reenvía únicamente la forma canónica de `WASOS_GPU_ADAPTER` tras `env_clear()`, sin usar `std::env::set_var`.

## Archivos tocados

- `crates/wasos-gpu/src/lib.rs`: `GpuAdapterSelector`, `GpuAdapterSummary`, `parse_adapter_selector`, `validate_gpu_adapter`, `list_gpu_adapters`, `request_adapter_and_device_with_selector`, pruebas `gpu_adapter_selector_valid` y `gpu_adapter_selector_invalid_attack`.
- `crates/wasos-gpu/src/process.rs`: campo `adapter_selector` en `ProcessGpuService`, `with_adapter_selector`, validación/reenvío en `GpuChildProcess::spawn`.
- `crates/wasos-app/src/wiring/gpu.rs`, `crates/wasos-app/src/wiring/media.rs`, `crates/wasos-app/src/wiring/mod.rs`, `crates/wasos-app/src/lib.rs`, `crates/wasos-app/src/desktop/mod.rs`, `crates/wasos-app/src/main.rs`: soporte `--list-gpus` y `--gpu-adapter <spec>` con validación previa a SDL, soporte sin feature `gpu`, `wiring/mod.rs` en `380` líneas (`<= 380`) y `wiring/{abi,media}.rs` sin `#[cfg(feature)]`.
- `crates/wasos-app/tests/release.rs`: `gpu_adapter_list_and_select` y `gpu_adapter_invalid_rejected`.
- `crates/wasos-app/tests/removal.rs`: actualizado el patrón de `remove_display` para `run_desktop_window(..., gpu_adapter, profile)`.
- `.github/workflows/release.yml`: `prerelease: true` automático cuando el tag contiene `-alpha`, `-beta` o `-rc`.

## Verificación

### Hallazgo previo corregido
En la primera ejecución en Debian (`llvmpipe`), `id=10005:0000` (vendor Vulkan `u32` de 5 dígitos hex) falló con `InvalidArgument` porque el parser aceptaba solo 4 dígitos hex. Se amplió `parse_hex_u32` a `4..=8` dígitos hex ASCII y se añadió el caso en `gpu_adapter_selector_valid` y `123456789:0000` en `gpu_adapter_selector_invalid_attack`.

### Casos en Debian 13 `x86_64` (`./dev --remote`)
- `case wasos-gpu gpu_adapter_selector --lib`: `2 passed; 0 failed` (`0.03s`).
- `case wasos-app gpu_adapter_ --test release --all-features`: `2 passed; 0 failed` (`0.07s`).
- `case wasos-app remove_gpu --test removal --all-features`: `1 passed; 0 failed` (`85.23s`).
- `case wasos-app wiring_modules_per_provider --test bootstrap --all-features`: `1 passed; 0 failed` (`0.00s`, `wiring/mod.rs` = `380` líneas).
- `case wasos-app remove_display --test removal --all-features`: `1 passed; 0 failed` (`103.05s`).
- `case wasos-app remove_media --test removal --all-features`: `1 passed; 0 failed` (`104.13s`).
- `case wasos-app remove_abi --test removal --all-features`: `1 passed; 0 failed` (`103.80s`).
- Regresión previa en `./dev --remote gate` (`8m27s`): todos los demás targets aprobados (`browser` 13/13, `abi_process` 55/55, `nav` 3/3 + `release` 12/12, Python 23/23, `wasos-sdk` 6/6, resto del workspace); los dos únicos fallos (`wiring_modules_per_provider` por límite de líneas en `wiring/mod.rs` y `remove_display` por patrón de firma en `removal.rs`) quedaron corregidos y re-verificados arriba.

### Prueba física local en dos GPUs reales (Arch/CachyOS, Hyprland 60 Hz, `--release`)
`./target/wasos-desktop --list-gpus`:
- `index=0 id=1002:1636 IntegratedGpu "AMD Radeon Graphics (RADV RENOIR)" driver="radv"`
- `index=1 id=10de:1f99 DiscreteGpu "NVIDIA GeForce GTX 1650" driver="NVIDIA"`
- `index=2 id=10005:0000 Cpu "llvmpipe (LLVM 23.1.5, 256 bits)" driver="llvmpipe"`

Con `WASOS_FRAME_STATS=1 ./target/wasos-desktop --desktop --third-party www/egui_demo.wasm`:
- `WASOS_GPU_ADAPTER=1002:1636` (AMD): `fps=59.92–60.00`, `p95=16.929–16.938 ms`, `render_avg=3.51–3.93 ms`, **`dmabuf=true`**, `active_grants=0`.
- `WASOS_GPU_ADAPTER=10de:1f99` (NVIDIA): `fps=59.37–59.99`, `p95=16.904–16.926 ms`, `render_avg=5.22–5.62 ms`, **`dmabuf=false`**, `active_grants=0`.
- `WASOS_GPU_ADAPTER=ffff:fffe` (ausente): 0 `wasos-frame` emitidos (sin *fallback* silencioso a otra GPU), `active_grants=0`.
- `--gpu-adapter bad;rm`: rechazado antes de SDL (`adaptador GPU inválido: InvalidArgument`, `rc=2`).

## Relevo
Listo para ejecutar `./dev --remote gate`, cerrar `GPUSEL01` y preparar commit limpio de beta para confirmación humana del tag/push.
