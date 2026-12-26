# Evidencia · AOT01

## Propiedad comprobada

Cachear en disco los artefactos compilados por Cranelift (`Module::serialize` / `Module::deserialize`) en formato envoltorio `WASAO01\0` (108 bytes de cabecera + cuerpo `.cwasm`), indexados por `(BLAKE3(wasm), engine_fingerprint)` donde `engine_fingerprint` incorpora versión de Wasmtime (`wasmtime-51`), `CARGO_PKG_VERSION`, arquitectura, SO y flags del `Engine` (`epoch_interruption=1`, `wasm_simd=1`, `memory_init_cow=0`, `memory_reservation`, `memory_reservation_for_growth`, `memory_guard_size`). El artefacto se captura **antes** de ejecutar `wasos_init`, se verifica con BLAKE3 y `O_NOFOLLOW` / `nlink == 1` en el host, se envía por IPC v1 (`MAX_ABI_IPC_BYTES = 66 MiB`) al subproceso aislado `wasos-abi-child` (`Seccomp: 2`, sin acceso a sistema de archivos ni relajación de `ALLOWED` en `sandbox.rs`) y, ante cualquier corrupción o incompatibilidad, cae de forma *fail-closed* a recompilación limpia desde el `.wasm` verificado. Cada reapertura ejecuta un PID distinto sin compartir memoria ni permisos entre orígenes.

## Archivos tocados

- `crates/wasos-protocol/src/abi.rs` — constantes `ABI_MAX_AOT_ARTIFACT_BYTES` (`64 MiB`), `ABI_DEFAULT_AOT_CACHE_MAX_ENTRIES` (`64`), `ABI_DEFAULT_AOT_CACHE_MAX_ENTRY_BYTES` (`64 MiB`), `ABI_DEFAULT_AOT_CACHE_MAX_TOTAL_BYTES` (`256 MiB`), `AotCacheLimits` y `AotCacheStats` (0 dependencias externas, 0 `unsafe`).
- `crates/wasos-cache/Cargo.toml`, `Cargo.lock` — aristas `blake3` (`1.8.9`, ya presente en `Cargo.lock`) y `libc` (`0.2` en Unix, ya presente en `Cargo.lock`).
- `crates/wasos-cache/src/aot.rs` — `AotDiskCache` con envoltorio `WASAO01\0`, verificación BLAKE3 de `.wasm` y artefacto, `O_NOFOLLOW` + `nlink == 1`, escritura atómica `.tmp-<pid>-<seq>` + `rename`, desalojo LRU por cuota de entradas y bytes totales, y 2 pruebas unitarias.
- `crates/wasos-cache/src/lib.rs` — exposición de `aot` / `AotDiskCache` y métodos `enable_aot_disk_cache`, `aot_enabled`, `aot_get`, `aot_put`, `aot_invalidate`, `aot_stats`, `aot_artifact_path` en `ContentCache`.
- `crates/wasos-worker/src/abi/mod.rs`, `crates/wasos-worker/src/lib.rs` — `aot_engine_fingerprint`, `AbiInstance::compile_or_deserialize_module` (con `Engine::detect_precompiled` y fallback *fail-closed*), y `AbiInstance::instantiate_module_with_storage_and_ticker`.
- `crates/wasos-worker/src/abi/manager.rs` — `spawn_with_limits_aot_and_storage_bridge`.
- `crates/wasos-worker/src/abi_ipc.rs` — `MAX_ABI_IPC_BYTES` ampliado a `66 MiB` manteniendo `MAX_ABI_CONTROL_PAYLOAD_BYTES = 64 KiB` y rechazo previo a reservar.
- `crates/wasos-worker/src/abi_child.rs` — `OP_REP_SPAWN_OK` clasificado por longitud de payload, `encode_spawn`/`decode_spawn` con flags AOT y `.cwasm` opcional, `encode_spawn_ok`/`decode_spawn_ok`, y `ProcessAbiManager::spawn_with_limits_aot_and_dispatcher`. (`sandbox.rs` intacto.)
- `crates/wasos-worker/tests/abi_ipc.rs` — actualización de mocks `OP_REP_SPAWN_OK` al payload de 5 bytes (`\x00\x00\x00\x00\x00`).
- `crates/wasos-app/src/host/cache.rs`, `crates/wasos-app/src/wiring/cache.rs` — extensión de `CacheBackend` y fachada `Host` (`enable_aot_cache`, `aot_cache_stats`, `aot_cache_artifact_path`).
- `crates/wasos-app/src/host/abi.rs`, `crates/wasos-app/src/wiring/abi.rs` — extensión de `AbiBackend`, `AbiAdapter`, `ProcessAbiAdapter` y `Host::abi_aot_engine_fingerprint`; integración automática en `spawn_abi_app` y `spawn_abi_app_provisional`.
- `crates/wasos-app/tests/abi_process.rs` — suite `aot01_process` con `abi_aot_cache_hit_and_fast_reopen` y `abi_aot_cache_tamper_version_mismatch_and_quota_attack`.
- `AI_CONTEXT.md`, `SECURITY.md`, `ROADMAP_CHECKLIST.md`.

