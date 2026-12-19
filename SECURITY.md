# Modelo de amenazas inicial

Proteger el host, la identidad visible, los datos de cada sesión y la capacidad de las demás sesiones para seguir funcionando. Considerar hostiles los binarios, los metadatos de publicación, las entradas del bus y las respuestas remotas. Un archivo local o generado por un agente tampoco recibe permisos implícitos.

## Qué podemos demostrar en Fase 0

| Amenaza | Defensa y evidencia |
|---|---|
| Trama corrupta o gigante | K02 rechaza antes de reservar según tamaños no confiables. |
| Suplantación y reutilización de IDs | K03–K05 ligan puertos y permisos a generaciones y alcances. |
| Saturación o monopolio | K06–K07 acotan colas, distribuyen turnos y preservan el cierre. |
| Revocación con trabajo pendiente | K08 descarta mensajes y respuestas que han perdido autoridad. |
| Cierre o sustitución con referencias vivas | K09–K11 invalidan referencias y comprueban contadores. |
| Dependencias ocultas y fallos de integración | K12–K13 quitan proveedores y repiten el ciclo bajo carga. |

En esta fase el código nativo comparte proceso y es confiable. Los dobles simulan entradas hostiles. Estas pruebas no demuestran contención de un fallo nativo ni autorizan abrir aplicaciones de terceros.

## Condiciones para ampliar la exposición

- **Ejecución** · Sin WASI ambiental. Limitar tamaño, compilación, memoria, tablas, CPU y llamadas al host. Probar interrupción de bucles y recuperación del supervisor. Ejecutar contenido no confiable solo tras verificar el aislamiento del proceso.
- **Datos locales** · Entregar un recurso elegido y derechos mínimos. Distinguir leer, escribir y exportar. Evaluar la combinación de archivos y red. No otorgar acceso al shell del sistema por ser una herramienta de mantenimiento.
- **Red** · Separar la navegación iniciada por el host del acceso de la app a la red. Validar destino, resolución y conexión, incluidas variantes IPv6, redirecciones y destinos locales. Probar mediante simuladores sin relajar controles de producción.
- **Integridad** · El hash de un bloque comprueba correspondencia con el valor esperado. La procedencia de ese valor requiere una decisión de confianza independiente. Un manifiesto nunca puede conceder autoridad.
- **Interfaz** · Reservar identidad, avisos y permisos al host. El contenido de la app no modifica la identidad verificada. Tratar textos de descubrimiento y accesibilidad como datos no confiables.
- **Recursos externos** · Las cuotas del motor Wasm no limitan automáticamente GPU, codecs o E/S. Cada proveedor deberá probar su propio agotamiento, cancelación y recuperación.
- **Cadena de desarrollo** · Separar compilar fuentes ajenas de ejecutar el .wasm resultante. El navegador inicial solo abre artefactos. No ejecutar scripts de construcción incluidos por terceros al navegar.

Antes de publicar una versión para usuarios habrá que definir las plataformas admitidas, la actualización de dependencias vulnerables, los límites reales y el procedimiento de respuesta a incidentes.

## Checklist de endurecimiento (estado actual y pendientes)

Resumen verificable del estado real frente a ataques de JIT, canal lateral, drivers GPU y DoS:

### Defensas verificadas hoy (M01–M18)

- [x] **Sin WASI ni acceso ambiental al SO:** lista blanca estricta de `wasos_v0` (`surface_present`, `input_poll`, `time_now_ms`, `log`, `nav_request`) y seis imports GPU (`gpu_create_buffer`, `gpu_write_buffer`, `gpu_create_shader`, `gpu_create_pipeline`, `gpu_submit`, `gpu_destroy`).
- [x] **Cuotas anti-DoS en CPU, RAM y colas:** `8 MiB` de memoria lineal máxima por instancia, `20_000_000` de combustible por frame (corta bucles infinitos), `64 MiB` totales en superficies, `64` eventos por sesión / `256` globales, `1 MiB` de descarga TLS por recurso y máximo `1` solicitud `nav_request` por gesto.
- [x] **Presentación y GPU opcional** · Con `gpu`, el host recibe comandos y shaders WGSL, valida con wgpu/Naga y controla los handles. Limita los buffers contabilizados a 32 MiB por sesión y 128 MiB globales. El compositor Vulkan dibuja la escena debajo de la barra del host sin leer los píxeles 3D en CPU. El contenido 2D y la barra se suben como RGBA. Sin proveedor GPU se mantiene la presentación SDL de superficies RGBA.
- [x] **Red, integridad e identidad bajo control del host:** HTTPS obligatorio (`rustls` + X.509/SNI + `Content-Length`), guardia SSRF `is_public_ip` con fijación de IP, caché verificada por SHA-256 y confirmación confiable del host al cambiar de origen.
- [x] **Subprocesos acotados para trabajos simples (`worker-process`):** ejecución aislada en proceso hijo con `RLIMIT_*` y cierre de grupo de procesos (`M01`–`M02`).

### Pendiente antes de ejecutar apps de terceros en producción

