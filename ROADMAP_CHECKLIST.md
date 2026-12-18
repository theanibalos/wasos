# Checklist de WasOS

**Fase 0 y M01–M12 completados** · Todos los hitos del roadmap verificados (K01–K13, W01–W09, I01–I05, S01–S05, D01–D05, G01–G05, E01–E05, F01–F05, N01–N05, H01–H05, V01–V05, C01–C05, B01–B05).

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
- [x] **I03 · W, A** Acotar recursos y autoridad antes de procesar entradas. `child_budget` verifica límites efectivos y ejecución sana. `child_denied` comprueba denegación de archivos, red, creación de procesos y agotamiento de presupuesto. [Evidencia y relevo](docs/evidence/I03.md)
- [x] **I04 · A, W** Conectar el proveedor opcional al ciclo de sesión. `process_session` verifica composición y respuesta única. `process_close` cancela durante el trabajo, retira y reinstala sin respuestas tardías ni hijos vivos. Repetir ausencia y borrado en copia. [Evidencia y relevo](docs/evidence/I04.md)
- [x] **I05 · A** Cerrar M02 con `isolated_worker` y `worker_crash`. Repetir M01 y forzar caída e intento de E/S prohibida con progreso del host y de otra sesión. [Evidencia y relevo](docs/evidence/I05.md)

## M03 · Shell y pestañas

**Objetivo** · Gestionar pestañas con sesiones independientes del host, cambiar de pestaña activa, cerrar pestañas cancelando su sesión y reservar una banda de chrome e indicador de origen confiable controlado exclusivamente por el host. Sin GPU/GUI ni red real todavía (modelo lógico y geométrico que prepara la frontera para M05 y M06). Depende de Fase 0, M01 y M02 verificados (`I05`).

**Contrato** · Cada pestaña recibe un `TabId` monotónico nunca reutilizado, vincula una sesión del host y un `VerifiedOrigin` asignado solo por el host (nunca texto libre del guest). La geometría se particiona en banda de chrome reservada al host y área de contenido estrictamente disjunta; ningún contenido ni etiqueta no confiable puede cubrir el chrome ni alterar el origen verificado. La API de rutas sigue abierta hasta M10.

**Autoridad y presupuesto** · Sin autoridad de archivos, red ni ejecución de terceros. Límite inicial acotado e inyectable de 16 pestañas simultáneas, etiquetas no confiables saneadas hasta 128 caracteres, coordenadas sin signo sin desbordamiento y altura mínima reservada para la banda del host.

**Cancelación y retirada** · Cerrar una pestaña o retirar el proveedor opcional `shell` (ID 5, compuesto exclusivamente en `wiring.rs`) cierra inmediatamente las sesiones asociadas y cancela trabajos pendientes (incluidos hijos aislados de M02) de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, S = crates/wasos-shell, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Snn.md por cambio.

- [x] **S01 · P** Definir tipos de frontera del shell (`TabId`, `VerifiedOrigin`, `Rect`, `ShellError`) y saneado de etiquetas no confiables. `shell_types` comprueba orígenes canónicos, rectángulos disjuntos y saneado válido. `spoofed_origin` rechaza orígenes malformados, rutas disfrazadas, homóglifos, controles/BIDI y geometría desbordada. [Evidencia y relevo](docs/evidence/S01.md)
- [x] **S02 · S, raíz** Crear `crates/wasos-shell` con ciclo de vida de pestañas acotado y cambio de foco. `tab_lifecycle` abre, cambia y cierra pestañas reasignando la activa. `tab_limits` rechaza exceso de presupuesto, `TabId` inexistente o cerrado, doble cierre y reutilización de ID. [Evidencia y relevo](docs/evidence/S02.md)
- [x] **S03 · S** Reservar banda del host y validar geometría e indicador de origen. `chrome_layout` particiona chrome y contenido disjuntos exponiendo el origen verificado activo. `chrome_overlap` rechaza solapamiento con la banda del host, dimensiones inválidas e intento de sobrescribir el origen desde texto del guest. [Evidencia y relevo](docs/evidence/S03.md)
- [x] **S04 · A, S** Conectar el proveedor opcional `shell` en `wiring.rs` al ciclo de sesión de `Host`. `shell_feature` verifica composición, ausencia y cierre de sesión al cerrar pestaña. `remove_shell` retira el shell cancelando sesiones activas y verifica borrado físico de `S` en copia temporal sin tocar `K`, `P`, `W` ni los dobles. [Evidencia y relevo](docs/evidence/S04.md)
- [x] **S05 · A** Cerrar M03 con `tab_switch` y `origin_spoof`. `tab_switch` cambia y cierra pestañas con sesiones aisladas reales conservando otra operativa. `origin_spoof` comprueba que una app no puede cubrir la banda del host, falsificar el indicador de origen ni inyectar actualizaciones tardías tras cambio o cierre. [Evidencia y relevo](docs/evidence/S05.md)

