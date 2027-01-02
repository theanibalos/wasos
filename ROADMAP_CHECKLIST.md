# Checklist activo de WasOS

Trabajar en la primera fila abierta. Consultar [AGENTS.md](AGENTS.md) para el flujo y [la ficha del ID](docs/ENTREGAS.md) cuando exista.

**Límites de laboratorio** · Usar módulos y muestras controlados. La prueba de publicación se hace en entornos de prueba autorizados. Mantener la restricción hasta completar la integración y la decisión humana de publicación. Mantener permisos, cuotas, revocación y contención de fallos desde el primer cambio.

[Plan de vídeo local](docs/VIDEO_LOCAL.md) · [Plan de LLM local](docs/LLM_LOCAL.md) · [Portabilidad (Windows y Android)](docs/PORTABILIDAD.md) · [Registro de seguridad](SECURITY.md#registro-por-componente).

P = wasos-protocol, W = wasos-worker, A = wasos-app, D = wasos-display, Q = wasos-gpu, todos bajo `crates/`.

## Beta pública · Aplicaciones desconocidas en Linux x86_64

Cerrada tras `REL06` (aprobación humana el 2026-12-27 para `linux-x86_64-third-party-v1`, [Evidencia](docs/evidence/REL06.md)).

## Gateway GPU con WebGPU y extensiones WasOS

Cerrado el 2026-12-29 (`GW01`–`GW08B` y `GW10` verificados en Debian/Xeon y en AMD Radeon / NVIDIA GTX 1650 físicas; [fichas](docs/ENTREGAS.md#gateway-gpu)). `GW09` (`egui-wgpu 0.38.1`) se retiró porque su código llama incondicionalmente a `wgpu::web_sys::window()` en `wasm32`, inyectando imports `__wbindgen_*` rechazados por WasOS; `egui-wasos` sigue cubriendo el caso de interfaz.

## Estable · Validaciones tras REL06

### Ejecución y portabilidad GPU antes de la estable

Conservar el [microkernel](ARCHITECTURE.md) y el proveedor opcional 22. [Fronteras y puerta común](docs/ENTREGAS.md#ejecución-gpu-y-portabilidad). `GP09` y `GQ14` (Intel física) quedan aplazados hasta disponer de hardware Intel y no bloquean el trabajo actual de optimización, cuotas para juegos grandes ni fricción con IA. `CMP04` conserva su alcance independiente.

**Entregas agrupadas.** Cada ID conserva su cambio y sus dos casos. Las líneas estimadas incluyen código nuevo o modificado a mano, sin documentación ni archivos generados. Cada entrega comparte una [validación](docs/ENTREGAS.md#condiciones-comunes-de-gq01-a-gq14).

| Entrega | IDs | Resultado comprobable | Implementación | Pruebas |
|---|---|---|---:|---:|
| 1 | GQ01–02 | Orden y cuotas entre envíos | 250–500 | 400–700 |
| 2 | GQ03–05 | Pasadas en orden, efectos únicos y retirada | 500–1.000 | 600–1.000 |
| 3 | GQ06–08 | Límites efectivos, finalización y lectura asíncrona | 1.500–2.500 | 900–1.500 |
| 4 | GQ09–11 | Regiones y copias dentro de la GPU | 900–1.500 | 700–1.200 |
| 5 | GQ12–13 | Exportación y paridad C/Rust | 700–1.300 | 600–1.000 |
| 6 | GQ14 | Validación física tras GP09 | 0–150 | 150–350 |

**Primero, que el trabajo aceptado produzca el resultado correcto.**

Entrega 1 (`GQ01`–`GQ02`), Entrega 2 (`GQ03`–`GQ05`), Entrega 3 (`GQ06`–`GQ08`), Entrega 4 (`GQ09`–`GQ11`) y Entrega 5 (`GQ12`–`GQ13`) cerradas ([GQ01](docs/evidence/GQ01.md), [GQ02](docs/evidence/GQ02.md), [GQ03](docs/evidence/GQ03.md), [GQ04](docs/evidence/GQ04.md), [GQ05](docs/evidence/GQ05.md), [GQ06](docs/evidence/GQ06.md), [GQ07](docs/evidence/GQ07.md), [GQ08](docs/evidence/GQ08.md), [GQ09](docs/evidence/GQ09.md), [GQ10](docs/evidence/GQ10.md), [GQ11](docs/evidence/GQ11.md), [GQ12](docs/evidence/GQ12.md), [GQ13](docs/evidence/GQ13.md)).

**Validaciones aplazadas (no bloquean el trabajo actual).**

- [ ] **GP09 · GPU física** (aplazado hasta disponer de Intel, [evidencia parcial](docs/evidence/GP09.md)). Probar Intel y comparar con AMD y NVIDIA. Registrar equipo, controlador, transporte, recuperación ante caída del hijo y progreso de otra sesión. Comparar con AMD y documentar los límites del controlador.
- [ ] **[GQ14](docs/ENTREGAS.md#gq14) · Validación física** (aplazado tras GP09). Comprobar la misma carga y la continuidad de otra sesión en AMD, NVIDIA e Intel, incluida la retirada del proveedor.

### Endurecimiento tras auditoría (2027-01-01)

Correcciones prioritarias de hallazgos reproducidos en `41de5a9`. SEC01–SEC04 cerrados tras la puerta local: [SEC01](docs/evidence/SEC01.md), [SEC02](docs/evidence/SEC02.md), [SEC03](docs/evidence/SEC03.md), [SEC04](docs/evidence/SEC04.md). Las pruebas inconclusas de GPU y memoria multimedia no se consideran fallos confirmados. No activa proveedores ni autoriza publicación. SEC05–SEC06 requieren candidata real de CI además de la validación local.

- [ ] **SEC05 · Cobertura de dependencias nativas por artefacto · Implementado, pendiente CI real**. Auditar versiones realmente utilizadas y rechazar divergencias entre inventario y política. [Evidencia](docs/evidence/SEC05.md).
- [ ] **SEC06 · Trazabilidad de candidata · Implementado, pendiente CI real**. Vincular revisión, pruebas, inventario y huella del paquete a la decisión humana de publicación; nunca inferir aprobación. [Evidencia](docs/evidence/SEC06.md).

### Red pública multiorigen · Tras THR02

[Fichas y criterios de aceptación](docs/RED_PUBLICA.md) · [Checklist del laboratorio](docs/LAB_RED.md)

- [ ] **RED01 · Internet público multiorigen · En curso**. [Evidencia](docs/evidence/RED01.md). Implementar NETOPEN01–08 de corrido, con aislamiento entre pestañas, exclusión de redes internas y revocación. Una línea base, una comparación final y una puerta compartida para todo el bloque.

### Estable · Continuación de las validaciones

- [ ] **STAB01 · Resistencia · En curso (Debian remoto)**. Ejecutar sesiones de 24–72 h con carga normal, cierres y reinicios de auxiliares. Medir progreso de sesiones sanas y registrar bloqueos o caídas. [Evidencia](docs/evidence/STAB01.md).
- [ ] **SDKV1-01 · Paridad del SDK y alta de aplicaciones v1 · En curso**. [Evidencia](docs/evidence/SDKV1-01.md). Resueltos `wasos-init.py` (vende `wasos-abi`), cuerpo HTTP opcional en `IoOp::Fetch`, demultiplexación de CQ por `req_id` y buffers de salida en los wrappers asíncronos del SDK (`net::fetch_*`, `resources::read_*`, `gpu::read_*`, `fs::*pick_*`), demos recompiladas (`15/15` en `wasos_v1`, `www/sqlite.wasm` retirado) y docs sincronizadas. Pendiente puerta local desde terminal limpia (`m32_lx00::sandbox_filter_inheritance` falló por FDs heredados del runner).
- [ ] **REL07 · Firma e integridad**. Verificar el paquete firmado antes de instalar. Rechazar firma ausente, clave ajena o contenido alterado sin modificar la instalación.
- [ ] **REL08 · Actualización atómica**. Ampliar REL05 con paquetes verificados por REL07. Interrumpir cada fase y comprobar que el arranque usa la versión anterior o la nueva completa, sin mezclar binarios ni requerir reparación manual.
- [ ] **REL09 · Compatibilidad Linux**. Definir distribuciones y versiones soportadas. Repetir REL03–05 y REL07–08 en instalaciones limpias de cada una y verificar el rechazo seguro cuando falta aislamiento.
- [ ] **STAB03 · Respuesta a vulnerabilidades**. Documentar canal privado, responsables, clasificación, corrección y aviso. Ensayar el procedimiento con un informe simulado hasta la entrega corregida.
- [ ] **STAB04 · Auditoría independiente**. Revisar aislamiento del host, permisos, IPC y auxiliares. Registrar alcance, hallazgos, correcciones verificadas y riesgos residuales con responsable.
- [ ] **REL10 · Validar la estable**. Exigir todas las validaciones anteriores de esta fase, repetir la puerta de REL06 sobre la candidata firmada y registrar la decisión humana para la matriz soportada.
- [ ] **FZ02 · Fuzzing prolongado** *(aplazado para una etapa posterior)*. Definir duración y cobertura objetivo antes de ejecutar campañas aisladas con sanitizadores. Conservar corpus, cobertura y regresiones reproducibles para cada fallo. Resolver los fallos de seguridad antes del cierre.

## M49 · Cómputo GPU genérico (WGSL) y carga directa desde FileHandle (IA y cómputo 100% en `.wasm`)

Cerrado el 2026-12-31 (`CMP01`–`CMP04`; [CMP01](docs/evidence/CMP01.md), [CMP02](docs/evidence/CMP02.md), [CMP03](docs/evidence/CMP03.md), [CMP04](docs/evidence/CMP04.md)). CMP01–04 quedan fuera de los requisitos de publicación. El motor de inferencia o cómputo corre íntegro dentro del `.wasm` sandboxed, sin helpers nativos de LLM ni acoplamiento en WasOS.

## Piezas en espera

Estas propuestas no son IDs habilitados. Al activarlas, convertir cada paso en una fila con ficha, casos y retirada. No se resuelven aquí las [preguntas de diseño](OPEN_QUESTIONS.md).

### Red · Opcionales tras RED01, sin bloquear la estable

[Fichas y criterios de aceptación](docs/RED_PUBLICA.md) · [Checklist del laboratorio](docs/LAB_RED.md)

- [ ] **RED02 · Panel y control temporal · En curso**. [Evidencia](docs/evidence/RED02.md). Agrupar NETSTAT01, NETUI01, NETBLOCK01 y NETLIMIT01. Retirar extras costosos sin afectar a RED01.
- [ ] **RED03 · Player y streaming · En curso**. [Evidencia](docs/evidence/RED03.md). Agrupar STREAM01–05 desde MP4 remoto hasta HLS en directo. Depende de RED01 y puede activarse sin RED02.

### Refactor del host y del ensamblaje

[Revisión y checklist RH01–RH27](docs/REFACTOR_HOST.md) completado en las 3 olas inspiradas en MicroCoreOS Go v3: escudo de fronteras en CI (`RH01`, `RH21`, `RH25` y `RH17` en todo `wiring/`), desacople real de red/media/sockets (`RH02`–`RH10`, `RH24`) y despiece vertical con resiliencia uniforme (`RH11`–`RH20`, `RH22`–`RH23`, `RH26`–`RH27`). Se mantienen `wasos-kernel` síncrono y la composición estática en `wiring/` sin cambiar la ABI ni conceder red al decodificador.

### SDK · Fachada opcional WASI Preview 1

Proponer `sdk/wasos-wasi` para aplicaciones recompiladas. Inventariar cada función de Preview 1 y documentar su equivalente en `wasos_v1`, las diferencias semánticas y los casos sin soporte. Traducir firmas, estructuras, descriptores y errores dentro del módulo. Devolver el error WASI correspondiente cuando falte soporte. Sin duplicar proveedores ni ampliar el microkernel.

Empezar con una lectura desde un archivo autorizado mediante `IoOp::FsRead`. Comparar bytes y posición con la API nativa. Comprobar que un descriptor revocado o ajeno no entrega datos. El host conserva la autoridad, las cuotas y la revocación incluso si se omite la fachada. Verificar que el módulo adaptado funciona con WASI-lite apagado y que se puede retirar la biblioteca sin afectar al SDK nativo.

### WasOS 10× · Consumo por aplicación

[Checklist general](docs/WASOS_10X.md) para comprobar si WasOS puede usar como máximo el 10 % de la RAM de Chrome con cargas equivalentes y aislamiento intacto. Incluye la [fase GPU](docs/MEMORIA_GPU.md).

### GPU · Memoria y presentación

[Checklist de memoria GPU](docs/MEMORIA_GPU.md) para medir Chubasco, reducir reservas y verificar el aislamiento entre sesiones. Activar cada cambio por separado según la evidencia.

### GPU · Ampliaciones sujetas a evidencia

Tras GQ13, activar por separado solo con una aplicación reproducible que demuestre la limitación. Comparar primero una solución dentro del guest. La evaluación no compromete a cubrir WebGPU entero ni a mantener adaptadores por biblioteca.

| Señal | Qué medir antes de activar |
| --- | --- |
| Shader portable o geometría que requiere reescribir los datos | Nombres configurables de entrada y atributos de vértice, bytes convertidos y coste de carga frente al cambio en el guest. |
| Pérdida de precisión en edición o cálculo | Error frente a referencia para color flotante y coste en VRAM por uso y formato. |
| Muestreo volumétrico o cambio de escala costoso | Mipmaps, arrays o texturas 3D frente a teselas y atlas. |
| Tránsito innecesario entre cómputo y dibujo | Texturas de almacenamiento y copias búfer–textura, con permisos y coherencia por región. |
| Cargas reales de vídeo o inferencia | Copias por etapa, latencia, memoria, resultado de referencia y recuperación. Mantener el motor dentro de la aplicación. |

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

Ya implementado como capacidad de plataforma: `media_ctrl` (operación `VideoPlanes`) en `wasos_v1` expone handles GPU opacos de solo lectura `(y, u, v)` para que cualquier app componga uno o varios vídeos dentro de su propio `gpu_submit` (verificado con `multi_video_gpu_planes_independent_layout` y `media_video_planes_readonly_and_ownership_attack`).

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
| Carga continua (*streaming*) por rangos y sectores | Activos pesados (> decenas de MiB) servidos fuera del `.wasm`. | Streaming por rangos con `IoOp::ResourceRead`, `io_poll` y `io_cancel`, subida a GPU liberando RAM lineal del guest, cancelación al cambiar de sector y pruebas de rendimiento (tiempo de arranque, latencia de frame y liberación al cerrar). |
| Rebobinado y bifurcación determinista (*Time-Travel*) | Se activa la capacidad explorada en [IDEAS.md](IDEAS.md) (ideas 2, 6, 7 y 8). | Canonicalización de `NaN`, snapshots periódicos o incrementales (páginas sucias para apps con mucha RAM) + log acotado de `(dt_ms, AbiEvent)` y rehidratación explícita de GPU/audio/red, garantizando que ningún snapshot transporte permisos ni `VerifiedOrigin`. |

## Plantilla para activar una pieza

- **ID y objetivo observable** · Dependencias verificadas, escenario de usuario y criterio cuantitativo si procede.
- **Alcance y contrato** · Rutas permitidas, formato, versión, errores, compatibilidad y comportamiento sin proveedor. Identificar qué detalle del proveedor puede cambiar sin tocar la app y qué prueba lo verifica.
- **Autoridad y presupuesto** · Titular, recurso, consentimiento, límites por operación, sesión y globales.
- **Cancelación y retirada** · Navegación, pérdida de foco, timeout, cierre, caída y eliminación física.
- **Seguridad por componente** · Amenaza, defensa actual, prueba, riesgo residual, alcance permitido e ID de endurecimiento.
- **Pruebas y evidencia** · Paquete, features, nombres de caso válido y adversarial, observación esperada, retirada, destino, comandos de puerta, enlace y relevo.