- [ ] **Aislamiento de proceso por pestaña/origen en `wasos_v0`:** sacar la ejecución interactiva de `wasos-app` a subprocesos independientes del SO (uno por `VerifiedOrigin`/pestaña) para contener escapes de Cranelift JIT y ataques de canal lateral tipo Spectre entre pestañas o hacia el host.
- [ ] **Framebuffer zero-copy por memoria compartida (`memfd` / doble búfer):** transferir los frames desde el subproceso de la app hacia el proceso de presentación sin copiar varios MiB por tubería ni bloquear el hilo de la ventana.
- [ ] **Confinamiento Linux a nivel de kernel en subprocesos:** activar `seccomp-bpf` estricto (lista mínima de syscalls), `PR_SET_NO_NEW_PRIVS`, espacios de nombres vacíos (`user`/`net`/`mnt`/`pid`) y descarte de capacidades tras inicializar el worker.
- [ ] **Aislamiento y tiempo de ejecución GPU** · Vulkan y el compilador de shaders aún se ejecutan dentro del host. La validación no acota el tiempo de ejecución de un shader ni la memoria interna del controlador. Reservar la demo para módulos de laboratorio hasta aislar el servicio y supervisar su consumo.
- [ ] **Higiene continua de dependencias y fuzzing:** auditoría periódica de CVEs en `wasmtime`/`cranelift`/`rustls` y fuzzing continuo de parsers, IPC y límites del ABI.

## Registro por componente

Durante la validación local, trabajar con módulos y muestras controlados. La etiqueta «local» nunca otorga permisos. Mantener desde el primer cambio los límites de entrada y recursos, la comprobación de titular y generación, la revocación y una prueba adversarial. El endurecimiento posterior no justifica omitir esas propiedades ni cerrar un ID con una vulneración de aislamiento conocida.

En cada ID del [checklist](ROADMAP_CHECKLIST.md), actualizar la fila del componente o crearla. Enlazar la evidencia del control probado y describir qué queda pendiente, cómo verificarlo y qué uso sigue bloqueado. Si aparece un riesgo sin ID, asignarle seguimiento en el checklist antes del cierre. Una fila de planificación no acredita una defensa implementada. Mantener el historial de cierres en docs/evidence.

| Componente | Amenaza y control exigido al construir | Pendiente antes de ampliar el uso |
|---|---|---|
| Navegación y ABI | Evitar heredar autoridad durante init y revocar al cambiar de generación (OR01). | UI00, IPC01–04, UI01–02 y LX00–03. Probar hijo hostil, bloqueo y aislamiento real antes de apps externas. |
| Archivos | Elección explícita, lectura acotada del mismo recurso y revocación (OS01–02, FSR01). | BR05 y UX01. Verificar sustitución y combinación de archivo y red antes de abrir acceso a terceros. |
| Media | MP4 y pistas son entradas hostiles. Limitar tamaños antes de reservar, tiempos y colas. El host elige el auxiliar instalado. Impedir que el módulo indique ejecutable, plugin, ruta o URL. Aislar parser y codecs nativos, validar también sus salidas y liberar referencias (MED00–07, incluidos MED01A, MED04A, MED05A y MUS01). | LAB02 permite hasta cuatro partes en loopback. Preparar solo archivos de confianza con FFmpeg local sin aislamiento. Los derivados son legibles por otros procesos locales. MPK01, BR08, DEP01, FZ01 y REL01. Incluir dependencias nativas, versiones compatibles, actualización del auxiliar, corpus MP4/H.264/AAC y recuperación tras caída. Verificar el confinamiento del proceso multimedia por separado del worker Wasm. |
| Audio | Evitar mezcla entre sesiones, limitar PCM pendiente y silenciar al cerrar (MED04–06 y MUS01). | BR02 y BR08. Probar que una caída no deja muestras sonando. |
| GPU y superficies | Comprobar sesión, generación, planos, dimensiones, stride y vida útil de texturas (MED05, TX04). | FB01–03 y GP01–03. Comprobar mutación concurrente, cuotas y protección de la barra. Mantener shaders ajenos fuera del perfil admitido hasta verificarlo. |
| Caché | Al saturarse, conservar límites, integridad y permisos entre orígenes. Separar contenido descartable de datos personales (C06). | C06 y REL01. Verificar que la presión de un origen no permite leer datos ajenos ni reactivar concesiones. Revisar privacidad y espacio libre antes de habilitar persistencia o deduplicación entre orígenes. |
| Storage | Vincular claves al origen del host y limitar disco. Evitar colisiones de nombres locales (KV01–02 y APP01). | BR09 y REL01. Demostrar separación al reiniciar, borrado selectivo y política de persistencia visible. |
| Entrada y portapapeles | Validar foco, gesto y texto. Descartar respuestas tardías (OS01–05). | TB02, BG01, GAME01, IPC04 y BR06. Probar que un hijo no puede inventar una activación ni leer sin foco. |
| Red | Autorizar destino y acotar respuestas, canales y colas. Conservar [NW02](docs/evidence/NW02.md) y [NW03](docs/evidence/NW03.md). | BR03–04, PUB01 y UX01. Revalidar destino, cancelación y permisos combinados en el proceso aislado. |

**Plantilla de seguimiento** · Componente e ID de origen, entrada hostil, autoridad y límite, control probado con enlace, riesgo residual, uso restringido, ID pendiente, prueba de cierre y evidencia final.
