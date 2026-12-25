# Checklist activo de WasOS

**M35 completada · Todos los IDs técnicos cerrados (REL02, GP03A, PERF02, GP04, DEP02, SDK02 y OS05 físico).** M31–M35 en verde (`./dev --remote gate`). Único bloqueo físico abierto: UX01 (M30, sin segundo equipo). Decisión humana de publicación separada en [docs/DECISION_PUBLICACION.md](docs/DECISION_PUBLICACION.md). Los [178 cierres acumulados (Fase 0–M30)](ROADMAP_DONE.md) conservan su evidencia y límites.

**Un ID por encargo.** Leer la fila y [su ficha de ejecución](docs/ENTREGAS.md) antes de editar. Solo se habilita el ID siguiente al registrar un cierre completo. Al terminar una fase, actualizar la fase activa y el siguiente ID en la cabecera y detenerse.

**Para continuar en otra sesión**

> Lee AGENTS.md. Implementa únicamente el primer ID abierto de la fase activa de ROADMAP_CHECKLIST.md. Consulta su ficha en docs/ENTREGAS.md y la evidencia del prerrequisito. Marca la fila en curso, prueba primero el fallo, aplica el cambio mínimo, ejecuta ambos casos, retiradas y puerta acumulativa. Actualiza SECURITY.md y la evidencia. Si algo falla, deja la fila abierta y documenta lo que queda. Termina con el siguiente ID y detente.

**Límites de laboratorio** · Usar módulos y muestras controlados. La prueba de publicación se hace en entornos de prueba autorizados. Mantener la restricción hasta completar la integración y la decisión humana de publicación. Mantener permisos, cuotas, revocación y contención de fallos desde el primer cambio.

