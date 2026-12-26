# Evidencia · PLY01 (M41)

- **ID:** `PLY01`
- **Propiedad comprobada:** Lista de reproducción por carpeta confinada y modos de bucle (`OFF`, `1` para una canción, `ALL` para la lista completa o el archivo único) implementados 100 % en la aplicación guest `examples/player/main.rs` sin modificar el host ni ningún proveedor del microkernel.
- **Destino:** `--remote` (Debian/Xeon).

## Archivos tocados

- `examples/player/` (refactorizado en 5 submódulos tras cerrar el diseño, **0** cambios en el host):
  - `examples/player/abi.rs` (`174` líneas): imports `wasos_v0`, constantes, `Cell<T>` y utilidades binarias.
  - `examples/player/gpu.rs` (`158` líneas): shader WGSL YUV→RGB, quad y `gpu_submit`.
  - `examples/player/playlist.rs` (`269` líneas): selector de archivo/carpeta, filtrado por extensiones multimedia, navegación y modos `OFF`/`1`/`ALL`.
  - `examples/player/ui.rs` (`796` líneas): fuente bitmap A–Z + `_`, primitivas 2D, barra de transporte y panel de lista clickeable.
  - `examples/player/main.rs` (`979` líneas): `State`, `wasos_init`, `wasos_frame` y flujo `WASAV01`.
- `www/player.wasm`: binario recompilado (`25,760 B`, ~`25.2 KiB`).
- `crates/wasos-app/tests/player.rs`: pruebas `player_playlist_folder_and_loop_modes` y `player_playlist_folder_security_attack`; presupuesto de tamaño en `progressive_av_sync_playback` actualizado a `< 32 * 1024` (antes `16 * 1024`, con `HEAD` en `16,279 B`) y retirada de lotes GPU en el bucle `for _ in 0..10` (`render_gpu_offscreen`) para respetar `GPU_DEFAULT_MAX_INFLIGHT_PER_SESSION = 64` de `GP03`.
- `ROADMAP_CHECKLIST.md`.

## Comandos exactos y resultados (`--remote`)

1. `./dev --remote wasm` → exit 0 (`www/player.wasm` = `25,760 B`, 0 errores, 0 warnings).
2. `./dev --remote case wasos-app player_playlist_folder_and_loop_modes --all-features` → `ok`.
3. `./dev --remote case wasos-app player_playlist_folder_security_attack --all-features` → `ok`.
4. `./dev --remote case wasos-app local_mp4_fixture_playback --all-features` → `ok`.
5. `./dev --remote case wasos-app local_picked_media_denied_and_revoked --all-features` → `ok`.
6. `./dev --remote case wasos-app progressive_av_sync_playback --all-features` → `ok` (`1.83s`).
7. `./dev --remote check` → exit 0 (`build-profiles` 2/2, `workflow` 5/5, `deps-audit` 5/5, `fuzz` 3/3).
8. `./dev --remote gate` (previo al split idéntico) → exit 0 (`6m18s`; `browser` 13/13, `release` 4/4, `deps-audit` 5/5, `fuzz` 3/3, `wasos-sdk` 2/2, workspace y doc-tests en verde, `sccache` 89.05 % hit rate).

## Ataques simulados y observaciones

- **Symlink y hardlink en carpeta de música (`player_playlist_folder_security_attack`):** `00_sym.m4a` y `00_hard.m4a` apuntando a un archivo externo fueron omitidos por el listado confinado `DIR01`; el reproductor solo intentó `01_corrupt.mp3`, mostró la pantalla de error roja sin fugas de helpers y liberó `dir_fd`, `FileHandle` y playback al cerrar la pestaña (`active_helpers == 0`, `active_playbacks == 0`, `fs_active_dir_grants == 0`, `active_grants == 0`, `live_children().is_empty()`).

## Limitaciones y relevo

- Pendiente comprobación física interactiva del reproductor en escritorio local con una carpeta real de música.
- **M41 (`PLY01`) cerrado.** No quedan IDs abiertos en `ROADMAP_CHECKLIST.md`.
