# Checklist activo de WasOS

**M46.1 y M46.2 cerradas (PERF03 y PERF04). M46.3 en curso por petición de rendimiento. Después M47, pendiente UX04.** Fases anteriores completadas: M46 (`THR01` cerrado), M45 (`SDK01` cerrado), M44 (`GP06` cerrado), M43 (`AOT01` cerrado), M42 (`RT01`, `RT02` cerrados), M41 (`PLY01` cerrado), M40 (`DIR01` cerrado), M39 (`AUD01` cerrado), M38 (`GP05` cerrado), M37 (`BG02` cerrado) y M36 (`KV03`, `AIR01`, `SRV01`, `DEV01`, `AIR02` cerrados). Los **212 cierres acumulados (Fase 0–M35)** están archivados en [ROADMAP_DONE.md](ROADMAP_DONE.md) con su evidencia y límites. `UX01` (segundo equipo limpio) ya está cerrado. Decisión humana de publicación separada en [docs/DECISION_PUBLICACION.md](docs/DECISION_PUBLICACION.md).

**Un ID por encargo.** Leer la fila y [su ficha de ejecución](docs/ENTREGAS.md) antes de editar. Solo se habilita el ID siguiente al registrar un cierre completo. Al terminar una fase, actualizar la fase activa y el siguiente ID en la cabecera y detenerse.

**Para continuar en otra sesión**

> Lee AGENTS.md. Implementa únicamente el primer ID abierto de la fase activa de ROADMAP_CHECKLIST.md. Consulta su ficha en docs/ENTREGAS.md y la evidencia del prerrequisito. Marca la fila en curso, prueba primero el fallo, aplica el cambio mínimo, ejecuta ambos casos, retiradas y puerta acumulativa. Actualiza SECURITY.md y la evidencia. Si algo falla, deja la fila abierta y documenta lo que queda. Termina con el siguiente ID y detente.

**Límites de laboratorio** · Usar módulos y muestras controlados. La prueba de publicación se hace en entornos de prueba autorizados. Mantener la restricción hasta completar la integración y la decisión humana de publicación. Mantener permisos, cuotas, revocación y contención de fallos desde el primer cambio.