## M04 · Plano de datos

**Objetivo** · Transferir bloques de datos fuera del bus de control mediante buffers con propietario, derechos, rangos validados, cuotas, sellado irreversible, préstamos acotados y reutilización segura sin enviar jamás punteros nativos. Depende de Fase 0, M01, M02 y M03 verificados (`S05`).

**Contrato** · Cada buffer pertenece a una sesión propietaria (`SessionId`) y se referencia solo por un `BufferHandle { id, generation }` opaco. Lecturas y escrituras validan rango comprobado (`offset + len <= capacity`) y derechos (`BufferRights`). Sellar (`Mutable -> Sealed`) congela el contenido de forma irreversible; solo un buffer sellado puede prestarse (`LeaseId`) en solo lectura a otra sesión autorizada. Al liberar (sin préstamos activos), la memoria se limpia a cero y la generación avanza para invalidar referencias antiguas.

**Autoridad y presupuesto** · Sin autoridad de archivos, red ni ejecución. Cuotas iniciales por defecto e inyectables en pruebas: 64 buffers simultáneos, 1 MiB por buffer, 4 MiB por sesión y 16 MiB globales; validar cuotas antes de reservar.

**Cancelación y retirada** · Cerrar una sesión o retirar el proveedor opcional `data-plane` (ID 6, compuesto exclusivamente en `wiring.rs`) invalida préstamos, limpia a cero y libera los buffers y cuotas de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, D = crates/wasos-data, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Dnn.md por cambio.

- [x] **D01 · P** Definir tipos de frontera del plano de datos (`BufferHandle`, `LeaseId`, `BufferRights`, `BufferRange`, `BufferError`, `DataPlaneLimits`) sin punteros nativos. `buffer_types` comprueba rangos, derechos, cuotas y handles con generación. `malformed_range` rechaza desbordamientos, fuera de capacidad y límites incoherentes. [Evidencia y relevo](docs/evidence/D01.md)
- [x] **D02 · D, raíz** Crear `crates/wasos-data` con asignación por propietario, cuotas y lectura/escritura acotada. `buffer_alloc` reserva, escribe, lee por rango y libera recuperando cuotas. `buffer_quota` rechaza exceso individual, por sesión, global, rango desbordado y acceso desde sesión ajena. [Evidencia y relevo](docs/evidence/D02.md)
- [x] **D03 · D** Implementar sellado irreversible, préstamos de solo lectura y reutilización segura con limpieza a cero y generaciones. `buffer_seal_lease` sella, presta, devuelve y reutiliza capacidad limpia. `buffer_stale_lease` rechaza escritura tras sellar, préstamo sin sellar, liberación con préstamos activos, devolución duplicada y handle obsoleto. [Evidencia y relevo](docs/evidence/D03.md)
- [x] **D04 · A, D** Conectar el proveedor opcional `data-plane` en `wiring.rs` al ciclo de sesión de `Host`. `data_feature` verifica composición, ausencia y liberación de cuotas al cerrar sesión. `remove_data` retira el proveedor liberando buffers/préstamos y verifica borrado físico de `D` en copia temporal sin tocar `K`, `P`, `W`, `S` ni los dobles. [Evidencia y relevo](docs/evidence/D04.md)
- [x] **D05 · A** Cerrar M04 con `buffer_transfer` e `invalid_buffer`. `buffer_transfer` reserva, escribe, sella, presta a otra sesión y libera devolviendo cuotas a cero. `invalid_buffer` rechaza rango desbordado, escritura tardía, exceso de cuota, referencia ajena y handle obsoleto sin dañar otra sesión. [Evidencia y relevo](docs/evidence/D05.md)

## M05 · Superficie gráfica

**Objetivo** · Presentar superficies RGBA por sesión/pestaña con inicialización diferida del framebuffer, comandos de dibujo acotados e integración con dibujo originado desde Wasm sin fijar un toolkit gráfico ni un ABI público (siguen abiertos en `OPEN_QUESTIONS.md`). Depende de Fase 0 y M01–M04 verificados (`D05`).

**Contrato** · Cada superficie recibe un `SurfaceId` monotónico ligado a una sesión propietaria (`SessionId`). Nace en estado `Uninitialized` con `0` bytes de framebuffer reservados; el primer `present` válido reserva e inicializa el framebuffer RGBA (`width * height * 4` bytes) y aplica comandos (`Clear`, `FillRect`) comprobando estrictamente cotas sin desbordamiento. Comandos o redimensionados inválidos se rechazan sin corromper el frame previo ni otras pestañas. Con `shell` activo, toda superficie debe respetar la banda de chrome reservada del host.

