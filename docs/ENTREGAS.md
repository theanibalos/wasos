# Fichas de entregas activas

El [checklist](../ROADMAP_CHECKLIST.md) es la única fuente de orden, alcance y estado. Leer solo la sección del ID activo después de AGENTS.md. Cada ficha complementa su fila.

## Gateway GPU

[Orden y estado](../ROADMAP_CHECKLIST.md#gateway-gpu-con-webgpu-y-extensiones-wasos) · [GP07](evidence/GP07.md) · [GP08](evidence/GP08.md) · [GP09](evidence/GP09.md) · [Seguridad](../SECURITY.md#registro-por-componente).

El adaptador opcional del guest traduce un subconjunto documentado de WebGPU al protocolo binario. Mantener independientes las versiones de la biblioteca Rust, del perfil y de la ABI. Mantener una sola versión activa del protocolo GPU. Migrar y recompilar los consumidores del repositorio con cada cambio incompatible. Prohibir decodificadores paralelos, alias y traducción de formatos retirados. Comparar rendimiento con compilaciones separadas de referencia. En esta migración histórica de GPU, el resto de servicios de la entonces ABI v0 quedó fuera del alcance. El contrato vigente es [wasos_v1](ABI_V1.md). Publicar las operaciones y límites verificados, sin prometer conformidad completa. Usar una única ruta de comandos agrupados y el proceso aislado existente. No añadir un proceso, un RPC por dibujo ni acceso nativo desde WASM.

### Condiciones de cada entrega GW

- **Superficie de ataque.** En GW01 inventariar las entradas alcanzables desde WASM y desde un worker comprometido. Comparar cada candidata con el padre y con GW01. Revisar imports, campos, combinaciones aceptadas, decodificadores, mensajes IPC, permisos, dependencias y operaciones expuestas al controlador. Para cada cambio identificar qué entrada sustituye y demostrar que conserva o reduce la autoridad y el trabajo máximo alcanzable. Un recuento estable de imports no basta. Mantener las traducciones en el guest cuando sea posible. Si una capacidad exige exponer una operación adicional, dejarla pendiente sin integrarla, incluso si es opcional.
- **Sin pérdida de rendimiento.** Las tolerancias solo describen el ruido de medida. Una caída reproducible a igualdad de carga bloquea la entrega aunque entre en la tolerancia. Comparar también la sesión sana bajo ataque y la ruta sin GPU. Si el resultado es incierto, ampliar la muestra antes de decidir.

- **Autoridad.** El adaptador es prescindible para un atacante. Repetir el ataque desde un WASM que emita bytes directamente cuando exista entrada guest. El host obtiene la sesión del contexto confiable y aplica permisos y cuotas por operación, sesión y globales. El auxiliar valida formatos, titularidad, generación, usos y coste antes de ejecutar. Rechazar sin efectos parciales ni exposición de memoria ajena. Mantener fuera de la ABI los identificadores nativos y la selección del controlador.
- **Ciclo de vida.** Respetar suspensión y pérdida de foco según la política del host. Al revocar, navegar, cerrar, expirar el plazo o caer el hijo, cancelar pendientes, descartar respuestas antiguas y comprobar liberación y progreso de otra sesión. El watchdog no garantiza preempción física. Mantener el confinamiento GP08 y la barra bajo control del host.
- **Rendimiento.** Antes del cambio fijar carga, resultado visual, plazos y tolerancias según la dispersión de GW01. Alternar al menos cinco pares base/candidata en release, con igual equipo, controlador, resolución, transporte, cuotas y sincronización. Calentar 10 s y medir 60 s por ejecución. Comparar por separado sesión sola y sesión sana con vecina hostil. Registrar frames presentados, p50/p95/p99 del intervalo entre presentaciones, CPU, RSS, VRAM contabilizada, bytes copiados e intercambios IPC por frame. Separar tiempo de aceptación de envío y presentación efectiva. Guardar muestras y variación absoluta y porcentual frente al padre y a GW01, indicando bases cero. Repetir si el ruido impide concluir. Dejar abierto si se supera el presupuesto previo, se pierde progreso, se omite trabajo o falta medición. No compensar una regresión de latencia con FPS medios.
- **Puerta.** Casos nuevos en `crates/wasos-app/tests/gpu.rs` o `gpu_window.rs` si necesitan ventana. Ejecutar cada nombre con `./dev --remote case wasos-app NOMBRE --all-features`, comprobarlo en la salida y repetir la integración física de escritorio local según [manual](DESARROLLO.md). Verificar `remove_gpu` en `tests/removal.rs`, arranque sin la feature y salida CPU. Regenerar y comprobar AI_CONTEXT cuando corresponda y ejecutar `./dev --remote gate`. Registrar en `docs/evidence/ID.md` el entorno, comandos, resultados, ataque, comparación, riesgos y relevo. Enlazar la fila y actualizar Seguridad al cambiar controles o evidencia. Una prueba vacía, ignorada, bloqueada o fuera de plazo deja abierto el ID.

### GW01

Con GP09 abierto, usar Aurora y una segunda sesión con el proveedor 22. Instrumentar solo los puntos necesarios en W/src/abi/gpu.rs, W/src/abi_child.rs, Q/src/process.rs y presentación de A. Contadores acotados de laboratorio sin contenido de usuario. Medir también el coste de activarlos. Conservar una escena fija para todas las comparaciones y calibrar las tolerancias repitiendo el mismo binario antes de comparar cambios.

- `gw01_presented_baseline` comprueba píxeles y presentaciones reales. `gw01_saturation_attack` agota el cupo de una sesión y verifica rechazo, progreso de la otra y vuelta al consumo inicial. Invalidar la muestra si falta una sesión o se cuentan envíos como frames.

### GW02

P/src/gpu.rs, W/src/abi/, Q/src/process.rs y emisores del SDK, ejemplos y pruebas. Sustituir la codificación y su lector en la misma entrega. Usar una cabecera inequívoca que identifique el único formato admitido. Rechazar versión, longitud u operación desconocida antes de ejecutar el lote. Mantener errores estables aunque cambie la versión interna de wgpu.

- `gw02_current_format` verifica la imagen esperada con un WASM recompilado. `gw02_malformed_version_attack` envía por separado un lote retirado, una versión desconocida y un lote truncado. Verificar cero comandos ejecutados en cada rechazo. Medir bytes de cabecera y coste de decodificación por lote.

### GW03

P/src/gpu.rs, A/src/host/gpu.rs, A/src/wiring/gpu.rs, W/src/abi/ y Q/. Negociar al abrir la sesión la intersección de capacidades implementadas, hardware y concesión vigente. Rechazar requisitos obligatorios ausentes y omitir opcionales denegados. No revelar identificadores físicos. Revalidar la autoridad al usar el recurso.

- `gw03_session_caps` compara dos perfiles sobre el mismo dispositivo y la ausencia del proveedor. `gw03_forged_caps_attack` falsifica límites y reutiliza una concesión revocada. Medir latencia de apertura y comprobar que la consulta no se repite por dibujo.

### GW04

W/src/abi/gpu.rs, W/src/abi_child.rs, recepción IPC en A y Q/src/process.rs. Comprobar rango, suma y tamaño máximo antes de cada copia o reserva controlada por la entrada. Mantener una instantánea inmutable hasta el consumo. Conservar el límite efectivo de sesión aunque el emisor omita el SDK.

- `gw04_submit_at_limit` acepta un lote válido en el límite. `gw04_oversize_submit_attack` prueba límite más uno, desbordamiento y longitud IPC falsa. Verificar con contadores que el rechazo precede a la reserva proporcional. Medir pico de RAM y copias por envío.

### GW05

En sdk/ implementar el backend opcional de wgpu para el guest con un ejemplo WASM y shaders WGSL. Traducir únicamente el perfil anunciado, agrupar dibujos en el encoder y devolver error verificable ante funciones ausentes. Mantener wgpu fuera de W y P. Comparar con el mismo triángulo por el SDK actual.

- `gw05_wgpu_triangle` verifica la imagen y un envío para varios dibujos. `gw05_unsupported_descriptor_attack` exige rechazo de un descriptor no soportado sin pánico ni recursos vivos. Comparar tamaño WASM, arranque, CPU de codificación y viajes IPC.

### GW06

P/src/gpu.rs, Q/src/commands.rs y adaptador guest. Añadir rangos de instancias explícitos en todos los emisores, incluido el caso de una instancia. Acotar el trabajo acumulado por lote con aritmética comprobada, incluyendo índices y vértices. Un límite de bytes por sí solo no limita la carga GPU.

- `gw06_instanced_scene` compara una escena repetida con dibujos individuales. `gw06_instance_overflow_attack` fuerza desbordamiento de rango y exceso acumulado con comandos pequeños. Comparar CPU, bytes y tiempo de frame a igual geometría visible.

### GW07

Reutilizar `media_video_planes` y los controles de A/src/host/media/ en el adaptador guest. Negociar una extensión opcional para muestrear Y/U/V sin exportar memoria nativa. Mantener utilizable el dibujo base sin vídeo y comprobar retirada de media además de GPU.

- `gw07_video_extension_overlay` verifica vídeo y geometría en el mismo lote con alternativa sin extensión. `gw07_video_plane_attack` intenta escribir, destruir y reutilizar planos ajenos o caducados tras buscar. Medir envíos, copias por plano y frames perdidos frente a la composición actual.

### GW08

A/src/host/gpu.rs, Q/src/process.rs y adaptador guest. Traducir la caída del auxiliar a pérdida de dispositivo durante envío o creación de recursos sobre el subconjunto activo, y terminar cada operación pendiente una sola vez. Recuperar por cierre y recarga según GP09, sin transferir permisos ni identificadores anteriores. Desacoplado de CMP01: el caso de caída durante `read_buffer` se verifica en CMP01.

- `gw08_device_lost_reload` mata al auxiliar durante una operación GPU activa y verifica recarga y progreso de otra sesión. `gw08_stale_completion_attack` inyecta una respuesta de la generación anterior tras reabrir. Medir tiempo hasta el error, mayor pausa de la sesión sana y consumo tras ciclos repetidos.

### GW08B

En `sdk/wgpu-wasos`, ampliar el adaptador sobre el protocolo binario vigente (sin nuevos imports ni operaciones de host) para soportar bind groups/uniforms, texturas y `write_texture`, samplers, depth-stencil y layouts de vértices configurables. Alinear la versión de `wgpu` con el objetivo sin arrastrar `web-sys` en `wasm32`, y sustituir el fallo permanente al primer error por manejo recuperable (`push_error_scope`/`pop_error_scope`/`on_uncaptured_error`), reservando la invalidación total del dispositivo para `DeviceLost`. Evaluar antes de congelar el formato si el límite de 256 instancias en `encode_draw` (`0x82`) es suficiente para escenas reales.

- `gw08b_wgpu_resources_and_error_scope` verifica renderizado con bind groups/uniforms, texturas, samplers, depth-stencil y layouts flexibles, además de recuperación limpia dentro de un ámbito de error. `gw08b_wgpu_resource_quota_and_invalid_layout_attack` fuerza cuotas excedidas y layouts inválidos verificando rechazo sin fugas ni bloqueo permanente del dispositivo.

### GW09

En sdk/ fijar versiones compatibles y ejecutar egui-wgpu sin parches sobre el adaptador. Inventariar primero los descriptores, formatos, índices, layouts y operaciones requeridos. Si falta una propiedad del protocolo, añadir un ID previo con su propio par de casos y presupuesto antes de implementarla. Migrar la demo y retirar su renderizador GPU sustituido. Conservar la integración de entrada y ventana que siga siendo necesaria.

- `gw09_egui_wgpu_frame` verifica texto, recorte, actualización de textura y respuesta al input. `gw09_egui_texture_churn_attack` fuerza altas y bajas hasta la cuota y reutiliza una textura retirada. Comparar tamaño, arranque, memoria y latencia de interacción con la misma interfaz en una compilación de referencia previa a la migración.

### GW10

Revisar sdk/, ejemplos, módulos publicados de laboratorio, pruebas y documentación. La retirada de la API pública `wasos_sdk::gpu` requiere haber completado GW07 y GW08B para cubrir las operaciones usadas por los consumidores actuales. Migrar los consumidores restantes al adaptador y eliminar la API gráfica pública sustituida, sus dependencias exclusivas y cualquier ruta duplicada. Conservar el transporte interno único, las extensiones vigentes y la presentación CPU independiente. Si falta una operación necesaria, cubrirla en un ID previo con pruebas y mediciones.

- `gw10_current_clients` recompila y ejecuta los consumidores GPU inventariados, verifica sus imágenes y comprueba la ausencia de la API retirada en el SDK distribuido. `gw10_retired_protocol_attack` intenta usar el formato retirado desde WASM y exige rechazo sin efectos ni reintento por otra ruta. Comparar tamaño del paquete, arranque y tiempo de frame con las referencias de GW01 y GW09.

Dejar en espera memoria compartida, colas asíncronas nuevas y extensiones nativas experimentales. Activarlas por separado ante un coste medido o una necesidad reproducible, con prueba de aislamiento y presupuesto propios.

## Ejecución GPU y portabilidad

[Orden y estado](../ROADMAP_CHECKLIST.md#ejecución-y-portabilidad-gpu-antes-de-la-estable) · [Arquitectura](../ARCHITECTURE.md) · [Seguridad](../SECURITY.md#registro-por-componente) · [Manual](DESARROLLO.md)

### Condiciones comunes de GQ01 a GQ14

- **Fronteras.** Conservar el microkernel. `wasos-kernel` solo depende de P y mantiene mecanismos comunes de identidad, permisos, cuotas y enrutamiento. P define datos, codificación y validaciones puras sin dependencias ni `unsafe`. A decide concesiones y coordina la sesión. W valida la memoria del módulo y transporta solicitudes. Q, proveedor 22 opcional, conserva la cola de trabajo GPU, los recursos, la sincronización y el dispositivo en el proceso aislado. D compone la ventana. Sin llamadas laterales entre proveedores ni tipos nativos en la ABI. Componer en `A/src/wiring/`. Un cambio que exija llevar lógica gráfica al kernel requiere replantear el alcance.
- **Contrato.** Mantener un formato activo en beta. Si cambia, migrar productores y consumidores juntos, recompilar y rechazar la versión retirada antes de ejecutar. Sin traducciones heredadas, adaptadores obligatorios ni RPC por dibujo. Preservar el carácter opcional de `wgpu-wasos` y la distinción entre ABI y transporte interno del SDK de [GW10](evidence/GW10.md). Nuevos efectos requieren justificar su autoridad y actualizar el registro de seguridad.
- **Presupuesto y retirada.** En cada ficha delimitar bytes y operaciones por llamada, trabajo por turno y recursos pendientes por sesión y globales. Revalidar titular, generación, uso y límites antes de reservar y al confirmar efectos diferidos. Probar sin SDK. Ante cola llena devolver rechazo acotado sin efecto parcial. Respetar suspensión y foco. Al navegar, revocar, cerrar o perder el auxiliar, invalidar entregas, cancelar lo pendiente y liberar lo ya enviado cuando sea seguro. No atribuir al watchdog capacidad de interrumpir el controlador físico.
- **Pruebas.** Los nombres propuestos abajo son casos por implementar en `A/tests/gpu.rs` o sus módulos. Para ventana usar `A/tests/gpu_window.rs`. Probar primero el fallo previo cuando sea viable. Comparar valores, píxeles y progreso de otra sesión, sin tomar un retorno de aceptación como ejecución. Registrar latencia, bytes de IPC, picos RAM/VRAM contabilizados y vuelta a la línea base según la propiedad. Fijar tolerancias antes de comparar con el padre. Ningún doble sustituye las pruebas físicas exigidas.
- **Puerta por entrega.** Seguir los grupos del checklist. Verificar los prerrequisitos externos al activar el grupo y preparar los cambios en orden de dependencia, con pruebas separadas por ID. Agrupar la compilación al final. Regenerar AI_CONTEXT y comprobarlo cuando corresponda. En la misma revisión ejecutar los filtros comunes con `./dev --remote case wasos-app gq01_ --test gpu --all-features`, sustituyendo el prefijo según el ID. Usar `gpu_window` y escritorio local cuando corresponda. Confirmar ambos nombres exactos por ID, sin ignorados. Compartir entre los IDs de la entrega la comprobación `./dev --remote case wasos-app remove_gpu --test removal --all-features`, el arranque sin la feature, la presentación CPU y una ejecución de `./dev --remote gate`. Si cambia el código, repetir la validación afectada y la puerta sobre la revisión final.
- **Cierre.** Registrar cada propiedad en `docs/evidence/ID.md` y enlazar desde la fila. Referenciar el resultado común de la misma revisión. Cerrar en orden solo con la puerta aprobada y todas las dependencias verificadas. Mantener abierto cualquier ID con casos, hardware o evidencia pendientes y sus dependientes. Detenerse al terminar la entrega.

### GQ01

Base [GP03A](evidence/GP03A.md), [CMP01](evidence/CMP01.md) y [GP08](evidence/GP08.md). Revisar Q/src/bridge.rs, Q/src/lib.rs, Q/src/process.rs y Q/src/commands.rs. Definir cuándo un lote pasa a ser irrevocablemente aceptado por la cola, cómo se ordena con escrituras y qué sucede al saturarse. Evitar sustituir una lista pendiente por la siguiente. La política de concesión permanece en A.

- `gq01_ordered_submissions` usa Storage inicializado a cero y un shader de una invocación que suma uno. Exigir 2 con dos despachos juntos y con dos envíos aceptados sin lectura intermedia, en el mismo turno y en turnos sucesivos. Incrementar y después escribir 10 debe dejar 10. Repetir con C y Rust, perfil normal y Compute.
- `gq01_queue_full_attack` llena una cola acotada con trabajo identificable. El siguiente rechazo conserva íntegros los efectos aceptados y la otra sesión progresa.

### GQ02

Tras GQ01. P/src/gpu.rs, W/src/abi/gpu.rs, A/src/wiring/abi.rs y Q. El host delimita el turno. Mantener separados los contadores de lote, turno y trabajo en vuelo. No reiniciar el presupuesto al leer o completar un envío.

- `gq02_turn_budget` acepta 4 + 4 despachos en el perfil normal, comprueba el 8 y recupera el presupuesto al cambiar de turno. Verificar los límites propios de cada perfil.
- `gq02_split_budget_attack` prueba 8 + 1 con y sin lectura intermedia. Rechazar el exceso antes de ejecutar, sin perder los ocho previos. Repetir en los límites de grupos, dibujos y vértices sin cargar el coste a otra sesión.

### GQ03

Tras GQ01–02. Q/src/commands.rs y Q/src/bridge.rs. Conservar el orden de dependencias de una lista mixta también cuando una lectura obliga a completar trabajo pendiente.

- `gq03_mixed_pass_order` dibuja desde Storage, modifica el mismo dato por cómputo y dibuja de nuevo en otro destino. Comparar las dos imágenes y la lectura final con una referencia CPU.
- `gq03_early_read_attack` intercala lectura antes de presentar. No adelantar el cálculo al primer dibujo ni ejecutarlo de nuevo al presentar.

### GQ04

Tras GQ03. Q/src/lib.rs, Q/src/present.rs y presentación de A. La ventana puede reutilizar la última imagen, pero el cálculo con efectos se ejecuta una sola vez.

- `gq04_present_once` en `gpu_window` redibuja dos veces una imagen con contador asociado y comprueba píxeles y contador en 1.
- `gq04_hidden_window_attack` en `gpu_window` fuerza indisponibilidad de superficie y recuperación. El trabajo aceptado no se pierde ni se duplica. Mantener la barra confiable y la sesión vecina.

### GQ05

Tras GQ04. A/src/host/gpu.rs y Q/src/process.rs, Q/src/lib.rs. Comprobar retirada por generación con tareas pendientes y en ejecución, sin prometer deshacer efectos consumados.

- `gq05_queue_retirement` cierra y vuelve a abrir la sesión. Medir liberación de referencias y contadores tras finalizar o cancelar.
- `gq05_stale_completion_attack` alterna revocación, navegación y caída del hijo. Una respuesta antigua no entrega datos ni altera cuotas de la nueva generación. Otra sesión CPU conserva progreso.

### GQ06

Tras GQ05 y [GW03](evidence/GW03.md). P/src/gpu.rs, W/src/abi/, A/src/host/gpu.rs y Q. Describir la intersección de operación, dispositivo, perfil y permiso. Distinguir tamaño de búfer, rango enlazable, formatos por uso, grupos, transferencias y cuotas. Separar consulta de autorización. CMP04 sigue siendo una política diferente.

- `gq06_effective_caps` compara perfiles normal, pesado, Compute y proveedor ausente. Actualizar la vista de la app al cambiar la concesión sin consultar por dibujo.
- `gq06_stale_caps_attack` altera la instantánea del guest y usa una copia tras revocar. La operación real se revalida. No revelar identificadores físicos ni memoria libre de terceros.

### GQ07

Tras GQ06. P, W, A y Q en las rutas GPU. Definir identidad opaca, progreso sin presentación y un único resultado terminal por trabajo. Acotar estados pendientes y su retención.

- `gq07_headless_completion` consulta hasta completar cálculo sin dibujo ni lectura de datos que fuerce el avance. Verificar el valor después y medir retorno del control al host.
- `gq07_foreign_ticket_attack` prueba consulta ajena, identificador caducado y finalización tardía tras caída. No filtrar resultados ni completar dos veces.

### GQ08

Tras GQ07 y [CMP01](evidence/CMP01.md). P, W, A y Q en las rutas GPU. Separar solicitud, consulta y recogida de bytes. Acotar el almacenamiento temporal. No conservar punteros a memoria del guest entre turnos.

- `gq08_async_read` solicita un rango propio, procesa entrada durante la espera y recoge exactamente los bytes comprometidos. Verificar límite, alineación y latencia del turno.
- `gq08_cancel_read_attack` prueba cancelación, destino insuficiente, revocación y reutilización del identificador. Sin escritura fuera de rango ni entrega obsoleta. Recuperar la reserva.

### GQ09

Tras GQ08 y [GW04](evidence/GW04.md). P/src/gpu.rs, W, A, Q/src/texture.rs y SDK. Actualizar por origen, dimensión y paso de fila. Validar extremos antes de copiar o reservar.

- `gq09_texture_region` modifica 64 × 64 píxeles de una textura RGBA8 de 2048 × 2048. Comparar interior y bordes, y medir 16 KiB de píxeles útiles frente a 16 MiB de imagen completa. Desglosar cabeceras y relleno.
- `gq09_region_overflow_attack` rechaza sumas desbordadas, paso corto, destino ajeno y planos de vídeo prestados sin alterar píxeles.

### GQ10

Tras GQ09. P, W, A y Q en las rutas GPU. Definir copia ordenada entre rangos de búfer con usos y alineación explícitos, sin memoria intermedia del guest.

- `gq10_buffer_copy` compara origen, destino y centinelas tras copiar un rango producido por cómputo. El tráfico de control no crece con los bytes copiados.
- `gq10_buffer_alias_attack` rechaza solapamiento prohibido, rango desbordado y recurso de otra sesión antes de modificar el destino.

### GQ11

Tras GQ10. P, W, A y Q en las rutas GPU. Definir compatibilidad de formatos, usos, regiones y propiedad para copias internas de textura.

- `gq11_texture_copy` compone una región copiada a otro destino y verifica píxeles intactos alrededor y ausencia de descarga al guest.
- `gq11_texture_owner_attack` rechaza formato incompatible, solapamiento prohibido y destino prestado o ajeno. No ampliar permisos por copia.

### GQ12

Tras GQ08 y GQ11. P, W, A y Q en las rutas GPU. Reutilizar la finalización y cancelación de lecturas. Definir formato, orientación, paso de fila y bytes válidos de una región propia.

- `gq12_texture_export` exporta un recorte de ancho impar y compara filas y alfa con una referencia sin exponer relleno interno.
- `gq12_revoked_export_attack` revoca en vuelo y prueba un plano prestado. No entregar bytes ni conservar reservas después de terminar.

### GQ13

Tras GQ12. P, SDK, documentación y pruebas de A. Describir firmas, disposición binaria, errores, autoridad, límites y finalización en una fuente común verificable. Mantener independientes los lenguajes y el proveedor.

- `gq13_c_rust_parity` ejecuta la misma secuencia desde C sin SDK y Rust. Comparar capacidades, orden, píxeles, resultados y errores. Comprobar que la referencia publicada coincide con las firmas vigentes.
- `gq13_contract_drift_attack` comprueba que una firma divergente o versión retirada se detecta antes de ejecutar. Sin enlazar una segunda implementación del protocolo.

### GQ14

Tras GQ13 y [GP09](evidence/GP09.md). Prueba física en `gpu_window` con las mismas entradas y tolerancias previas en AMD, NVIDIA e Intel. Mantener separada esta evidencia de la validación original de GP09.

- `gq14_physical_progress` mantiene una sesión interactiva mientras otra edita y exporta por teselas. Comprobar píxeles, progreso, transporte, p95 de latencia, memoria y liberación al cerrar. Registrar hardware y controlador.
- `gq14_device_loss_attack` interrumpe el auxiliar con operaciones pendientes. Exigir rechazo de resultados antiguos y presentación nueva de una sesión CPU. Repetir sin proveedor. Documentar límites físicos del controlador. Dejar abierto si falta una GPU.

### THR02

Tras [THR01](evidence/THR01.md), habilitar cálculo paralelo opcional en el SDK Rust. Solo el host concede el perfil pesado. Un trabajo por vez con datos escalares, pila independiente y plazo del frame. Sin permisos nuevos. Ante fallo de unión no reutilizar la pila. El host conserva la cancelación y retirada al cerrar la sesión. Al quitar la feature deben permanecer idénticos los binarios estándar.

Verificar en Debian con `wasos-app --test abi_process --all-features` los casos `sdk_threads_parallel` (resultado y reutilización) y `sdk_threads_denied` (rechazo estándar y concurrencia anidada), la regresión THR01 y gate. Documentar la compilación, comparar binarios y comprobar que el cierre libera los auxiliares.
