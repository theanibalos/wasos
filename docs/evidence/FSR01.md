# Evidencia FSR01 — Lectura acotada por posición y longitud sobre archivos concedidos

## Propiedad comprobada

La ruta `FsBridge` → `HostFsBridge` → `FileService` y el import `fs_read` de `wasos_v0` permiten leer rangos arbitrarios `(offset: u64, len: usize)` sobre un archivo regular concedido mayor de `1 MiB` sin cargarlo entero ni aumentar el límite por operación (`FileLimits::default().max_read_bytes == 1 MiB`), conservando intacta `read_file` para consumidores existentes y sin ampliar el tamaño de los módulos Wasm.

- **Identidad y descriptor fijados al conceder (`wasos-fs`):** en `grant_chosen`, se validan componentes sin symlinks, se abre el descriptor de solo lectura (`pinned_read`) para concesiones `FileRights::Read` y se registra `FileIdentity { dev, ino }` (Unix) comprobando coincidencia con `file.metadata()` para cerrar la ventana TOCTOU.
- **Revalidación sin reapertura ciega:** `read_range` (y `read`) comprueban propietario, derechos, `len <= max_read_bytes` y `offset.checked_add(len)` **antes** de cualquier E/S, revalidan la ruta y su identidad `(dev, ino)` contra `slot.identity` (y la identidad del descriptor fijado), y leen exclusivamente `[offset..offset + len]` con `FileExt::read_at` (reintentando en `EINTR`, con reserva máxima igual a `len`).
- **Semántica en bordes:**
  - `offset >= file_len` (sin desbordamiento) → `Ok(vec![])` / `0` bytes (EOF).
  - `offset < file_len < offset + len` → lectura corta con los bytes restantes.
  - `len == 0` → `Ok(vec![])` / `0` bytes (sin leer E/S, tras validar derechos, generación e identidad).
  - `offset + len` desbordando `u64` (`FileService`) o `i64` (`fs_read` en `wasos-worker`) → error antes de E/S (`FileError::InvalidLimits` / `-1`).
  - `len > max_read_bytes` → `FileError::SizeExceeded` (`-4`) antes de reservar memoria o leer.
  - Sustitución del archivo por otro inodo → `FileError::EscapeDenied` (`-3`).
- **ABI `fs_read` (`wasos-worker`):** comprueba `start + cap <= mem.len()` y `offset + cap` en `i64` antes de llamar a `FsBridge::read_file_range`, verifica `bytes.len() <= cap` y copia solo los bytes leídos.

## Archivos tocados

- `crates/wasos-protocol/src/fs.rs`: nuevo método `FsBridge::read_file_range`.
- `crates/wasos-fs/src/lib.rs`: `FileIdentity`, `pinned_read` en `GrantSlot`, `FileService::read_range`, `read_at_bounded` (Unix `FileExt::read_at` + fallback `Seek`/`Read` no-Unix) y reutilización en `FileService::read`.
- `crates/wasos-app/src/host/fs.rs`: `read_range` en `FsBackend`, `read_file_range` en `HostFsBridge` y `Host::read_file_range`.
- `crates/wasos-app/src/wiring/fs.rs`: `FsAdapter::read_range`.
- `crates/wasos-worker/src/abi.rs`: `fs_read` usa `read_file_range` con validación previa de `offset + cap`.
- `crates/wasos-app/tests/fs_abi.rs`: nuevas pruebas `chosen_file_large_ranges` y `chosen_file_range_attack`.
- `AI_CONTEXT.md`, `SECURITY.md`, `ROADMAP_CHECKLIST.md` y `docs/evidence/FSR01.md`.
- Intactos: `crates/wasos-kernel`, `Cargo.toml`, `Cargo.lock` y `OPEN_QUESTIONS.md`.

## Entorno

- Todo compilado y probado en **Debian remoto (Xeon)** mediante `./dev --remote` (`target/fsr01-remote-gate.log`).

## Comandos exactos y resultados

1. **Comprobación roja previa (antes de implementar)**:
   - `./dev --remote case wasos-app chosen_file_large_ranges --test fs_abi --all-features`
   - Resultado: exit `101`. Sobre un archivo disperso de `2 MiB + 17` bytes, todas las lecturas `fs_read` (incluyendo `12` bytes y `0` bytes) fallaron con `-4` (`SizeExceeded`): `left: ["1", "-4", "-4", "-4", "-4", "-4", "-4", "0"]`.