**Autoridad y presupuesto** · Sin acceso directo a GPU/X11/Wayland, archivos ni red. Cuotas iniciales por defecto e inyectables en pruebas: `16` superficies simultáneas, `4096x4096` máx., `2048*2048` píxeles por superficie, `64 MiB` totales de framebuffer y `256` comandos por frame; validar antes de reservar.

**Cancelación y retirada** · Cerrar una sesión/pestaña o retirar el proveedor opcional `surface` (ID `7`, compuesto exclusivamente en `wiring.rs`) limpia a cero y libera los framebuffers y cuotas de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, G = crates/wasos-surface, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Gnn.md por cambio.

- [x] **G01 · P** Definir tipos de frontera gráfica (`SurfaceId`, `ColorRgba`, `DrawCommand`, `SurfaceLimits`, `SurfaceError`). `surface_types` comprueba colores, comandos, cálculo comprobado de bytes RGBA y límites válidos. `malformed_surface` rechaza dimensiones nulas, desbordamientos `u32::MAX`, exceso de presupuesto y límites incoherentes. [Evidencia y relevo](docs/evidence/G01.md)
- [x] **G02 · G, raíz** Crear `crates/wasos-surface` con superficies por propietario, inicialización diferida y rasterización RGBA acotada. `surface_lazy_init` comprueba `0` bytes antes del primer `present`, rasteriza `Clear`/`FillRect` y libera cuotas. `surface_budget` rechaza exceso de superficies, dimensiones, memoria global, comandos por frame, rectángulos fuera de superficie y acceso desde sesión ajena. [Evidencia y relevo](docs/evidence/G02.md)
- [x] **G03 · G** Implementar ciclo de vida de frames, redimensionado seguro, limpieza a cero al cerrar sesión y `Provider` (ID 7). `surface_lifecycle` encadena frames, redimensiona y limpia en `close_session`/`clear_all`. `surface_isolation` comprueba que fallos no corrompen el frame previo ni otras sesiones e invalidan `SurfaceId` al cerrar. [Evidencia y relevo](docs/evidence/G03.md)
- [x] **G04 · A, G** Conectar el proveedor opcional `surface` en `wiring.rs` al ciclo de sesión/pestaña de `Host`. `surface_feature` verifica composición, ausencia y liberación al cerrar sesión/pestaña. `remove_surface` retira en caliente y verifica borrado físico de `G` en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/G04.md)
- [x] **G05 · A** Cerrar M05 con `first_frame` y `oversized_surface`. `first_frame` dibuja el primer frame desde un `.wasm` en worker aislado verificando inicialización diferida. `oversized_surface` rechaza dimensiones, comandos, solapamiento con chrome y cuotas excesivas sin dañar otra pestaña. [Evidencia y relevo](docs/evidence/G05.md)

## M06 · Input

**Objetivo** · Enrutar eventos de entrada (teclado, puntero y texto) exclusivamente a la pestaña/sesión con foco efectivo, reteniendo la entrada durante diálogos confiables del host y descartando eventos rezagados al perder foco sin fijar un toolkit ni API de accesibilidad (siguen abiertos en `OPEN_QUESTIONS.md`). Depende de Fase 0 y M01–M05 verificados (`G05`).

**Contrato** · Solo la sesión enfocada (`FocusTarget::Session(SessionId)`) puede recibir y leer eventos validados (`InputEvent`: `Key`, `Pointer`, `Text`) en orden FIFO acotado. Un diálogo del host (`FocusTarget::HostDialog`) captura el foco e impide toda entrega, lectura o robo de foco por sesiones. Cambiar de foco, abrir un diálogo del host o cerrar sesión descarta de inmediato las colas rezagadas.

**Autoridad y presupuesto** · Sin acceso global a dispositivos de entrada del SO, archivos ni red. Cuotas iniciales por defecto e inyectables en pruebas: `64` eventos por sesión, `256` eventos globales y texto de entrada de hasta `64` caracteres sin controles ni BIDI; rechazar saturación (`QueueFull`) sin reservar por encima del límite.

**Cancelación y retirada** · Cerrar sesión/pestaña o retirar el proveedor opcional `input` (ID `8`, compuesto exclusivamente en `wiring.rs`) vacía colas y limpia el foco de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, E = crates/wasos-input, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Enn.md por cambio.

