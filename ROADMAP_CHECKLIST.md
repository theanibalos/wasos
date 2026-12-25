# Checklist activo de WasOS

**Fase activa: M36 · Modo estanco (anti-exfiltración) y servicios locales efímeros.** Los **212 cierres acumulados (Fase 0–M35)** están archivados en [ROADMAP_DONE.md](ROADMAP_DONE.md) con su evidencia y límites. Único bloqueo físico previo: `UX01` (segundo equipo limpio). Decisión humana de publicación separada en [docs/DECISION_PUBLICACION.md](docs/DECISION_PUBLICACION.md).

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

- [ ] **UX01 · examples, www, A/tests, docs** *(bloqueado físicamente: pendiente de prueba en segundo equipo Linux limpio; pruebas automatizadas en verde)* Ensayar [la visión](VISION.md) desde proyecto vacío hasta apertura en un segundo equipo. `shared_app_two_machines` registra pasos, tiempos, dependencias, archivo elegido, persistencia consentida y cierre. `shared_app_file_network_attack` combina permisos de archivo y red y exige que un destino no autorizado no reciba datos. Repetir el caso mínimo sin manifiesto y sin proveedores opcionales. Registrar qué ocurre si la propia app tiene red autorizada. [Ficha](docs/ENTREGAS.md#ux01) · [Evidencia](docs/evidence/UX01.md)

## M36 · Modo estanco (anti-exfiltración) y servicios locales efímeros

- [ ] **AIR01 · P/src/{display,net}.rs, D, A/src/{host,desktop}/, A/tests/net.rs** Añadir un **switch de Modo Estanco (sin salida de datos)** visible en la barra confiable (`chrome`) por pestaña/sesión. Al activarlo, el host revoca y bloquea `fetch`, `ws` y navegación externa para esa sesión (incluso si la app ya tenía permisos de red o abre archivos locales confidenciales), respaldado por el namespace de red vacío (`CLONE_NEWNET`) de `wasos-abi-child`. `airgap_local_file_offline_work` comprueba que la app sigue funcionando sobre archivos locales elegidos con cero paquetes salientes. `airgap_exfiltration_attack` intenta enviar datos por `fetch`, `ws` y redirección de navegación con el switch activo y exige bloqueo total en el host. Retirar `net` y `https`.
- [ ] **SRV01 · P/src/net.rs, W, A/src/{host,wiring,desktop}/, A/tests/net.rs** Permitir **servicios locales efímeros en 1 clic (`127.0.0.1`) sin Docker**: mediante confirmación explícita en la barra confiable, el **host** enlaza estrictamente `127.0.0.1:<puerto>` (`>= 1024`) y reenvía conexiones TCP acotadas por IPC al hijo Wasm (el hijo nunca recibe red real ni `listen` directo). Cerrar la pestaña, navegar o activar **Modo Estanco** (`AIR01`) cierra el socket al instante. `local_port_loopback_roundtrip` verifica petición/respuesta desde un cliente local hacia la app Wasm y liberación del puerto al cerrar. `local_port_bind_escape_attack` rechaza `0.0.0.0`, puertos `< 1024`, falta de consentimiento y tráfico tras cierre o con `AIR01` activo. Retirar `net`.
- [ ] **DEV01 · examples/, www/, A/tests/** App `.wasm` de referencia de servicio de desarrollo efímero en 1 clic (p. ej. almacén/DB tipo SQLite/PGlite o servidor HTTP local en `127.0.0.1` con interfaz gráfica en vivo dentro de la misma pestaña y cero persistencia al cerrar, usando el perfil de cuotas `ABI04` si necesita memoria lineal ampliada). `ephemeral_dev_server_ui` verifica arranque, consulta/uso por `127.0.0.1`, inspección visual en la pestaña y limpieza al cerrar. `ephemeral_dev_server_isolation_attack` comprueba cero acceso a disco no consentido y cero salida externa.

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
