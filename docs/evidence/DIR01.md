# Evidencia · DIR01 (M40)

- **ID:** `DIR01`
- **Propiedad comprobada:** Acceso confinado a carpetas elegidas explícitamente por el usuario mediante `SDL_ShowOpenFolderDialog` y `TurnActivation`, con descriptor `dir_fd` (`O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`), recorrido relativo `openat`, apertura con `O_NONBLOCK` (sin bloqueo en FIFOs) y sin `O_TRUNC` en escritura, rechazo de enlaces simbólicos, *hardlinks* (`st_nlink > 1`) y archivos especiales, atenuación de derechos (`Read`/`Write`, nunca `Export`), revocación en cascada de `FileHandle` derivados y cuotas acotadas (`MAX_DIR_GRANTS = 8`, `MAX_DIR_LIST_ENTRIES = 256`, `MAX_DIR_REL_PATH_BYTES = 512`, `MAX_DIR_DEPTH = 16`, `MAX_DIR_LIST_BYTES = 64 KiB`).
- **Destino:** `--remote` (Debian/Xeon).

## Archivos tocados

- `crates/wasos-protocol/src/fs.rs` (0 deps externas, 0 `unsafe`): `DirHandle`, `FilePickKind`, `DirPickPoll`, `DirEntryKind`, `DirEntry`, `encode_dir_entries`/`decode_dir_entries`, cuotas `MAX_DIR_*` y métodos de carpeta en `FsBridge`.
- `crates/wasos-fs/Cargo.toml` y `Cargo.lock`: dependencia `libc = "0.2"` bajo `[target.'cfg(unix)'.dependencies]`.
- `crates/wasos-fs/src/unix_dir.rs` (nuevo): `open_dir_root_nofollow`, `open_subdir_nofollow`, `list_dir_confined`, `open_file_in_dir_confined` (con `O_NONBLOCK`, sin `O_TRUNC`), `write_pinned_file` y `fstat_file_safe`.
- `crates/wasos-fs/src/lib.rs`: `DirGrantSlot`/`DirGrantEntry`, `validate_dir_rel_path`, `inspect_native_dir_choice`, `grant_dir`, `grant_dir_verified`, `list_dir`, `open_file_in_dir`, `revoke_dir` (en cascada), `active_dir_grants` y limpieza en `close_session`/`clear_all`.
- `crates/wasos-display/src/sdl.rs`: `SDL_ShowOpenFolderDialog` y `SdlWindow::show_open_folder_dialog`.
- `crates/wasos-worker/src/abi/{validate,mod,fs}.rs`: 6 imports `fs_dir_*` en `wasos_v0`, estado `owned_dir_handles`/`pending_dir_pick_rights` y limpieza automática.
- `crates/wasos-worker/src/abi_ipc.rs` y `crates/wasos-worker/src/abi_child.rs`: opcodes `OP_BRIDGE_FS_DIR_*` (`0x0607`..`0x060C`) y `ChildFsBridge`.
- `crates/wasos-app/src/host/fs.rs`, `crates/wasos-app/src/wiring/{fs,abi}.rs`, `crates/wasos-app/src/desktop/{mod,loader}.rs`: despacho IPC v1, limpieza en caída/`SIGKILL`, invalidación por `NavGeneration` y apertura del diálogo nativo de carpetas según `FilePickKind`.
- `crates/wasos-fs/tests/dirs.rs` (nuevo), `crates/wasos-app/tests/{fs_abi,abi_process,removal}.rs`.
- `AI_CONTEXT.md`, `SECURITY.md`, `ROADMAP_CHECKLIST.md`.

## Hallazgo adversarial corregido durante el desarrollo

Al ejecutar `dir_traversal_symlink_hardlink_and_special_file_attack`, `openat` sobre una tubería con nombre (`mkfifo`) se bloqueó indefinidamente sin `O_NONBLOCK`. Se añadió `libc::O_NONBLOCK` en `open_file_in_dir_confined` (`crates/wasos-fs/src/unix_dir.rs`), tras lo cual `mkfifo` devuelve inmediatamente `FileError::EscapeDenied` sin colgarse.

## Comandos exactos y resultados (`--remote`)

1. `python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit 0.
2. `./dev --remote case wasos-fs dir_grant_list_open_read_write_roundtrip` → `ok` (`0.00s`).
3. `./dev --remote case wasos-fs dir_traversal_symlink_hardlink_and_special_file_attack` → `ok` (`0.00s`).
4. `./dev --remote case wasos-app abi_dir_pick_list_and_open_file_roundtrip --all-features` → `ok` (`0.06s`).
5. `./dev --remote case wasos-app abi_dir_privilege_escalation_and_lifecycle_attack --all-features` → `ok` (`0.05s`).
6. `./dev --remote case wasos-app abi_process_dir_pick_list_and_cleanup_on_crash --all-features` → `ok`.
7. `./dev --remote case wasos-app abi_process_dir_escape_and_airgap_isolation_attack --all-features` → `ok`.
8. `./dev --remote case wasos-app remove_fs --all-features` → `ok` (`102.03s`).
9. `cargo fmt && python3 scripts/gen-ai-context.py --check && ./dev --remote gate` → exit 0 (`6m50s`; `browser` 13/13, `deps-audit` 5/5, `fuzz` 3/3, `wasos-sdk` 2/2, workspace y doc-tests en verde, `sccache` 90.00 % hit rate).

## Ataques simulados y observaciones

- **Traversal y rutas malformadas:** `..`, `../secret.txt`, `sub/../../secret.txt`, `/etc/passwd`, `sub//ok.txt`, `./sub/ok.txt`, `sub/`, `sub\ok.txt`, `\0`, longitud > 512 B y profundidad > 16 → `FileError::EscapeDenied`.
- **Enlaces simbólicos:** archivo symlink, directorio symlink y carpeta raíz symlink → omitidos en listado y rechazados con `FileError::EscapeDenied`.
- **Hardlinks (`st_nlink > 1`):** rechazados en lectura y escritura sin truncar el destino (`secret.txt` intacto).
- **FIFO (`mkfifo`):** omitido en listado y rechazado inmediatamente sin bloquear gracias a `O_NONBLOCK`.
- **TOCTOU:** hardlink añadido tras abrir un archivo en escritura → `write` rechazado con `FileError::EscapeDenied` (contenido previo intacto); identidad `(dev, ino)` cambiada entre selección y concesión → `EscapeDenied`.
- **Escalada de privilegios y ciclo de vida ABI:** sin gesto (`-9`), `Export` (`-5`), reutilización de gesto (`-9`), apilar archivo+carpeta (`-11`), `Write` sobre carpeta `Read` (`-5`), puntero OOB (`-2`), propietario cruzado (`WrongOwner`), cambio de `NavGeneration` (`-7`) y revocación en cascada tras `fs_dir_close` (`-7`).
- **Aislamiento de subproceso (`20`) y `ESTANCO`:** crash (`unreachable`) en hijo revoca carpeta y archivo en el padre (`fs_active_dir_grants == 0`, `active_grants == 0`); traversal/symlink/hardlink/escritura rechazados por IPC v1 y `fetch` bloqueado en `EgressMode::Airgap` mientras se lee la carpeta local.

## Limitaciones y relevo

- Pendiente comprobación física interactiva del diálogo `SDL_ShowOpenFolderDialog` en escritorio local.
- En plataformas no Unix no hay `openat`/`O_NOFOLLOW` ni verificación `(dev, ino)`.
- **M40 (`DIR01`) cerrado.** No quedan IDs abiertos en `ROADMAP_CHECKLIST.md`.
