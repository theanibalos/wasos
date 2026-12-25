# SDK02 · Contrato monohilo, no reentrada y pruebas remotas de `wasos-sdk`

Destino remoto (`./dev --remote`, Debian 13 Xeon 24 vCPU), 25 de diciembre de 2026.

## Propiedad comprobada y cambios

Se endureció `AppCell<T>` en `wasos-sdk` para garantizar exclusividad sin `unsafe fn get_mut`, detectar y bloquear reentrada o concurrencia mediante `AtomicBool` + guarda RAII, rechazar compilaciones `wasm32` con `target_feature = "atomics"` en tiempo de compilación, e integrar el workspace `sdk/` en las pruebas remotas y CI.

Archivos tocados:

- `sdk/wasos-sdk/src/lib.rs`:
  - `compile_error!` si se compila con `target_arch = "wasm32"` y `target_feature = "atomics"`.
  - `AppCell<T>` ahora guarda `in_use: AtomicBool` y expone `try_with_mut` / `with_mut` con guarda RAII `BorrowGuard` (que libera `in_use` incluso ante pánico). Se eliminó `unsafe fn get_mut`.
  - `export_app!` invoca `WASOS_APP_INSTANCE.with_mut(...)`.
  - Pruebas unitarias `sdk_single_thread_and_sequential_calls` y `sdk_reentrancy_and_concurrent_attack`.
- `scripts/remote-build.sh`: incluye `/sdk/***` en `rsync` excluyendo `/sdk/target/***`.
- `scripts/build-workflow.sh`: añade `cargo fmt --manifest-path sdk/Cargo.toml --all -- --check`, `cargo check --manifest-path sdk/Cargo.toml -p wasos-sdk --locked`, `cargo check --manifest-path sdk/Cargo.toml --workspace --target wasm32-unknown-unknown --locked` y `cargo test --manifest-path sdk/Cargo.toml -p wasos-sdk --locked`.
- `.github/workflows/sdk.yml`: flujo CI dedicado para formato, compilación host/`wasm32` y pruebas de `wasos-sdk`.

## Comandos exactos y resultados

```sh
cargo fmt --manifest-path sdk/Cargo.toml --all -- --check
cargo test --manifest-path sdk/Cargo.toml --workspace --locked
./dev --remote gate
```

- `sdk_single_thread_and_sequential_calls`: **OK** (uso secuencial y liberación RAII tras `catch_unwind`).
- `sdk_reentrancy_and_concurrent_attack`: **OK** (reentrada con `try_with_mut` devuelve `None`, reentrada con `with_mut` entra en pánico sin aliasing y 4 hilos concurrentes registran `max_active == 1`).
- `./dev --remote gate`: **código 0** (7 m 21 s), incluyendo `check` en host + `wasm32-unknown-unknown` y pruebas de `wasos-sdk` en Debian Xeon.

## Límites y relevo

- `wasos-template` es un `cdylib` `#![no_std]` con `#[panic_handler]` solo en `wasm32`, por lo que en el host se verifica con `-p wasos-sdk` y en `wasm32-unknown-unknown` con `--workspace`.
- Estado: **Cerrado `[x]`. M35 completada.**
