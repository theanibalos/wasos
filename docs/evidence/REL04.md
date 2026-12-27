# REL04 · Compatibilidad entre binarios

## Propiedad y alcance

Antes de entregar bytes del guest a un proceso auxiliar en el perfil de terceros:
- `wasos-worker`: `run_abi_child_from_args` responde a `--abi-child --protocol-version` con `abi_ipc=1` (`ABI_IPC_VERSION`) sin leer `stdin`, sin instalar sandbox ni arrancar hilos. `check_abi_child_protocol_version` ejecuta esa sonda con `env_clear()`, `stdin=null`, plazo de 5 s y verificación estricta de salida.
- `wasos-media`: `check_media_helper_protocol` ejecuta exclusivamente el handshake `TAG_HELLO`/`TAG_HELLO_OK` (`HELPER_PROTOCOL_VERSION=1`) y cierra con `TAG_BYE` sin enviar datos del guest.
- `wasos-app`: `assemble_desktop(true)` (perfil `--third-party`) usa `install_abi_process_third_party()`, que exige un binario hermano `wasos-abi-child` (o `<profile_dir>/wasos-abi-child` desde `deps/` en pruebas) y valida `check_abi_child_protocol_version` antes de registrar el proveedor `20`. Nunca recurre a ejecución local (`15`) ni a auto-invocación de `wasos-desktop`. `verify_helper_compatibility` comprueba ambos auxiliares.

Archivos modificados:
- `crates/wasos-worker/src/abi_child.rs`
- `crates/wasos-worker/src/lib.rs`
- `crates/wasos-media/src/lib.rs`
- `crates/wasos-app/src/wiring/abi.rs`
- `crates/wasos-app/src/wiring/mod.rs`
- `crates/wasos-app/src/lib.rs`
- `crates/wasos-app/tests/release.rs` (`release_helpers_compatible`, `release_helpers_mismatch`)

## Verificación

```sh
cargo fmt --all -- --check
./dev --remote case wasos-app release_helpers_ --test release --all-features
```
Resultado (Debian 13 x86_64):
- `release_helpers_compatible ... ok` (`verify_helper_compatibility` devuelve `Ok((1, 1))`, `--check-profile` devuelve proveedores `20`, `21`, `22` y excluye `15`, `17`).
- `release_helpers_mismatch ... ok`:
  - `wasos-abi-child` ausente → exit 2 (`falta wasos-abi-child`), sin fallback local.
  - `wasos-abi-child` incompatible (`abi_ipc=99`) → exit 2 (`wasos-abi-child incompatible`), centinela confirma que el binario nunca fue invocado ni recibió bytes de `stdin`.
  - `wasos-abi-child` con caída (exit 17) → rechazado.
  - `wasos-media-helper` ausente o con `HELPER_PROTOCOL_VERSION=99` → rechazado antes de entregar datos tras `TAG_HELLO` (`0` bytes posteriores).

Tiempo: `0.34s`.

## Notas y relevo

Pendiente probar en `REL06` sobre el conjunto `--release` final con `wasos-media-helper` compilado contra FFmpeg de Debian. Próximo ID: `REL05`.
