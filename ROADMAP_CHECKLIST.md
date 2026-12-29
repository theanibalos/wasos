# Checklist activo de WasOS

Trabajar en la primera fila abierta. Consultar [AGENTS.md](AGENTS.md) para el flujo y [la ficha del ID](docs/ENTREGAS.md) cuando exista.

**Límites de laboratorio** · Usar módulos y muestras controlados. La prueba de publicación se hace en entornos de prueba autorizados. Mantener la restricción hasta completar la integración y la decisión humana de publicación. Mantener permisos, cuotas, revocación y contención de fallos desde el primer cambio.

[Plan de vídeo local](docs/VIDEO_LOCAL.md) · [Plan de LLM local](docs/LLM_LOCAL.md) · [Portabilidad (Windows y Android)](docs/PORTABILIDAD.md) · [Registro de seguridad](SECURITY.md#registro-por-componente).

P = wasos-protocol, W = wasos-worker, A = wasos-app, D = wasos-display, Q = wasos-gpu, todos bajo `crates/`.

## Beta pública · Aplicaciones desconocidas en Linux x86_64

Cerrada tras `REL06` (aprobación humana el 2026-12-27 para `linux-x86_64-third-party-v1`, [Evidencia](docs/evidence/REL06.md)).

## Gateway GPU con WebGPU y extensiones WasOS

[Fichas y verificación por ID](docs/ENTREGAS.md#gateway-gpu). Adelanto autorizado mientras GP09 sigue abierto. Validar el gateway en AMD y NVIDIA físicas. Intel queda sin cobertura y pendiente en GP09 hasta disponer de hardware. GW01 usa GP07–08 y Aurora. GW08 no depende de CMP01 (el caso de caída durante `read_buffer` se verifica en CMP01). Cerrar cada ID de forma secuencial antes de abrir el siguiente. Cada fila exige caso válido, ataque, comparación de rendimiento, retirada y evidencia. No integrar si amplía la superficie de ataque, reduce el rendimiento o falta evidencia para decidir. Consultar el [checklist de relevo del gateway](docs/GATEWAY_RELEVO.md) para distinguir casos aprobados y cierres pendientes. Carga física suspendida por el usuario.

- [ ] **GW02 · Formato GPU único** (en curso, [evidencia](docs/evidence/GW02.md)). Sustituir el formato anterior, migrar productores y rechazar lotes obsoletos sin traducirlos.
- [ ] **GW03 · Capacidades por sesión** (verificado en VM, [evidencia](docs/evidence/GW03.md)). Conceder únicamente funciones y límites disponibles y autorizados.
- [ ] **GW04 · Envío acotado** (verificado en VM, [evidencia](docs/evidence/GW04.md)). Aplicar el límite de bytes antes de copiar o reservar en cada frontera del envío.
- [ ] **GW05 · Adaptador Rust** (verificado en VM, [evidencia](docs/evidence/GW05.md)). Renderizar un triángulo con `wgpu-wasos` desde WASM por el proveedor 22.
- [ ] **GW06 · Instancias** (verificado en VM, [evidencia](docs/evidence/GW06.md)). Dibujar geometría repetida con un envío agrupado y trabajo acotado.
- [ ] **GW07 · Extensión de vídeo** (verificado en VM, [evidencia](docs/evidence/GW07.md)). Componer planos de vídeo de solo lectura y dibujo estándar en el mismo lote.
- [ ] **GW08 · Pérdida del dispositivo** (verificado en VM, sin bloqueo de CMP01, [evidencia](docs/evidence/GW08.md)). Invalidar recursos y operaciones pendientes sin interrumpir una sesión sana.
- [ ] **GW08B · Recursos y errores en wgpu-wasos** (verificado en VM, [evidencia](docs/evidence/GW08B.md)). Ampliar el adaptador a bind groups, uniforms, texturas, samplers, profundidad, layouts de vértices flexibles y ámbitos de error recuperables antes de integrar librerías externas.
- [ ] **GW09 · Compatibilidad real** (bloqueado por upstream `egui-wgpu 0.38.1`). Renderizar una interfaz con `egui-wgpu` sin modificar su renderizador.
- [ ] **GW10 · Retirada de la API GPU anterior** (verificado en VM, [evidencia](docs/evidence/GW10.md)). Requiere que GW07 y GW08B cubran las operaciones usadas por los consumidores actuales; migrar el resto y verificar que solo se distribuye la interfaz nueva con sus extensiones.

## Estable · Validaciones tras REL06

- [ ] **GP09 · GPU física** (en curso, [evidencia parcial](docs/evidence/GP09.md)). Probar Intel y ampliar NVIDIA. Registrar equipo, controlador, transporte, recuperación ante caída del hijo y progreso de otra sesión. Comparar con AMD y documentar los límites del controlador.
- [ ] **FZ02 · Fuzzing prolongado**. Definir duración y cobertura objetivo antes de ejecutar campañas aisladas con sanitizadores. Conservar corpus, cobertura y regresiones reproducibles para cada fallo. Resolver los fallos de seguridad antes del cierre.
- [ ] **STAB01 · Resistencia**. Ejecutar sesiones de 24–72 h con carga normal, cierres y reinicios de auxiliares. Medir progreso de sesiones sanas y registrar bloqueos o caídas.
- [ ] **STAB02 · Liberación de recursos**. Comparar RAM, VRAM, procesos y descriptores con la línea base tras ciclos de apertura, cierre y caída. Fijar tolerancias antes de medir y descartar crecimiento sostenido o procesos huérfanos.
- [ ] **REL07 · Firma e integridad**. Verificar el paquete firmado antes de instalar. Rechazar firma ausente, clave ajena o contenido alterado sin modificar la instalación.
- [ ] **REL08 · Actualización atómica**. Ampliar REL05 con paquetes verificados por REL07. Interrumpir cada fase y comprobar que el arranque usa la versión anterior o la nueva completa, sin mezclar binarios ni requerir reparación manual.
- [ ] **REL09 · Compatibilidad Linux**. Definir distribuciones y versiones soportadas. Repetir REL03–05 y REL07–08 en instalaciones limpias de cada una y verificar el rechazo seguro cuando falta aislamiento.
- [ ] **STAB03 · Respuesta a vulnerabilidades**. Documentar canal privado, responsables, clasificación, corrección y aviso. Ensayar el procedimiento con un informe simulado hasta la entrega corregida.
- [ ] **STAB04 · Auditoría independiente**. Revisar aislamiento del host, permisos, IPC y auxiliares. Registrar alcance, hallazgos, correcciones verificadas y riesgos residuales con responsable.
- [ ] **REL10 · Validar la estable**. Exigir todas las validaciones anteriores de esta fase, repetir la puerta de REL06 sobre la candidata firmada y registrar la decisión humana para la matriz soportada.

## M49 · Cómputo GPU genérico (WGSL) y carga directa desde FileHandle (IA y cómputo 100% en `.wasm`)

En espera hasta REL06. CMP01–03 quedan fuera de los requisitos de publicación. El motor de inferencia o cómputo corre íntegro dentro del `.wasm` sandboxed, sin helpers nativos de LLM ni acoplamiento en WasOS.

- [ ] **CMP01 · P/src/gpu.rs, Q/, W/src/abi/ (readback `read_buffer` y perfil de cuotas sobre `GP07`)** Partir del subconjunto de cómputo WebGPU `GP07` ya existente (`Storage`, `create_bind_group`, `create_compute_pipeline`, `DispatchWorkgroups` validados por `naga` en `wasos-gpu-child`) para añadir lectura acotada `read_buffer` (GPU → `.wasm`) y un perfil de cuotas de VRAM, tamaño de buffer y dispatches de cómputo aprobado por el usuario, sin API específica de LLM ni dependencias de motores externos. Aplicar límites de workgroup, timeout por dispatch, cancelación y recuperación limpia ante caída del hijo GPU. `cmp01_wgsl_compute_pipeline_and_readback` y `cmp01_compute_oob_workgroup_timeout_and_crash_attack`. Retirar `gpu`.
- [ ] **CMP02 · P/src/gpu.rs, Q/, A/src/host/, W/src/abi/ (subida directa `FileHandle -> GPU buffer` por bloques)** Permitir que un `.wasm` suba rangos (`offset`, `len`) desde un `FileHandle` read-only elegido por el usuario directamente a un buffer GPU (`gpu_upload_from_file`) sin copiar gigabytes a la RAM lineal de `wasm32`, respetando titularidad, `O_NOFOLLOW`, cuotas de VRAM, revocación y liberación garantizada al cerrar la pestaña. `cmp02_file_handle_chunk_upload_to_gpu_buffer` y `cmp02_unowned_file_oob_and_vram_quota_attack`. Retirar `gpu`.
- [ ] **CMP03 · examples/chat/, www/chat.wasm, A/tests/ (inferencia LLM local 100% sandboxed en `.wasm`)** App `.wasm` de chat/inferencia que embebe su propio motor compilado a Wasm (sin helper nativo ni acoplamiento en WasOS), carga un modelo local (p. ej. `.gguf`) mediante selector nativo y `gpu_upload_from_file`, ejecuta cómputo en `wasos-gpu-child` y funciona íntegramente en modo **`ESTANCO`** (`AIR01`) con 0 bytes salientes. `cmp03_wasm_llm_compute_in_airgap` y `cmp03_wasm_llm_exfiltration_and_unconsented_file_attack`.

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