- [x] **E01 · P** Definir tipos de frontera de entrada (`KeyAction`, `PointerAction`, `InputEvent`, `FocusTarget`, `InputLimits`, `InputError`, `MAX_INPUT_TEXT`). `input_types` comprueba teclado, puntero, texto válido, foco y cuotas válidas. `malformed_input` rechaza límites incoherentes, tecla nula y texto vacío, excesivo o con controles/BIDI. [Evidencia y relevo](docs/evidence/E01.md)
- [x] **E02 · E, raíz** Crear `crates/wasos-input` con enrutador por foco (`InputRouter`) y colas FIFO acotadas por sesión y globales. `input_routing` enfoca, entrega en orden y recupera capacidad al drenar. `input_limits` rechaza entrega sin foco, saturación por sesión/global, lectura desde sesión no enfocada y eventos malformados. [Evidencia y relevo](docs/evidence/E02.md)
- [x] **E03 · E** Implementar diálogo modal del host, descarte inmediato de colas al perder foco o cerrar sesión y `Provider` (ID 8). `dialog_focus` entra/sale de diálogo, limpia sesiones cerradas y ejecuta `Provider::stop`. `queued_theft` comprueba descarte de cola rezagada al cambiar foco o abrir diálogo, bloqueo `HostDialogActive` e imposibilidad de robo de foco. [Evidencia y relevo](docs/evidence/E03.md)
- [x] **E04 · A, E** Conectar el proveedor opcional `input` en `wiring.rs` sincronizado con el foco de `shell` y cierre de sesiones. `input_feature` verifica composición, ausencia y limpieza al cerrar sesión/pestaña. `remove_input` retira en caliente y verifica borrado físico de `E` en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/E04.md)
- [x] **E05 · A** Cerrar M06 con `focused_input` y `focus_theft`. `focused_input` entrega eventos a la pestaña activa respetando cambios de pestaña. `focus_theft` prueba eventos en cola tras pérdida de foco, durante un diálogo del host y tras cierre sin fugas ni robo de foco. [Evidencia y relevo](docs/evidence/E05.md)

## M07 · Archivos locales

**Objetivo** · Permitir que una sesión opere únicamente sobre archivos locales elegidos explícitamente por el host mediante concesiones opacas con derechos mínimos (`Read`, `Write`, `Export`), impidiendo acceso a archivos vecinos, enlaces simbólicos fuera de alcance y uso tras revocación o cierre. Depende de Fase 0 y M01–M06 verificados (`E05`).

**Contrato** · El guest nunca recibe rutas arbitrarias del sistema ni acceso al shell del SO. Cada concesión devuelve un `FileHandle { id, generation }` ligado a una sesión propietaria (`SessionId`), a un único archivo regular verificado bajo una raíz del host (sin componentes `..`, rutas absolutas ni enlaces simbólicos en ningún segmento) y a un derecho mínimo (`FileRights`: `Read`, `Write` o `Export`). Cada operación revalida propietario, derecho, cuota de tamaño y ausencia de sustitución por symlink antes de tocar el disco.

**Autoridad y presupuesto** · Solo archivos regulares explícitamente concedidos por el host dentro de su raíz autorizada; cero acceso a directorios vecinos ni red. Cuotas iniciales por defecto e inyectables en pruebas: `32` concesiones simultáneas, `1 MiB` por lectura y `1 MiB` por escritura/exportación.

**Cancelación y retirada** · Revocar una concesión, cerrar la sesión propietaria o retirar el proveedor opcional `fs` (ID `9`, compuesto exclusivamente en `wiring.rs`) invalida las referencias y avanza la generación de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, F = crates/wasos-fs, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Fnn.md por cambio.

- [x] **F01 · P** Definir tipos de frontera de archivos (`FileHandle`, `FileRights`, `FileLimits`, `FileError`). `file_types` comprueba handles con generación, separación de `Read`/`Write`/`Export` y límites válidos. `malformed_file_limits` rechaza cuotas nulas. [Evidencia y relevo](docs/evidence/F01.md)
- [x] **F02 · F, raíz** Crear `crates/wasos-fs` con concesión de archivo elegido, verificación real anti-escape/symlink y lectura/escritura/exportación acotadas. `file_grant_io` lee, escribe y exporta archivos concedidos respetando derechos. `file_escape_unit` rechaza `..`, rutas absolutas, symlinks, sustitución TOCTOU, exceso de tamaño/cuota, derecho incorrecto y sesión ajena. [Evidencia y relevo](docs/evidence/F02.md)
- [x] **F03 · F** Implementar revocación explícita, cierre de sesión, limpieza global y `Provider` (ID 9). `file_revoke_lifecycle` revoca, cierra sesiones y ejecuta `Provider::stop` devolviendo concesiones a cero. `file_stale_grant` rechaza uso tras revocación, doble revocación, cierre y reutilización de handle antiguo. [Evidencia y relevo](docs/evidence/F03.md)
- [x] **F04 · A, F** Conectar el proveedor opcional `fs` en `wiring.rs` al ciclo de sesión de `Host`. `fs_feature` verifica composición, ausencia y revocación al cerrar sesión. `remove_fs` retira en caliente y verifica borrado físico de `F` en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/F04.md)
- [x] **F05 · A** Cerrar M07 con `chosen_file` y `file_escape`. `chosen_file` procesa un archivo concedido con derechos mínimos y sin afectar otras sesiones. `file_escape` deniega archivos vecinos, enlaces simbólicos fuera de alcance y uso tras revocación o cierre. [Evidencia y relevo](docs/evidence/F05.md)

