# Evidencia ABI04 — Perfiles de cuotas configurables por el host para apps pesadas

## Propiedad comprobada

WasOS admite perfiles de cuotas configurables exclusivamente por el host para aplicaciones Wasm pesadas (CAD 3D tipo SolidCraft, emuladores 3D), elevando los techos del protocolo (`ABI_MAX_MEMORY_BYTES` hasta `256 MiB`, `ABI_MAX_MODULE_BYTES` hasta `16 MiB`, fuel hasta `1_000_000_000` por init/frame y `GpuLimits::heavy_app_profile()`), conservando los valores conservadores por defecto (`8 MiB` RAM lineal, `1 MiB` `.wasm`, `2M/20M` fuel, `32 MiB` VRAM) y garantizando que el guest no tiene autoridad para ampliar sus propios límites.

## Archivos tocados

- `crates/wasos-protocol/src/abi.rs`: constantes públicas `ABI_MIN_MEMORY_BYTES`, `ABI_MAX_MEMORY_BYTES` (`256 MiB`), `ABI_DEFAULT_MODULE_BYTES` (`1 MiB`), `ABI_MAX_MODULE_BYTES` (`16 MiB`), `ABI_MAX_FUEL_PER_INIT`, `ABI_MAX_FUEL_PER_FRAME`; campo `AbiLimits::max_module_bytes`, métodos `with_max_module_bytes`, `validate` y `heavy_app_profile()`.
- `crates/wasos-protocol/src/gpu.rs`: `GpuLimits::heavy_app_profile()`.
- `crates/wasos-protocol/tests/abi.rs`: actualización al nuevo techo `ABI_MAX_MEMORY_BYTES` y validación de `with_max_module_bytes` y `heavy_app_profile()`.
- `crates/wasos-worker/src/abi/validate.rs`: `ValidatedAbiModule::parse_with_max_bytes` manteniendo `parse` con el tope por defecto `ABI_DEFAULT_MODULE_BYTES`.
- `crates/wasos-worker/src/abi/manager.rs`: `AbiManager::with_limits` valida mediante `limits.validate()?` y `spawn_with_storage_bridge` usa `self.limits.max_module_bytes`.
- `crates/wasos-worker/src/abi_child.rs`: `ProcessAbiManager::with_limits` valida con `limits.validate()?`, expone `limits()`, y acota el módulo al mínimo entre `self.limits.max_module_bytes` y `MAX_BYTES` del sobre IPC.
- `crates/wasos-app/src/host/abi.rs` y `crates/wasos-app/src/wiring/abi.rs`: `AbiBackend::limits()` y `Host::abi_limits()`.
- `crates/wasos-app/src/desktop/loader.rs`: `load_local_into_tab` aplica el tope dinámico `host.abi_limits()` (con respaldo `MAX_DESKTOP_WASM_BYTES`).
- `crates/wasos-app/tests/abi.rs`: casos `abi04_tests::abi_heavy_profile_limits` y `abi04_tests::abi_heavy_profile_escape_attack`.
- `ROADMAP_CHECKLIST.md`: fila `ABI04` cerrada.

## Entorno

- **Remoto (`--remote`)**: Debian/Xeon (destino final para verificación y build de `ABI04`).
- **Local (`--local`)**: Linux x86_64 (pruebas unitarias iniciales de `wasos-protocol` y `wasos-worker`).

## Comandos exactos y resultados

### Remoto (`./dev --remote`)

| Comando | Resultado |
| --- | --- |
| `./dev --remote check` | exit 0 (`Finished dev profile in 1.39s`; 4 warnings previos de `rustls::crypto::ring::default_provider` en `wasos-https`) |
| `./dev --remote case wasos-app abi04_tests --test abi --all-features` | exit 0 |
| `./dev --remote case wasos-app abi --test abi --all-features` | exit 0 (**4 passed**: `abi04_tests::abi_heavy_profile_escape_attack`, `abi04_tests::abi_heavy_profile_limits`, `abi_sandbox_attack`, `abi_feature`; `20.92s`) |
| `./dev --remote case wasos-app remove_abi --test removal --all-features` | exit 0 (**1 passed**: `remove_abi`; `92.06s`) |
| `./dev --remote build` | exit 0 (`Finished dev profile in 5.35s`; `target/wasos-media-helper` generado) |

### Local (pruebas previas al cambio a remoto)

| Comando | Resultado |
| --- | --- |
| `cargo test --locked -p wasos-protocol --test abi` | exit 0 (**6 passed**) |
| `cargo test --locked -p wasos-worker` | exit 0 (**25 passed**) |

## Ataques simulados y observación de contención

1. **Módulo sobre el tope del perfil** (`abi_heavy_profile_limits` y `abi_heavy_profile_escape_attack`):
   - Perfil por defecto (`1 MiB`) rechaza módulo válido de `1_200_000` B con `Err(AbiError::InvalidModule)`.
   - Perfil personalizado (`2 MiB`) rechaza módulo de `2 MiB + 64` B con `Err(AbiError::InvalidModule)`.
2. **Escape de RAM lineal**:
   - Perfil por defecto (`8 MiB`) rechaza `memory.grow(199)` (`12.8 MiB`) con `Err(AbiError::ExecutionFailed)`.
   - Perfil personalizado (`12 MiB`) bloquea `memory.grow(255)` (`16 MiB`) con `Err(AbiError::ExecutionFailed)`.
3. **Agotamiento de CPU / fuel**:
   - Bucle infinito en `wasos_frame` bajo perfil personalizado corta determinísticamente con `Err(AbiError::OutOfFuel)`.
4. **Techos absolutos de protocolo**:
   - `AbiLimits::new(..., ABI_MAX_MEMORY_BYTES + 1, ...)` y `.with_max_module_bytes(ABI_MAX_MODULE_BYTES + 1)` devuelven `Err(AbiError::InvalidLimits)`.
5. **Aislamiento y limpieza**:
   - La pestaña vecina sigue ejecutando `step_abi_app` tras todos los ataques del atacante.
   - Al cerrar las sesiones, `active_instances == 0` y (con `gpu`) `total_vram_bytes == 0`.

## Limitaciones y próximo ID habilitado

- `ProcessAbiManager` conserva temporalmente el tope exterior IPC de `MAX_BYTES` (`1 MiB` para el payload `.wasm` enviado al hijo) hasta el endurecimiento de transporte `M31` (`IPC01`–`IPC03`).
- `wasos-protocol` mantiene `0` dependencias externas y `0` `unsafe`.
- Próximo ID habilitado en el carril de apps pesadas: **`SDK01`** (adaptador guest reutilizable `egui-wasos` sobre `wasos_v0`, fuera del binario del host); **`MED08`** (vídeo 4K) sigue abierto en paralelo independiente.
