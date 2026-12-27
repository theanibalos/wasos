# Checklist activo de WasOS

Trabajar en la primera fila abierta. Consultar [AGENTS.md](AGENTS.md) para el flujo y [la ficha del ID](docs/ENTREGAS.md) cuando exista.

**Límites de laboratorio** · Usar módulos y muestras controlados. La prueba de publicación se hace en entornos de prueba autorizados. Mantener la restricción hasta completar la integración y la decisión humana de publicación. Mantener permisos, cuotas, revocación y contención de fallos desde el primer cambio.

[Plan de vídeo local](docs/VIDEO_LOCAL.md) · [Portabilidad (Windows y Android)](docs/PORTABILIDAD.md) · [Registro de seguridad](SECURITY.md#registro-por-componente).

P = wasos-protocol, W = wasos-worker, A = wasos-app, D = wasos-display, Q = wasos-gpu, todos bajo `crates/`.

## Beta pública · Aplicaciones desconocidas en Linux x86_64

Prioridad sobre nuevas funciones hasta cerrar REL06. Limitar la candidatura a `linux-x86_64-third-party-v1` según la [decisión de publicación](docs/DECISION_PUBLICACION.md). Los nombres de pruebas nuevas son propuestas.

- [ ] **BUILD04 · Aislar compilaciones de navegación**. Reproducir la [incidencia](docs/INFORME_SEGURIDAD.md#incidencia-pendiente-de-reproducibilidad) en Debian. Comparar la huella de `CARGO_BIN_EXE_wasos-app` antes y después de `nav_feature`. Aislar los `cargo run` de `A/tests/nav.rs` y verificar que se conserva el ejecutable completo, incluso al compilar sin features. Mantener las aserciones de `release_desktop_profile` y `release_desktop_override_rejected`.
- [ ] **BUILD05 · Regresión conjunta**. Tras BUILD04, incluir ambas suites juntas en `scripts/build-workflow.sh`. Verificar en `scripts/test-dev.py` que la puerta ejecuta ambas y propaga un fallo. Ejecutar `./dev --remote case wasos-app _ --test nav --test release --all-features` (3 + 4 casos actuales) y publicación aislada (4).
- [ ] **REL03 · Artefactos de distribución**. Sobre el paquete final, registrar versiones y huellas de escritorio y auxiliares. Verificar el perfil real de [REL02](docs/evidence/REL02.md) y detectar sustituciones antes de distribuir (`release_package_profile`, `release_package_tampered`).
- [ ] **REL04 · Compatibilidad entre binarios**. Probar el conjunto de REL03 y mezclar versiones incompatibles. Rechazar el auxiliar ausente o incompatible antes de entregar datos del guest, sin recurrir a ejecución local (`release_helpers_compatible`, `release_helpers_mismatch`).
- [ ] **REL05 · Instalación y recuperación**. En Linux limpio, instalar, actualizar desde la versión anterior e interrumpir la actualización. Verificar que se puede recuperar un conjunto compatible de REL04 y conservar los datos (`release_clean_upgrade`, `release_interrupted_recovery`).
- [ ] **DEP03 · Avisos en CI**. Automatizar la sincronización de RustSec y avisos nativos con `scripts/sync-deps-advisories.py`. Verificar con `scripts/check-release-gate.py` una base vigente y el bloqueo por base caducada, cobertura incompleta o aviso aplicable.
- [ ] **REL06 · Validar la candidata beta**. Reunir BUILD04–05, REL03–05 y DEP03 para la misma revisión. Ejecutar `./dev --remote gate` con navegación y publicación juntas y ABI completa (55 casos actuales). Exigir todos los casos requeridos, sin omisiones. Registrar huellas del paquete probado, riesgos aceptados y revisión humana antes de distribuir.

## Estable · Validaciones tras REL06

- [ ] **PERF05 · reanudar tras la beta** · Medir índice solo, egui 3D sola y egui con dos películas 1080p y lista en FONDO a 60 Hz. Comparar FPS, tiempo p95 y máximo, cortes y RAM base antes y tras cerrar con el mismo perfil de compilación. Objetivo 60 FPS sin cortes. Evaluar apertura, búsquedas y almacenamiento lento, además del tiempo de un turno guest individual. Casos `desktop_pacing_deadlines`, `desktop_pacing_stall_attack` y `clipboard_update_coalesces_attack`. [Ficha](docs/ENTREGAS.md#perf05) · [Evidencia](docs/evidence/PERF05.md)
- [ ] **GP09 · GPU física**. Probar Intel y ampliar NVIDIA. Registrar equipo, controlador, transporte, recuperación ante caída del hijo y progreso de otra sesión. Comparar con AMD y documentar los límites del controlador.
- [ ] **FZ02 · Fuzzing prolongado**. Definir duración y cobertura objetivo antes de ejecutar campañas aisladas con sanitizadores. Conservar corpus, cobertura y regresiones reproducibles para cada fallo. Resolver los fallos de seguridad antes del cierre.
- [ ] **STAB01 · Resistencia**. Ejecutar sesiones de 24–72 h con carga normal, cierres y reinicios de auxiliares. Medir progreso de sesiones sanas y registrar bloqueos o caídas.
- [ ] **STAB02 · Liberación de recursos**. Comparar RAM, VRAM, procesos y descriptores con la línea base tras ciclos de apertura, cierre y caída. Fijar tolerancias antes de medir y descartar crecimiento sostenido o procesos huérfanos.
- [ ] **REL07 · Firma e integridad**. Verificar el paquete firmado antes de instalar. Rechazar firma ausente, clave ajena o contenido alterado sin modificar la instalación.
- [ ] **REL08 · Actualización atómica**. Ampliar REL05 con paquetes verificados por REL07. Interrumpir cada fase y comprobar que el arranque usa la versión anterior o la nueva completa, sin mezclar binarios ni requerir reparación manual.
- [ ] **REL09 · Compatibilidad Linux**. Definir distribuciones y versiones soportadas. Repetir REL03–05 y REL07–08 en instalaciones limpias de cada una y verificar el rechazo seguro cuando falta aislamiento.
- [ ] **STAB03 · Respuesta a vulnerabilidades**. Documentar canal privado, responsables, clasificación, corrección y aviso. Ensayar el procedimiento con un informe simulado hasta la entrega corregida.
- [ ] **STAB04 · Auditoría independiente**. Revisar aislamiento del host, permisos, IPC y auxiliares. Registrar alcance, hallazgos, correcciones verificadas y riesgos residuales con responsable.
- [ ] **REL10 · Validar la estable**. Exigir todas las validaciones anteriores de esta fase, repetir la puerta de REL06 sobre la candidata firmada y registrar la decisión humana para la matriz soportada.

## M49 · Inferencia LLM local (BYOM) mediante helper nativo confinado

En espera hasta REL06. LLM01–03 quedan fuera de los requisitos de publicación.

- [ ] **LLM01 · P/src/llm.rs, P/src/abi.rs, wasos-llm (contrato y stub)** Definir el contrato mínimo `llm_*` en `wasos-protocol` (`llm_load_model`, `llm_generate_start`, `llm_generate_poll`, `llm_cancel`, `llm_close`) desacoplado de `llama.cpp`, operando exclusivamente sobre un `FileHandle` read-only elegido por el usuario (sin rutas crudas desde el guest), con cuotas de contexto/tokens/tiempo y retirada limpia cuando no existe el proveedor `llm`. `llm01_contract_roundtrip_and_streaming` y `llm01_missing_owner_raw_path_and_quota_attack`. Retirar `llm`.
- [ ] **LLM02 · crates/wasos-llm/, crates/wasos-llm/helper/ (proceso auxiliar `llama.cpp` CPU/Vulkan)** Implementar `wasos-llm-helper` como subproceso nativo desechable (mismo patrón que `wasos-media-helper`), recibiendo únicamente el descriptor read-only del `.gguf` (`O_NOFOLLOW`), ejecutando en namespace sin red (`CLONE_NEWNET` en Linux; equivalente en otras plataformas según [docs/PORTABILIDAD.md](docs/PORTABILIDAD.md)), con `mmap`/offload nativo (sin límite de 4 GiB de `wasm32`), streaming de tokens por IPC, cancelación y liberación garantizada de RAM/VRAM al cerrar la pestaña o ante crash. Mantener CUDA/ROCm como backend opcional bajo demanda para no inflar el instalador base. `llm02_helper_loads_gguf_and_streams_tokens` y `llm02_helper_no_network_no_fs_escape_and_crash_cleanup_attack`. Retirar `llm`.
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
