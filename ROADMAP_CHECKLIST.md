# Checklist de WasOS

**Fase 0 completada** · M01 completado. M02 activo. Siguiente ID I03.

## Puerta de cada ID

Orden estricto de arriba abajo. Un ID queda habilitado cuando el anterior tiene evidencia y está verde. Cada fila exige ambas pruebas y la regresión acumulada. Alcance P = crates/wasos-protocol, K = crates/wasos-kernel, A = crates/wasos-app, F = fixtures. Las pruebas de integración residen en A/tests. Los controles de arquitectura pueden emplear cargo metadata y fixtures sintéticos.

Después de generar Cargo.lock en K01, ejecutar en cada ID

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo test --workspace --locked
```

Ejecutar además cada caso por nombre con cargo test --locked -p PAQUETE NOMBRE y las features que correspondan. Confirmar que el caso aparece y pasa. Desde K10 repetir la matriz de composición en invocaciones separadas. Aislar los arneses que lanzan Cargo para que nunca invoquen su propia suite recursivamente. Para saturación y concurrencia usar reloj simulado, presupuestos de pasos y un supervisor externo con plazo finito.

## Fase 0 · Microkernel sin aplicaciones reales

- [x] **K01 · raíz, P, K, A** Crear workspace mínimo, versión de protocol y arranque diagnóstico vacío desde wiring.rs. Válida `empty_boot` comprueba salida satisfactoria sin proveedores. Adversarial `forbidden_edge` verifica el grafo real y detecta una dependencia prohibida inyectada en una copia de sus metadatos. [Evidencia](docs/evidence/K01.md)
- [x] **K02 · P** Implementar trama de control v1 y errores. Válida `frame_roundtrip` compara vector binario fijo y tamaño máximo. Adversarial `malformed_frame` cubre truncamiento, longitud desbordada, versión desconocida y exceso de un byte sin pánico ni reserva desproporcionada. [Evidencia](docs/evidence/K02.md)
- [x] **K03 · P, K** Crear sesiones y puertos con identidad asignada por el host. Válida `distinct_sessions` identifica dos titulares. Adversarial `forged_sender` intenta usar la identidad de la otra sesión y comprueba cero entregas con emisor falso. [Evidencia](docs/evidence/K03.md)
- [x] **K04 · P, K** Introducir permisos acotados por titular, proveedor, operación y recurso. Válida `scoped_grant` acepta exactamente lo concedido. Adversarial `wrong_scope` prueba ausencia de permiso, token inventado, titular ajeno y cada dimensión alterada. [Evidencia](docs/evidence/K04.md)
- [x] **K05 · K** Implementar revocación y vencimiento con reloj inyectado. Válida `grant_lifetime` verifica el intervalo válido. Adversarial `stale_grant` prueba el instante límite, la revocación repetida y la reutilización del permiso retirado. [Evidencia](docs/evidence/K05.md)
- [x] **K06 · P, K** Implementar envío acotado y no bloqueante. Válida `queue_recovers` llena, drena y recupera capacidad. Adversarial `queue_flood` satura por emisor, receptor y límite global. Comprobar Full y contadores acotados sin reservar por cada rechazo. [Evidencia](docs/evidence/K06.md)
- [x] **K07 · K** Repartir turnos y reservar progreso para el control del host. Válida `fair_delivery` verifica orden por emisor. Adversarial `no_starvation` mantiene un productor saturado y exige progreso del segundo y de la revocación en un número acotado de turnos. [Evidencia](docs/evidence/K07.md)
- [x] **K08 · P, K** Vincular cada respuesta a una solicitud y revalidar antes de entregar. Válida `matching_reply` entrega una vez al titular. Adversarial `late_reply` prueba duplicados, proveedor equivocado y revocación entre admisión y entrega. Ningún efecto del doble se confirma después de revocar. [Evidencia](docs/evidence/K08.md)
- [x] **K09 · K, A** Cerrar una sesión y reclamar sus recursos contabilizados. Válida `session_cleanup` devuelve cuotas y colas al nivel inicial. Adversarial `close_under_load` cierra dos veces con colas llenas, reutiliza un slot y rechaza el puerto antiguo mientras otra sesión progresa. [Evidencia](docs/evidence/K09.md)
- [x] **K10 · P, K, A, F, raíz** Definir el contrato de proveedor y conectar dos dobles opcionales mediante wiring.rs. Válida `feature_matrix` ejecuta sin features, cada una sola y ambas juntas. Adversarial `duplicate_provider` rechaza IDs duplicados sin cambiar el proveedor original. [Evidencia](docs/evidence/K10.md)
- [x] **K11 · P, K, A, F** Retirar y volver a registrar un proveedor. Válida `provider_restart` comprueba stop único y nueva instancia. Adversarial `stale_provider` exige Unavailable durante ausencia y deniega permisos, mensajes y respuestas de la instancia vieja tras reemplazo. [Evidencia](docs/evidence/K11.md)
- [x] **K12 · A** Verificar independencia física en una copia temporal. Válida `remaining_provider` ejecuta el proveedor superviviente. Adversarial `remove_provider` elimina por turno cada doble, registro y entradas Cargo, regenera el lock y exige compilación sin cambios en P, K ni el otro doble. No tocar el árbol original. [Evidencia](docs/evidence/K12.md)
- [x] **K13 · A** Cerrar Fase 0 con una demostración reproducible. Válida `kernel_scenario` abre dos sesiones, concede una operación, comprueba entrega y termina sin recursos pendientes. Adversarial `kernel_churn` repite 100 ciclos de saturación, revocación, retirada y cierre con semilla fija. Comprobar progreso de la sesión sana y ausencia de crecimiento en recursos vivos. [Evidencia](docs/evidence/K13.md)

## M01 · Worker local Wasmtime

K13 verificado. Objetivo de laboratorio con fixtures propios en el mismo proceso. El host elige el archivo y entrega una lectura acotada. El guest recibe cero permisos, imports y llamadas al host. Mantener cerrada la ejecución de terceros hasta verificar M02.

**Perfil de prueba** · Módulo core binario sin manifiesto, exportación `run() -> i32`. Convención privada de los fixtures. El ABI público sigue [abierto](OPEN_QUESTIONS.md). Los bytes permanecen fuera del bus.

**Presupuestos iniciales de ensayo** · 1 MiB de entrada, una compilación simultánea, una instancia por ejecución, una memoria de hasta 16 páginas de 64 KiB, una tabla de hasta 256 entradas y 100 000 unidades de fuel compartidas entre inicio y llamada. Cancelar al cerrar. Supervisar cada ensayo de ejecución en un hijo con plazo de 5 s después del build. Si vence, terminarlo y fallar la prueba. Registrar por separado el coste de compilación. Queda para M02 limitar CPU y RAM totales del proceso.

**Alcance** · W = crates/wasos-worker. Usar pruebas unitarias en W e integración en A/tests. Permitir manifiestos y lockfile imprescindibles. Mantener K intacto. Aplicar la puerta acumulativa y guardar docs/evidence/Wnn.md por fila. Conservar K12 con todas las features incluso si sube el tiempo de compilación.

- [x] **W01 · W, raíz** Acotar la lectura antes del motor. `bounded_input` conserva los bytes exactos en lecturas parciales hasta el máximo. `oversized_input` corta una fuente interminable al byte límite + 1 sin entregar un módulo parcial. Sin Wasmtime aún. [Evidencia](docs/evidence/W01.md)
- [x] **W02 · W** Validar el perfil antes de instanciar. `valid_profile` acepta un binario con la firma prevista. `invalid_profile` rechaza texto, binario truncado, firma incorrecta e imports WASI o desconocidos. Identificar el import con diagnóstico acotado y comprobar cero instanciaciones. [Evidencia](docs/evidence/W02.md)
- [x] **W03 · W** Aplicar cuotas de memoria y tabla al crear y crecer. `store_budget` admite el límite exacto. `store_overflow` rechaza mínimos excesivos, recursos adicionales y crecimiento de una unidad sobre el máximo. Probar sin ejecutar código guest. [Evidencia](docs/evidence/W03.md)
- [x] **W04 · W** Ejecutar con presupuesto desde antes de instanciar. `run_value` devuelve 42. `fuel_exhausted` agota el presupuesto en la sección de inicio y en run por separado, detecta una recarga indebida entre ambas y permite otra ejecución sana. [Evidencia](docs/evidence/W04.md)
- [x] **W05 · W** Cancelar una ejecución activa. `worker_progress` completa una segunda ejecución independiente. `cancel_running` interrumpe un bucle ya iniciado con fuel suficiente, distingue cancelación de agotamiento y verifica liberación de la instancia. [Evidencia](docs/evidence/W05.md)
- [x] **W06 · P, W, A** Conectar el adaptador opcional en wiring.rs mediante `worker-local`. `worker_feature` verifica presencia y ausencia en las cuatro composiciones de K10. `worker_unavailable` exige error explícito al solicitar ejecución sin adaptador. Ninguna ruta arbitraria de usuario habilitada. [Evidencia](docs/evidence/W06.md)
- [x] **W07 · A, W** Vincular cada ejecución a una sesión. `worker_session` entrega una vez y libera al cerrar. `worker_closed` cierra durante la ejecución, confirma cancelación, reutiliza el slot y descarta la respuesta tardía sin afectar otra sesión. [Evidencia](docs/evidence/W07.md)
- [x] **W08 · A** Verificar retirada. `worker_restart` retira el adaptador, cancela trabajo y ejecuta con una instancia nueva. `remove_worker` borra W en una copia, ajusta solo Cargo y wiring.rs y repite K10 sin tocar K, P ni los dobles. [Evidencia](docs/evidence/W08.md)
- [x] **W09 · A, F** Cerrar M01 desde el host. `local_wasm` abre un .wasm local de prueba sin manifiesto y obtiene 42. `worker_limits` prueba bucle, crecimiento excesivo e import prohibido. Exigir motivo correcto, cero permisos y una ejecución sana tras cada rechazo. [Evidencia](docs/evidence/W09.md)

## M02 · Proceso aislado

**Objetivo** · Repetir M01 en un hijo desechable y mantener otra sesión operativa ante caída o intento de E/S. Depende de W09 verificado. Primer laboratorio en Linux x86_64. Mantener cerradas las rutas de terceros durante el ensayo.

**Contrato** · Un hijo por ejecución. El host entrega hasta 1 MiB por una tubería privada y recibe exactamente una respuesta v1 por otra. Sin rutas, entorno heredado, credenciales de sesión ni permisos para el guest. Conservar los límites de M01 y una compilación a la vez. Comprobar la salida del proceso antes de entregar. Cerrar o retirar cancela, termina y recoge al hijo. Presupuestos iniciales de ensayo de 2 s de CPU, 2 GiB de espacio virtual y 5 s de pared. Supervisión externa de las pruebas tras compilar.

**Alcance** · P, W, A y sus pruebas por fila. K intacto. Composición exclusiva en wiring.rs. Puerta acumulativa y evidencia en docs/evidence/ID.md por cambio.

- [x] **I01 · P** Codificar una respuesta del hijo con Frame v1. `worker_reply` cubre i32 y todos los errores. `malformed_worker_reply` rechaza tipos desconocidos, versiones, longitudes, concatenaciones y cargas no canónicas. [Evidencia y relevo](docs/evidence/I01.md)
- [x] **I02 · W, A** Ejecutar fixtures en un hijo supervisado. `child_run` comprueba ida y vuelta y salida limpia. `child_failure` descarta salida parcial, excesiva o con terminación anómala y recoge al hijo. [Evidencia y relevo](docs/evidence/I02.md)
- [ ] **I03 · W, A** Acotar recursos y autoridad antes de procesar entradas. `child_budget` verifica límites efectivos y ejecución sana. `child_denied` comprueba denegación de archivos, red, creación de procesos y agotamiento de presupuesto.
- [ ] **I04 · A, W** Conectar el proveedor opcional al ciclo de sesión. `process_session` verifica composición y respuesta única. `process_close` cancela durante el trabajo, retira y reinstala sin respuestas tardías ni hijos vivos. Repetir ausencia y borrado en copia.
- [ ] **I05 · A** Cerrar M02 con `isolated_worker` y `worker_crash`. Repetir M01 y forzar caída e intento de E/S prohibida con progreso del host y de otra sesión.

## Piezas en espera

Descomponer solo la pieza siguiente tras cerrar la anterior. Cada proveedor opcional hereda las pruebas de activación, ausencia, retirada y borrado físico.

- [ ] **M03 · Shell y pestañas** Válida `tab_switch` cambia y cierra sesiones. Adversarial `origin_spoof` comprueba que la app no puede cubrir ni falsificar el indicador de origen del host.
- [ ] **M04 · Plano de datos** Válida `buffer_transfer` presta, sella y libera un buffer. Adversarial `invalid_buffer` rechaza rango desbordado, escritura tardía, exceso de cuota y referencia ajena.
- [ ] **M05 · Superficie gráfica** Válida `first_frame` dibuja desde Wasm con inicialización diferida. Adversarial `oversized_surface` rechaza dimensiones y comandos fuera de presupuesto sin dañar otra pestaña.
- [ ] **M06 · Input** Válida `focused_input` entrega eventos a la pestaña activa. Adversarial `focus_theft` prueba eventos en cola tras pérdida de foco y durante un diálogo del host.
- [ ] **M07 · Archivos locales** Válida `chosen_file` procesa un archivo concedido. Adversarial `file_escape` deniega archivos vecinos, enlaces fuera de alcance y uso tras revocación.
- [ ] **M08 · Servicio de red** Válida `approved_destination` usa transporte simulado. Adversarial `blocked_destination` prueba destinos internos, DNS cambiante, redirecciones y salida no autorizada con cero conexiones prohibidas.
- [ ] **M09 · Transporte HTTPS** Válida `direct_wasm_url` descarga un .wasm autocontenido desde servidor de prueba sin manifiesto. Adversarial `invalid_download` rechaza certificado incorrecto, tamaño excesivo y descarga incompleta antes de ejecutar.
- [ ] **M10 · Navegación** Resolver antes la cuestión de rutas. Válida `shared_article` abre enlace profundo y recorre historial. Adversarial `navigation_race` rechaza cambio de identidad y solicitudes de una generación cerrada.
- [ ] **M11 · Caché por contenido** Válida `cache_reuse` evita una descarga repetida autorizada. Adversarial `cache_poison` rechaza corrupción, publicación parcial y lectura entre orígenes sin permiso.
- [ ] **M12 · Lectura por bloques** Válida `partial_dataset` registra rangos reales y evita descargar regiones no consultadas. Adversarial `invalid_range` rechaza Content-Range, tamaño o hash incorrectos antes de entregar datos.

Accesibilidad, metadatos públicos y selección de ABI tienen [preguntas de diseño](OPEN_QUESTIONS.md). QUIC, audio, gamepad, almacenamiento persistente, servicios en procesos independientes y SDK quedan como extensiones sin compromiso de implementación simultánea.

## Plantilla para activar una pieza

Registrar objetivo observable, dependencias ya verificadas, rutas permitidas, contrato mínimo, autoridad que recibe, presupuesto, cancelación, prueba válida, prueba adversarial, prueba de retirada y evidencia de cierre. Si se necesitan varias propiedades independientes, crear un ID para cada una antes de programar.