## M08 · Servicio de red

**Objetivo** · Seleccionar transporte por esquema (`https`) y aplicar políticas de origen, bloqueo de destinos internos (IPv4, IPv6 e IPv4-mapeado en IPv6), fijación de IP contra DNS cambiante y validación de redirecciones sin relajar controles de producción. Depende de Fase 0 y M01–M07 verificados (`F05`).

**Contrato** · Los traits de frontera `DnsResolver` y `NetTransport` viven en `wasos-protocol`. Se separa la navegación iniciada por el host (`RequestKind::HostNavigation`) del acceso de red de una app (`RequestKind::AppFetch`, que exige autorización explícita por sesión y origen). Antes de cada conexión —y en cada salto de redirección— se valida el esquema `https`, la política de origen, la resolución DNS y que toda IP resuelta sea pública, pasando el `SocketAddr` ya validado al transporte para impedir DNS rebinding.

**Autoridad y presupuesto** · Cero acceso de red por defecto para sesiones (`AppFetch`). Cero conexiones a destinos internos/locales (`127.0.0.0/8`, `10/8`, `172.16/12`, `192.168/16`, `169.254/16`, `100.64/10`, `::1`, `fc00::/7`, `fe80::/10`, `::ffff:0:0/96` privados, `64:ff9b::/96` privados, multicast/reservados). Límites iniciales por defecto e inyectables: `2 MiB` por respuesta, `5` redirecciones máx. y `16` destinos autorizados por sesión.

**Cancelación y retirada** · Cerrar una sesión o retirar el proveedor opcional `net` (ID `10`, compuesto exclusivamente en `wiring.rs`) revoca autorizaciones de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, N = crates/wasos-net, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Nnn.md por cambio.

- [x] **N01 · P** Definir tipos y traits de transporte de red (`NetUrl`, `NetMethod`, `RequestKind`, `NetRequest`, `NetResponse`, `NetLimits`, `NetError`, `DnsResolver`, `NetTransport`). `net_types` comprueba parseo HTTPS canónico y límites válidos. `malformed_url` rechaza esquemas no HTTPS, credenciales embebidas, controles/CRLF, puertos inválidos y límites incoherentes. [Evidencia y relevo](docs/evidence/N01.md)
- [x] **N02 · N, raíz** Crear `crates/wasos-net` con `is_public_ip` (IPv4/IPv6/IPv4-mapeado/NAT64), fijación de IP resuelta, validación de redirecciones y política por sesión (`NetService`). `net_policy_allow` ejecuta tráfico autorizado con transporte simulado y redirección permitida. `net_policy_block` bloquea destinos internos, IPv6 mapeado, DNS cambiante, redirecciones maliciosas y salida no autorizada con cero conexiones prohibidas. [Evidencia y relevo](docs/evidence/N02.md)
- [x] **N03 · N** Implementar ciclo de vida de sesión, limpieza global, `Provider` (ID 10) y simulador de red observable sin relajar controles. `net_session_lifecycle` gestiona altas/revocaciones, `close_session` idempotente y `Provider::stop`. `net_rebinding_isolation` prueba DNS rebinding y revocación sin dañar otra sesión y con cero conexiones prohibidas. [Evidencia y relevo](docs/evidence/N03.md)
- [x] **N04 · A, N** Conectar el proveedor opcional `net` en `wiring.rs` al ciclo de sesión de `Host`. `net_feature` verifica composición, ausencia y revocación al cerrar sesión. `remove_net` retira en caliente y verifica borrado físico de `N` en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/N04.md)
- [x] **N05 · A** Cerrar M08 con `approved_destination` y `blocked_destination`. `approved_destination` usa transporte simulado autorizado. `blocked_destination` prueba destinos internos, DNS cambiante, redirecciones y salida no autorizada con cero conexiones prohibidas. [Evidencia y relevo](docs/evidence/N05.md)

## M09 · Transporte HTTPS

**Objetivo** · Descargar módulos `.wasm` autocontenidos (y respuestas HTTPS verificadas) sobre TLS real (`rustls` + `ring`), validando cadena de certificados X.509, nombre de servidor (SNI/SAN), tamaño máximo antes de reservar memoria y recepción íntegra sin truncamiento antes de entregar bytes al worker aislado. Depende de Fase 0 y M01–M08 verificados (`N05`).

**Contrato** · El cliente TLS valida certificados contra raíces confiables explícitas y el nombre DNS esperado (`ServerName`). La respuesta HTTP/1.1 exige `Content-Length` explícito (rechaza respuestas truncadas o fragmentación sin cota), rechaza tamaños por encima de `max_download_bytes` antes de asignar buffers y exige recepción exacta de todos los bytes antes de entregar `DownloadResult` para ejecución `.wasm`.

