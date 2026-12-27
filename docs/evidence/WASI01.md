# Evidencia WASI01 · Shim opcional `wasi-lite` (`wasi_snapshot_preview1`) sin autoridad ambiental

- **ID:** `WASI01` (fase `M50 · Plataforma universal de apps WebAssembly`)
- **Fecha:** `2026-12-27`
- **Destino:** `./dev --local` (Linux `x86_64`)

## Propiedad comprobada

Las instancias `wasos_v0` mantienen por defecto (`AbiLimits::default().wasi_lite == false`) el rechazo estricto de cualquier import de `wasi_snapshot_preview1`. Cuando el host habilita explícitamente `AbiLimits::with_wasi_lite(true)`, solo se permite y enlaza el subconjunto mínimo sin autoridad ambiental (8 funciones) dentro de `wasos-abi-child` sin relajar `seccomp-bpf` ni capacidades:

1. `clock_time_get(id, precision, retptr) -> errno`: solo relojes `0` (`REALTIME`) y `1` (`MONOTONIC`), alimentados exclusivamente desde `now_ms * 1_000_000` del host (sin fuga de reloj físico directo).
2. `fd_write(fd, iovs_ptr, iovs_len, nwritten_ptr) -> errno`: únicamente `fd == 1` (`stdout`) y `fd == 2` (`stderr`) redirigidos a `logs` del host con límites `WASI_LITE_MAX_IOVS = 16`, `max_log_bytes` y `max_logs_per_frame`, rechazando UTF-8 inválido y bytes de control/ANSI distintos de `\t`, `\r`, `\n`.
3. `random_get(buf_ptr, buf_len) -> errno`: CSPRNG acotado (`WASI_LITE_MAX_RANDOM_BYTES = 64 KiB`) mediante `libc::getrandom` (ya incluido en `ALLOWED` de `sandbox.rs`; fuera de Linux `x86_64` devuelve `WASI_ERRNO_NOSYS` sin fallback inseguro).
4. `args_sizes_get`, `args_get`, `environ_sizes_get`, `environ_get`: siempre vacíos (`0`), evitando fuga de argumentos CLI o variables de entorno del host.
5. `proc_exit(code) -> ()`: termina la instancia inmediatamente vía `WasiProcExit(code)` -> `AbiError::Exited(code)` propagado en `OP_REP_ERR` (5 bytes), sin invocar `std::process::exit` y limpiando recursos/PID del hijo sin afectar pestañas vecinas.

Cualquier import de sistema de archivos ambiental (`path_*`, `fd_open`, `fd_read`, `fd_close`, `fd_readdir`, `fd_prestat_*`), red ambiental (`sock_*`), señales/polling (`poll_oneoff`, `proc_raise`), módulo `wasi_unstable` o firma incorrecta sigue rechazándose en validación previa (`AbiError::ForbiddenImport`).

## Archivos tocados

- `crates/wasos-protocol/src/abi.rs`: constantes `WASI_LITE_*`/`WASI_ERRNO_*`/`WASI_CLOCK_*`/`WASI_STDOUT_FD`/`WASI_STDERR_FD`, `AbiError::Exited(i32)` + diagnóstico, campo `wasi_lite: bool` (por defecto `false`) y helpers `with_wasi_lite` / `wasi_lite_enabled`.
- `crates/wasos-worker/src/abi/wasi_lite.rs`: nuevo shim con lista blanca de firmas, `fill_csprng` vía `getrandom` (cero cambios en `seccomp-bpf`), `WasiProcExit` y los 8 hostcalls con validación de límites y memoria compartida.
- `crates/wasos-worker/src/abi/validate.rs`: aceptación condicional de la lista blanca `wasi_snapshot_preview1` únicamente cuando `limits.wasi_lite_enabled() == true`.
- `crates/wasos-worker/src/abi/mod.rs`: registro de `wasi_lite`, campo `wasi_exit_code: Option<i32>` en `AbiHostState` y mapeo `WasiProcExit` → `AbiError::Exited(code)`.
- `crates/wasos-worker/src/abi/threads.rs`: cuando `wasi_lite` está activo, los hilos trabajadores también stubbean imports `wasi_snapshot_preview1` devolviendo `WASI_ERRNO_NOSYS` (52) sin tocar puentes del host.
- `crates/wasos-worker/src/abi_child.rs`: propagación del flag `SPAWN_FLAG_WASI_LITE = 0x04` dentro del byte de flags existente en `encode_spawn`/`decode_spawn` y codificación/decodificación de `AbiError::Exited(i32)` en `OP_REP_ERR`.
- `crates/wasos-app/tests/abi_process.rs`: pruebas `wasi01_tests::abi_wasi_lite_roundtrip` y `wasi01_tests::abi_wasi_lite_ambient_escape_attack`.
- `ROADMAP_CHECKLIST.md`, `SECURITY.md`, `AI_CONTEXT.md`, `docs/evidence/WASI01.md`.