2. **Formato y mapa de arquitectura**:
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check`
   - Resultado: exit `0`.
3. **Casos de `FSR01`, regresiones `fs_abi` y retiradas en Debian (`target/fsr01-remote-gate.log`)**:
   - `./dev --remote case wasos-app chosen_file_large_ranges --test fs_abi --all-features` → `ok` (`0.06s`, `1 passed; 0 failed; 0 ignored; 3 filtered out`).
   - `./dev --remote case wasos-app chosen_file_range_attack --test fs_abi --all-features` → `ok` (`0.04s`, `1 passed; 0 failed; 0 ignored; 3 filtered out`).
   - `./dev --remote case wasos-app wasm_fs_pick_read_write_close --test fs_abi --all-features` → `ok` (`0.05s`, `1 passed; 0 failed; 0 ignored; 3 filtered out`).
   - `./dev --remote case wasos-app wasm_fs_gesture_rights_oob_and_stale_gen_attack --test fs_abi --all-features` → `ok` (`0.10s`, `1 passed; 0 failed; 0 ignored; 3 filtered out`).
   - `./dev --remote case wasos-app remove_fs --test removal --all-features` → `ok` (`85.37s`, `1 passed; 0 failed; 0 ignored; 17 filtered out`).
   - `./dev --remote case wasos-app remove_abi --test removal --all-features` → `ok` (`84.64s`, `1 passed; 0 failed; 0 ignored; 17 filtered out`).
4. **Puerta acumulativa en Debian (`target/fsr01-remote-gate.log`, duración total casos+gate `8m42s`)**:
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2`.
   - `Workflow`: `5/5`.
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.33s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`7.97s`).
   - `tests/removal.rs`: `18 passed; 0 failed; 0 ignored` (`318.34s`, incluyendo `remove_fs` y `remove_abi`).
   - Total acumulado en `gate`: `242 passed; 0 failed; 0 ignored` en `137` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Lectura por rangos sobre archivo disperso > 1 MiB (`chosen_file_large_ranges`)**: sobre `2 MiB + 17` bytes (`HEAD-MARK-01` al inicio, `TAIL-MARK-99` al final), `fs_read` leyó exactamente `12` bytes al inicio, `12` bytes al final (> 2 MiB), lectura corta de `5` bytes (`RK-99`) pidiendo `16`, `0` bytes en EOF y más allá de EOF, y `0` bytes con `len == 0`. En llamada directa, `1 MiB` exacto funcionó, `1 MiB + 1` devolvió `Err(FileError::SizeExceeded)`, `u64::MAX - 4` + `16` devolvió `Err(FileError::InvalidLimits)`, `(u64::MAX, 0)` devolvió `Ok([])` y `read_file` completa siguió devolviendo `Err(FileError::SizeExceeded)`.
- **Desbordamiento, OOB, sustitución y revocación (`chosen_file_range_attack`)**:
  - `offset = 9223372036854775800` + `cap = 16` (overflow `i64`) → `-1` antes de E/S.
  - `offset = -5` → `-1`.
  - `out_ptr = 65530, cap = 16` (OOB) y `out_ptr = 2147483640, cap = 16` (overflow) → `-2`.
  - Tras reemplazar `movie.mp4` con `decoy.mp4` vía `std::fs::rename` (cambio de inodo), `fs_read` devolvió `-3` (`EscapeDenied`) sin entregar bytes del archivo sustituto.
  - Tras `nav_reload`, `fs_read` devolvió `-7` (`Revoked`) y `active_grants == 0`.

## Limitaciones, bloqueos y próximo ID habilitado

- El límite máximo por operación sigue siendo `1 MiB` (`FileLimits::default().max_read_bytes`).
- El diálogo nativo de selección y el estado pendiente sin bloquear SDL se implementan en `OS01`–`OS02`; el puente IPC en proceso hijo corresponde a `BR05`.
- En plataformas no Unix se mantiene fallback `try_clone` + `Seek`/`Read` sin verificación de `(dev, ino)`.
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED01`** (`P/src/{media,lib}.rs`, `P/tests/media.rs`, `docs`).