**Autoridad y presupuesto** · Mismas restricciones de red de M08; cero ejecución de `.wasm` ante error TLS, certificado inválido, tamaño excesivo o descarga incompleta. Límites iniciales por defecto e inyectables: `1 MiB` de descarga máxima, `16 KiB` de cabeceras y `5000 ms` de timeout de lectura/escritura.

**Cancelación y retirada** · Cerrar una sesión o retirar el proveedor opcional `https` (ID `11`, compuesto exclusivamente en `wiring.rs`) limpia raíces de prueba y contadores de sesión de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, H = crates/wasos-https, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Hnn.md por cambio.

- [x] **H01 · P** Definir tipos de frontera HTTPS (`HttpsLimits`, `HttpsError`, `DownloadResult`) en `wasos-protocol`. `https_types` comprueba límites válidos y resultados de descarga. `malformed_https` rechaza límites nulos o incoherentes. [Evidencia y relevo](docs/evidence/H01.md)
- [x] **H02 · H, raíz** Crear `crates/wasos-https` con cliente HTTP/1.1 sobre TLS real (`rustls` + `ring`), validación X.509/SNI, cota estricta de tamaño antes de reservar, verificación de descarga completa y servidor TLS local de prueba (`test_support`). `https_tls_download` descarga un payload exacto sobre TLS verificado. `https_tls_reject` rechaza certificado no confiable, SAN/SNI equivocado, tamaño excesivo y descarga truncada. [Evidencia y relevo](docs/evidence/H02.md)
- [x] **H03 · H** Implementar `HTTPS_PROVIDER_ID = 11`, `Provider`, `HttpsService` con métricas por sesión, limpieza global/cierre idempotente y `NetTransport`. `https_service_lifecycle` gestiona descargas, `close_session` y `Provider::stop`. `https_incomplete_reject` verifica que rechazos TLS/tamaño/truncamiento no contaminan sesiones ni descargas sanas posteriores. [Evidencia y relevo](docs/evidence/H03.md)
- [x] **H04 · A, H** Conectar el proveedor opcional `https` en `wiring.rs` al ciclo de sesión de `Host`. `https_feature` verifica composición, ausencia y limpieza al cerrar sesión. `remove_https` retira en caliente y verifica borrado físico de `H` (y `rustls`) en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/H04.md)
- [x] **H05 · A** Cerrar M09 con `direct_wasm_url` e `invalid_download`. `direct_wasm_url` descarga un `.wasm` autocontenido sin manifiesto desde servidor TLS local real y lo ejecuta en worker aislado obteniendo `42`. `invalid_download` rechaza certificado incorrecto, tamaño excesivo y descarga incompleta antes de ejecutar Wasm. [Evidencia y relevo](docs/evidence/H05.md)

## M10 · Navegación

**Objetivo** · Gestionar rutas de aplicación dentro del mismo origen (enlace profundo, `Push`/`Replace`, recarga, atrás/adelante) e invalidar solicitudes tardías mediante generaciones monotónicas, manteniendo el indicador confiable exclusivamente en el host. Depende de Fase 0 y M01–M09 verificados (`H05`).

**Contrato** · De acuerdo con la decisión registrada en [decisiones pendientes](OPEN_QUESTIONS.md), la aplicación solo puede proponer rutas `AppRoute` validadas (`path`, `query`, `fragment` sin esquema, autoridad, `@`, `..` ni controles/BIDI) en modo `Push` o `Replace` dentro de su origen actual. Solo la navegación explícita del host puede asignar o cambiar `VerifiedOrigin`; todo cambio de origen, recarga o salto de historial avanza `NavGeneration`.

**Autoridad y presupuesto** · Cero capacidad de alterar `VerifiedOrigin` desde la app ni acceder a red/archivos directamente. Límites iniciales por defecto e inyectables: `64` entradas en historial por sesión, `32` sesiones simultáneas y longitud máxima de ruta `MAX_ROUTE_LEN = 512`.

**Cancelación y retirada** · Cerrar una sesión/pestaña o retirar el proveedor opcional `nav` (ID `12`, compuesto exclusivamente en `wiring.rs`) elimina su historial y vuelve obsoleta toda `NavGeneration` previa de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, V = crates/wasos-nav, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Vnn.md por cambio.

