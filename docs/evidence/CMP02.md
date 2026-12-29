# CMP02 · Subida directa `FileHandle -> GPU buffer` por bloques

Cerrado (29 de diciembre de 2026) — verificado en Debian/Xeon sobre el proveedor GPU aislado `22` (`wasos-gpu-child`) y `wasos-fs` con `O_NOFOLLOW`.

## Propiedad observable

Permitir que un `.wasm` suba rangos (`file_offset`, `len`) desde un `FileHandle` de solo lectura elegido por el usuario directamente a un buffer GPU (`wasos_v0::gpu_upload_from_file`) en bloques de `1 MiB` sin copiar gigabytes a la memoria lineal de `wasm32`, manteniendo `wasos-fs` y `wasos-gpu` desacoplados y respetando titularidad, `O_NOFOLLOW`, cuotas de VRAM, revocación y liberación garantizada al cerrar la pestaña.

## Archivos modificados

- Contrato (`0` deps, `0` `unsafe`): `crates/wasos-protocol/src/gpu.rs` (`GPU_MAX_FILE_UPLOAD_BYTES = 16 MiB`, `GPU_FILE_UPLOAD_CHUNK_BYTES = 1 MiB`, `GpuFileUploadError`, `GpuBridge::upload_from_file`).
- Worker ABI / IPC:
  - `crates/wasos-worker/src/abi/validate.rs`: allowlist de `wasos_v0::gpu_upload_from_file(i64, i64, i32, i32, i32) -> i32`.
  - `crates/wasos-worker/src/abi/fs.rs`: `map_fs_err_code` expuesto como `pub(super)`.
  - `crates/wasos-worker/src/abi/gpu.rs`: hostcall `gpu_upload_from_file` (alineación a 4 B, `<= 16 MiB`, validación de `file_offset + len` y `gpu_offset + len`, verificación de titularidad/lectura del `FileHandle`, fallback por bloques para `AbiManager` en proceso, revocación limpia de tokens).
  - `crates/wasos-worker/src/abi_ipc.rs` y `abi_child.rs`: `OP_BRIDGE_GPU_UPLOAD_FROM_FILE = 0x080E` y `RemoteGpuBridge::upload_from_file`.
- Host wiring: `crates/wasos-app/src/wiring/abi.rs` (orquestación `FsBridge::read_file_range` → `GpuBridge::write_buffer` en bloques de `1 MiB`, preflight de `FileHandle` y rango GPU antes de leer datos, sin acoplar `wasos-fs` con `wasos-gpu`).
- SDK: `sdk/wasos-sdk/src/{raw,lib}.rs` (`gpu_upload_from_file`, `wasos_sdk::gpu::upload_from_file`).
- Pruebas: `crates/wasos-app/tests/gpu.rs` y `crates/wasos-app/tests/gpu/cmp02_tests.rs` (`cmp02_file_handle_chunk_upload_to_gpu_buffer`, `cmp02_unowned_file_oob_and_vram_quota_attack`).

## Verificación remota (Debian/Xeon)

- `cmp02_file_handle_chunk_upload_to_gpu_buffer` y `cmp02_unowned_file_oob_and_vram_quota_attack`: **2/2 OK** (`0,44 s`).
  - Caso válido: `.wasm` con **1 sola página de memoria lineal (64 KiB)** sube un archivo de `1 MiB + 64 KiB` (`1 114 112 B`) por bloques a un buffer GPU `Storage`, sube un rango parcial desde el desplazamiento `1 MiB`, verifica los extremos y la frontera de `1 MiB` con un shader `@compute` + `gpu_read_buffer`, y deja `0` bytes de VRAM y `0` concesiones FS al cerrar la pestaña.
  - Ataques: rechazo de *symlink* (`O_NOFOLLOW` → `-3` en `fs_pick_open`), `FileHandle` falso/ajeno (`-7`), `FileHandle` de solo escritura (`-5`), desalineación / `len == 0` / `file_offset < 0` / `gpu_buf == 0` (`-1`), exceso de `16 MiB` (`-4`), lectura fuera de archivo (`-1` `ShortRead`), escritura fuera de buffer GPU (`-1`), exceso de cuota VRAM por sesión sin perfil de cómputo (`-4`), uso tras `fs_close` (`-7`), canario de memoria lineal `wasm32` intacto, y rechazo de subida cruzada hacia un handle GPU de otra pestaña.
- `python3 scripts/gen-ai-context.py --check`, `remove_gpu`, `gpu_feature --no-default-features` y `./dev --remote gate`: aprobados.

## Limitaciones y relevo

- `CMP02` completa la carga directa desde `FileHandle` hacia VRAM en bloques de `1 MiB` (máximo `16 MiB` por llamada; archivos mayores se suben en múltiples llamadas desde el `.wasm` con `file_offset`/`gpu_offset`).
- Siguiente y último ID de M49: **`CMP03`** (app `.wasm` de chat/inferencia local 100 % sandboxed en modo `ESTANCO` `AIR01`).
