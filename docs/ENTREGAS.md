# Fichas de entregas activas

El [checklist](../ROADMAP_CHECKLIST.md) es la única fuente de orden, alcance y estado. Leer solo la sección del ID activo después de AGENTS.md. Cada ficha complementa su fila.

## Gateway GPU

[Orden y estado](../ROADMAP_CHECKLIST.md#gateway-gpu-con-webgpu-y-extensiones-wasos) · [GP07](evidence/GP07.md) · [GP08](evidence/GP08.md) · [GP09](evidence/GP09.md) · [Seguridad](../SECURITY.md#registro-por-componente).

El adaptador opcional del guest traduce un subconjunto documentado de WebGPU al protocolo binario. Mantener independientes las versiones de la biblioteca Rust, del perfil y de la ABI. Mantener una sola versión activa del protocolo GPU. Migrar y recompilar los consumidores del repositorio con cada cambio incompatible. Prohibir decodificadores paralelos, alias y traducción de formatos retirados. Comparar rendimiento con compilaciones separadas de referencia. El resto de servicios de wasos_v0 queda fuera de esta migración. Publicar las operaciones y límites verificados, sin prometer conformidad completa. Usar una única ruta de comandos agrupados y el proceso aislado existente. No añadir un proceso, un RPC por dibujo ni acceso nativo desde WASM.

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