- [x] **V01 · P** Definir tipos de frontera de navegación (`NavMode`, `NavGeneration`, `AppRoute`, `HistoryEntry`, `NavLimits`, `NavError`, `MAX_ROUTE_LEN`). `nav_types` comprueba rutas canónicas con path/query/fragment y límites válidos. `malformed_route` rechaza intentos de cambio de origen (`://`, `//`, `scheme:`, `@`), traversal (`..`, `%2e`, `%2f`), controles/BIDI, exceso de longitud y límites nulos. [Evidencia y relevo](docs/evidence/V01.md)
- [x] **V02 · V, raíz** Crear `crates/wasos-nav` con historial acotado por sesión (`NavManager`), enlace profundo en frío, `Push`/`Replace` en mismo origen, `reload`, `back` y `forward`. `nav_history` recorre apertura profunda, push, replace, reload, back y forward. `nav_origin_guard` rechaza suplantación de origen, rutas ambiguas e inundación de historial sin alterar el origen verificado. [Evidencia y relevo](docs/evidence/V02.md)
- [x] **V03 · V** Implementar generaciones monotónicas de navegación (`validate_generation`), `NAV_PROVIDER_ID = 12`, `Provider`, `close_session` y `clear_all`. `nav_generation_lifecycle` valida avance monotónico en navegación/recarga/historial, cierre idempotente y `Provider::stop`. `nav_stale_generation` rechaza solicitudes tardías de generaciones previas o cerradas sin afectar otra sesión. [Evidencia y relevo](docs/evidence/V03.md)
- [x] **V04 · A, V** Conectar el proveedor opcional `nav` en `wiring.rs` al ciclo de sesión de `Host`. `nav_feature` verifica composición, ausencia y limpieza al cerrar sesión. `remove_nav` retira en caliente y verifica borrado físico de `V` en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/V04.md)
- [x] **V05 · A** Cerrar M10 con `shared_article` y `navigation_race`. `shared_article` abre enlace profundo, navega `Push`/`Replace`, recarga, vuelve atrás y avanza. `navigation_race` rechaza cambio de identidad desde la app, historial inundado y solicitudes de una generación cerrada sin afectar otra pestaña. [Evidencia y relevo](docs/evidence/V05.md)

## M11 · Caché por contenido

**Objetivo** · Almacenar recursos verificados por contenido (`ContentHash` SHA-256) con publicación atómica (sin exponer escrituras parciales), comprobación de integridad en cada lectura, cuotas estrictas y aislamiento por origen por defecto salvo concesión explícita entre orígenes. Depende de Fase 0 y M01–M10 verificados (`V05`).

**Contrato** · Toda publicación se prepara mediante un flujo por etapas (`begin_stage` -> `write_stage` -> `commit_stage`) o `put_verified`, validando longitud exacta y SHA-256 antes de hacer visible la entrada. Ninguna escritura parcial o corrupta llega a ser visible. Cada lectura revalida el hash SHA-256 antes de devolver los bytes y exige mismo origen (o concesión explícita entre orígenes).

**Autoridad y presupuesto** · Cero acceso a disco ni red directa; solo almacenamiento en memoria acotado por cuotas configurables (`64` entradas, `2 MiB` por entrada, `16 MiB` globales por defecto).

**Cancelación y retirada** · Cerrar una sesión descarta todas sus escrituras pendientes sin confirmar; retirar el proveedor opcional `cache` (ID `13`, compuesto exclusivamente en `wiring.rs`) vacía entradas, staging y permisos entre orígenes de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, C = crates/wasos-cache, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Cnn.md por cambio.

- [x] **C01 · P** Definir tipos de frontera de caché (`ContentHash`, `sha256` puro FIPS 180-4, `StagingId`, `CacheLimits`, `CacheError`) en `wasos-protocol`. `cache_types` comprueba vectores estándar SHA-256 y límites válidos. `malformed_cache_limits` rechaza cuotas nulas o `max_entry_bytes > max_total_bytes`. [Evidencia y relevo](docs/evidence/C01.md)
- [x] **C02 · C, raíz** Crear `crates/wasos-cache` con publicación atómica por etapas, verificación SHA-256 en publicación y en cada lectura, cuotas estrictas y aislamiento por origen. `cache_put_get` publica atómicamente y reutiliza entradas verificadas. `cache_integrity` rechaza publicación parcial (`PartialWrite`), hash erróneo, corrupción en almacenamiento (`IntegrityMismatch`) y exceso de cuotas. [Evidencia y relevo](docs/evidence/C02.md)
- [x] **C03 · C** Implementar `CACHE_PROVIDER_ID = 13`, `Provider`, permisos explícitos entre orígenes (`grant_cross_origin`), cierre de sesión descartando escrituras sin confirmar y limpieza global. `cache_lifecycle` verifica concesión explícita entre orígenes, `close_session` y `Provider::stop`. `cache_cross_origin_deny` deniega lectura entre orígenes sin permiso y publicación parcial de sesiones cerradas. [Evidencia y relevo](docs/evidence/C03.md)
- [x] **C04 · A, C** Conectar el proveedor opcional `cache` en `wiring.rs` al ciclo de sesión de `Host`. `cache_feature` verifica composición, ausencia y limpieza al cerrar sesión. `remove_cache` retira en caliente y verifica borrado físico de `C` en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/C04.md)
- [x] **C05 · A** Cerrar M11 con `cache_reuse` y `cache_poison`. `cache_reuse` evita una descarga repetida autorizada comprobando reutilización real desde caché. `cache_poison` rechaza corrupción de datos, publicación parcial y lectura entre orígenes sin permiso. [Evidencia y relevo](docs/evidence/C05.md)