## Comandos exactos y resultados

- `cargo test -p wasos-protocol --test abi` → **`7 passed; 0 failed`** (`0.00 s`).
- `./dev --local case wasos-app abi_wasi_lite_roundtrip --all-features` → **`1 passed; 0 failed`** (`0.11 s`).
- `./dev --local case wasos-app abi_wasi_lite_ambient_escape_attack --all-features` → **`1 passed; 0 failed`** (`0.09 s`).
- `cargo test -p wasos-app --test abi --all-features` → **`11 passed; 0 failed`** (`19.16 s`; incluye `sdk_forbidden_imports_and_oom_containment_attack`).
- `cargo test -p wasos-worker --test abi_ipc` → **`6 passed; 0 failed`** (`0.97 s`).

## Ataques simulados y contención observada

- **Habilitación implícita:** con `AbiLimits::default()` (`wasi_lite == false`), el módulo válido `wasi_lite_roundtrip_wasm` fue rechazado con `AbiError::ForbiddenImport`.
- **Escape ambiental FS/red/proceso:** con `wasi_lite == true`, los 19 casos hostiles (`path_open`, `path_create_directory`, `path_unlink_file`, `path_rename`, `path_filestat_get`, `fd_read`, `fd_close`, `fd_readdir`, `fd_prestat_get`, `fd_prestat_dir_name`, `sock_open`, `sock_accept`, `sock_recv`, `sock_send`, `poll_oneoff`, `proc_raise`, `wasi_unstable::fd_write`, y firmas erróneas de `fd_write`/`proc_exit`) devolvieron `Err(AbiError::ForbiddenImport)` antes de instanciar.
- **Ataques en tiempo de ejecución dentro de `wasos-abi-child`:** `fd_write` sobre `fd=0` y `fd=3` devolvió `BADF (8)`; payload con escape ANSI `\x1b` e `iovs_len=17` devolvieron `INVAL (28)` sin contaminar logs; `ciovec` OOB devolvió `FAULT (21)`; `random_get` de `65537 B` devolvió `INVAL (28)` y OOB devolvió `FAULT (21)`; `clock_time_get(2)` devolvió `INVAL (28)`; `args_sizes_get`/`environ_sizes_get` OOB devolvieron `FAULT (21)`.
- **Terminación y aislamiento:** `proc_exit(42)` en frame y `proc_exit(0)` en `wasos_init` devolvieron `Err(AbiError::Exited(42))` y `Err(AbiError::Exited(0))` respectivamente, cosechando el PID hijo sin afectar la pestaña vecina.
- **Confinamiento Linux:** `Seccomp_filters == parent + 1`, `NoNewPrivs == 1`, `Seccomp == 2`, `CapEff == 0000000000000000`.

## Limitaciones y relevo

- Fuera de Linux `x86_64`, `random_get` devuelve `WASI_ERRNO_NOSYS` (52) de forma *fail-closed* al no haber dependencia `libc` en otros destinos.
- Aún no se expone interruptor UI/Host para activar `wasi_lite` por pestaña en el escritorio (`ProcessAbiManager::with_limits(..., AbiLimits::default().with_wasi_lite(true))` lo controla directamente; pendiente integrarlo al conectar el adaptador universal `wgpu`/`egui-wgpu` en `sdk/`).
- No se ejecutó todavía `./dev --local gate` completo sobre los cambios sin commitear del workspace (`AOT02` + `GP07` + `WASI01`).
- **Fase `M50` (`AOT02`, `GP07`, `WASI01`) completada.** Próximo paso sugerido: ejecutar `./dev --local gate` o diseñar el adaptador guest universal (`wgpu`/`egui-wgpu`) sobre `GP07` + `WASI01`.
