# Evidencia de cierre · THR01 (M46)

- **ID:** `THR01`
- **Propiedad comprobada:** Habilitar opcionalmente `wasm-threads` (`shared memory` + `atomics`) únicamente bajo el perfil pesado consentido (`AbiLimits::heavy_app_profile()`, `max_guest_threads = 4`; por defecto `0` = deshabilitado), confinado dentro del subproceso `wasos-abi-child` mediante un pool fijo pre-creado **antes** de `RLIMIT_NPROC = 0` y `seccomp-bpf` (`TSYNC`, sin `clone`/`clone3` en `ALLOWED`), pausa automática en segundo plano (salvo `[FONDO]`) y terminación limpia ante timeout, deadlock o `SIGKILL` sin hilos ni procesos huérfanos.
- **Entorno:** Remoto (`./dev --remote`, `wasos-builder`, Linux `x86_64`, Debian 13, `sccache` 89.03 % hit rate).
- **Dependencias nuevas:** Ninguna (`wasmtime` añade feature `"threads"` que solo depende de `"std"`; `Cargo.lock` sin crates nuevos).

## Archivos tocados

- `crates/wasos-protocol/src/abi.rs` — `ABI_DEFAULT_GUEST_THREADS = 0`, `ABI_HEAVY_GUEST_THREADS = 4`, `ABI_MAX_GUEST_THREADS = 8`, `ABI_THREAD_ENTRY_EXPORT = "wasos_thread_entry"`, campo `AbiLimits::max_guest_threads`, `with_max_guest_threads`, `wasm_threads_enabled` y validación `<= ABI_MAX_GUEST_THREADS`.
- `crates/wasos-worker/Cargo.toml` — feature `"threads"` en `wasmtime`.
- `crates/wasos-worker/src/sandbox.rs` — `set_limit(libc::RLIMIT_NPROC, 0)?;` justo después de `before_seccomp()?` y antes de `install_seccomp()?` (`ALLOWED` intacta, sin `clone`/`clone3`).
- `crates/wasos-worker/src/abi/threads.rs` — nuevo `GuestThreadPool` pre-creado antes de `TSYNC`, tope estricto de slots, `spawn_task`, `join_until`, `drain_all`, `has_stuck`, enlace aislado de workers (`memory`, `time_now_ms`, `thread_spawn`, `thread_join` y stubs `-1` sin acceso a puentes/IPC del host) y `Drop` no bloqueante si un hilo queda `Stuck`.
- `crates/wasos-worker/src/abi/validate.rs` — `ValidatedAbiModule::parse_with_limits`, validación de `("wasos_v0", "memory")` solo si `threads_enabled && shared && !memory64` con máximo dentro de `max_memory_bytes`, y whitelist condicional de `thread_spawn`/`thread_join`.
- `crates/wasos-worker/src/abi/surface.rs` — helpers seguros `guest_read_vec`/`guest_write_slice` para `Memory` y `SharedMemory`, y hostcalls `thread_spawn`/`thread_join`.
- `crates/wasos-worker/src/abi/mod.rs` — `.wasm_threads(...)` y `.shared_memory(...)` en `AbiInstance::build_engine`, bit en `aot_engine_fingerprint`, acceso atómico `AtomicU8` (`Ordering::Relaxed`) en `SharedMemory`, `prepare_shared_memory_and_pool`, `drain_all` tras `wasos_init`/`wasos_frame` y `has_stuck_thread`.
- `crates/wasos-worker/src/abi/manager.rs` — validación con `parse_with_limits` y regeneración de `Engine` si cambia `wasm_threads_enabled()`.
- `crates/wasos-worker/src/abi_child.rs` — `max_guest_threads` en `encode_spawn`/`decode_spawn`, parser estricto `parse_abi_child_args`/`run_abi_child_from_args` (`--shm-slots`, `--threads=1..=8`), `run_abi_child_*_with_threads`, comprobación `limits.max_guest_threads <= thread_pool.capacity()`, propagación `--threads={N}` solo si `> 0`, y salida inmediata (`exit_group`) si queda un hilo `Stuck`.
- `crates/wasos-worker/src/lib.rs` y `crates/wasos-worker/src/bin/wasos-abi-child.rs` — re-exports y entrada unificada `run_abi_child_from_args`.
- `crates/wasos-app/src/{lib,main,wiring/mod,wiring/abi}.rs` — cableado de `run_abi_child_from_args`.
- `crates/wasos-app/tests/abi_process.rs` — módulo `thr01_tests` con `abi_wasm_threads_parallel_work_and_shutdown` y `abi_wasm_threads_fork_bomb_and_deadlock_attack`.
- `SECURITY.md` y `ROADMAP_CHECKLIST.md` — actualización de registro y cierre.