[Histórico completado (212 IDs, Fase 0–M35)](ROADMAP_DONE.md) · [Revisión de los últimos cierres](docs/REVISION_M25_M26.md) · [Plan de vídeo local](docs/VIDEO_LOCAL.md) · [Registro de seguridad](SECURITY.md#registro-por-componente).

## Puerta de cada ID

Seguir [AGENTS.md](AGENTS.md) y el [manual](docs/DESARROLLO.md). Orden estricto de arriba abajo. Solo la primera fila abierta de la fase activa está habilitada. Marcarla «en curso» al comenzar la implementación. Las fases siguientes son propuestas ordenadas. Al terminar una fase, indicar la siguiente y detenerse. Antes de programar cada pieza, completar la ficha al pie si quedan decisiones o límites por fijar. Separar todo prerrequisito nuevo en una fila previa.

Cada fila indica alcance, propiedad y dos nombres de prueba previstos, primero válida y después adversarial. P = wasos-protocol, W = wasos-worker, A = wasos-app, D = wasos-display, Q = wasos-gpu, todos bajo `crates/`. Por defecto pruebas en A/tests con las features indicadas o `--all-features`. Para pruebas propias de un crate usar su paquete. Añadir solo tests, manifiestos, lockfile, mapa y evidencia necesarios. No modificar [decisiones abiertas](OPEN_QUESTIONS.md) durante la implementación.

Actualizar en cada ID el [registro por componente](SECURITY.md#registro-por-componente) junto a la evidencia. Anotar controles probados y riesgos pendientes con criterio de cierre. Esta actualización documental forma parte del alcance de la fila. Un fallo de aislamiento bloquea el ID.

1. Observar el fallo previo cuando sea viable. Ejecutar ambos filtros por separado y comprobar los nombres en la salida. Añadir pruebas de retirada de cada proveedor afectado en A/tests/removal.rs y arranque sin la feature. Ningún doble sustituye una comprobación física exigida por una fila.
2. Mantener un destino por encargo. Usar `./dev` por defecto o `./dev --remote` si se solicita. Escritorio y Nginx siempre locales. Regenerar `python3 scripts/gen-ai-context.py` tras cambios estructurales y verificar `python3 scripts/gen-ai-context.py --check`. Ejecutar `./dev gate` (formato, check, mapa, navegación y regresión del workspace) además de los casos específicos.
3. Enlazar `docs/evidence/ID.md` junto a la fila con propiedad, archivos, entorno, comandos exactos, casos, ataque y observación, resultados acumulados, límites y relevo. Si falta una prueba, hay filtros vacíos, ignorados, bloqueo, fallo o timeout, dejar abierto. Marcar [x] solo tras verificar toda la puerta. No empezar el siguiente ID en el mismo encargo.

## M30 · Pendiente físico

- [x] **UX01 · examples, www, A/tests, docs** *(cerrado: ensayo físico confirmado en segundo equipo limpio con todas las apps de examples/; pruebas automatizadas en verde)* Ensayar [la visión](VISION.md) desde proyecto vacío hasta apertura en un segundo equipo. `shared_app_two_machines` registra pasos, tiempos, dependencias, archivo elegido, persistencia consentida y cierre. `shared_app_file_network_attack` combina permisos de archivo y red y exige que un destino no autorizado no reciba datos. Repetir el caso mínimo sin manifiesto y sin proveedores opcionales. Registrar qué ocurre si la propia app tiene red autorizada. [Ficha](docs/ENTREGAS.md#ux01) · [Evidencia](docs/evidence/UX01.md)

## M36 · Modo estanco (anti-exfiltración) y servicios locales efímeros

- [x] **KV03 · wasos-storage, A/tests/storage.rs** Endurecer `wasos-storage` en Unix/Linux con descriptor de directorio raíz fijado (`openat`), `O_NOFOLLOW` a nivel de kernel en todas las aperturas de directorios y archivos, y rechazo de *hardlinks* (`st_nlink > 1`) sobre el descriptor abierto (`fstat`/`fstatat`) para eliminar carreras TOCTOU sin cambiar el contrato `wasos-protocol`. `storage_nofollow_openat_roundtrip` verifica escritura atómica, lectura, sobrescritura, borrado, reinicio y limpieza por origen vía `openat` + `O_NOFOLLOW`. `storage_symlink_and_hardlink_attack` rechaza *hardlinks* y *symlinks* (en raíz, subdirectorio de origen y archivo `.wst`, tanto al abrir como en caliente en `get`/`set`/`delete`/`clear_origin`) devolviendo `StorageError::SymlinkDenied` sin modificar el archivo externo. Retirar `storage`. [Evidencia](docs/evidence/KV03.md)
- [x] **AIR01 · P/src/{display,net}.rs, D, A/src/{host,desktop}/, A/tests/net.rs** Añadir un **switch de Modo Estanco (sin salida de datos)** visible en la barra confiable (`chrome`) por pestaña/sesión. Al activarlo, el host revoca y bloquea `fetch`, `ws` y navegación externa para esa sesión (incluso si la app ya tenía permisos de red o abre archivos locales confidenciales), respaldado por el namespace de red vacío (`CLONE_NEWNET`) de `wasos-abi-child`. `airgap_local_file_offline_work` comprueba que la app sigue funcionando sobre archivos locales elegidos con cero paquetes salientes. `airgap_exfiltration_attack` intenta enviar datos por `fetch`, `ws` y redirección de navegación con el switch activo y exige bloqueo total en el host. Retirar `net` y `https`. [Evidencia](docs/evidence/AIR01.md)
- [x] **SRV01 · P/src/net.rs, W, A/src/{host,wiring,desktop}/, A/tests/net.rs** Permitir **servicios locales efímeros en 1 clic (`127.0.0.1`) sin Docker**: mediante confirmación explícita en la barra confiable, el **host** enlaza estrictamente `127.0.0.1:<puerto>` (`>= 1024`) y reenvía conexiones TCP acotadas por IPC al hijo Wasm (el hijo nunca recibe red real ni `listen` directo). Cerrar la pestaña, navegar o activar **Modo Estanco** (`AIR01`) cierra el socket al instante. `local_port_loopback_roundtrip` verifica petición/respuesta desde un cliente local hacia la app Wasm y liberación del puerto al cerrar. `local_port_bind_escape_attack` rechaza `0.0.0.0`, puertos `< 1024`, falta de consentimiento y tráfico tras cierre o con `AIR01` activo. Retirar `net`. [Evidencia](docs/evidence/SRV01.md)
- [x] **DEV01 · examples/, www/, A/tests/** App `.wasm` de referencia de servicio de desarrollo efímero en 1 clic (p. ej. almacén/DB tipo SQLite/PGlite o servidor HTTP local en `127.0.0.1` con interfaz gráfica en vivo dentro de la misma pestaña y cero persistencia al cerrar, usando el perfil de cuotas `ABI04` si necesita memoria lineal ampliada). `ephemeral_dev_server_ui` verifica arranque, consulta/uso por `127.0.0.1`, inspección visual en la pestaña y limpieza al cerrar. `ephemeral_dev_server_isolation_attack` comprueba cero acceso a disco no consentido y cero salida externa. [Evidencia](docs/evidence/DEV01.md)
- [x] **AIR02 · P/src/{display,net}.rs, wasos-net, D, A/src/{host,wiring,desktop}/, A/tests/net.rs** Ampliar el selector de salida de red por pestaña a 3 estados (`RED OK` → `LOCAL` → `ESTANCO`, `Ctrl+E`). En `LOCAL` (`EgressMode::LoopbackOnly`), el host revoca y bloquea toda salida a internet (grants externos, `fetch`/`ws` no-`127.0.0.1`, `https_download` externo y navegación externa sin DNS), pero permite servicios locales efímeros `127.0.0.1:<puerto >= 1024>` y `fetch`/`ws` estrictamente hacia `127.0.0.1` (bajo la política de origen vigente). `ESTANCO` (`EgressMode::Airgap`) conserva el corte total incluido `127.0.0.1`. Pruebas: `loopback_only_server_and_local_fetch_ws` y `loopback_only_internet_exfiltration_attack`. Retirar `net` y `https`. [Evidencia](docs/evidence/AIR02.md)

## M37 · Ejecución explícita en segundo plano por pestaña

- [x] **BG02 · P/src/{display,shell}.rs, D, A/src/desktop/, A/tests/input.rs** Sustituir la excepción automática de segundo plano para servidores locales por un **switch explícito por pestaña (`PAUSA` / `FONDO`, `Ctrl+B`)** en la barra confiable (`chrome`) controlado exclusivamente por el host (`BackgroundTabScheduler`), con indicador `[FONDO]` en la pestaña y drenaje de audio en segundo plano. `background_pin_explicit_tab_execution` verifica que una pestaña fijada avanza y drena audio en segundo plano mientras otra está activa, y deja de avanzar al desactivarla. `background_pin_isolation_and_reset_attack` comprueba que una pestaña fijada no recibe entrada ni portapapeles sin foco/gesto, que un servidor local sin fijar sigue pausado en segundo plano y que `forget_tab`/`clear` limpian la fijación. Retirar `shell` e `input`. [Evidencia](docs/evidence/BG02.md)

## M38 · Guardia DRM multi-GPU para DMA-BUF

- [x] **GP05 · P/src/gpu.rs, Q, D, A/tests/gpu_window.rs** Verificar que la identidad DRM (`vendor_id`, `device_id`) del dispositivo EGL del host coincide con la del adaptador Vulkan de `--gpu-child` antes de importar un DMA-BUF (`eglCreateImageKHR`), evitando el `SIGABRT` (`amdgpu: CS rejected (-12)`) en equipos híbridos con fallback automático a `memfd` y 0 % de coste en el camino caliente (misma GPU). Pruebas: `gpu_window_dmabuf_compose` y `gpu_window_dmabuf_cross_gpu_rejected_attack`. Retirar `gpu` y `display`. [Evidencia](docs/evidence/GP05.md)

## M39 · Mezclador multi-pestaña en salida de audio

- [x] **AUD01 · crates/wasos-audio/src/system.rs** Sustituir la única cola FIFO compartida de `SystemAudioSink` por un mezclador con colas acotadas por `(SessionId, AudioStreamId)` (`MAX_STREAM_QUEUE_SAMPLES = 96_000`, `MAX_MIXER_STREAMS = 32`) que suma y limita a `[-1.0, 1.0]` en el callback de `cpal` y aísla el cierre de sesión/stream sin cortar ni retrasar el audio de otras pestañas. Pruebas: `audio_mixer_concurrent_tabs_sum_and_clamp` y `audio_mixer_session_isolation_and_quota_attack`. Retirar `audio`. [Evidencia](docs/evidence/AUD01.md)

## M40 · Acceso confinado a carpetas elegidas por el usuario

- [x] **DIR01 · P/src/fs.rs, wasos-fs, D, W, A/src/{host,wiring,desktop}/, A/tests/** Conceder acceso confinado a carpetas elegidas explícitamente mediante `SDL_ShowOpenFolderDialog` y `TurnActivation`, con descriptor `dir_fd` (`O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`), recorrido relativo `openat` (`O_NONBLOCK`, sin `O_TRUNC` en escritura), rechazo de enlaces simbólicos, *hardlinks* (`st_nlink > 1`) y archivos especiales (FIFO/socket/dispositivo), atenuación de derechos (`Read`/`Write`, nunca `Export`), revocación en cascada de `FileHandle` derivados y cuotas acotadas (`MAX_DIR_GRANTS`, `MAX_DIR_LIST_ENTRIES`, `MAX_DIR_REL_PATH_BYTES`, `MAX_DIR_DEPTH`). Pruebas: `dir_grant_list_open_read_write_roundtrip`, `dir_traversal_symlink_hardlink_and_special_file_attack`, `abi_dir_pick_list_and_open_file_roundtrip`, `abi_dir_privilege_escalation_and_lifecycle_attack`, `abi_process_dir_pick_list_and_cleanup_on_crash` y `abi_process_dir_escape_and_airgap_isolation_attack`. Retirar `fs`. [Evidencia](docs/evidence/DIR01.md)

## M41 · Lista de reproducción y bucle en player.wasm

- [x] **PLY01 · examples/player/main.rs, www/player.wasm, A/tests/player.rs** Añadir soporte de lista de reproducción por carpeta confinada (`fs_dir_pick_open`/`fs_dir_pick_poll`/`fs_dir_list`/`fs_dir_open_file`/`fs_dir_close`), navegación entre pistas (`N`/`B`/`|`/`>|`/clic en la lista), panel de lista de reproducción en audio y vídeo (`L`), y modos de repetición (`R` / botón `REP`: `OFF`, `1` para una canción, `ALL` para la lista completa o el archivo único), manteniendo compatibilidad con `--media-fixture`, `WASAV01` y archivos sueltos (`O`). Pruebas: `player_playlist_folder_and_loop_modes` y `player_playlist_folder_security_attack`. [Evidencia](docs/evidence/PLY01.md)

## M42 · Ejecución sin freno artificial y cuotas modernas (CPU, SIMD y RAM perezosa)

- [x] **RT01 · P/src/abi.rs, W/src/abi/, W/src/abi_child.rs, A/tests/{abi,abi_process}.rs** Sustituir el corte por fuel bajo como límite principal por interrupción por tiempo real (`epoch_interruption` de Wasmtime con ticker acotado en `wasos-abi-child` y coste nulo en reposo), habilitar SIMD 128-bit en `wasmtime::Config` y activar `memory_init_cow(true)` para consumo físico perezoso de páginas (nota: en Linux `wasos-abi-child` mantiene `memory_init_cow(false)` con *demand-paging* de `mmap` anónimo para no relajar `seccomp-bpf` ante `memfd_create`/`fcntl` hasta `AOT01`). `abi_epoch_simd_heavy_frame_completes` comprueba que un frame intensivo/SIMD que superaba los 20M de fuel completa limpio y sin penalización en reposo. `abi_epoch_infinite_loop_and_init_hang_attack` verifica que un bucle infinito en `wasos_init`, `(start ...)` o `wasos_frame` se corta por epoch/timeout sin bloquear al host ni a pestañas vecinas. Retirar `abi` y `worker-process`. [Evidencia](docs/evidence/RT01.md)
- [x] **RT02 · P/src/{abi,display}.rs, wasos-shell, W, D, A/src/{host,wiring,desktop}/, A/tests/{abi,abi_process,display}.rs** Elevar las cuotas por defecto (`AbiLimits::default()`: `64 MiB` de RAM lineal perezosa y `8 MiB` de `.wasm`, conservando `RLIMIT_*` y aislamiento), ampliar `DEFAULT_MAX_TABS` y `max_instances` hasta `32` pestañas, exponer el perfil pesado consentido (`256 MiB`–`1 GiB` RAM, `32 MiB` `.wasm`) desde la barra confiable cuando una pestaña alcanza su cuota, añadir diagnóstico claro del límite alcanzado y aplicar un presupuesto global multi-pestaña de RAM/VRAM que suspenda/descarte automáticamente el subproceso de las pestañas inactivas más antiguas (no fijadas en `[FONDO]`), conservando URL e historial para recargarlas al volver a activarlas. `abi_modern_defaults_and_heavy_profile_consent` verifica arranque con defaults modernos, hasta 32 pestañas y escalado consentido al perfil pesado. `abi_multi_tab_memory_exhaustion_and_unconsented_escalation_attack` contiene intentos de agotar RAM global con muchas pestañas (comprobando descarte automático sin tocar pestañas `[FONDO]` ni la activa) o escalar sin gesto del usuario sin afectar al host ni a otras pestañas. Retirar `abi`, `shell` y `display`. [Evidencia](docs/evidence/RT02.md)

## M43 · Arranque instantáneo con caché AOT verificada

- [x] **AOT01 · P/src/abi.rs, W/src/abi/, wasos-cache, A/src/{host,wiring}/, A/tests/abi_process.rs** Cachear artefactos compilados por Cranelift (`Module::serialize` / `deserialize`) indexados por `(BLAKE3(wasm), versión Wasmtime, arquitectura/flags)` en disco con cuota máxima y desalojo LRU, reduciendo la reapertura de módulos grandes (10–30 MiB) a milisegundos sin compartir memoria ni permisos entre orígenes. `abi_aot_cache_hit_and_fast_reopen` verifica acierto de caché y reducción real del tiempo de instanciación. `abi_aot_cache_tamper_version_mismatch_and_quota_attack` rechaza artefactos manipulados o incompatibles (recompilando de forma segura) y respeta la cuota máxima en disco. Retirar `cache` y `abi`. [Evidencia](docs/evidence/AOT01.md)

## M44 · Ruta GPU 3D para CAD y apps gráficas exigentes

- [x] **GP06 · P/src/gpu.rs, Q, W/src/abi/, sdk/wasos-sdk, A/tests/gpu.rs** Añadir soporte de depth buffer (Z-buffer), topología de líneas/wireframe y cuotas de VRAM ampliables por perfil con liberación garantizada al cerrar o suspender pestañas en segundo plano, habilitando CAD paramétrico 3D (tipo SolidCraft) y motores 3D fluidos en GPU. `gpu_3d_depth_buffer_and_wireframe_render` verifica oclusión correcta por profundidad y renderizado de aristas/líneas. `gpu_multi_tab_vram_quota_and_cleanup_attack` contiene intentos de desbordar VRAM entre múltiples pestañas y verifica liberación total tras cierre o crash. Retirar `gpu`. [Evidencia](docs/evidence/GP06.md)

## M45 · Ergonomía libre para portar apps (sin imponer UI kit)

- [x] **SDK01 · sdk/wasos-sdk/, sdk/template/, sdk/AGENTS.md, docs/GUIA_APPS.md** Optimizar `Canvas` en `wasos-sdk` (`copy_within`), añadir plantilla/ejemplo opcional de `no_std + alloc` (heap sobre memoria lineal para portar crates Rust/C existentes como `egui`, SQLite o kernels geométricos sin WASI) y actualizar `sdk/AGENTS.md` con las nuevas cuotas y diagnóstico sin imponer ningún toolkit gráfico. `sdk_alloc_and_fast_canvas_smoke` valida una app con `alloc` y `Canvas` rápido dentro de `wasos_v0` sin `unsafe` en la app. `sdk_forbidden_imports_and_oom_containment_attack` comprueba rechazo de imports WASI/ajenos y contención de un `alloc` desbocado dentro de la cuota de la pestaña. [Evidencia](docs/evidence/M45_SDK01.md)

## M46 · Multihilo acotado opcional dentro de una pestaña (`wasm-threads`)

- [x] **THR01 · P/src/abi.rs, W/src/{abi,abi_child}.rs, A/tests/abi_process.rs** Habilitar opcionalmente `wasm-threads` (`shared memory` + `atomics`) únicamente bajo el perfil pesado consentido, confinado dentro del subproceso `wasos-abi-child` con tope estricto de hilos por pestaña (`MAX_GUEST_THREADS`, `RLIMIT_NPROC`), pausa automática en segundo plano (salvo `[FONDO]`) y terminación limpia ante timeout, cierre o crash. `abi_wasm_threads_parallel_work_and_shutdown` verifica ejecución paralela real en memoria compartida y cierre sin hilos huérfanos. `abi_wasm_threads_fork_bomb_and_deadlock_attack` contiene intentos de crear hilos infinitos, deadlocks o fugas tras `SIGKILL`/timeout sin afectar al host ni a otras pestañas. Retirar `abi` y `worker-process`. [Evidencia](docs/evidence/THR01.md)

## M46.1 · Fluidez del escritorio

- [x] **PERF03 · A/src/desktop/{mod,tests}.rs, D/src/sdl.rs** Acotar la pausa tras dibujar al tiempo restante del refresco. Casos `desktop_refresh_budget` y `desktop_refresh_invalid_attack`. [Ficha](docs/ENTREGAS.md#perf03) · [Evidencia](docs/evidence/PERF03.md)

## M46.2 · Rendimiento concurrente

- [x] **PERF04 · A/src/{host,desktop,wiring}, A/tests/player.rs, wasos-{media,audio,gpu}/src** Desacoplar entrega de A/V, repartir trabajo de fondo y seleccionar GPU al inicializar. Casos `concurrent_playback_progress`, `concurrent_playback_revocation_attack` y `concurrent_egui_two_movies_and_music`. [Ficha](docs/ENTREGAS.md#perf04) · [Evidencia](docs/evidence/PERF04.md)

## M46.3 · Cadencia física

- [ ] **PERF05 en curso** · Medir índice solo, egui 3D sola y egui con dos películas 1080p y lista en FONDO a 60 Hz. Comparar FPS, tiempo p95 y máximo, cortes y RAM base antes y tras cerrar con el mismo perfil de compilación. Objetivo 60 FPS sin cortes. Evaluar apertura, búsquedas y almacenamiento lento, además del tiempo de un turno guest individual. Casos `desktop_pacing_deadlines`, `desktop_pacing_stall_attack` y `clipboard_update_coalesces_attack`. [Ficha](docs/ENTREGAS.md#perf05) · [Evidencia](docs/evidence/PERF05.md)

## M47 · Experiencia de escritorio, popups modales y barra de direcciones

- [x] **UX01 · P/src/display.rs, D/src/{chrome_rgba,sdl}.rs, A/src/desktop/mod.rs** Sustituir la barra amarilla de confirmaciones por un popup modal confiable centrado con backdrop oscurecido, botones clicables `[Aceptar]`/`[Cancelar]`, animación de entrada/micro-nudge y bloqueo estricto de input al guest. `ux01_confirm_modal_render_and_hit_test` y `ux01_confirm_modal_blocks_guest_and_preserves_chrome_attack`. [Evidencia](docs/evidence/UX01_UX03.md)
- [x] **UX02 · P/src/display.rs, D/src/{address,layout,sdl}.rs, A/src/desktop/mod.rs** Barra de direcciones con selección y arrastre de mouse, doble/triple clic, `Ctrl+A/C/X/V`, `Shift/Ctrl+Flechas`, caret vertical fino, scroll horizontal, `Ctrl+Tab`/`Ctrl+Shift+Tab`/`Alt+D` y cierre de pestaña con botón central. `ux02_address_editor_mouse_drag_selection_and_shortcuts` y `ux02_address_editor_unicode_and_oversize_paste_attack`. [Evidencia](docs/evidence/UX01_UX03.md)
- [x] **UX03 · D/src/{font,chrome_rgba,sdl}.rs, A/src/desktop/mod.rs** Rediseño visual del cromo sin dependencias externas nuevas: tipografía vectorial proporcional con antialiasing SDF y jerarquía de tamaños, botones redondeados con iconos vectoriales, estados hover/pressed/disabled, cursores SDL3, destello AOT `HIT`, alerta descartable `×` y tarjeta de error con botones clicables `[Reintentar]` / `[Cambiar a RED OK]`. `ux03_antialiased_font_icons_and_error_card_hits`. [Evidencia](docs/evidence/UX01_UX03.md)
- [ ] **UX04 · P/src/display.rs, D/src/sdl.rs, A/src/desktop/{mod,loader}.rs** Arrastrar y soltar archivos `.wasm` desde el gestor de archivos del sistema a la ventana de WasOS (`SDL_EVENT_DROP_FILE` -> `DisplayEvent::FileDropped`) para abrirlos en una pestaña aislada mediante `load_local_wasm` sin otorgar acceso a la carpeta de origen ni permitir rutas inválidas o no-`.wasm`. `ux04_drag_and_drop_local_wasm_opens_isolated_tab` y `ux04_drag_and_drop_non_wasm_and_dir_isolation_attack`.

## M48 · Portabilidad Windows sin mezclar código ni relajar fronteras

- [ ] **WIN01 · docs/SECURITY.md, docs/FRONTERAS_PLATAFORMA.md** Mapear las **fronteras de ataque** de cada crate con código dependiente del SO (`wasos-worker`, `wasos-media`, `wasos-gpu`, `wasos-fs`, `wasos-storage`, `wasos-cache`, `wasos-blocks`, `wasos-display`) y fijar la matriz de paridad Linux ↔ Windows (`seccomp-bpf`/namespaces ↔ Job Objects/Restricted Token/AppContainer, `memfd` sellado ↔ `CreateFileMapping`, `openat`/`O_NOFOLLOW`/`st_nlink` ↔ `CreateFileW`/reparse points/enlaces duros, `DMA-BUF` ↔ handle compartido o fallback). Prohibir cualquier reducción de garantías en Linux para encajar con Windows. `win01_platform_boundary_matrix_complete` y `win01_no_weakened_linux_guarantee_audit`.
- [ ] **WIN02 · wasos-{worker,media,gpu,fs,storage,cache,blocks}/src/sys/, wasos-media/helper/linux/** Separar el código dependiente del SO en módulos `src/sys/{mod,linux|unix}.rs` (y `wasos-media/helper/linux/`) detrás de contratos `pub(crate)` idénticos usando solo `#[cfg(...)]` en tiempo de compilación (sin `dyn Trait` ni ramas runtime), dejando la lógica común libre de syscalls y manteniendo el rendimiento y la superficie de ataque intactos en Linux. `win02_linux_sys_split_parity_and_perf` y `win02_no_cross_os_symbols_in_linux_build_attack`.
- [ ] **WIN03 · wasos-{worker,media,gpu,fs,storage,cache,blocks}/src/sys/windows.rs, Cargo.toml, wasos-media/helper/windows/** Implementar los backends `windows.rs` (y helper de vídeo de Windows) con `[target.'cfg(windows)'.dependencies]` estrictamente acotado y compilación verificada para Windows, sin añadir dependencias ni syscalls al binario de Linux. `win03_windows_target_build_and_smoke` y `win03_windows_sandbox_and_fs_boundary_enforcement`.
- [ ] **WIN04 · A/tests/, crates/*/tests/ (Linux y Windows)** Verificar paridad funcional y de seguridad con **múltiples pruebas en ambas plataformas** (válidas y adversariales): aislamiento de procesos worker, bloqueo de red/Airgap, escape de rutas (symlinks, *reparse points*, *hardlinks*, archivos especiales), cuotas de RAM/VRAM/hilos, aislamiento entre pestañas, cierre/crash limpio y reproducción multimedia. Ningún ID de soporte Windows se considera cerrado si falla o se omite alguna frontera en cualquiera de los dos SO. `win04_dual_platform_security_suite_linux` y `win04_dual_platform_security_suite_windows`.

## M49 · Inferencia LLM local (BYOM) mediante helper nativo confinado

- [ ] **LLM01 · P/src/llm.rs, P/src/abi.rs, wasos-llm (contrato y stub)** Definir el contrato mínimo `llm_*` en `wasos-protocol` (`llm_load_model`, `llm_generate_start`, `llm_generate_poll`, `llm_cancel`, `llm_close`) desacoplado de `llama.cpp`, operando exclusivamente sobre un `FileHandle` read-only elegido por el usuario (sin rutas crudas desde el guest), con cuotas de contexto/tokens/tiempo y retirada limpia cuando no existe el proveedor `llm`. `llm01_contract_roundtrip_and_streaming` y `llm01_missing_owner_raw_path_and_quota_attack`. Retirar `llm`.
- [ ] **LLM02 · crates/wasos-llm/, crates/wasos-llm/helper/ (proceso auxiliar `llama.cpp` CPU/Vulkan)** Implementar `wasos-llm-helper` como subproceso nativo desechable (mismo patrón que `wasos-media-helper`), recibiendo únicamente el descriptor read-only del `.gguf` (`O_NOFOLLOW`), ejecutando en namespace sin red (`CLONE_NEWNET` en Linux; equivalente en Windows bajo M48), con `mmap`/offload nativo (sin límite de 4 GiB de `wasm32`), streaming de tokens por IPC, cancelación y liberación garantizada de RAM/VRAM al cerrar la pestaña o ante crash. Mantener CUDA/ROCm como backend opcional bajo demanda para no inflar el instalador base. `llm02_helper_loads_gguf_and_streams_tokens` y `llm02_helper_no_network_no_fs_escape_and_crash_cleanup_attack`. Retirar `llm`.
- [ ] **LLM03 · examples/chat/, www/chat.wasm, A/tests/** App `chat.wasm` minimalista (~30–50 KB) que permita elegir un `.gguf` local (descargado de Hugging Face o propio) con el selector nativo, conversar con streaming de tokens y funcionar íntegramente en modo **`ESTANCO`** (`AIR01`) con 0 bytes salientes y cero instalación de Python/Ollama/llama.cpp. `llm03_chat_wasm_pick_gguf_and_stream_in_airgap` y `llm03_chat_wasm_exfiltration_and_unconsented_file_attack`.

## Piezas en espera

Estas propuestas no son IDs habilitados. Al activarlas, convertir cada paso en una fila con ficha, casos y retirada. No se resuelven aquí las [preguntas de diseño](OPEN_QUESTIONS.md).

### Rendimiento después de PERF04

- **PERF06** · Evaluar VAAPI y NVDEC en un servicio aislado. No otorgar acceso al controlador al lector multimedia. Antes de habilitar, probar perfiles incompatibles, cuotas, cancelación, cambio de generación, identidad DRM y retorno al software ante fallo. La selección de adaptador de PERF04 solo afecta al dibujo y se realiza al crear el dispositivo.

### Caché · ampliar solo ante una necesidad observada

Usar los resultados de C06 y MED06 antes de elegir presupuestos. No reservar 1 GiB ni dividirlo por categorías de antemano. Mantener las concesiones explícitas entre orígenes. Ninguna limpieza automática debe borrar partidas, documentos o preferencias.

| Señal para retomar la propuesta | Qué evaluar |
|---|---|
| Se activa la caché persistente del escritorio | Presupuesto global configurable y reserva de espacio libre. Probar disco casi lleno, reinicio y borrado selectivo antes de activarla por defecto. |
| El vídeo largo aumenta la memoria con la duración | Medir las colas de MED06 y probar un búfer circular si hace falta. Verificar que buscar o cerrar libera los datos pendientes. |
| Varias apps descargan módulos idénticos de tamaño significativo | Medir primero los bytes repetidos. Evaluar bibliotecas Wasm versionadas y deduplicación por contenido sin revelar visitas ni compartir permisos o memoria entre orígenes. |
| La compilación domina el tiempo de reapertura | Medir la caché de código compilado de Wasmtime, con cuota e invalidación por versión, configuración y arquitectura. |
| Los usuarios necesitan controlar qué queda en el equipo | Panel de uso y limpieza por origen, modo privado sin persistencia y conservación explícita para uso sin conexión. Probar que limpiar caché respeta los datos guardados. |

### Formatos adicionales

WebM (VP9 + Opus) y MP3 ya se añadieron de forma inicial al contrato (`wasos-protocol/src/media.rs`) y al auxiliar `wasos-media-helper` (pendiente ampliar pruebas de sincronización/corrupción/límites y su aislamiento en `BR08` / `FZ01`). Cada nueva combinación debe demostrar apertura, sincronización, rechazo de datos corruptos, límites y mantenimiento de dependencias.

Ya implementado como capacidad de plataforma: `media_video_planes` en `wasos_v0` expone handles GPU opacos de solo lectura `(y, u, v)` para que cualquier app componga uno o varios vídeos dentro de su propio `gpu_submit` (verificado con `multi_video_gpu_planes_independent_layout` y `media_video_planes_readonly_and_ownership_attack`).

### Experimentos independientes

| Prioridad al revisar | Demostración | Motivo para detener o revisar |
|---|---|---|
| Compatibilidad HTML opcional (auxiliar desechable) | Proceso auxiliar nativo opcional (p. ej. Servo o WebKit headless) separado del host, como `wasos-media-helper`, que devuelve frames RGBA sin añadir un motor HTML al binario base. | Aumenta excesivamente el peso base, el mantenimiento de seguridad o comparte autoridad con el host. |
| Accesibilidad | Probar teclado, foco, zoom y lector de pantalla con usuarios sobre artículo, enlace y gráfica. Incluir la barra del host. | El contenido suplanta la barra, atrapa el foco o exige un toolkit único. |
| Metadatos públicos | Lector independiente recupera dos artículos por ruta sin ejecutar Wasm. Mantener opcional y separado de permisos. | Filtra rutas locales, estado privado o secretos. |
| Interoperabilidad | Dos lenguajes, uno sin SDK, realizan la misma operación. Comparar core y componentes, WIT y perfiles WASI. | Import incompatible sin diagnóstico o autoridad ambiental adicional. |
| Transporte | Medir una limitación reproducible del transporte actual antes de evaluar HTTP/2 o QUIC mediante adaptador. | Cambia identidad, controles de destino o cancelación. Descartar por ahora `wasos://` mientras baste una URL HTTPS. |

### Carga continua, cuotas para apps pesadas y rebobinado

Estas tres piezas se activarán cuando exista un caso pesado real que permita medir el rendimiento antes de fijar nuevos límites por defecto.

| Pieza | Señal para activarla | Qué evaluar |
|---|---|---|
| Cuotas ampliables para apps/juegos pesados | Aparece una app o juego que supera los defaults actuales (`8 MiB` de RAM lineal en `wasos-protocol/src/abi.rs`, `32 MiB`/`128 MiB` de VRAM en `wasos-protocol/src/gpu.rs`, `8 MiB` de caché de bloques por origen en `wasos-protocol/src/blocks.rs`). | Perfiles de cuota aprobados por el usuario, caché LRU en disco y medición real de RAM, VRAM y FPS/p99 antes de subir los defaults. |
| Carga continua (*streaming*) por rangos y sectores | Activos pesados (> decenas de MiB) servidos fuera del `.wasm`. | Streaming por rangos con `resource_read_start`/`resource_read_poll`/`resource_read_cancel`, subida a GPU liberando RAM lineal del guest, cancelación al cambiar de sector y pruebas de rendimiento (tiempo de arranque, latencia de frame y liberación al cerrar). |
| Rebobinado y bifurcación determinista (*Time-Travel*) | Se activa la capacidad explorada en [IDEAS.md](IDEAS.md) (ideas 2, 6, 7 y 8). | Canonicalización de `NaN`, snapshots periódicos o incrementales (páginas sucias para apps con mucha RAM) + log acotado de `(dt_ms, AbiEvent)` y rehidratación explícita de GPU/audio/red, garantizando que ningún snapshot transporte permisos ni `VerifiedOrigin`. |

## Plantilla para activar una pieza

- **ID y objetivo observable** · Dependencias verificadas, escenario de usuario y criterio cuantitativo si procede.
- **Alcance y contrato** · Rutas permitidas, formato, versión, errores, compatibilidad y comportamiento sin proveedor. Identificar qué detalle del proveedor puede cambiar sin tocar la app y qué prueba lo verifica.
- **Autoridad y presupuesto** · Titular, recurso, consentimiento, límites por operación, sesión y globales.
- **Cancelación y retirada** · Navegación, pérdida de foco, timeout, cierre, caída y eliminación física.
- **Seguridad por componente** · Amenaza, defensa actual, prueba, riesgo residual, alcance permitido e ID de endurecimiento.
- **Pruebas y evidencia** · Paquete, features, nombres de caso válido y adversarial, observación esperada, retirada, destino, comandos de puerta, enlace y relevo.