## Entorno

- Destino: `./dev --remote` (`wasos-builder`, Debian `x86_64`, `rustc`, `sccache`).
- `sandbox.rs` (`ALLOWED` syscalls, `AS_LIMIT_BYTES = 2 GiB`, `RLIMIT_*`, namespaces) sin modificaciones.

## Comandos exactos y resultados

1. `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
2. `./dev --remote build` → exit `0` (0 warnings tras retirar `instantiate_with_storage_and_ticker`).
3. `./dev --remote case wasos-cache aot` → **2/2 ok** (0.00s):
   - `aot::tests::aot_disk_cache_hit_miss_and_lru_eviction` → ok
   - `aot::tests::aot_disk_cache_tamper_mismatch_and_symlink_attack` → ok
4. `./dev --remote case wasos-worker _ --test abi_ipc` → **6/6 ok** (0.95s):
   - `abi_rpc_malformed_attack`, `abi_rpc_roundtrip`, `abi_rpc_init_frame_destroy`, `abi_rpc_deadline_progress`, `abi_rpc_replay_flood_attack`, `abi_rpc_stalled_pipe_attack` → ok
5. `./dev --remote case wasos-app abi_aot_cache_hit_and_fast_reopen --test abi_process --all-features` → **1/1 ok** (1.01s).
6. `./dev --remote case wasos-app abi_aot_cache_tamper_version_mismatch_and_quota_attack --test abi_process --all-features` → **1/1 ok** (0.48s).
7. `./dev --remote gate` → **exit `0`** (7m7s):
   - `check`, `scripts` (`build-profiles`, `workflow`, `audit-deps`, `fuzz`), `browser` (13/13), workspace tests, `removal.rs` incluyendo `remove_abi ... ok` y `remove_cache ... ok`, y `wasos-sdk` (3/3).

## Ataques simulados y observación de contención

- **Corrupción de artefacto en disco:** se invierten bytes del cuerpo `.cwasm` tras el primer arranque; el host detecta el fallo BLAKE3, elimina el archivo corrupto, incrementa `rejections`, recompila el `.wasm` verificado y presenta el píxel esperado.
- **Envoltorio alterado con firma inválida:** se sobrescribe el archivo con un cuerpo basura y hash inválido; rechazado *fail-closed* y recompilado sin afectar la ejecución.
- **Incompatibilidad de versión/flags (`engine_fingerprint`):** un archivo con huella alterada en cabecera incrementa `rejections` y se descarta; el perfil pesado (`heavy_app_profile()`, distinta `memory_reservation`) produce una huella distinta (`fp_heavy != fp_default`) sin colisionar ni compartir caché.
- **Ataque de enlace simbólico (`symlink`):** se sustituye el `.cwasm` por un symlink hacia un archivo externo centinela; rechazado vía `O_NOFOLLOW`, `rejections` incrementa, el archivo externo permanece intacto (`DO-NOT-TOUCH`) y la app recompila de forma segura.
- **Agotamiento de cuota y desalojo LRU:** con `max_entries = 2` y 3 módulos distintos se observa `evictions >= 1`, `entries <= 2` y la suma real de bytes `.cwasm` en disco coincide con `stats.total_bytes` dentro de la cuota. En `wasos-cache`, una entrada mayor que `max_entry_bytes` se rechaza con `CacheError::QuotaExceeded` sin desalojar entradas sanas.
- **Aislamiento de proceso:** el hijo AOT conserva `Seccomp: 2`, cada reapertura usa un PID distinto y `abi_aot_cache_hit_and_fast_reopen` verifica `warm_median < cold_ms` con píxeles idénticos.

## Limitaciones y relevo

- La caché AOT en disco se activa explícitamente desde el host (`Host::enable_aot_cache`). `wasos-abi-child` sigue utilizando `memory_init_cow(false)` y `mmap` anónimo (demand-paging en Linux) para no relajar `seccomp-bpf`.
- **Fase M43 completada.** Próximo ID habilitado: **`GP06`** (Fase **M44** · Ruta GPU 3D para CAD y apps gráficas exigentes).