## M12 · Lectura por bloques

**Objetivo** · Descargar únicamente los rangos solicitados de recursos o conjuntos de datos remotos, validando estrictamente `206 Partial Content`, `Content-Range`, longitud exacta y hash SHA-256 esperado antes de entregar datos al llamante. Depende de Fase 0 y M01–M11 verificados (`C05`).

**Contrato** · El trait `RangeTransport` reside en `wasos-protocol`. Toda solicitud valida `ByteRange { start, end }` sin desbordamiento ni inversión; la respuesta debe ser `206`, coincidir exactamente con `ContentRange::parse(&content_range)` y longitud declarada, y superar la comprobación `sha256(&body) == expected_hash` antes de contabilizar cuota o devolver bytes.

**Autoridad y presupuesto** · Cero descargas de regiones completas o no consultadas; cuotas configurables (`256 KiB` por bloque, `4 MiB` por sesión, `16 MiB` globales por defecto) comprobadas antes de invocar transporte.

**Cancelación y retirada** · Cerrar una sesión o retirar el proveedor opcional `blocks` (ID `14`, compuesto exclusivamente en `wiring.rs`) reclama inmediatamente sus cuotas de forma idempotente; la retirada física en copia temporal toca solo `Cargo.toml` y `wiring.rs`.

**Alcance** · P, B = crates/wasos-blocks, A y sus pruebas por fila. K intacto. Puerta acumulativa y evidencia en docs/evidence/Bnn.md por cambio.

- [x] **B01 · P** Definir tipos y trait de lectura por rangos (`ByteRange`, `ContentRange`, `BlockLimits`, `BlockError`, `RangeResponse`, `RangeTransport`) en `wasos-protocol`. `block_types` comprueba rangos inclusivos, parseo de `Content-Range: bytes start-end/total` y límites válidos. `malformed_content_range` rechaza rangos invertidos, `Content-Range` malformados/desbordados y límites incoherentes. [Evidencia y relevo](docs/evidence/B01.md)
- [x] **B02 · B, raíz** Crear `crates/wasos-blocks` con `BlockReader` y servidor simulado observable (`SimRangeServer`) que valida `206 Partial Content`, `Content-Range` exacto, tamaño exacto y hash SHA-256 antes de entregar bytes. `block_range_read` lee solo los bloques solicitados registrando rangos exactos. `block_range_reject` rechaza `Content-Range` alterado, estado != 206, tamaño incorrecto, hash erróneo y exceso de bloque sin entregar datos. [Evidencia y relevo](docs/evidence/B02.md)
- [x] **B03 · B** Implementar `BLOCKS_PROVIDER_ID = 14`, `Provider`, contabilidad de cuotas por sesión/globales, `close_session` y `clear_all`. `block_lifecycle` gestiona cuotas, `close_session` idempotente y `Provider::stop`. `block_quota_isolation` rechaza exceso de cuota por sesión/global sin dañar otra sesión sana. [Evidencia y relevo](docs/evidence/B03.md)
- [x] **B04 · A, B** Conectar el proveedor opcional `blocks` en `wiring.rs` al ciclo de sesión de `Host`. `blocks_feature` verifica composición, ausencia y liberación de cuotas al cerrar sesión. `remove_blocks` retira en caliente y verifica borrado físico de `B` en copia temporal tocando solo `Cargo.toml` y `wiring.rs`. [Evidencia y relevo](docs/evidence/B04.md)
- [x] **B05 · A** Cerrar M12 con `partial_dataset` e `invalid_range`. `partial_dataset` registra rangos reales consultando solo cabecera e índice/cola de un dataset grande sin descargar regiones intermedias no consultadas. `invalid_range` rechaza `Content-Range`, tamaño o hash incorrectos antes de entregar datos. [Evidencia y relevo](docs/evidence/B05.md)

## Piezas en espera

Hitos principales Fase 0 y M01–M12 cubiertos; extensiones futuras según diseño incremental.

Accesibilidad, metadatos públicos y selección de ABI tienen [preguntas de diseño](OPEN_QUESTIONS.md). QUIC, audio, gamepad, almacenamiento persistente, servicios en procesos independientes y SDK quedan como extensiones sin compromiso de implementación simultánea.

## Plantilla para activar una pieza

Registrar objetivo observable, dependencias ya verificadas, rutas permitidas, contrato mínimo, autoridad que recibe, presupuesto, cancelación, prueba válida, prueba adversarial, prueba de retirada y evidencia de cierre. Si se necesitan varias propiedades independientes, crear un ID para cada una antes de programar.