[Histórico completado (178 IDs)](ROADMAP_DONE.md) · [Revisión de los últimos cierres](docs/REVISION_M25_M26.md) · [Plan de vídeo local](docs/VIDEO_LOCAL.md) · [Registro de seguridad](SECURITY.md#registro-por-componente).

## Puerta de cada ID

Seguir [AGENTS.md](AGENTS.md) y el [manual](docs/DESARROLLO.md). Orden estricto de arriba abajo. Solo la primera fila abierta de la fase activa está habilitada. Marcarla «en curso» al comenzar la implementación. Las fases siguientes son propuestas ordenadas. Al terminar una fase, indicar la siguiente y detenerse. Antes de programar cada pieza, completar la ficha al pie si quedan decisiones o límites por fijar. Separar todo prerrequisito nuevo en una fila previa.

Cada fila indica alcance, propiedad y dos nombres de prueba previstos, primero válida y después adversarial. P = wasos-protocol, W = wasos-worker, A = wasos-app, D = wasos-display, Q = wasos-gpu, todos bajo `crates/`. Por defecto pruebas en A/tests con las features indicadas o `--all-features`. Para pruebas propias de un crate usar su paquete. Añadir solo tests, manifiestos, lockfile, mapa y evidencia necesarios. No modificar [decisiones abiertas](OPEN_QUESTIONS.md) durante la implementación.

Actualizar en cada ID el [registro por componente](SECURITY.md#registro-por-componente) junto a la evidencia. Anotar controles probados y riesgos pendientes con criterio de cierre. Esta actualización documental forma parte del alcance de la fila. Un fallo de aislamiento bloquea el ID.

1. Observar el fallo previo cuando sea viable. Ejecutar ambos filtros por separado y comprobar los nombres en la salida. Añadir pruebas de retirada de cada proveedor afectado en A/tests/removal.rs y arranque sin la feature. Ningún doble sustituye una comprobación física exigida por una fila.
2. Mantener un destino por encargo. Usar `./dev` por defecto o `./dev --remote` si se solicita. Escritorio y Nginx siempre locales. Regenerar `python3 scripts/gen-ai-context.py` tras cambios estructurales y verificar `python3 scripts/gen-ai-context.py --check`. Ejecutar `./dev gate` (formato, check, mapa, navegación y regresión del workspace) además de los casos específicos.
3. Enlazar `docs/evidence/ID.md` junto a la fila con propiedad, archivos, entorno, comandos exactos, casos, ataque y observación, resultados acumulados, límites y relevo. Si falta una prueba, hay filtros vacíos, ignorados, bloqueo, fallo o timeout, dejar abierto. Marcar [x] solo tras verificar toda la puerta. No empezar el siguiente ID en el mismo encargo.

## M29 · Pendiente físico

- [x] **OS05 · D, A/src/desktop.rs, P/src/display.rs** Detectar conexión, desconexión y polling SDL3 con índices y ejes de IS02. `desktop_gamepad_hotplug` observa mando físico en la pestaña activa. `desktop_gamepad_activation_attack` comprueba que no activa navegación, archivos ni portapapeles y que no deja botones pulsados. Retirar input y display. [Ficha](docs/ENTREGAS.md#os05) · [Evidencia](docs/evidence/OS05.md)

## M30 · Pendiente antes de M31

- [ ] **UX01 · examples, www, A/tests, docs** *(bloqueado físicamente: sin segundo equipo físico; pruebas automatizadas en verde)* Ensayar [la visión](VISION.md) desde proyecto vacío hasta apertura en un segundo equipo. `shared_app_two_machines` registra pasos, tiempos, dependencias, archivo elegido, persistencia consentida y cierre. `shared_app_file_network_attack` combina permisos de archivo y red y exige que un destino no autorizado no reciba datos. Repetir el caso mínimo sin manifiesto y sin proveedores opcionales. Registrar qué ocurre si la propia app tiene red autorizada. [Ficha](docs/ENTREGAS.md#ux01) · [Evidencia](docs/evidence/UX01.md)
- [x] **MED08 · wasos-media, P/src/media.rs, A/src/host/media.rs, A/tests/player.rs** Habilitar reproducción de vídeo 4K (`3840×2160`, ~11,9 MiB/frame YUV420p) antes del endurecimiento M31. Sustituir o ampliar los topes actuales de laboratorio (`MEDIA_FIXTURE_HELPER_MAX_PAYLOAD = 2 MiB` y `MEDIA_PLAYBACK_MAX_PENDING_VIDEO_BYTES = 8 MiB`) mediante transporte acotado por memoria compartida (`memfd`/shm) entre auxiliar y host, añadir códecs HEVC (H.265) y AV1 en `wasos-media-helper`, y soportar decodificación por hardware (VA-API / NVDEC / Vulkan Video) con *fallback* por CPU. `media_4k_playback` comprueba apertura, sincronización A/V, resolución y liberación tras cierre. `media_4k_oversize_attack` rechaza frames sobre el límite de contrato y corrupción sin agotar memoria. Repetir `remove_media`. [Evidencia](docs/evidence/MED08.md)

## M31 · Autoridad y transporte entre padre e hijo

**Contrato común IPC** · Extender el canal de [abi_child.rs](crates/wasos-worker/src/abi_child.rs) para atender llamadas durante init y frame. El padre conoce al emisor por el canal y vuelve a comprobar vigencia antes de cada efecto. Nunca confiar en un origen, foco, gesto, puntero o identificador de sesión aportado por el hijo. Conservar el límite exterior de 8 MiB y aplicar además topes por operación, bytes acumulados y número de llamadas por turno. Acotar también memoria y colas globales. Cerrar y recoger al hijo ante error fatal, sin bloquear otra pestaña. Retirada común `remove_abi`.

- [x] **IPC01 · W** Definir versión, clase, correlación, longitudes y errores tipados, separando control de datos grandes. `abi_rpc_roundtrip` verifica vectores fijos de solicitud y respuesta. `abi_rpc_malformed_attack` rechaza versión, tamaño, truncado y bytes sobrantes antes de reservar según datos no fiables. [Ficha](docs/ENTREGAS.md#ipc01) · [Evidencia](docs/evidence/IPC01.md)
- [x] **IPC02 · W** Cubrir escritura, lectura y cierre con un plazo absoluto. Hoy `exchange` escribe antes de `recv_timeout`. `abi_rpc_deadline_progress` mantiene otra instancia operativa. `abi_rpc_stalled_pipe_attack` deja de leer o envía fragmentos y exige fin acotado, PID recogido e hilos liberados. [Ficha](docs/ENTREGAS.md#ipc02) · [Evidencia](docs/evidence/IPC02.md)
- [x] **IPC03 · W, A/src/host y wiring de ABI** Despachar llamadas correlacionadas durante spawn y step con un puente de prueba. `abi_rpc_init_frame_destroy` observa respuesta única, ausencia tipada y limpieza. `abi_rpc_replay_flood_attack` niega duplicados, respuestas de otra instancia y exceso acumulado sin reiniciar el plazo. [Ficha](docs/ENTREGAS.md#ipc03) · [Evidencia](docs/evidence/IPC03.md)
- [x] **IPC04 · A, W** Consumir en el padre una activación de ratón o teclado por frame y sesión, compartida entre navegación, selector y portapapeles. `abi_parent_activation_once` observa un efecto. `abi_child_forged_gesture_attack` simula un hijo que inventa gesto, reutiliza turno o pierde foco y verifica cero efectos. [Ficha](docs/ENTREGAS.md#ipc04) · [Evidencia](docs/evidence/IPC04.md)
- [x] **DEP01 · scripts, CI, SECURITY.md** Inventariar Cargo.lock y dependencias nativas, fijar frecuencia en cada cambio de dependencias y semanal, responsable y caducidad de excepciones. `audit_clean_lock` produce informe fechado. `audit_stale_or_flagged_fixture` bloquea base caducada o aviso pendiente en fixture. Probar retirada del control sin afectar Cargo. [Ficha](docs/ENTREGAS.md#dep01) · [Evidencia](docs/evidence/DEP01.md)
- [x] **TLS01 · wasos-https** Resolver los cuatro usos obsoletos de `ring::default_provider` en cliente, servidor, soporte de tests y WS sin silenciar warnings. Reutilizar `https_tls_download` y `https_tls_reject`, añadir regresión WS y `remove_https`. Exigir compilación limpia de esos avisos. [Ficha](docs/ENTREGAS.md#tls01) · [Evidencia](docs/evidence/TLS01.md)
- [x] **FZ01 · scripts, CI, arnés externo a producción** Corpus mínimo de IPC, ABI, manifiesto, URLs, WS, MP4, H.264 y AAC. Prueba corta en cada cambio y campaña nocturna acotada con artefactos reproducibles. `fuzz_seed_replay` reproduce semillas. `fuzz_failure_capture` detecta fallo sintético y conserva entrada mínima. Retirar arnés sin cambiar el binario. Convertir cada hallazgo en regresión. [Ficha](docs/ENTREGAS.md#fz01) · [Evidencia](docs/evidence/FZ01.md)

### Paridad de puentes y escritorio por defecto

Cada fila de puente toca W/src/{abi,abi_child}.rs y A/src/{host,wiring}/abi.rs, más el adaptador del dominio si resulta imprescindible. Ejecutar el mismo módulo local de referencia y en hijo real. Comparar resultado, error sin proveedor, cuotas y limpieza tras trap, navegación, cierre y caída. Conservar firmas existentes. Verificar `remove_abi` y cada retirada indicada.

- [x] **BR01 · resources** `child_verified_resource_read` monta y lee un rango verificado. `child_resource_stale_attack` cancela y rechaza raíz alterada o petición antigua. Retirar blocks. [Ficha](docs/ENTREGAS.md#br01) · [Evidencia](docs/evidence/M31.md)
- [x] **BR02 · audio** `child_pcm_clock_mute` comprueba PCM, reloj y silencio por pestaña. `child_pcm_overflow_attack` prueba saturación, stream ajeno y cierre con datos pendientes. Retirar audio. [Ficha](docs/ENTREGAS.md#br02) · [Evidencia](docs/evidence/M31.md)
- [x] **BR03 · fetch** `child_fetch_granted` cubre inicio, sondeo y cancelación. `child_fetch_destination_attack` bloquea destino privado, concesión caducada y respuesta tardía. Retirar net y https. [Ficha](docs/ENTREGAS.md#br03) · [Evidencia](docs/evidence/M31.md)
- [x] **BR04 · ws** `child_ws_echo_close` prueba intercambio y cierre. `child_ws_queue_attack` comprueba límites RX/TX, canal ajeno y liberación al navegar. Retirar net y https. [Ficha](docs/ENTREGAS.md#br04) · [Evidencia](docs/evidence/M31.md)
- [x] **BR05 · fs** `child_file_grant_cycle` usa selector inyectado y token opaco. `child_file_rights_attack` impide ampliar derechos, reutilizar token o enviar rutas. Retirar fs. [Ficha](docs/ENTREGAS.md#br05) · [Evidencia](docs/evidence/M31.md)
- [x] **BR06 · clipboard** `child_clipboard_gesture` usa texto acotado con foco. `child_clipboard_replay_attack` deniega gesto ya consumido, diálogo activo y UTF-8 inválido. Retirar input. [Ficha](docs/ENTREGAS.md#br06) · [Evidencia](docs/evidence/M31.md)
- [x] **BR07 · gpu, solo laboratorio** `child_gpu_texture_present` comprueba buffers, shaders, pipeline, texturas y envío. `child_gpu_foreign_handle_attack` rechaza handles ajenos, tamaños y stride inválidos. Retirar gpu. Mantener explícito que Vulkan sigue en el host hasta M33. [Ficha](docs/ENTREGAS.md#br07) · [Evidencia](docs/evidence/M31.md)
- [x] **BR08 · media** `child_media_playback` repite MED07 con la app en proceso aislado. `child_media_stale_lease_attack` comprueba liberación ante caída y rechazo de referencias de otra sesión. Retirar media. Incluir cuota por sesión en `open_file`/`dirty_opens` y revocación del playback al revocar el `FileHandle` (`fs_close`/`revoke_file`). [Ficha](docs/ENTREGAS.md#br08) · [Evidencia](docs/evidence/M31.md)
- [x] **BR09 · storage** Exponer KV01 en hijo con origen derivado por el padre. `child_storage_roundtrip` diferencia ausente y valor vacío en proceso. `child_storage_origin_oob_attack` rechaza origen ajeno, punteros fuera de rango y exceso de cuota. Retirar storage. [Ficha](docs/ENTREGAS.md#br09) · [Evidencia](docs/evidence/M31.md)

### Ciclo de vida de la ventana

- [x] **UI01 · A/src/{desktop,wiring/mod}.rs, W** Separar espera del hijo del bombeo SDL con cola acotada por pestaña. `desktop_pending_frame_progress` permite cambiar y cerrar mientras otro frame está pendiente. `desktop_late_frame_attack` descarta resultado de una pestaña reemplazada. Retirar display y abi. Desacoplar también la apertura/probe de `wasos-media-helper` (`open_picked_file_into_slot`) del hilo SDL. [Ficha](docs/ENTREGAS.md#ui01) · [Evidencia](docs/evidence/M31.md)
- [x] **UI02 · A/src/{desktop,wiring/mod,wiring/abi}.rs** Elegir proveedor 20 al arrancar el escritorio. Reservar 15 para pruebas o diagnóstico explícito. `desktop_process_default` observa dos PID distintos incluso con igual origen, PID nuevo al cambiar de app y demos índice, audio y player funcionando. `desktop_child_failure_no_fallback` fuerza fallo de arranque y crash, comprueba error visible, vecino operativo y ninguna ejecución local. Retirar display, shell y abi. Registrar ejecución real con `./dev build`, `./dev lab` y `./dev run`. [Ficha](docs/ENTREGAS.md#ui02) · [Evidencia](docs/evidence/M31.md)

## M32 · Confinamiento Linux y presentación

Partir de los límites, seccomp y `NO_NEW_PRIVS` de IS01. Documentar en SECURITY.md la matriz de kernel, arquitectura y política admitidas. Alcance W/src/{sandbox,abi_child}.rs, pruebas W y A/tests/abi_process.rs. Para presentación añadir A/src/{host/surface,desktop}.rs y wasos-surface si hace falta. Retiradas abi, worker y, al tocar presentación, surface y display.

- [x] **LX00 · A/tests/{process,abi_process}.rs** Comparar filtros seccomp del hijo con los heredados en lugar de fijar el total a uno. `sandbox_filter_inheritance` exige exactamente un filtro nuevo en ambos workers con y sin filtro previo. `sandbox_missing_filter_rejected` detecta incremento cero aunque el padre ya esté confinado. Mantener comprobaciones de modo, límites y NoNewPrivs. Retirar worker y abi. [Evidencia](docs/evidence/M32.md)
- [x] **LX01 · W** Verificar orden de arranque antes de procesar contenido no confiable, descriptores permitidos, descarte de capacidades y límites. `child_linux_hardening_state` inspecciona el proceso real. `child_inherited_authority_attack` detecta descriptor heredado o privilegio residual y bloquea el arranque. [Evidencia](docs/evidence/M32.md)
- [x] **LX02 · W** Aislar user, net, mnt y pid con montaje mínimo, sin red y con recolección de descendientes. `child_namespace_isolation` compara espacios padre/hijo y confirma que sigue renderizando. `child_namespace_denied_attack` fuerza falta de soporte y exige error explícito en el perfil protegido. Sin degradación automática. [Evidencia](docs/evidence/M32.md)
- [x] **LX03 · W, A** Verificar sesiones largas y presupuesto agregado. El límite CPU de IS01 es acumulativo. `child_long_session_budget` mide tiempo de CPU, memoria y progreso bajo actividad sostenida. `child_aggregate_exhaustion_attack` satura varias pestañas y exige recuperar cuotas sin perder la ventana. Fijar presupuestos reproducibles antes del caso. [Evidencia](docs/evidence/M32.md)
- [x] **FB01 · W, A** Medir bytes copiados, latencia p50/p95 y memoria con dos tamaños de superficie y fijar umbral de mejora antes de FB02. `frame_transport_baseline` publica una línea base repetible. `frame_oversize_rejected` verifica el límite actual de IPC sin reservas desproporcionadas. [Evidencia](docs/evidence/M32.md)
- [x] **FB02 · W, A** Probar dos slots memfd de tamaño fijo, creados por el padre, sin descriptores ambientales adicionales. Validar formato, dimensiones, stride, rango, secuencia y generación en el padre. `shared_frame_alternation` verifica publicación, devolución y cero bytes RGBA en el canal de control. `shared_frame_mutation_attack` prueba truncado, escritura concurrente y reutilización prematura. Exigir lectura segura incluso con hijo hostil. Si hace falta copiar para mantener esa garantía, registrar la copia y dejar abierta la meta zero-copy. [Evidencia](docs/evidence/M32.md)
- [x] **FB03 · A, D, W** Integrar redimensionado, descarte de frames viejos y cierre con slot en vuelo. `desktop_shared_frame_benchmark` compara con FB01 en el mismo equipo. `desktop_shared_frame_crash_attack` exige cero mapeos y descriptores retenidos, barra intacta y progreso de otra pestaña. Distinguir transporte, copia desde memoria Wasm y subida a pantalla. [Evidencia](docs/evidence/M32.md)

## M33 · GPU fuera del proceso de confianza

Alcance Q, P/src/gpu.rs si cambia el contrato, A/src/{host/gpu,wiring/gpu,desktop,main}.rs y D para composición. Mantener `remove_gpu`, `remove_display` y la ruta SDL sin GPU. Perfil para terceros con GPU de apps apagada hasta demostrar las tres filas. Si no se puede acotar un controlador, excluirlo del perfil admitido.

- [x] **GP01 · A, D** Separar la superficie de app de la barra y confirmaciones confiables. `desktop_cpu_composition` mantiene presentación RGBA sin Vulkan. `gpu_content_bounds_attack` rechaza dimensiones y recortes que invaden la barra. [Evidencia](docs/evidence/M33.md)
- [x] **GP02 · Q, A** Trasladar compilación WGSL, wgpu y Vulkan al proceso auxiliar con permisos mínimos de dispositivo y mensajes validados. `gpu_process_render` verifica PID y resultado de textura, sin inicialización Vulkan en el host. `gpu_process_crash_attack` mata al auxiliar y preserva barra, sesiones y salida CPU. [Evidencia](docs/evidence/M33.md)
- [x] **GP03 · Q, A** Acotar compilaciones, comandos, memoria contabilizada y trabajo en vuelo por sesión y global. `gpu_budget_recovery` recupera recursos tras cierre. `gpu_watchdog_timeout_attack` simula bloqueo y exceso con un proveedor controlado. Registrar límites reales del driver y ensayos físicos. Matar el proceso por sí solo no acredita interrupción del trabajo en GPU. [Evidencia](docs/evidence/M33.md)

## M34 · Puerta para terceros

- [x] **REL01 · SECURITY.md, manual, scripts y A/tests** Enumerar plataforma, versiones, mitigaciones JIT y de canal lateral, proveedores habilitados, recursos medidos, auditoría reciente, campañas de fuzzing, canal de incidencias, actualización y reversión. `release_supported_profile` verifica evidencias y arranque del perfil exacto. `release_missing_control_rejected` retira un control requerido y exige bloqueo. Sin excepciones implícitas por pasar gate. Toda ruta expuesta debe estar verificada. Documentar decisión humana de publicación por separado. Exigir ruta absoluta explícita o junto a `current_exe()` para `wasos-media-helper` (sin fallback relativo al `cwd`). [Evidencia](docs/evidence/M34.md)

## M35 · Integración y verificación final

- [x] **REL02 · corrección de REL01 · A/src, A/tests/{release,removal}.rs, scripts de publicación y gate** Verificar el perfil de terceros desde el ejecutable sin reconfigurar el host en pruebas. `release_desktop_profile` y `release_desktop_override_rejected`. [Ficha](docs/ENTREGAS.md#rel02) · [Evidencia](docs/evidence/REL02.md)
- [x] **GP03A · Q/src/{lib,bridge,present}.rs, A/src/host/{abi,media/fixture}.rs y A/tests/gpu_window.rs** Corregir el agotamiento de envíos y verificar presentación continua de juegos y vídeo sin pista de audio antes de integrar GP04. `gpu_window_continuous`, `gpu_window_quota_guard`, `gpu_window_desktop_apps` y `gpu_window_video`. [Evidencia](docs/evidence/GP03A.md) [Ficha](docs/ENTREGAS.md#gp03a)
- [x] **PERF02 · examples/egui_demo y www/egui_demo.wasm** Corregir el giro y medir los fotogramas dentro de la demo. `demo_frame_meter` y `demo_frame_meter_isolation`. [Ficha](docs/ENTREGAS.md#perf02) · [Evidencia](docs/evidence/PERF02.md)
- [x] **GP04 · A, D, Q** Integrar presentación en ventana desde el auxiliar con composición de confianza. Mantener GPU apagada para terceros hasta ensayos físicos. `gpu_window_process_compose` y `gpu_window_process_crash_attack`. Retirar gpu y display. [Ficha](docs/ENTREGAS.md#gp04) · [Evidencia](docs/evidence/GP04.md)
- [x] **DEP02 · scripts y CI** Sincronizar avisos Rust y nativos y bloquear fuentes vacías, incompletas o caducadas. [Ficha](docs/ENTREGAS.md#dep02) · [Evidencia](docs/evidence/DEP02.md)
- [x] **SDK02 · sdk, scripts y CI** Verificar el contrato monohilo y la ausencia de reentrada, incluir el workspace del SDK en las pruebas remotas. [Ficha](docs/ENTREGAS.md#sdk02) · [Evidencia](docs/evidence/SDK02.md)

Concretar cada ficha al habilitar su ID. La GPU bajo demanda sigue como experimento independiente.

## Piezas en espera

Estas propuestas no son IDs habilitados. Al activarlas, convertir cada paso en una fila con ficha, casos y retirada. No se resuelven aquí las [preguntas de diseño](OPEN_QUESTIONS.md).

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
| SDK externo (`wasos-sdk`, tras M31–M34) | Extraer el adaptador de `SDK01` (`examples/egui_demo/egui_wasos.rs`) a un crate independiente y plantilla mínima que envuelva de forma segura toda la ABI `wasos_v0` (GPU, audio, media, fetch, ws, fs, storage, clipboard), sin `extern "C"` ni `unsafe` en el código de la app, para bajar al mínimo la fricción al programar, adaptar o generar apps al vuelo con IA sin tocar el binario del host. | Añade dependencias obligatorias al host, expone autoridad ambiental o acopla la ABI a un toolkit concreto. |
| GPU bajo demanda (junto a GP01–GP03) | Arrancar `wasos-browser` en 2D (SDL3, ~14–30 MB) e inicializar Vulkan solo cuando una pestaña importe `gpu_*` o abra vídeo con planos GPU; al cerrar la última pestaña GPU, detener el auxiliar para recuperar el 100 % de RAM/VRAM. | Retraso perceptible al abrir la primera pestaña 3D o parpadeo/fallo al alternar entre presentación CPU y Vulkan. |
| Compatibilidad HTML opcional (auxiliar desechable) | Proceso auxiliar nativo opcional (p. ej. Servo o WebKit headless) separado del host, como `wasos-media-helper`, que devuelve frames RGBA sin añadir un motor HTML al binario base. | Aumenta excesivamente el peso base, el mantenimiento de seguridad o comparte autoridad con el host. |
| Accesibilidad | Probar teclado, foco, zoom y lector de pantalla con usuarios sobre artículo, enlace y gráfica. Incluir la barra del host. | El contenido suplanta la barra, atrapa el foco o exige un toolkit único. |
| Metadatos públicos | Lector independiente recupera dos artículos por ruta sin ejecutar Wasm. Mantener opcional y separado de permisos. | Filtra rutas locales, estado privado o secretos. |
| Interoperabilidad | Dos lenguajes, uno sin SDK, realizan la misma operación. Comparar core y componentes, WIT y perfiles WASI. | Import incompatible sin diagnóstico o autoridad ambiental adicional. |
| Transporte | Medir una limitación reproducible del transporte actual antes de evaluar HTTP/2 o QUIC mediante adaptador. | Cambia identidad, controles de destino o cancelación. Descartar por ahora `wasos://` mientras baste una URL HTTPS. |

## Plantilla para activar una pieza

- **ID y objetivo observable** · Dependencias verificadas, escenario de usuario y criterio cuantitativo si procede.
- **Alcance y contrato** · Rutas permitidas, formato, versión, errores, compatibilidad y comportamiento sin proveedor. Identificar qué detalle del proveedor puede cambiar sin tocar la app y qué prueba lo verifica.
- **Autoridad y presupuesto** · Titular, recurso, consentimiento, límites por operación, sesión y globales.
- **Cancelación y retirada** · Navegación, pérdida de foco, timeout, cierre, caída y eliminación física.
- **Seguridad por componente** · Amenaza, defensa actual, prueba, riesgo residual, alcance permitido e ID de endurecimiento.
- **Pruebas y evidencia** · Paquete, features, nombres de caso válido y adversarial, observación esperada, retirada, destino, comandos de puerta, enlace y relevo.
