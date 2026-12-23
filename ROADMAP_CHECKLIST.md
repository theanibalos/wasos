# Checklist activo de WasOS

**Fase activa M29 · OS05 bloqueado por falta de mando físico (código y tests en verde); TB02, BG01, GAME01, TX04 y MED07 cerrados. Siguiente ID sin bloqueo físico: PUB01 (M30).** M27 (Vídeo y música) y M28 (Aplicaciones y archivos locales) completadas. Los [143 cierres hasta M26](ROADMAP_DONE.md) incluyen BUILD01, BUILD02 y LAB01. Conservar su evidencia y sus límites. Cada integración nueva tiene ID propio.

**Primera entrega · LAB02** · Abrir Player Media desde el índice y ver movimiento con sonido en el escritorio usando el formato experimental WASAV01. Nginx sirve la muestra preparada en loopback. [Ficha y comandos de LAB02](docs/ENTREGAS.md#lab02). La muestra sintética dura cinco segundos. El vídeo local se prepara en hasta cuatro partes a 64 × 64.

**Primer MP4 directo · MED05A** · Ver y oír un MP4 local H.264 + AAC de 720p30 en `player.wasm`. Usar una muestra controlada, sin Nginx. Al terminar, revisar el resultado y los problemas observados antes de ampliar el alcance. Para esta prueba bastan lectura por rangos y colas acotadas de audio y vídeo. El MP4 local se lee de su archivo, sin duplicarlo en la caché.

## Orden de trabajo

| Prioridad | Fase y recorrido | Demostración de cierre |
|---|---|---|
| 1. Vídeo y música | M27 · LAB02 → OR01 → UI00 → MED00 → FSR01 → MED01 → MED01A → MED02 → MED03 → MED04 → MED04A → MED05 → MED05A → OS01 → OS02 → MED06 → MUS01 | Demo raw en LAB02 y MP4 en MED05A. Después abrir un MP4 propio y escuchar un archivo de audio sin vídeo. |
| 2. Aplicaciones y archivos | M28 · KV01 → KV02 → OS03 → OS04 → APP01 | Abrir texto, editarlo, copiar y pegar con el SO y conservar una preferencia al reiniciar. |
| 3. Juegos y gráficos | M29 · TB02 → BG01 → GAME01 → OS05 → TX04 → MED07 | Jugar, cambiar de pestaña, volver y probar el vídeo como material en una escena 3D. |
| 4. Crear y publicar | M30 · PUB01 → C06 → UX01 → MPK01 | Crear una app mínima y abrir el mismo archivo desde otro equipo de prueba. Verificar el paquete multimedia por separado. |

**Un ID por encargo.** Leer la fila y [su ficha de ejecución](docs/ENTREGAS.md) antes de editar. La primera columna indica prioridades de producto. Las flechas fijan el orden. Solo se habilita el ID siguiente al registrar un cierre completo. Al terminar una fase, actualizar la fase activa y el siguiente ID en la cabecera y detenerse. La demostración se registra en la evidencia del último ID correspondiente, sin crear otra lista de tareas.

**Para continuar en otra sesión**

> Lee AGENTS.md. Implementa únicamente el primer ID abierto de la fase activa de ROADMAP_CHECKLIST.md. Consulta su ficha en docs/ENTREGAS.md y la evidencia del prerrequisito. Marca la fila en curso, prueba primero el fallo, aplica el cambio mínimo, ejecuta ambos casos, retiradas y puerta acumulativa. Actualiza SECURITY.md y la evidencia. Si algo falla, deja la fila abierta y documenta lo que queda. Termina con el siguiente ID y detente.

**Límites de laboratorio** · Usar módulos y muestras controlados. La prueba de publicación se hace en entornos de prueba autorizados. Para abrir aplicaciones de terceros en producción quedan M31 (IPC y escritorio aislado), M32 (Linux y presentación), M33 (GPU) y M34 (revisión de publicación). Mantener permisos, cuotas, revocación y contención de fallos desde el primer cambio.

[Revisión de los últimos cierres](docs/REVISION_M25_M26.md) · [Plan de vídeo local](docs/VIDEO_LOCAL.md) · [Registro de seguridad](SECURITY.md#registro-por-componente).

## Puerta de cada ID

Seguir [AGENTS.md](AGENTS.md) y el [manual](docs/DESARROLLO.md). Orden estricto de arriba abajo. Solo la primera fila abierta de la fase activa está habilitada. Marcarla «en curso» al comenzar la implementación. Las fases siguientes son propuestas ordenadas. Al terminar una fase, indicar la siguiente y detenerse. Antes de programar cada pieza, completar la ficha al pie si quedan decisiones o límites por fijar. Separar todo prerrequisito nuevo en una fila previa.

Cada fila indica alcance, propiedad y dos nombres de prueba previstos, primero válida y después adversarial. P = wasos-protocol, W = wasos-worker, A = wasos-app, D = wasos-display, Q = wasos-gpu, todos bajo `crates/`. Por defecto pruebas en A/tests con las features indicadas o `--all-features`. Para pruebas propias de un crate usar su paquete. Añadir solo tests, manifiestos, lockfile, mapa y evidencia necesarios. No modificar [decisiones abiertas](OPEN_QUESTIONS.md) durante la implementación.

Actualizar en cada ID el [registro por componente](SECURITY.md#registro-por-componente) junto a la evidencia. Anotar controles probados y riesgos pendientes con criterio de cierre. Esta actualización documental forma parte del alcance de la fila. Un fallo de aislamiento bloquea el ID.

1. Observar el fallo previo cuando sea viable. Ejecutar ambos filtros por separado y comprobar los nombres en la salida. Añadir pruebas de retirada de cada proveedor afectado en A/tests/removal.rs y arranque sin la feature. Ningún doble sustituye una comprobación física exigida por una fila.
2. Mantener un destino por encargo. Usar `./dev` por defecto o `./dev --remote` si se solicita. Escritorio y Nginx siempre locales. Regenerar `python3 scripts/gen-ai-context.py` tras cambios estructurales y verificar `python3 scripts/gen-ai-context.py --check`. Ejecutar `./dev gate` (formato, check, mapa, navegación y regresión del workspace) además de los casos específicos.
3. Enlazar `docs/evidence/ID.md` junto a la fila con propiedad, archivos, entorno, comandos exactos, casos, ataque y observación, resultados acumulados, límites y relevo. Si falta una prueba, hay filtros vacíos, ignorados, bloqueo, fallo o timeout, dejar abierto. Marcar [x] solo tras verificar toda la puerta. No empezar el siguiente ID en el mismo encargo.

## M27 · Vídeo y música

### 0 · Comprobar la reproducción existente en el escritorio

- [x] **LAB02 · crates/wasos-blocks/examples, infra/{docker-compose.yml,nginx.conf,test_lab.py}, A/tests/player.rs, docs/DESARROLLO.md** Publicar una muestra determinista con manifiesto, índice y paquete verificado. `lab_player_visible` comprueba movimiento y sonido con los recursos publicados. `lab_player_missing_resource` comprueba fallo seguro si falta el recurso. Repetir AV03 y `test_lab_private_files`. Abrir la tarjeta y registrar vídeo y audio físicos. Retirar con `./dev down` si se inició para la prueba. FFmpeg solo prepara la muestra fuera del navegador. Mantener ABI y permisos del guest. [Evidencia](docs/evidence/LAB02.md) [Ficha](docs/ENTREGAS.md#lab02)

### 1 · Autoridad y continuidad de la ventana

**Ficha de OR01** · Parte de [IS01](docs/evidence/IS01.md), [AV02](docs/evidence/AV02.md) y [NW03](docs/evidence/NW03.md). En [browser.rs](crates/wasos-app/src/host/browser.rs) y [desktop.rs](crates/wasos-app/src/desktop.rs) se llama a `spawn_abi_app` antes de `host_navigate`. [host/abi.rs](crates/wasos-app/src/host/abi.rs) consulta la navegación vigente al crear los puentes. Verificar el riesgo con dos orígenes controlados antes de cambiar el orden.

**Contrato y alcance** · A/src/host/{browser,abi,nav}.rs, A/src/desktop.rs y A/tests/browser.rs. El host prepara el destino y liga sesión, instancia, origen y generación. Durante la transición denegar operaciones sensibles sin vínculo confirmado. Mantener las cuotas actuales de instancias y recursos, como máximo una carga provisional por pestaña y cero concesiones heredadas. Si falla inicio, confirmación o navegación, destruir la candidata, cancelar sus operaciones y mantener una vista anterior coherente o mostrar error sin autoridad. Nunca mostrar la identidad nueva sobre contenido antiguo. Conservar el uso directo de ABI en pruebas sin navegación.

- [x] **OR01 · A** Probar carga web y local, recarga y retorno con origen verificado desde el primer frame. `navigation_instance_binding` comprueba identidad y recursos correctos. `navigation_init_stale_origin_attack` intenta usar en init un recurso y un destino de la app anterior, fuerza un fallo y comprueba cero bytes ajenos, cero peticiones indebidas y cero instancias huérfanas. Retirada `remove_abi`, `remove_nav`. [Evidencia](docs/evidence/OR01.md) [Ficha](docs/ENTREGAS.md#or01)

```sh
./dev case wasos-app navigation_instance_binding --test browser --all-features
./dev case wasos-app navigation_init_stale_origin_attack --test browser --all-features
./dev case wasos-app https_wasm_navigate_cache --test browser --all-features
./dev case wasos-app hyperlink_silent_redirect_attack --test browser --all-features
./dev case wasos-app remove_abi --test removal --all-features
./dev case wasos-app remove_nav --test removal --all-features
./dev gate
```

- [x] **UI00 · A/src/desktop.rs, A/tests/display.rs** Contener el error de frame en la pestaña afectada. Invalidar la instancia y sus operaciones, mostrar error y permitir cerrar o recargar sin salir del bucle de escritorio. `desktop_frame_recovery` mantiene una segunda pestaña interactiva. `desktop_frame_trap_isolated` inyecta un trap por la ruta de escritorio y comprueba ausencia de audio, solicitudes y frames residuales. Retirar display y abi. [Evidencia](docs/evidence/UI00.md) [Ficha](docs/ENTREGAS.md#ui00)

### 2 · Muestra, lectura por rangos y contrato

Partir de [ST02](docs/evidence/ST02.md), [AV03](docs/evidence/AV03.md) e [IS03](docs/evidence/IS03.md). Usar el escritorio local de laboratorio. No esperar al proxy general de pestañas. Mantener el demultiplexor y los decodificadores nativos fuera del host. El host valida la autorización y enlaza servicios a través de contratos. Sin dependencias laterales entre proveedores.

**Primer MP4 directo** · Seguir el [plan de vídeo local](docs/VIDEO_LOCAL.md). Tras OR01 y UI00, validar primero una muestra MP4 controlada desde `player.wasm` con sonido e imagen. El host de laboratorio entrega una concesión de lectura de la muestra. El selector nativo y la escena 3D llegan después de ver y oír el primer vídeo.

- [x] **MED00 · docs, scripts/test-media.py** Fijar muestra reproducible, presupuesto y decisión de IS03 antes de añadir dependencias. `media_reference_av` comprueba 90 frames YUV420p y 144 000 muestras por canal PCM a 48 kHz. `media_reference_incomplete` detecta pérdida de una pista o recuento incorrecto. Documentar la comparación con Wasm o la revisión explícita del criterio de IS03. Retirar el arnés sin afectar al workspace. [Evidencia](docs/evidence/MED00.md) [Ficha](docs/ENTREGAS.md#med00)
- [x] **FSR01 · P/src/fs.rs, wasos-fs, A/src/{host,wiring}/fs.rs, W** Leer por posición y longitud sobre el recurso elegido, sin cargarlo entero ni subir el límite por operación. `chosen_file_large_ranges` lee principio y final de un archivo mayor de 1 MiB con memoria acotada. `chosen_file_range_attack` rechaza desbordamiento, token revocado y sustitución del archivo. Retirar fs y abi. [Evidencia](docs/evidence/FSR01.md) [Ficha](docs/ENTREGAS.md#fsr01)
- [x] **MED01 · P/src/{media,lib}.rs, P/tests/media.rs, docs** Completar el contrato de IS03. Separar pistas MP4, configuración H.264/AAC, tiempos, sondeo, búsqueda y fin. Añadir referencias opacas a planos y PCM, hoy solo se devuelven metadatos. Cubrir cero o varias salidas por paquete, reordenamiento, drenado al finalizar, frecuencia y canales PCM. `media_track_frame_cycle` verifica entrega y liberación. `media_invalid_frame_lease` rechaza rangos y referencias caducadas. Sin dependencias nuevas en P. Conservar funcionamiento sin proveedor. Incluir el contrato de control del guest previsto para MED05. [Evidencia](docs/evidence/MED01.md) [Ficha](docs/ENTREGAS.md#med01)

### 3 · Separar pistas y decodificar

- [x] **MED01A · crates/wasos-media, A/src/{host,wiring,lib.rs}, manifiestos, scripts de compilación** Crear el proveedor opcional 21 y probar el transporte con un auxiliar de prueba sin codecs. `media_helper_lifecycle` inicia, negocia versión, intercambia un rango y recoge al hijo. `media_helper_stalled_or_oversize` limita tiempo y memoria si el hijo deja de leer o declara una respuesta excesiva. Probar ausencia y `remove_media`. [Evidencia](docs/evidence/MED01A.md) [Ficha](docs/ENTREGAS.md#med01a)

- [x] **MED02 · crates/wasos-media, A/src/{host,wiring,main.rs}, scripts de compilación** Aplicar la decisión registrada en MED00. Para la vía nativa propuesta, proveedor opcional 21 con bibliotecas FFmpeg en ejecutable auxiliar independiente con cuotas y plazo absoluto para lectura, escritura y cierre, sin red ni escritura en disco, alimentado por rangos autorizados. `media_child_mp4_tracks` reconoce ambas pistas, incluido índice al final. `media_child_bad_container` contiene truncado, tamaños falsos y caída. Revisar distribución y actualizaciones. Retirada `remove_media`. [Evidencia](docs/evidence/MED02.md) [Ficha](docs/ENTREGAS.md#med02)
- [x] **MED03 · wasos-media, A** Decodificar H.264 a planos YUV acotados, con marcas de presentación. `media_h264_known_frames` compara imágenes y orden con una muestra conocida. `media_h264_bad_dimensions` comprueba límites y recuperación. Retirar media. [Evidencia](docs/evidence/MED03.md) [Ficha](docs/ENTREGAS.md#med03)
- [x] **MED04 · wasos-media, A** Decodificar AAC a PCM compatible con audio, incluyendo frecuencia y canales. `media_aac_known_samples` comprueba duración y señal. `media_aac_queue_attack` limita producción si el consumidor se detiene. Retirar media y audio. [Evidencia](docs/evidence/MED04.md) [Ficha](docs/ENTREGAS.md#med04)

### 4 · Primera reproducción visible y audible

- [x] **MED04A · A/src/host/{media,audio,gpu,nav}.rs y wiring asociado** Conectar el proveedor con audio y texturas desde el host antes de exponerlo al guest. `media_host_clock_and_planes` usa timestamps y reloj PCM para elegir la imagen. `media_host_stale_output` rechaza salida tardía tras búsqueda o navegación y libera recursos. Retirar media, audio y gpu. [Evidencia](docs/evidence/MED04A.md) [Ficha](docs/ENTREGAS.md#med04a)

- [x] **MED05 · W, A, P, Q** Exponer control `media_*` a wasos_v0 local. Usar la conexión de MED04A sin enviar píxeles por el canal de órdenes. Empezar con copias acotadas y medirlas. `wasm_media_texture_clock` comprueba textura y reloj PCM. `wasm_media_foreign_frame` deniega uso cruzado y tras cierre. Retirar media, gpu, audio y abi. [Evidencia](docs/evidence/MED05.md) [Ficha](docs/ENTREGAS.md#med05)
- [x] **MED05A · examples/player, www, A/tests, A/src/{desktop.rs,main.rs,wiring/mod.rs,lib.rs}** `local_mp4_fixture_playback` reproduce la muestra de MED00 en la ventana mediante el módulo Wasm y una concesión explícita del laboratorio. Registrar primer frame, reloj, fin y comprobación física de audio. `local_mp4_fixture_revoked` revoca a mitad y verifica que cesan audio y vídeo sin afectar otra pestaña. Retirar media y conservar WASAV01. [Evidencia](docs/evidence/MED05A.md) [Ficha](docs/ENTREGAS.md#med05a)

### 5 · Abrir un archivo elegido por el usuario

- [x] **OS01 · P/src/fs.rs, W, A, D** Resolver la espera del selector sin bloquear el hilo SDL ni extender indefinidamente el plazo del frame. Documentar compatibilidad de `fs_pick_open` y estado pendiente antes de cambiar firmas. `picker_pending_cancel` completa o cancela una vez. `picker_late_result_attack` descarta respuesta tras cambiar generación. Retirar fs, display y abi. [Evidencia](docs/evidence/OS01.md) [Ficha](docs/ENTREGAS.md#os01)
- [x] **IDX01 · examples/index, www/index.wasm, wasos-worker/src/abi.rs** Corregir el agotamiento de fuel del índice. `index_frame_budget` presenta a tamaño máximo y `index_resize_attack` acota un redimensionado excesivo. [Evidencia](docs/evidence/IDX01.md)
- [x] **PERF01 · escritorio SDL, ABI y demos estáticas** Esperar eventos tras presentar sin trabajo pendiente. `desktop_idle_wakeup` dibuja y responde al redimensionado. `idle_marker_attack` descarta marcas incompatibles y conserva el límite de fuel. [Ficha](docs/ENTREGAS.md#perf01) · [Evidencia](docs/evidence/PERF01.md)
- [x] **OS02 · D, A/src/{desktop,host/fs,wiring/fs}.rs, wasos-fs** Conectar diálogo nativo y validar el recurso elegido en el momento de conceder acceso. `desktop_native_pick_read` abre solo el archivo elegido. `desktop_picker_substitution_attack` niega sustitución, enlaces, ruta vecina y escritura no aprobada. Retirar fs y display. [Evidencia](docs/evidence/OS02.md) [Ficha](docs/ENTREGAS.md#os02)
- [x] **MED06 · examples/player, www, A/src/{desktop,host/media}.rs, D, A/tests** Reproducir un MP4 real del disco sin Nginx. Pausa, volumen, búsqueda, pantalla completa y cierre. `local_mp4_playback` registra resolución, FPS, memoria, cortes y deriva A/V con umbrales fijados en la ficha. `local_mp4_seek_close_attack` descarta frames atrasados y libera todo. Conservar WASAV01 sin media, verificar salida física de audio y vídeo. [Evidencia](docs/evidence/MED06.md) [Ficha](docs/ENTREGAS.md#med06)
- [x] **MUS01 · examples/player, www, wasos-media, A/src/host/media.rs, A/tests** Reutilizar AAC con un archivo M4A de solo audio. `local_audio_only_playback` comprueba sonido, pausa y fin sin texturas. `local_audio_only_revoked` corta el flujo al revocar o cerrar. Repetir sin GPU y retirar media y audio. [Evidencia](docs/evidence/MUS01.md) [Ficha](docs/ENTREGAS.md#mus01)

## M28 · Aplicaciones y archivos locales

Punto de partida en [ST01](docs/evidence/ST01.md), [ST02](docs/evidence/ST02.md), [ST03](docs/evidence/ST03.md) e [IS02](docs/evidence/IS02.md). A conserva decisiones y foco. D traduce eventos SDL3. Validar con dobles deterministas y documentar una ejecución real de cada integración de SO. Ante pérdida de foco, navegación, cierre o retirada descartar resultados pendientes y liberar el estado de WasOS.

- [x] **KV01 · P/src/storage.rs, W, A/src/host y wiring de ABI y storage** Definir firmas, errores, tamaños y lectura de longitud para `storage_get`, `storage_set` y `storage_delete` en wasos_v0 local. El puente IPC se añade en BR09. Origen derivado por el padre. `wasm_storage_roundtrip` diferencia ausente y valor vacío. `wasm_storage_origin_oob_attack` rechaza cruce de origen, clave inválida, punteros fuera de rango y exceso de cuota. Retirar storage y abi. [Evidencia](docs/evidence/KV01.md) [Ficha](docs/ENTREGAS.md#kv01)
- [x] **KV02 · A/src/{desktop,host/storage,wiring/storage,wiring/mod}.rs** Activar directorio privado solo bajo política explícita, con borrado por origen desde el host. Mantener memoria por defecto y denegar persistencia local basada solo en nombre de archivo. `desktop_storage_restart_clear` reinicia y borra selectivamente. `desktop_storage_local_collision_attack` compara dos app.wasm de carpetas distintas y comprueba ausencia de datos compartidos. Retirar storage. [Evidencia](docs/evidence/KV02.md) [Ficha](docs/ENTREGAS.md#kv02)
- [x] **OS03 · D, A/src/{desktop,host/input,wiring/input}.rs, wasos-input** Portapapeles SDL con gesto consumible, foco y límite ST03. `desktop_sdl_clipboard_roundtrip` intercambia texto con otra aplicación. `desktop_clipboard_focus_attack` verifica denegación sin foco y que cerrar WasOS no borra el portapapeles global. Retirar input y display. [Evidencia](docs/evidence/OS03.md) [Ficha](docs/ENTREGAS.md#os03)
- [x] **OS04 · D, A/src/desktop.rs, P/src/{display,input,abi}.rs si procede** Entregar composición, cursor, confirmación y cancelación de IME. `desktop_ime_compose_commit` introduce texto multibyte una vez. `desktop_ime_focus_attack` evita que composición anterior llegue a otra pestaña o a la barra. Retirar input y display. [Evidencia](docs/evidence/OS04.md) [Ficha](docs/ENTREGAS.md#os04)
- [x] **APP01 · examples/{texto,index}, www, A/tests** Crear una demo mínima de texto mediante los imports anteriores. `local_text_workflow` abre un archivo elegido, copia texto y recupera una preferencia de un origen autorizado. `local_text_denied_write` mantiene intacto el original con permiso de solo lectura y no conserva el contenido sin consentimiento. Retirar fs, storage e input por separado. [Evidencia](docs/evidence/APP01.md) [Ficha](docs/ENTREGAS.md#app01)

## M29 · Juegos y gráficos

- [x] **TB02 · A/src/desktop.rs, D, A/tests/display.rs** Procesar cierres de pestañas del mismo lote respetando identidad y orden. `desktop_close_batch` cierra dos pestañas distintas y mantiene el foco correcto. `desktop_close_duplicate_attack` repite un cierre sin afectar a la pestaña que ocupa la posición liberada. Retirar display y shell. [Ficha](docs/ENTREGAS.md#tb02) · [Evidencia](docs/evidence/TB02.md)
- [x] **BG01 · A/src/desktop.rs, A/tests/input.rs** Usar el planificador real con política elegida por el host. `desktop_background_frame_counts` cuenta frames de dos módulos en pausa y throttle con reloj controlado. `desktop_background_focus_attack` comprueba que una pestaña de fondo no obtiene entrada ni activación y que cesa al cerrar. Retirar input y shell. [Ficha](docs/ENTREGAS.md#bg01) · [Evidencia](docs/evidence/BG01.md)
- [x] **GAME01 · A/tests, examples/paddle y examples/scene3d si es necesario, www** Probar las demos existentes con teclado y cambio de foco antes del mando y de nuevas texturas. `desktop_game_resume` confirma progreso tras volver. `desktop_game_focus_loss` comprueba que la pestaña oculta no recibe entrada ni deja teclas atascadas. Retirar input y gpu por separado. [Ficha](docs/ENTREGAS.md#game01) · [Evidencia](docs/evidence/GAME01.md)
- [ ] **OS05 · D, A/src/desktop.rs, P/src/display.rs** *(bloqueado: sin mando SDL3 físico `/dev/input/js*`; código y pruebas automatizadas en verde)* Detectar conexión, desconexión y polling SDL3 con índices y ejes de IS02. `desktop_gamepad_hotplug` observa mando físico en la pestaña activa. `desktop_gamepad_activation_attack` comprueba que no activa navegación, archivos ni portapapeles y que no deja botones pulsados. Retirar input y display. [Ficha](docs/ENTREGAS.md#os05) · [Evidencia](docs/evidence/OS05.md)
- [x] **TX04 · P/src/gpu.rs, Q, W, A** Admitir coordenadas UV de malla y matrices de transformación junto con texturas. Hoy los layouts solo incluyen posición, color y opcionalmente normal, y el pipeline texturizado rechaza uniformes. `gpu_uv_transform_video` conserva el mapeo al girar. `gpu_uv_binding_attack` rechaza stride incorrecto y planos ajenos. Retirar gpu. [Ficha](docs/ENTREGAS.md#tx04) · [Evidencia](docs/evidence/TX04.md)
- [x] **MED07 · examples/{scene3d,index}, www, A/tests** Demostrar que una app distinta de player aplica la misma textura de vídeo al abdomen de un personaje 3D en movimiento. `video_material_on_moving_mesh` comprueba que sigue la superficie y respeta oclusión, con una única reproducción de audio. `video_material_stale_frame` comprueba que cerrar o navegar invalida el material anterior. Verificar comportamiento sin media ni gpu. [Ficha](docs/ENTREGAS.md#med07) · [Evidencia](docs/evidence/MED07.md)

## M30 · Crear y publicar en laboratorio

- [x] **PUB01 · examples, docs/DESARROLLO.md, scripts de prueba, A/tests** Documentar y probar el camino desde un directorio vacío hasta un único Wasm compatible, sin SDK obligatorio. `publish_minimal_wasm` verifica el artefacto con el navegador. `publish_unknown_import` comprueba que un import incompatible falla con diagnóstico sin ejecutar el módulo. Retirar la plantilla sin afectar al host. [Ficha](docs/ENTREGAS.md#pub01) · [Evidencia](docs/evidence/PUB01.md)

**Punto de partida** · [C05](docs/evidence/C05.md) ya cubre la caché de aplicaciones en memoria (64 entradas, 16 MiB de contenido confirmado por defecto). [T06](docs/evidence/T06.md) cubre los bloques verificados en disco con expulsión y cuotas (32 MiB globales y 8 MiB por origen por defecto, desactivada al arrancar el escritorio). [ST01](docs/evidence/ST01.md) guarda datos de usuario por separado. Estas cuotas no miden el consumo total del navegador.

- [x] **C06 · wasos-cache, A/src/host/{cache,browser}.rs, A/src/wiring/cache.rs, A/tests/cache.rs** Evitar que una caché llena impida abrir una app web válida. Conservar el rechazo estricto de C02. En la ruta de navegación, tras validar la descarga, expulsar entradas antiguas hasta que quepa o continuar sin guardar si no hay espacio recuperable. Distinguir saturación de errores de integridad, autorización y tamaño. `cache_full_navigation` recorre 1 000 módulos pequeños de prueba con límites reducidos, reabre el primero y registra entradas, bytes y descargas repetidas. `cache_pressure_isolation` satura desde otro origen y comprueba cuotas, revocación de referencias expulsadas, rechazo de datos corruptos y conservación de preferencias. Repetir `cache_integrity`, `cache_poison` y `remove_cache`. Sin servicios nuevos ni escritura en disco. [Ficha](docs/ENTREGAS.md#c06) · [Evidencia](docs/evidence/C06.md)
- [ ] **UX01 · examples, www, A/tests, docs** *(bloqueado físicamente: sin segundo equipo físico; pruebas automatizadas en verde)* Ensayar [la visión](VISION.md) desde proyecto vacío hasta apertura en un segundo equipo. `shared_app_two_machines` registra pasos, tiempos, dependencias, archivo elegido, persistencia consentida y cierre. `shared_app_file_network_attack` combina permisos de archivo y red y exige que un destino no autorizado no reciba datos. Repetir el caso mínimo sin manifiesto y sin proveedores opcionales. Registrar qué ocurre si la propia app tiene red autorizada. [Ficha](docs/ENTREGAS.md#ux01) · [Evidencia](docs/evidence/UX01.md)
- [x] **MPK01 · wasos-media, A/src/wiring, scripts, docs** Empaquetar el auxiliar opcional para Linux y consultar formatos disponibles desde la app. `media_optional_package` usa el mismo Wasm antes y después de instalar y retirar el paquete. `media_incompatible_helper` rechaza versión incompatible y rutas elegidas por el guest, con diagnóstico legible. Documentar licencia efectiva de las bibliotecas, configuración y fuentes correspondientes antes de redistribuir. Comprobar que el ejecutable principal no enlaza codecs y repetir `remove_media`. [Ficha](docs/ENTREGAS.md#mpk01) · [Evidencia](docs/evidence/MPK01.md)

## M31 · Autoridad y transporte entre padre e hijo

**Contrato común IPC** · Extender el canal de [abi_child.rs](crates/wasos-worker/src/abi_child.rs) para atender llamadas durante init y frame. El padre conoce al emisor por el canal y vuelve a comprobar vigencia antes de cada efecto. Nunca confiar en un origen, foco, gesto, puntero o identificador de sesión aportado por el hijo. Conservar el límite exterior de 8 MiB y aplicar además topes por operación, bytes acumulados y número de llamadas por turno. Acotar también memoria y colas globales. Cerrar y recoger al hijo ante error fatal, sin bloquear otra pestaña. Retirada común `remove_abi`.

- [ ] **IPC01 · W** Definir versión, clase, correlación, longitudes y errores tipados, separando control de datos grandes. `abi_rpc_roundtrip` verifica vectores fijos de solicitud y respuesta. `abi_rpc_malformed_attack` rechaza versión, tamaño, truncado y bytes sobrantes antes de reservar según datos no fiables.
- [ ] **IPC02 · W** Cubrir escritura, lectura y cierre con un plazo absoluto. Hoy `exchange` escribe antes de `recv_timeout`. `abi_rpc_deadline_progress` mantiene otra instancia operativa. `abi_rpc_stalled_pipe_attack` deja de leer o envía fragmentos y exige fin acotado, PID recogido e hilos liberados.
- [ ] **IPC03 · W, A/src/host y wiring de ABI** Despachar llamadas correlacionadas durante spawn y step con un puente de prueba. `abi_rpc_init_frame_destroy` observa respuesta única, ausencia tipada y limpieza. `abi_rpc_replay_flood_attack` niega duplicados, respuestas de otra instancia y exceso acumulado sin reiniciar el plazo.
- [ ] **IPC04 · A, W** Consumir en el padre una activación de ratón o teclado por frame y sesión, compartida entre navegación, selector y portapapeles. `abi_parent_activation_once` observa un efecto. `abi_child_forged_gesture_attack` simula un hijo que inventa gesto, reutiliza turno o pierde foco y verifica cero efectos.
- [ ] **DEP01 · scripts, CI, SECURITY.md** Inventariar Cargo.lock y dependencias nativas, fijar frecuencia en cada cambio de dependencias y semanal, responsable y caducidad de excepciones. `audit_clean_lock` produce informe fechado. `audit_stale_or_flagged_fixture` bloquea base caducada o aviso pendiente en fixture. Probar retirada del control sin afectar Cargo.
- [ ] **TLS01 · wasos-https** Resolver los cuatro usos obsoletos de `ring::default_provider` en cliente, servidor, soporte de tests y WS sin silenciar warnings. Reutilizar `https_tls_download` y `https_tls_reject`, añadir regresión WS y `remove_https`. Exigir compilación limpia de esos avisos.
- [ ] **FZ01 · scripts, CI, arnés externo a producción** Corpus mínimo de IPC, ABI, manifiesto, URLs, WS, MP4, H.264 y AAC. Prueba corta en cada cambio y campaña nocturna acotada con artefactos reproducibles. `fuzz_seed_replay` reproduce semillas. `fuzz_failure_capture` detecta fallo sintético y conserva entrada mínima. Retirar arnés sin cambiar el binario. Convertir cada hallazgo en regresión.

### Paridad de puentes y escritorio por defecto

Cada fila de puente toca W/src/{abi,abi_child}.rs y A/src/{host,wiring}/abi.rs, más el adaptador del dominio si resulta imprescindible. Ejecutar el mismo módulo local de referencia y en hijo real. Comparar resultado, error sin proveedor, cuotas y limpieza tras trap, navegación, cierre y caída. Conservar firmas existentes. Verificar `remove_abi` y cada retirada indicada.

- [ ] **BR01 · resources** `child_verified_resource_read` monta y lee un rango verificado. `child_resource_stale_attack` cancela y rechaza raíz alterada o petición antigua. Retirar blocks.
- [ ] **BR02 · audio** `child_pcm_clock_mute` comprueba PCM, reloj y silencio por pestaña. `child_pcm_overflow_attack` prueba saturación, stream ajeno y cierre con datos pendientes. Retirar audio.
- [ ] **BR03 · fetch** `child_fetch_granted` cubre inicio, sondeo y cancelación. `child_fetch_destination_attack` bloquea destino privado, concesión caducada y respuesta tardía. Retirar net y https.
- [ ] **BR04 · ws** `child_ws_echo_close` prueba intercambio y cierre. `child_ws_queue_attack` comprueba límites RX/TX, canal ajeno y liberación al navegar. Retirar net y https.
- [ ] **BR05 · fs** `child_file_grant_cycle` usa selector inyectado y token opaco. `child_file_rights_attack` impide ampliar derechos, reutilizar token o enviar rutas. Retirar fs.
- [ ] **BR06 · clipboard** `child_clipboard_gesture` usa texto acotado con foco. `child_clipboard_replay_attack` deniega gesto ya consumido, diálogo activo y UTF-8 inválido. Retirar input.
- [ ] **BR07 · gpu, solo laboratorio** `child_gpu_texture_present` comprueba buffers, shaders, pipeline, texturas y envío. `child_gpu_foreign_handle_attack` rechaza handles ajenos, tamaños y stride inválidos. Retirar gpu. Mantener explícito que Vulkan sigue en el host hasta M33.
- [ ] **BR08 · media** `child_media_playback` repite MED07 con la app en proceso aislado. `child_media_stale_lease_attack` comprueba liberación ante caída y rechazo de referencias de otra sesión. Retirar media. Incluir cuota por sesión en `open_file`/`dirty_opens` y revocación del playback al revocar el `FileHandle` (`fs_close`/`revoke_file`).
- [ ] **BR09 · storage** Exponer KV01 en hijo con origen derivado por el padre. `child_storage_roundtrip` diferencia ausente y valor vacío en proceso. `child_storage_origin_oob_attack` rechaza origen ajeno, punteros fuera de rango y exceso de cuota. Retirar storage.

### Ciclo de vida de la ventana

- [ ] **UI01 · A/src/{desktop,wiring/mod}.rs, W** Separar espera del hijo del bombeo SDL con cola acotada por pestaña. `desktop_pending_frame_progress` permite cambiar y cerrar mientras otro frame está pendiente. `desktop_late_frame_attack` descarta resultado de una pestaña reemplazada. Retirar display y abi. Desacoplar también la apertura/probe de `wasos-media-helper` (`open_picked_file_into_slot`) del hilo SDL.
- [ ] **UI02 · A/src/{desktop,wiring/mod,wiring/abi}.rs** Elegir proveedor 20 al arrancar el escritorio. Reservar 15 para pruebas o diagnóstico explícito. `desktop_process_default` observa dos PID distintos incluso con igual origen, PID nuevo al cambiar de app y demos índice, audio y player funcionando. `desktop_child_failure_no_fallback` fuerza fallo de arranque y crash, comprueba error visible, vecino operativo y ninguna ejecución local. Retirar display, shell y abi. Registrar ejecución real con `./dev build`, `./dev lab` y `./dev run`.

## M32 · Confinamiento Linux y presentación

Partir de los límites, seccomp y `NO_NEW_PRIVS` de IS01. Documentar en SECURITY.md la matriz de kernel, arquitectura y política admitidas. Alcance W/src/{sandbox,abi_child}.rs, pruebas W y A/tests/abi_process.rs. Para presentación añadir A/src/{host/surface,desktop}.rs y wasos-surface si hace falta. Retiradas abi, worker y, al tocar presentación, surface y display.

- [ ] **LX00 · A/tests/{process,abi_process}.rs** Comparar filtros seccomp del hijo con los heredados en lugar de fijar el total a uno. `sandbox_filter_inheritance` exige exactamente un filtro nuevo en ambos workers con y sin filtro previo. `sandbox_missing_filter_rejected` detecta incremento cero aunque el padre ya esté confinado. Mantener comprobaciones de modo, límites y NoNewPrivs. Retirar worker y abi.
- [ ] **LX01 · W** Verificar orden de arranque antes de procesar contenido no confiable, descriptores permitidos, descarte de capacidades y límites. `child_linux_hardening_state` inspecciona el proceso real. `child_inherited_authority_attack` detecta descriptor heredado o privilegio residual y bloquea el arranque.
- [ ] **LX02 · W** Aislar user, net, mnt y pid con montaje mínimo, sin red y con recolección de descendientes. `child_namespace_isolation` compara espacios padre/hijo y confirma que sigue renderizando. `child_namespace_denied_attack` fuerza falta de soporte y exige error explícito en el perfil protegido. Sin degradación automática.
- [ ] **LX03 · W, A** Verificar sesiones largas y presupuesto agregado. El límite CPU de IS01 es acumulativo. `child_long_session_budget` mide tiempo de CPU, memoria y progreso bajo actividad sostenida. `child_aggregate_exhaustion_attack` satura varias pestañas y exige recuperar cuotas sin perder la ventana. Fijar presupuestos reproducibles antes del caso.
- [ ] **FB01 · W, A** Medir bytes copiados, latencia p50/p95 y memoria con dos tamaños de superficie y fijar umbral de mejora antes de FB02. `frame_transport_baseline` publica una línea base repetible. `frame_oversize_rejected` verifica el límite actual de IPC sin reservas desproporcionadas.
- [ ] **FB02 · W, A** Probar dos slots memfd de tamaño fijo, creados por el padre, sin descriptores ambientales adicionales. Validar formato, dimensiones, stride, rango, secuencia y generación en el padre. `shared_frame_alternation` verifica publicación, devolución y cero bytes RGBA en el canal de control. `shared_frame_mutation_attack` prueba truncado, escritura concurrente y reutilización prematura. Exigir lectura segura incluso con hijo hostil. Si hace falta copiar para mantener esa garantía, registrar la copia y dejar abierta la meta zero-copy.
- [ ] **FB03 · A, D, W** Integrar redimensionado, descarte de frames viejos y cierre con slot en vuelo. `desktop_shared_frame_benchmark` compara con FB01 en el mismo equipo. `desktop_shared_frame_crash_attack` exige cero mapeos y descriptores retenidos, barra intacta y progreso de otra pestaña. Distinguir transporte, copia desde memoria Wasm y subida a pantalla.

## M33 · GPU fuera del proceso de confianza

Alcance Q, P/src/gpu.rs si cambia el contrato, A/src/{host/gpu,wiring/gpu,desktop,main}.rs y D para composición. Mantener `remove_gpu`, `remove_display` y la ruta SDL sin GPU. Perfil para terceros con GPU de apps apagada hasta demostrar las tres filas. Si no se puede acotar un controlador, excluirlo del perfil admitido.

- [ ] **GP01 · A, D** Separar la superficie de app de la barra y confirmaciones confiables. `desktop_cpu_composition` mantiene presentación RGBA sin Vulkan. `gpu_content_bounds_attack` rechaza dimensiones y recortes que invaden la barra.
- [ ] **GP02 · Q, A** Trasladar compilación WGSL, wgpu y Vulkan al proceso auxiliar con permisos mínimos de dispositivo y mensajes validados. `gpu_process_render` verifica PID y resultado de textura, sin inicialización Vulkan en el host. `gpu_process_crash_attack` mata al auxiliar y preserva barra, sesiones y salida CPU.
- [ ] **GP03 · Q, A** Acotar compilaciones, comandos, memoria contabilizada y trabajo en vuelo por sesión y global. `gpu_budget_recovery` recupera recursos tras cierre. `gpu_watchdog_timeout_attack` simula bloqueo y exceso con un proveedor controlado. Registrar límites reales del driver y ensayos físicos. Matar el proceso por sí solo no acredita interrupción del trabajo en GPU.

## M34 · Puerta para terceros

- [ ] **REL01 · SECURITY.md, manual, scripts y A/tests** Enumerar plataforma, versiones, mitigaciones JIT y de canal lateral, proveedores habilitados, recursos medidos, auditoría reciente, campañas de fuzzing, canal de incidencias, actualización y reversión. `release_supported_profile` verifica evidencias y arranque del perfil exacto. `release_missing_control_rejected` retira un control requerido y exige bloqueo. Sin excepciones implícitas por pasar gate. Toda ruta expuesta debe estar verificada. Documentar decisión humana de publicación por separado. Exigir ruta absoluta explícita o junto a `current_exe()` para `wasos-media-helper` (sin fallback relativo al `cwd`).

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

Pendiente como capacidad de plataforma: exponer handles GPU opacos de los planos de vídeo en `wasos_v0` (sin exponer píxeles a memoria Wasm) para que cualquier app pueda componer el vídeo dentro de su propio `gpu_submit` en lugar de depender del quad de vista previa del host.

### Experimentos independientes

| Prioridad al revisar | Demostración | Motivo para detener o revisar |
|---|---|---|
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