## Comandos exactos y resultados

1. `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
2. `./dev --remote build` → exit `0` (`0` warnings en `wasos-worker` y `wasos-app` con features por defecto).
3. `./dev --remote case wasos-app abi_wasm_threads_parallel_work_and_shutdown --test abi_process --all-features` → `1 passed; 0 failed` tanto en padre como en subproceso supervisado (`0.04s`).
4. `./dev --remote case wasos-app abi_wasm_threads_fork_bomb_and_deadlock_attack --test abi_process --all-features` → `1 passed; 0 failed` tanto en padre como en subproceso supervisado (`1.24s`).
5. `./dev --remote case wasos-app remove_abi --test removal --all-features` → `1 passed; 0 failed` (`102.42s`).
6. `./dev --remote case wasos-app remove_worker --test removal --all-features` → `1 passed; 0 failed` (`58.23s`).
7. `./dev --remote gate` → exit `0` (`7m5s`; `check`, `build-profiles` 2/2, `workflow` 5/5, `deps-audit` 5/5, `fuzz` 3/3, `browser` 13/13, workspace + doc-tests, `wasos-sdk` 6/6).

## Ataques simulados y observaciones

- **Escalada sin consentimiento / perfil por defecto:** módulo con `shared memory` y `thread_spawn` bajo `AbiLimits::default()` rechazado con `AbiError::InvalidModule | AbiError::ForbiddenImport` antes de instanciar.
- **Flags CLI hostiles (`--threads=0`, `--threads=9`, `--threads=abc`, duplicado `--threads=2`):** todos rechazados con código distinto de `0` antes de iniciar el runtime.
- **Fork-bomb (ráfaga de 16 `thread_spawn` + spawn recursivo desde workers):** `thread_spawn` más allá de `max_guest_threads = 2` devuelve `-2` (log `"cap"`), `/proc/<pid>/status` confirma `Threads <= 4`, `Seccomp_filters == parent + 1`, `CapEff == 0`, `/proc/<pid>/limits` confirma `Max processes == (0, 0)`, y la pestaña vecina sana sigue ejecutando.
- **Bucle infinito en hilo worker:** interrumpido por `epoch_interruption` al vencer el plazo del frame (`thread_join` devuelve `-2`, log `"wto"`), sin bloquear al host ni a la pestaña vecina.
- **Deadlock en worker (`memory.atomic.wait32(..., -1)`):** `drain_all` marca el slot `Stuck`, el hijo responde `Err(AbiError::Timeout | AbiError::ExecutionFailed)` y termina vía `exit_group`; `wait_no_pid` confirma 0 hilos/PIDs huérfanos.
- **Deadlock en hilo principal (`memory.atomic.wait32(..., -1)`):** watchdog IPC del padre mata el hijo con `SIGKILL` (`Err(AbiError::ExecutionFailed)`), recoge el PID y la pestaña vecina sigue intacta.
- **`SIGKILL` en caliente sobre hijo multihilo:** detectado en el siguiente step (`Err(AbiError::ExecutionFailed)`), PID recogido, `live_children().is_empty()` al apagar.

## Limitaciones y relevo

- Aviso menor sin impacto funcional en compilación sin feature `abi`: `unused variable: args` en `crates/wasos-app/src/wiring/mod.rs:269`.
- `wasm-threads` queda disponible únicamente bajo perfil pesado consentido y en Linux `x86_64` dentro de `wasos-abi-child`; `wasos-sdk` mantiene la guarda monohilo salvo que una app use `shared memory`/`atomics` directamente o un adaptador propio.
- **Estado de fases M42–M46:** todas completadas (`RT01`, `RT02`, `AOT01`, `GP06`, `M45·SDK01`, `THR01`). Sin ID abierto en `ROADMAP_CHECKLIST.md`; esperar decisión humana sobre la siguiente fase en «Piezas en espera».
