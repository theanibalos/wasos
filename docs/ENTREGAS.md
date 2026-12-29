# Fichas para ejecutar las cuatro prioridades

El [checklist](../ROADMAP_CHECKLIST.md) es la única fuente de orden, alcance y estado. Leer solo la sección del ID activo después de AGENTS.md. Cada ficha complementa su fila. Los nombres de pruebas de las filas abiertas son objetivos por implementar. No contar un demo, una prueba de consola o un doble como evidencia de una integración física.

[Vídeo y música](#m27) · [Aplicaciones locales](#m28) · [Juegos](#m29) · [Publicación](#m30) · [Verificación y relevo](#verificacion)

## M27

### LAB02

[Preparación local](DESARROLLO.md#vídeo-de-laboratorio-lab02) · [Evidencia](evidence/LAB02.md). Validar movimiento y sonido en Player Media con WASAV01. El ejemplo sin argumentos genera 125 imágenes de 40 ms con un tono de 440 Hz. Por petición del usuario, admitir también la preparación local de un MP4 de confianza en hasta cuatro partes. Mantener el original y los derivados fuera de Git y del espejo remoto.

1. Revisar [AV03](evidence/AV03.md), [publicador](../crates/wasos-blocks/examples/player.rs), [lector](../examples/player/main.rs) y [pruebas](../crates/wasos-app/tests/player.rs). Conservar la cabecera de 16 bytes, planos YUV420p y 1 920 pares estéreo i16 por imagen. Limitar cada paquete a 275 imágenes para respetar la cuota.
2. Servir en loopback solo los nombres previstos de manifiesto, índice y paquete verificado de cada parte. Comprobar HTTP 200 y 206, rechazo de rutas privadas y ausencia de compresión HTTP adicional.
3. Ejecutar los casos autónomos y repetir el válido con Nginx por cada parte publicada. Verificar la tarjeta desde el índice, cambios de imagen, recuento PCM, pausa, reanudación, cierre y fallo seguro ante paquete ausente. Confirmar físicamente movimiento y sonido en el escritorio.

```sh
./dev case wasos-app lab_player_visible --test player --all-features
./dev case wasos-app lab_player_missing_resource --test player --all-features
./dev case wasos-app progressive_av_ --test player --all-features
./dev lab
WASOS_LAB_PLAYER=player ./dev case wasos-app lab_player_visible --test player --all-features
./dev build
./dev run http://localhost:8080/player.wasm
./dev gate
```

Preservar un laboratorio ajeno en uso. El siguiente ID es OR01. MED05A deberá abrir un MP4 sin conversión previa.

### OR01

**Objetivo** · El código de la app B nunca puede utilizar los permisos de A, tampoco en `wasos_init`. Revisar `load_wasm_inner`, `load_local_into_tab`, `spawn_abi_app`, `current_nav_binding` y las invalidaciones de `host_navigate`. Usar los comandos de la fila. Reutilizar dobles de `A/tests/{browser,fetch,manifest}.rs`.

- Iniciar A con recurso y destino de red verificables. Confirmar primero una lectura y una petición autorizadas para evitar falsos positivos. Cargar B con otro origen en la misma pestaña. Su init intenta ambas operaciones con las referencias previas. Medir llamadas al transporte y bytes entregados. Un error posterior a una petición ya enviada falla la prueba.
- Probar también una carga local, una recarga y retorno. Para una navegación ya registrada, confirmar que URL y entrada vigente coinciden antes de ejecutar. Si se deniega acceso durante init provisional, comprobar que el primer frame confirmado funciona con los permisos de B. El manifiesto se monta después de cargar.
- Forzar fallo durante init. Comprobar identidad, generación, historial coherente, instancias y solicitudes pendientes. Nunca reactivar una instancia antigua con el vínculo nuevo. Mantener el uso directo de ABI por los tests independientes. Probar la misma función que usa el escritorio, sin duplicar la decisión de navegación en el test.

### UI00

En `A/tests/display.rs` cargar dos pestañas. Inyectar un módulo WAT que trapea en frame y otro que incrementa un contador visible. Ejercitar el manejo de errores usado por el bucle de `desktop.rs`. Comprobar que la ventana acepta eventos, la segunda pestaña avanza, la primera deja de ejecutarse y se puede recargar o cerrar. Repetir cierre sin doble liberación. Limitar el cambio al tratamiento del fallo de la pestaña. Un error global del dispositivo sigue teniendo su propio diagnóstico.

### MED00

Usar la [receta de vídeo](VIDEO_LOCAL.md) en un directorio temporal. Generar en tiempo de prueba una muestra MP4 sintética de tres segundos y una variante sin pista AAC. En `scripts/test-media.py` usar pruebas independientes con los nombres del checklist y ejecutar `python3 scripts/test-media.py -v`. Verificar ambas pistas y cantidades decodificadas, incluidas 90 imágenes YUV420p y 144 000 muestras por canal tras tener en cuenta el recorte de AAC. Rechazar la variante incompleta como referencia de A/V.

Registrar versiones, límites y alternativa elegida frente a IS03. FFmpeg mediante bibliotecas en auxiliar nativo es la propuesta. La CLI solo prepara referencias. Si se modifica el criterio de IS03, dejar por escrito la razón y la decisión antes de incorporar dependencias. La versión local con GPL sirve para el ensayo. No incorporarla al paquete de distribución en esta fila.

### FSR01

Seguir `FsBridge` → `HostFsBridge` → `FileService` y el import `fs_read`. Mantener lectura completa para consumidores existentes. Añadir lectura acotada por desplazamiento u64 y longitud, respetando derechos de lectura y generación. Usar la identidad del archivo concedido y evitar reabrir a ciegas una ruta. Fijar y documentar la lectura corta al final y cero bytes en EOF. Comprobar sumas y capacidad del destino **antes** de E/S. En `A/tests/fs_abi.rs` probar un archivo disperso mayor de 1 MiB con marcas al inicio y al final, lectura parcial, sustitución, revocación y desplazamiento extremo. Medir el máximo leído por solicitud. No ampliar el tamaño de módulo Wasm.

### MED01

En `P/tests/media.rs` fijar el contrato antes del código nativo. Documentar para cada operación de apertura, consulta, pausa, búsqueda y cierre los parámetros de ancho fijo, unidades, códigos y estados. Reutilizar tipos existentes donde corresponda. P sigue sin dependencias ni unsafe. Definir identidad de pista, base temporal, parámetros PCM, planos con stride, capacidad, referencia y devolución. Ningún puntero nativo cruza el contrato. Distinguir espera, fin, error y cero o varias salidas por paquete. Probar entrada comprimida sin salida inmediata, salida diferida, vaciado al final y devolución doble o caducada. Mantener los límites de IS03 y probar los bordes.

### MED01A

Crear el transporte y ciclo de vida en el proveedor opcional. Elegir un auxiliar de prueba local de ruta controlada por el host. Usar una solicitud en vuelo inicialmente, con versión, correlación y longitudes acotadas. Plazo absoluto desde antes de escribir hasta cierre y recogida. En `A/tests/media.rs` iniciar dos sesiones y comprobar cierre de una con la otra operativa, versión errónea, respuesta gigante y lector bloqueado. Verificar ausencia de procesos y préstamos al final. Integrar el registro solo en wiring y `remove_media` en la copia de retirada. No incorporar codecs en esta tarea.

### MED02

Sustituir el auxiliar de prueba en la ruta real por un ejecutable que abre exclusivamente la fuente autorizada por rangos. Integrar su construcción con el destino elegido y comprobar que el escritorio no enlaza libav*. Aplicar el confinamiento antes de procesar el archivo, sin red, apertura arbitraria de rutas ni escritura. Si el confinamiento requiere otra pieza, separarla antes de aceptar datos. En `A/tests/media.rs` probar MP4 con índice al principio y al final, identificar H.264 y AAC, rechazar contenedor truncado y contener la caída del auxiliar. Limitar esta fila a abrir y reconocer pistas. Mantener errores distinguibles para proveedor ausente, formato incompatible y archivo inválido.

### MED03

Trabajar en el auxiliar de MED02 con la pista H.264. En `A/tests/media.rs` comparar geometría, secuencia de presentación y contenido de frames inicial, intermedio y final con MED00. Contar las 90 salidas tras vaciar el decodificador. Respetar stride y validar en el padre dimensiones, suma de planos y cuota antes de consumir la salida. Probar dimensiones inválidas sin reservar memoria según la cabecera. Liberar el frame antes de reutilizar su espacio. Sin audio ni cambios en SDL.

### MED04

Decodificar AAC a PCM f32 intercalado a 48 kHz estéreo para la muestra. En `A/tests/media.rs` comprobar muestras por canal, duración, señal audible de referencia y valores finitos. Detener al consumidor, comprobar que las colas se estabilizan dentro de los límites acordados, reanudar y cancelar. Registrar máximo de bytes en vuelo. No tocar el mezclador global.

### MED04A

En `A/tests/media.rs` usar reloj y salida inyectables. Fijar el reloj según muestras reproducidas. Con reloj detenido la imagen permanece. Al avanzar, mostrar el último frame cuyo tiempo ya llegó. Separar comandos y datos, registrar copias y acotar colas. Buscar o cambiar generación con un frame pendiente debe invalidar tanto la imagen como el audio anterior. Cerrar y comprobar contadores iniciales de recursos. Mantener el código de coordinación en Host.

### MED05

En `W/src/abi.rs` y `A/src/{host,wiring}/abi.rs` conectar las firmas de MED01 en el modo local. Registrar imports en validación y ejecución, y regenerar el mapa. Un módulo WAT pequeño en `A/tests/media.rs` usa únicamente referencias opacas, comprueba reloj y textura y libera ambas. Probar memoria fuera de rango, referencia ajena, revocación y ausencia del proveedor. No aceptar una ruta del guest. La ruta en proceso separado de la app corresponde a BR08.

### MED05A

**Primera prueba MP4 dentro de WasOS.** El operador pasa la muestra original al arrancar junto al player local mediante una opción de laboratorio documentada en este ID. El host abre solo ese archivo en lectura para esa instancia y entrega una referencia que caduca al cerrar. Si no se solicita la opción, preservar el flujo de AV03. Construir con `./dev wasm` y `./dev build`. Ejecutar directamente `./target/wasos-desktop --desktop www/player.wasm` con la nueva opción (sin usar `./dev lab`).

En `A/tests/player.rs` probar el recorrido con la muestra y con revocación a mitad. Ver y oír el MP4 de MED00 en la ventana, sin WASAV01 intermedio, sin reproductor externo y sin red. Anotar comando exacto, primer frame, progreso del reloj, cierre y recursos recuperados. No confundir un sink nulo con una salida audible.

### OS01

En `A/tests/fs_abi.rs` simular una elección asíncrona que tarda varios frames. Mantener la compatibilidad de ST02, consumir un único gesto al solicitar y correlacionar el resultado con sesión, instancia y generación. Documentar cómo se sondea y cancela. Probar aceptar, cancelar, navegar y recibir una respuesta tardía. El hilo SDL sigue atendiendo eventos y ninguna respuesta origina dos permisos. Sin diálogo físico aún.

### PERF01

El índice y el blog declaran que solo necesitan eventos después del primer frame. Comprobar la firma y los imports del módulo en el validador de ABI (15/20), mantener el resultado por instancia y decidir la espera en el escritorio. El proveedor SDL (16) solo entrega eventos. Probar redimensionado, cierre durante la espera, aislamiento, rechazo de marcas incompatibles y agotamiento de combustible. Medir CPU con el mismo módulo en release. Ver [contrato y mediciones](evidence/PERF01.md).

### OS02

Conectar el selector del SO a OS01 y usar FSR01 para leer el archivo concedido. En `A/tests/fs_abi.rs` verificar nombre con espacios y Unicode, archivo vecino, cambio de identidad y permisos distintos de los aprobados. En escritorio aceptar y cancelar dos veces con cambio de pestaña. Registrar cero concesiones tras cierre. No comunicar rutas completas al módulo.

### MED06

Desde `player.wasm` seleccionar el MP4 con el diálogo real, sin opción especial. En `A/tests/player.rs` comprobar pausa, reanudación, volumen, avance, retroceso y cierre durante una búsqueda. En SDL entrar y salir de pantalla completa preservando controles del host. Registrar los umbrales de [VIDEO_LOCAL.md](VIDEO_LOCAL.md) antes de medir 60 s a 720p30, repetir con archivo grande y anotar memoria máxima. No aprobar si se acumula el archivo entero o quedan muestras de la posición anterior.

### MUS01

Reutilizar el selector y AAC con una pista de solo audio en M4A. En `A/tests/player.rs` comprobar que avanza el reloj, no se reservan texturas y se puede pausar, reanudar y cerrar sin GPU. Verificar sonido físico, silencio tras revocar y regresión de `audio.wasm`. Dejar MP3 y listas de reproducción en espera.

## M28

### KV01

Reutilizar [ST01](evidence/ST01.md) desde el ABI local. En `A/tests/storage.rs` usar dos orígenes, la misma clave y dos valores distintos. Distinguir valor vacío de clave ausente, consulta de tamaño de lectura y destino insuficiente. Una operación fallida mantiene el valor anterior. Probar punteros inválidos y cambio de generación. No admitir origen libre ni acceso al directorio desde el guest. BR09 replica estos casos en proceso separado.

### KV02

Configurar almacenamiento privado optativo en el arranque y mantener el modo memoria cuando no se elija. Usar un directorio temporal en `A/tests/storage.rs`. Escribir, reiniciar el host, leer y borrar un solo origen. Dos archivos locales con igual nombre en carpetas distintas nunca comparten datos por el nombre. Si falta identidad persistente fiable, mantenerlos efímeros y mostrarlo. No guardar el contenido del archivo elegido en preferencias.

### OS03

Reutilizar [ST03](evidence/ST03.md). En `A/tests/input_ime_clipboard.rs` ensayar texto UTF-8 con un gesto por operación y una sola transferencia. Verificar límites en bytes, pérdida de foco, diálogo activo y revocación. Probar copiar hacia y desde un editor del sistema con texto de prueba. El cierre limpia el estado interno sin borrar el portapapeles del SO. No volcar su contenido a logs.

### OS04

En el mismo test, separar composición temporal, confirmación y cancelación. Usar una palabra con carácter multibyte, comprobar posición del cursor y una sola inserción confirmada. Cambiar a la barra y a otra pestaña durante la composición y verificar que no llega texto residual. Anotar método de entrada y escritorio usados en la prueba física.

### APP01

Reutilizar una app mínima de texto para probar juntos selector, entrada, portapapeles y preferencias. Incorporar la demo al índice y a `./dev lab`. En `A/tests/fs_abi.rs` comprobar que se muestra el archivo, se modifica la copia en memoria y el original sigue intacto sin permiso de escritura. Para la preferencia usar una identidad autorizada de KV02, sin excepciones para rutas locales. Registrar la secuencia completa y qué persiste tras reiniciar.

## M29

### TB02

En `A/tests/display.rs` simular tres pestañas A, B y C. Cerrar A y B en el mismo lote de eventos y comprobar que sobrevive C. Luego repetir el cierre de un mismo objetivo y verificar que no se cierra otro por cambio de índice. Mantener el foco y cancelar confirmaciones asociadas. Usar la misma lógica que procesa eventos en escritorio.

### BG01

En `A/tests/input.rs` contar frames reales de dos módulos con reloj inyectado. La activa progresa, la oculta en pausa no avanza. Con intervalo de 500 ms, comprobar el borde anterior y el instante exacto, retroceso del reloj y liberación al cerrar. Probar ausencia de gestos en la oculta. Reutilizar el planificador de IS02. Mantener la pausa como opción predeterminada.

### GAME01

Ejecutar `paddle.wasm` y `scene3d.wasm` desde el laboratorio en dos pestañas. En `A/tests/display.rs` comprobar cambio de estado por tecla, pérdida de foco con tecla pulsada y vuelta sin movimiento residual. Registrar una sesión física, tiempos de frame y contadores antes y después del cierre. Aislar el primer defecto reproducible. Evitar rediseñar los juegos.

### OS05

En `A/tests/input.rs` inyectar conexión, botón, extremos de eje y desconexión. Confirmar índices y normalización de IS02, sin navegación ni permisos por mando. Repetir con un mando SDL3 físico, también con un diálogo abierto. Sin dispositivo, registrar el bloqueo y dejar abierto.

### TX04

Extender los layouts sin cambiar el significado de los ya publicados. En `A/tests/gpu.rs` usar malla con UV conocidas y una textura de cuadrantes. Rotar la malla, muestrear píxeles identificables y comprobar orientación. Rechazar stride incorrecto y textura de otra sesión antes de enviar comandos. Repetir TX03 y la escena 3D existente.

### MED07

En `examples/scene3d` incorporar una malla original en movimiento y aplicar los frames del servicio al material del abdomen. En `A/tests/player.rs` comprobar que el motivo gira con la superficie, se oculta al quedar detrás y solo existe un flujo de audio. Cambiar de aplicación con una entrega pendiente y comprobar que no se reutiliza el frame. Verificar la demo en la ventana sin alterar la ruta de player.

## M30

### PUB01

Usar [examples/build.sh](../examples/build.sh) como referencia de compilación. Documentar memoria, imports admitidos, `wasos_init` y `wasos_frame`. Desde un directorio temporal crear una app que responda a una tecla, compilar y abrir sin manifiesto. En `A/tests/browser.rs` contrastar con un import inexistente sin ejecutar código ni conceder permisos. Registrar pasos manuales y herramientas. Si falta soporte para un diagnóstico útil, abrir un ID previo con alcance propio antes de modificar el host.

### C06

En `A/tests/cache.rs` probar una caché pequeña hasta agotar por separado entradas y bytes. Registrar ocupación máxima y solicitudes para 1 000 módulos, reabrir el primero y comprobar que funciona aunque haya que descargar otra vez. Diferenciar el límite por archivo de la saturación global. Una muestra corrupta sigue fallando. Conservar los límites de C02 y el aislamiento de C03. No añadir caché persistente ni deduplicación entre orígenes.

### UX01

Preparar la app de PUB01 en un servidor HTTPS de prueba autorizado. Abrir la misma URL en otro equipo con perfil limpio. Registrar hash, pasos, tiempo, herramientas, intervenciones manuales y fallos. En `A/tests/browser.rs` comprobar con transporte de prueba que un destino no autorizado no recibe bytes del archivo elegido. No subir datos personales ni publicar en producción. Si no hay segundo equipo, queda pendiente la demostración física.

### MPK01

En `A/tests/media.rs` ejecutar el mismo módulo con auxiliar presente, ausente e incompatible. Probar instalación y retirada en directorio temporal, sin modificar el sistema del usuario. Mantener funcional el blog sin multimedia. Inventariar versiones, configuración y licencias reales de cada binario y biblioteca. Revisar la distribución separada del código propio y de FFmpeg. No asumir que las bibliotecas del equipo son redistribuibles como MIT. No publicar instaladores en esta fila.

## Verificacion

**Aplicación** · Cada ficha indica el archivo de pruebas. Tomar los dos nombres literales de la fila en [ROADMAP_CHECKLIST.md](../ROADMAP_CHECKLIST.md). Sustituir los campos en mayúsculas antes de ejecutar. Si se usan varios paquetes, repetir por paquete. Para retiradas, `remove_SERVICIO` representa el nombre real de la prueba, por ejemplo `remove_audio`.

```sh
./dev case wasos-app CASO_VALIDO --test ARCHIVO_SIN_EXTENSION --all-features
./dev case wasos-app CASO_ADVERSARIAL --test ARCHIVO_SIN_EXTENSION --all-features
./dev case wasos-app remove_SERVICIO --test removal --all-features
./dev gate
```

**Otros paquetes** · Para MED01 usar `./dev case wasos-protocol NOMBRE --test media`. Para FSR01 usar `--test fs_abi` en la app. Para MED00 ejecutar el arnés Python además de gate. Si cambia un contrato, crate, feature, wiring o host, regenerar el mapa y ejecutar su comprobación antes de gate. Si cambian las demos, ejecutar `./dev wasm` y revisar el diff de www para preservar cambios ajenos. El [manual](DESARROLLO.md) manda sobre destino y pruebas. Si se pidió remoto, mantenerlo en todas las órdenes de compilación y casos.

**Relevo** · Aplicar [verificación y cierre](../AGENTS.md#verificación-y-cierre). Registrar observaciones físicas y contadores tras cerrar cuando corresponda. Ante la discrepancia local de filtros seccomp, consultar [la revisión](REVISION_M25_M26.md). No reducir aserciones, omitir pruebas ni cambiar de máquina. Si falla la puerta, el ID queda abierto.

M31–M34 son fases posteriores. Antes de activarlas, concretar solo la siguiente ficha con la plantilla del checklist y los resultados de uso obtenidos hasta entonces.

## M31

### IPC01

- **ID y objetivo observable** · `IPC01` (prerrequisito: `M30`, `ABI04`). Definir el enmarcado RPC v1 padre↔hijo de `wasos-worker` con versión, clase (`Control` vs `BulkData`), tipo (`HostCommand`, `HostReply`, `BridgeCall`, `BridgeReply`), operación, flags, correlación y longitud de payload, más errores tipados y rechazo previo a reservar memoria.
- **Alcance y contrato** · Exclusivamente `crates/wasos-worker/` (`src/abi_ipc.rs`, `src/abi_child.rs`, `src/lib.rs` y `tests/abi_ipc.rs`). Cabecera fija little-endian de 20 bytes: `[0..2]=version (u16=1)`, `[2]=class (u8: 1=Control, 2=BulkData)`, `[3]=kind (u8: 1=HostCommand, 2=HostReply, 3=BridgeCall, 4=BridgeReply)`, `[4..6]=op (u16)`, `[6..8]=flags (u16=0)`, `[8..16]=correlation_id (u64!=0)`, `[16..20]=payload_len (u32)`. Sin dependencias externas nuevas.
- **Autoridad y presupuesto** · Tope exterior de `8 MiB` (`MAX_ABI_IPC_BYTES`, cabecera incluida). `Control` acotado a `64 KiB` (`MAX_ABI_CONTROL_PAYLOAD_BYTES`); `BulkData` hasta `8 MiB - 20 B` (`MAX_ABI_BULK_PAYLOAD_BYTES`). Aritmética comprobada (`checked_add`). El padre valida clase, tipo y correlación en cada respuesta.
- **Cancelación y retirada** · Ante cabecera inválida, EOF parcial o error de E/S el transporte falla de forma explícita y `ProcessAbiManager` mata y recoge al hijo. Retirada: `remove_abi` en `crates/wasos-app/tests/removal.rs`.
- **Seguridad por componente** · Amenaza: reserva desproporcionada por longitud maliciosa, versión/clase/tipo inválidos, correlación nula o respuesta desajustada, truncado y bytes sobrantes. Defensa: `AbiRpcHeader::decode` valida todos los campos y límites antes de leer o asignar el payload. Riesgo residual cubierto por `IPC02–04`, `BR01–09`, `UI01–02` y `LX00–03`.
- **Pruebas y evidencia** · `./dev --remote case wasos-worker abi_rpc_roundtrip --test abi_ipc`, `./dev --remote case wasos-worker abi_rpc_malformed_attack --test abi_ipc`, `./dev --remote case wasos-worker abi_child`, `./dev --remote case wasos-app abi_process --test abi_process --all-features`, `./dev --remote case wasos-app remove_abi --test removal --all-features`, `python3 scripts/gen-ai-context.py --check` y `./dev --remote gate`. Evidencia en `docs/evidence/IPC01.md`.

### IPC02

- **ID y objetivo observable** · `IPC02` (prerrequisito: `IPC01`). Cubrir escritura, lectura y cierre del canal IPC padre↔hijo con un plazo absoluto único (`Instant`), eliminando el hilo lector bloqueante por instancia para evitar bloqueos en `write_frame` y fugas de hilos.
- **Alcance y contrato** · Exclusivamente `crates/wasos-worker/` (`src/abi_child.rs` y `tests/abi_ipc.rs`). Tuberías `stdin`/`stdout` en modo `O_NONBLOCK` con `libc::poll` acotado por el tiempo restante de `deadline` (reintento en `EINTR`, error inmediato ante EOF o `POLLNVAL`, error en `POLLOUT` ante `POLLERR | POLLHUP`).
- **Autoridad y presupuesto** · Un único `deadline = Instant::now() + timeout` cubre escritura y lectura en `exchange` y envío de `OP_DESTROY` + espera de salida en `shutdown_graceful` (con `kill()` + `wait()` garantizado al vencer el plazo).
- **Cancelación y retirada** · Ante timeout, fragmento incompleto, EOF inesperado o error de E/S, el padre cierra `stdin`/`stdout`, mata y recoge al hijo y retira solo la instancia afectada manteniendo operativas las demás. Retirada: `remove_abi`.
- **Seguridad por componente** · Amenaza: hijo hostil que deja de leer (`pipe` lleno > `64 KiB`), envía cabecera parcial y duerme, o ignora `OP_DESTROY`. Defensa: E/S no bloqueante bajo plazo absoluto sin hilo lector dedicado por hijo. Riesgo residual cubierto por `IPC03–04`, `BR01–09`, `UI01–02` y `LX00–03`.
- **Pruebas y evidencia** · `./dev --remote case wasos-worker abi_rpc_deadline_progress --test abi_ipc`, `./dev --remote case wasos-worker abi_rpc_stalled_pipe_attack --test abi_ipc`, `./dev --remote case wasos-worker abi_rpc_roundtrip --test abi_ipc`, `./dev --remote case wasos-worker abi_rpc_malformed_attack --test abi_ipc`, `./dev --remote case wasos-worker abi_child --lib`, `./dev --remote case wasos-app abi_process --test abi_process --all-features`, `./dev --remote case wasos-app remove_abi --test removal --all-features`, `python3 scripts/gen-ai-context.py --check` y `./dev --remote gate`. Evidencia en `docs/evidence/IPC02.md`.

### IPC03

- **ID y objetivo observable** · `IPC03` (prerrequisito: `IPC02`). Despachar llamadas correlacionadas `BridgeCall`/`BridgeReply` durante `spawn` y `step` bajo el mismo plazo absoluto, conectando un `AbiRpcDispatcher` en `ProcessAbiManager` y `ProcessAbiAdapter` con ausencia tipada (`Unavailable`) por defecto y limpieza ante caída.
- **Alcance y contrato** · `crates/wasos-worker/src/{abi_ipc,abi_child}.rs`, `crates/wasos-worker/tests/abi_ipc.rs`, `crates/wasos-app/src/{host,wiring}/abi.rs`. Tipos: `AbiRpcTurnLimits`, `AbiBridgeOutcome`, `AbiRpcDispatcher`, códigos `BRIDGE_STATUS_*` y `OP_BRIDGE_*`.
- **Autoridad y presupuesto** · El padre deriva el `SessionId` del dueño de la instancia; nunca confía en identificadores enviados por el hijo. Exige `correlation_id` estrictamente creciente (y distinto del `HostCommand` activo) y acota `max_calls_per_turn` y `max_bytes_per_turn` (entrada + salida) sin reiniciar `deadline`.
- **Cancelación y retirada** · Ante replay, correlación ajena, exceso de llamadas/bytes o timeout, el padre mata y recoge al hijo y retira la instancia. `destroy_abi_app` limpia `fs_picker` y `nav_instances` si la sesión es válida y el hijo ya fue retirado (`InstanceNotFound`). Retirada: `remove_abi`.
- **Seguridad por componente** · Amenaza: replay de llamadas, respuestas falsificadas de otra instancia, inundación por turno o goteo lento intentando extender el plazo. Defensa: contador de correlación monotónico por hijo, límites acumulados por turno comprobados antes de despachar/escribir y `deadline` absoluto inmutable. Riesgo residual cubierto por `IPC04`, `BR01–09`, `UI01–02` y `LX00–03`.
- **Pruebas y evidencia** · `./dev --remote case wasos-worker abi_rpc_init_frame_destroy --test abi_ipc`, `./dev --remote case wasos-worker abi_rpc_replay_flood_attack --test abi_ipc`, `./dev --remote case wasos-worker abi_rpc --test abi_ipc`, `./dev --remote case wasos-worker abi_child --lib`, `./dev --remote case wasos-app abi_process --test abi_process --all-features`, `./dev --remote case wasos-app remove_abi --test removal --all-features`, `python3 scripts/gen-ai-context.py --check` y `./dev --remote gate`. Evidencia en `docs/evidence/IPC03.md`.

### IPC04

- **ID y objetivo observable** · `IPC04` (prerrequisito: `IPC03`). Consumir en el padre una activación de ratón o teclado por frame y sesión, compartida entre navegación (`nav_request`), selector de archivos (`fs_pick_open`) y portapapeles (`clipboard_read`/`clipboard_write`). `abi_parent_activation_once` observa exactamente un efecto por frame y turno; `abi_child_forged_gesture_attack` verifica cero efectos cuando un hijo inventa gesto, reutiliza turno o pierde foco.
- **Alcance y contrato** · `crates/wasos-worker/src/{abi_ipc,abi_child}.rs`, `crates/wasos-worker/src/abi/{mod,surface,fs}.rs`, `crates/wasos-app/src/host/{mod,abi,fs,input}.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/{abi_process,fs_abi}.rs`. Añade `OP_BRIDGE_ACTIVATION_PROBE = 0x0102`, `AbiTurnActivation` en `wasos-worker` y `TurnActivation` en `Host`.
- **Autoridad y presupuesto** · Solo el padre arma la activación para `(session, frame)` cuando la sesión tiene foco (`FocusTarget::Session(session)`) y los eventos entregados por el padre contienen `MouseDown` o `KeyDown`. Cualquier consumo (`fs_pick_open`, `clipboard_read`, `clipboard_write`, `nav_request` o `OP_BRIDGE_ACTIVATION_PROBE`) agota esa única activación compartida para todo el turno. Un `nav_request` devuelto por el hijo sin activación válida del padre se descarta (`None`).
- **Cancelación y retirada** · La guarda RAII `TurnActivationGuard` limpia la activación al salir del turno (incluidos errores). Cambiar foco, limpiar foco, entrar/salir de diálogo de host, cerrar sesión, `remove_input`, `remove_abi` y `shutdown` limpian `TurnActivation`. Retirada: `remove_abi`.
- **Seguridad por componente** · Amenaza: hijo hostil que inventa gestos sin eventos del padre, reutiliza un gesto en varios puentes o turnos, o actúa tras perder foco / con diálogo del host activo. Defensa: autoridad única en el padre ligada al foco real y a eventos `MouseDown`/`KeyDown` entregados en ese turno, más `activation_used_in_frame` en el worker local. Riesgo residual cubierto por `BR01–09`, `UI01–02` y `LX00–03`.
- **Pruebas y evidencia** · `./dev --remote case wasos-app abi_parent_activation_once --test abi_process --all-features`, `./dev --remote case wasos-app abi_child_forged_gesture_attack --test abi_process --all-features`, `./dev --remote case wasos-app abi_process --test abi_process --all-features`, `./dev --remote case wasos-app fs_abi --test fs_abi --all-features`, `./dev --remote case wasos-worker abi_rpc --test abi_ipc`, `./dev --remote case wasos-app remove_abi --test removal --all-features`, `python3 scripts/gen-ai-context.py --check` y `./dev --remote gate`. Evidencia en `docs/evidence/IPC04.md`.

### DEP01

- **ID y objetivo observable** · `DEP01` (prerrequisito: `IPC04`). Inventariar `Cargo.lock` y dependencias nativas (`SDL3`, `ALSA`, `Vulkan`, `libavformat`, `libavcodec`, `libavutil`, `libswresample`, `libc`), fijar frecuencia (en cada cambio de dependencias y semanal), responsable (`seguridad-wasos`) y caducidad de excepciones (`max_exception_days = 30`). `audit_clean_lock` genera un informe JSON fechado; `audit_stale_or_flagged_fixture` bloquea base caducada, aviso pendiente sin excepción o excepción caducada.
- **Alcance y contrato** · `scripts/audit-deps.py`, `scripts/deps-audit-policy.json`, `scripts/deps-advisories.json`, `scripts/test-deps-audit.py`, `scripts/build-workflow.sh`, `.github/workflows/deps-audit.yml` y `SECURITY.md`. Solo biblioteca estándar de Python 3 (`tomllib`, `hashlib`, `json`, `datetime`, `subprocess`, `argparse`). Sin nuevas dependencias de Rust ni cambios en binarios de producción.
- **Autoridad y presupuesto** · Política explícita con `owner` obligatorio, `cadence` (`on_dependency_change = true` y cron semanal `0 6 * * 1`), `max_db_age_days = 14` y `max_exception_days = 30`. Cada excepción requiere `id`, `advisory_id`, `crate`, `owner`, `reason` y `expires_on`.
- **Cancelación y retirada** · Retirada física del control (`scripts/audit-deps.py`, `scripts/deps-*.json`, `.github/workflows/deps-audit.yml`) sin afectar `Cargo.toml`, `Cargo.lock` ni `cargo metadata --locked --offline --no-deps --format-version 1`.
- **Seguridad por componente** · Amenaza: dependencias Rust o nativas vulnerables sin inventario, base de avisos obsoleta o excepciones permanentes sin responsable. Defensa: auditoría determinista en cada cambio de dependencias y semanal que falla cerrado (`exit 1`, `status = "BLOCKED"`) ante `STALE_DB`, `FLAGGED` o `EXPIRED_EXCEPTION`. Riesgo residual: la base `scripts/deps-advisories.json` es local/offline y requiere sincronización periódica externa (p. ej. RustSec / avisos de distribución) en CI y `REL01`.
- **Pruebas y evidencia** · `python3 scripts/test-deps-audit.py -v`, `python3 scripts/audit-deps.py --out <tmp>/report.json`, `python3 scripts/gen-ai-context.py --check`, `./dev --remote check` y `./dev --remote gate`. Evidencia en `docs/evidence/DEP01.md`.

### TLS01

- **ID y objetivo observable** · `TLS01` (prerrequisito: `DEP01`). Resolver los cuatro usos obsoletos de `rustls::crypto::ring::default_provider` en `wasos-https` (cliente, servidor local, soporte de tests y WS) sin silenciar warnings (`#[allow(deprecated)]`), migrando al proveedor por defecto `aws_lc_rs` con `prefer-post-quantum`. Exigir compilación limpia de esos avisos.
- **Alcance y contrato** · `crates/wasos-https/Cargo.toml`, `crates/wasos-https/src/{lib,ws,local_server,test_support}.rs`, `crates/wasos-https/tests/ws.rs`, `Cargo.lock` y `scripts/deps-audit-policy.json` (sustituir `"ring"` por `"aws-lc-rs"` en `critical_crates`). Helper interno reutilizable `tls_crypto_provider()` en `wasos-https/src/lib.rs` con `OnceLock<Arc<rustls::crypto::CryptoProvider>>`.
- **Autoridad y presupuesto** · Mismas garantías TLS (X.509/SNI, `Content-Length`, `HttpsLimits`, SSRF `is_public_ip`, `WsLimits`). El proveedor `aws_lc_rs` habilita algoritmos post-cuánticos recomendados por `rustls 0.23.49` sin cambiar las firmas públicas de `wasos-https` ni de `wasos-protocol`.
- **Cancelación y retirada** · Sin cambios en las rutas de cancelación ni en el registro del proveedor (`HTTPS_PROVIDER_ID = 11`). Retirada verificada con `remove_https` en `crates/wasos-app/tests/removal.rs`.
- **Seguridad por componente** · Amenaza: dependencia de un proveedor criptográfico marcado como obsoleto sin soporte post-cuántico, certificado no confiable/SAN incorrecto, respuestas truncadas o gigantes y frames WS inválidos. Defensa: `rustls::crypto::aws_lc_rs::default_provider()` compartido mediante `tls_crypto_provider()` y pruebas `https_tls_reject`, `ws_rfc6455_invalid_frames_rejected` y `ws_tls_provider_handshake_and_masking`.
- **Pruebas y evidencia** · `./dev --remote case wasos-https https_tls_download --test tls`, `./dev --remote case wasos-https https_tls_reject --test tls`, `./dev --remote case wasos-https ws_tls_provider_handshake_and_masking --test ws`, `./dev --remote case wasos-https ws_rfc6455_invalid_frames_rejected --test ws`, `./dev --remote case wasos-app remove_https --test removal --all-features`, `./dev --remote check`, `python3 scripts/test-deps-audit.py -v`, `python3 scripts/gen-ai-context.py --check` y `./dev --remote gate`. Evidencia en `docs/evidence/TLS01.md`.

### FZ01

- **ID y objetivo observable** · `FZ01` (prerrequisito: `TLS01`). Arnés de fuzzing externo a producción con corpus mínimo para IPC, ABI, manifiesto, URLs, WS, MP4, H.264 y AAC. Prueba corta en cada cambio y campaña nocturna acotada con artefactos reproducibles. `fuzz_seed_replay` reproduce las semillas de los 8 objetivos; `fuzz_failure_capture` detecta un fallo sintético, minimiza la entrada, conserva `input.bin` + `repro.json` y permite reproducir y convertir el hallazgo en regresión.
- **Alcance y contrato** · `scripts/fuzz/Cargo.toml`, `scripts/fuzz/src/main.rs`, `scripts/fuzz/corpus/<target>/*`, `scripts/run-fuzz.py`, `scripts/test-fuzz.py`, `.github/workflows/fuzz.yml` y `scripts/build-workflow.sh` (enganchar `python3 scripts/test-fuzz.py -v` en `check_workspace()`). Cero cambios en `Cargo.toml`, `Cargo.lock` raíz ni en crates de producción. `scripts/run-fuzz.py` prepara el crate en `<CARGO_TARGET_DIR>/fuzz-stage/` copiando el `Cargo.lock` raíz para no generar lockfiles sueltos ni alterar el árbol Git.
- **Autoridad y presupuesto** · Solo lectura sobre el corpus y escritura acotada de informes/artefactos en el directorio elegido (`target/fuzz-artifacts/`). Modo `short` acotado (`128` iteraciones/objetivo, `seed = 1`, `max-seconds = 30`); modo `nightly` acotado (`10_000` iteraciones/objetivo, `max-seconds = 180`, `timeout-minutes: 15` en CI). Mutaciones acotadas a `64 KiB` y minimización determinista en dos fases (eliminación de bloques y recorte de extremos).
- **Cancelación y retirada** · Retirada física de `scripts/fuzz/`, `scripts/run-fuzz.py`, `scripts/test-fuzz.py` y `.github/workflows/fuzz.yml` sin modificar `Cargo.toml`, `Cargo.lock` raíz, `cargo metadata` ni los binarios de producción.
- **Seguridad por componente** · Amenaza: pánicos, reservas desproporcionadas, desbordamientos o lecturas fuera de rango en parsers expuestos (IPC, ABI, manifiesto, URLs, WS, MP4, H.264 y AAC). Defensa: arnés determinista externo en Rust que invoca los parsers reales bajo `catch_unwind`, minimiza cualquier fallo y produce artefactos reproducibles (`input.bin`, `repro.json` con `sha256` y comando de replay) para convertir cada hallazgo en prueba de regresión. Riesgo residual: fuzzing basado en mutación dirigida sin cobertura LLVM/libFuzzer; las campañas nocturnas y `REL01` pueden ampliarse con sanitizers o `cargo-fuzz` en entorno aislado.
- **Pruebas y evidencia** · `python3 scripts/test-fuzz.py -v`, `python3 scripts/run-fuzz.py --mode short --report <tmp>/short-report.json`, `./dev --remote check`, `python3 scripts/gen-ai-context.py --check` y `./dev --remote gate`. Evidencia en `docs/evidence/FZ01.md`.

### BR01

- **ID y objetivo observable** · `BR01` (prerrequisito: `FZ01`). Paridad del puente `resources` (`ResourceBridge`: `resource_info`, `resource_read_start`, `resource_read_poll`, `resource_read_cancel`) en el proceso hijo aislado (proveedor `20`) respecto al proveedor local de referencia (`15`). `child_verified_resource_read` monta y lee un rango verificado con el mismo módulo `progressive_v0.wasm` en ambos proveedores y comprueba el fallback `Unavailable` sin `blocks`. `child_resource_stale_attack` comprueba cancelación, rechazo de bloque/raíz alterada (`HashMismatch`), petición antigua tras navegación (`WrongOwner` / `NotFound`), cuotas (`QuotaExceeded`), y limpieza tras trap (`unreachable`), cierre y caída (`SIGKILL`).
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`, `SECURITY.md`, `ROADMAP_CHECKLIST.md`, `docs/ENTREGAS.md` y `docs/evidence/BR01.md`. Nuevos opcodes RPC v1 (`0x0200..=0x0203`) sobre `BridgeCall`/`BridgeReply` con codificación tipada de los 12 errores de `BlockError`, sin cambiar firmas públicas de `wasos-protocol`.
- **Autoridad y presupuesto** · `SessionId`, `VerifiedOrigin` y `NavGeneration` derivados exclusivamente por el padre en `HostResourceBridge`. `ProcessAbiAdapter` rastrea los `ReadRequestId` abiertos por instancia para cancelarlos en fallo de `spawn`, `destroy`, caída del hijo (`SIGKILL`) o cierre. Se conservan `MAX_ABI_IPC_BYTES` (`8 MiB`), `AbiRpcTurnLimits` y `AsyncBlockLimits`.
- **Cancelación y retirada** · `resource_read_cancel`, cambio de generación de navegación, trap Wasm, caída del hijo y retirada física (`remove_abi` y `remove_blocks`) cancelan y liberan lecturas en vuelo y memoria reservada sin afectar otras pestañas.
- **Seguridad por componente** · Amenaza: hijo hostil que solicita lecturas de otra sesión o generación, manipula tamaños de buffer en `poll_read`, agota lecturas concurrentes, deja lecturas huérfanas tras `SIGKILL` o lee datos corruptos. Defensa: validación estricta de longitudes de payload en padre/hijo, tope `max_len` acotado a `MAX_ABI_BULK_PAYLOAD_BYTES - 2`, vínculo de sesión/origen/generación en `HostResourceBridge`, verificación criptográfica BLAKE3 en `wasos-blocks` y cancelación de `owned_reads` ante cualquier terminación.
- **Pruebas y evidencia** · `./dev --remote case wasos-app child_verified_resource_read --features abi,shell,surface,input,blocks,nav`, `./dev --remote case wasos-app child_resource_stale_attack --features abi,shell,surface,input,blocks,nav`, `./dev --remote case wasos-app remove_abi --all-features`, `./dev --remote case wasos-app remove_blocks --all-features`, `./dev --remote check`, `python3 scripts/gen-ai-context.py --check` y `./dev --remote gate`. Evidencia en `docs/evidence/BR01.md`.

### BR02

- **ID y objetivo observable** · `BR02` (prerrequisito: `BR01`). Paridad del puente `audio` (`AudioBridge`: `audio_open`, `audio_write_pcm`, `audio_clock_ms`, `audio_close`) en el proceso hijo aislado (proveedor `20`) frente al local (`15`). `child_pcm_clock_mute` comprueba PCM, reloj y silencio por pestaña; `child_pcm_overflow_attack` prueba saturación (`BufferFull`), stream ajeno (`WrongOwner`), PCM desalineado y limpieza ante trap y `SIGKILL`.
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0300..=0x0303` y codecs de `AudioError`.
- **Pruebas y evidencia** · `child_pcm_clock_mute`, `child_pcm_overflow_attack`, `remove_abi`, `remove_audio` (lote final M31).

### BR03

- **ID y objetivo observable** · `BR03` (prerrequisito: `BR02`). Paridad del puente `fetch` (`FetchBridge`: `resolve_url`, `fetch_start`, `fetch_poll`, `fetch_cancel`) en el proceso hijo aislado (`20`) frente al local (`15`). `child_fetch_granted` cubre inicio, sondeo y cancelación; `child_fetch_destination_attack` bloquea destino privado, concesión revocada y respuesta tardía tras navegación o `SIGKILL`.
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0400..=0x0403` y codecs de `FetchError`.
- **Pruebas y evidencia** · `child_fetch_granted`, `child_fetch_destination_attack`, `remove_abi`, `remove_net`, `remove_https` (lote final M31).

### BR04

- **ID y objetivo observable** · `BR04` (prerrequisito: `BR03`). Paridad del puente `ws` (`WsBridge`: `resolve_url`, `ws_open`, `ws_send`, `ws_recv`, `ws_close`) en el proceso hijo aislado (`20`) frente al local (`15`). `child_ws_echo_close` prueba intercambio y cierre; `child_ws_queue_attack` comprueba límites RX/TX (`QueueFull`), canal ajeno (`WrongOwner`) y liberación al navegar, trap o `SIGKILL`.
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0500..=0x0504` y codecs de `WsError`.
- **Pruebas y evidencia** · `child_ws_echo_close`, `child_ws_queue_attack`, `remove_abi`, `remove_net`, `remove_https` (lote final M31).

### BR05

- **ID y objetivo observable** · `BR05` (prerrequisito: `BR04`). Paridad del puente `fs` (`FsBridge`: `start_pick_file`, `poll_pick_file`, `cancel_pick_file`, `read_file_range`, `write_file`, `export_file`, `revoke_file`) en el proceso hijo aislado (`20`) frente al local (`15`).
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0600..=0x0606` y codecs de `FileError`.

### BR06

- **ID y objetivo observable** · `BR06` (prerrequisito: `BR05`). Paridad del puente `clipboard` (`ClipboardBridge`: `read_text`, `write_text`) en el proceso hijo aislado (`20`) frente al local (`15`), con foco y activación única en el padre.
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0700..=0x0701` y codecs de `InputError`.

### UI01

- **ID y objetivo observable** · `UI01` (prerrequisito: `BR09`). Cola acotada de frames pendientes por pestaña (`TabFrameQueue`, máx. `1` por `TabId`) con descarte de resultados tardíos por `(session, instance, frame_gen)` y bandera `set_async_media_open(true)` para desacoplar la apertura/probe de `wasos-media-helper` del hilo SDL.
- **Alcance y contrato** · `crates/wasos-app/src/desktop/mod.rs`, `crates/wasos-app/src/desktop/tests.rs`, `crates/wasos-app/src/host/media/{mod,playback}.rs`.

### UI02

- **ID y objetivo observable** · `UI02` (prerrequisito: `UI01`). `boot_desktop()` instala proveedor `20` (`install_abi_process`) por defecto en el escritorio, reservando proveedor `15` exclusivamente a pruebas o `WASOS_ABI_LOCAL=1` explícito, sin fallback automático ante fallo de arranque o caída del hijo.
- **Alcance y contrato** · `crates/wasos-app/src/wiring/mod.rs`, `crates/wasos-app/src/desktop/mod.rs`, `crates/wasos-app/tests/abi_process.rs`.

### BR07

- **ID y objetivo observable** · `BR07` (prerrequisito: `BR06`). Paridad del puente `gpu` (`GpuBridge`, solo laboratorio; Vulkan permanece en el host hasta M33) en el proceso hijo aislado (`20`) frente al local (`15`).
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0800..=0x0808` y codecs de `GpuError`.

### BR08

- **ID y objetivo observable** · `BR08` (prerrequisito: `BR07`). Paridad del puente `media` (`MediaAbiBridge`) en el proceso hijo aislado (`20`) frente al local (`15`), más cuota por sesión/global en `open_file`/`dirty_opens` y revocación automática del playback al revocar el `FileHandle` (`fs_close` / `Host::revoke_file`).
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/src/host/{mod,fs}.rs`, `crates/wasos-app/src/host/media/{mod,bridge,playback}.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0900..=0x0909` y codecs de `MediaError`.

### BR09

- **ID y objetivo observable** · `BR09` (prerrequisito: `BR08`). Exponer `KV01` (`StorageAbiBridge`: `get`, `set`, `delete`) en el proceso hijo aislado (`20`) con origen derivado exclusivamente por el padre.
- **Alcance y contrato** · `crates/wasos-worker/src/abi_ipc.rs`, `crates/wasos-worker/src/abi_child.rs`, `crates/wasos-app/src/wiring/abi.rs`, `crates/wasos-app/tests/abi_process.rs`. Opcodes `0x0A00..=0x0A02` y codecs de `StorageError`.

### REL02

- **Objetivo y dependencia** · Corregir la verificación de [REL01](evidence/M34.md) que reconfiguraba el host en la propia prueba. Comprobar el perfil Linux x86_64 desde el arranque real del escritorio. Mantener el laboratorio para demos controladas.
- **Alcance** · A/src/{main,lib,wiring/mod,desktop/mod}.rs, A/tests/{release,removal}.rs, scripts/build-workflow.sh, scripts/release-profile.json y documentación. Sin cambios de ABI.
- **Autoridad y presupuesto** · El operador elige `--desktop --third-party`. Solo proveedores enumerados, ABI 20 y composición CPU. Rechazar diagnóstico local y fixtures antes de abrir SDL o leer contenido. Conservar cuotas, permisos y almacenamiento opcional del host.
- **Cancelación y retirada** · Ante plataforma o conjunto de proveedores incompatible, fallar sin degradación. El diagnóstico termina antes de SDL y cierra el host. Reutilizar remove_abi, remove_gpu y remove_display.
- **Seguridad y evidencia** · `release_desktop_profile` compara los IDs efectivos del binario con el perfil. `release_desktop_override_rejected` exige rechazo del modo local y fixture. REL01 debe ejecutar un frame con el mismo constructor. Casos y gate en Debian, sin autorizar distribución ni certificar hardware.

### GP03A

- **Dependencia y objetivo** · [GP03](evidence/M33.md) verifica lectura fuera de pantalla. El escritorio de laboratorio acumula trabajo al presentar en ventana. Corregir antes de GP04.
- **Alcance** · wasos-gpu/src/{lib,bridge,present}.rs y wasos-app/tests/gpu_window.rs. Sin cambios del guest ni habilitar GPU en terceros.
- **Autoridad y límites** · El host presenta los comandos validados de la sesión. Recuperar capacidad solo por trabajo presentado y completado por la cola. Mantener cuotas contra ráfagas sin presentación y aislamiento entre sesiones.
- **Cancelación** · El cierre descarta el estado. Ninguna notificación tardía debe abonar una sesión nueva. Un error de presentación no acredita trabajo terminado.
- **Pruebas** · `gpu_window_continuous` supera 64 envíos con ventana SDL3/Vulkan real. `gpu_window_quota_guard` satura sin presentar y comprueba rechazos y cierre. Destino local por la ventana física. Conservar GP03 y ejecutar gate.

La verificación de continuidad en ventana incluye `gpu_window_desktop_apps` con dos juegos y entrada real de la API de la pestaña, y `gpu_window_video` con MP4 H.264 sin audio. El segundo caso reprodujo imagen congelada incluso con envíos válidos. En A/src/host/{abi,media/fixture}.rs usar el delta del host al presentar vídeo sin pista de audio, respetando pausa y cierre. Con audio se conserva el reloj PCM.

### PERF02

- **Objetivo y dependencia** · Tras GP03A, estabilizar la rotación y medir la cadencia de la demo egui. Mantener GP04 pendiente.
- **Alcance** · Solo la demo y su adaptador local en `examples/egui_demo` y su `www/egui_demo.wasm`.
- **Autoridad y coste** · El usuario pulsa FPS en el panel. Usar el reloj ya recibido por la instancia, acumuladores de tamaño fijo y los buffers de la demo. Sin permisos ni eventos nuevos.
- **Cancelación** · Desactivar borra la muestra. Cerrar la instancia descarta todo el estado.
- **Pruebas** · `demo_frame_meter` con intervalos conocidos y `demo_frame_meter_isolation` con reinicio y reloj irregular. Comprobar continuidad del giro, caso GPU y gate local.

### GP04

- **Objetivo y dependencia** · Tras [GP03A](evidence/GP03A.md), integrar la presentación en ventana del escritorio de laboratorio usando el proceso auxiliar GPU (`--gpu-child`, proveedor `22`) con composición de confianza en SDL3 (barra del host siempre encima) y sin inicializar Vulkan en el proceso host. Reservar el proveedor local `17` al diagnóstico explícito `WASOS_GPU_LOCAL=1`. Mantener GPU deshabilitada para terceros (`--third-party`).
- **Alcance** · `crates/wasos-gpu/src/{lib,process}.rs`, `crates/wasos-display/src/sdl.rs`, `crates/wasos-app/src/{host/gpu,wiring/gpu,wiring/mod,desktop/mod}.rs` y `crates/wasos-app/tests/gpu_window.rs`. Sin cambios en `wasos-protocol` ni en la ABI guest `wasos_v0`.
- **Autoridad y límites** · `wasos-display` valida dimensiones y recortes (`y >= chrome_h` y dentro de la ventana) antes de subir texturas o dibujar, y compone siempre la barra confiable en último lugar. `GpuService::render_session_offscreen` reutiliza los targets offscreen por tamaño y recupera `command_submissions` e `inflight_work` completados tanto en el proveedor `17` como en el auxiliar `22`, conservando los topes contra ráfagas sin presentar.
- **Cancelación y contención** · Si el auxiliar GPU falla o muere durante la presentación en ventana, el escritorio registra el aviso en la pestaña activa y degrada a la presentación CPU de SDL3 manteniendo viva la barra confiable y el resto de pestañas, sin inicializar Vulkan en el host.
- **Pruebas** · `gpu_window_process_compose` verifica 80+ frames continuos vía proveedor `22` + overlay 2D compuesto en ventana SDL3 real, `host_vulkan_initialized == false` y recuperación total de contadores al cerrar. `gpu_window_process_crash_attack` verifica rechazo de recortes que invaden la barra, muerte del auxiliar (`kill_gpu_child`), ausencia de Vulkan en el host y continuidad de una pestaña CPU + barra. Ejecutar también `gpu_window_`, `gpu_process_`, `gpu_budget_recovery`, `remove_gpu`, `remove_display`, `release_desktop_`, build local y `./dev --local gate`.

### DEP02

- **Objetivo y dependencia** · Tras `DEP01` y `GP04`, sincronizar avisos de seguridad Rust y nativos (`schema_version: 2`) y bloquear fuentes vacías, incompletas, malformadas o caducadas (`EMPTY_FEED`, `INCOMPLETE_FEEDS`, `STALE_DB`).
- **Alcance** · `scripts/sync-deps-advisories.py`, `scripts/audit-deps.py`, `scripts/deps-advisories.json`, `scripts/test-deps-audit.py` y `.github/workflows/deps-audit.yml`.
- **Pruebas** · `test_sync_rust_and_native_feeds`, `test_empty_incomplete_or_stale_feed_blocked`, `test_remove_audit_control_preserves_cargo` y `./dev --remote gate`.

### SDK02

- **Objetivo y dependencia** · Verificar en tiempo de compilación y ejecución el contrato monohilo y la ausencia de reentrada de `wasos-sdk`, e incluir el workspace `sdk/` en las pruebas remotas y CI.
- **Alcance** · `sdk/wasos-sdk/src/lib.rs`, `scripts/remote-build.sh`, `scripts/build-workflow.sh` y `.github/workflows/sdk.yml`.
- **Pruebas** · `sdk_single_thread_and_sequential_calls`, `sdk_reentrancy_and_concurrent_attack`, compilación `wasm32-unknown-unknown` de `--workspace` y `./dev --remote gate`.

### PERF03

- Objetivo observable. Tras un dibujo de 17 ms a 60 Hz, omitir los 4 ms de pausa. Mantener reposo y sondeo multimedia sin dibujo.
- Contrato. D/src/sdl.rs consulta el modo actual de la ventana SDL3. A/src/desktop/mod.rs decide la espera. Sin ABI nueva ni cambio al arrancar sin display.
- Autoridad y presupuesto. Solo reloj y frecuencia del host. Entre 0 y 4 ms por dibujo, sin colas, hilos ni estado persistente.
- Cancelación. Cálculo por vuelta sin retener punteros ni trabajo tras navegación o cierre. Frecuencia desconocida conserva la pausa previa.
- Riesgo. Frecuencia inválida o vuelta lenta. Probar extremos y conservar reposo. No habilitar dispositivos a invitados.
- Debian remoto, wasos-app --lib --all-features. desktop_refresh_budget y desktop_refresh_invalid_attack, remove_display y gate. Evidencia en evidence/PERF03.md.

### PERF04

- Objetivo. Con PERF03, sacar la espera de los fotogramas del escritorio, alimentar el mezclador sin depender del refresco y limitar trabajo de pestañas fijadas. Elegir adaptador al inicializar, sin perder la guarda DRM.
- Contrato. A/src/{host,desktop,wiring}, A/tests/player.rs y wasos-{media,audio,gpu}/src. Solo el host activa el modo de escritorio, sin imports ni permisos nuevos.
- Límites. Un trabajo en curso por auxiliar contabilizado, dentro de las cuotas actuales. Solo lecturas de la fuente fijada y resultados con propietario válido. Mantener seccomp y la ruta sin acelerador.
- Cancelación. Desechar resultados al buscar, cerrar o revocar, recoger hilos y auxiliares, no reservar colas de reproducción en reposo. Retirada sin display, audio, media o GPU.
- Pruebas. Debian/Xeon remoto, wasos-app --all-features, concurrent_playback_progress, concurrent_playback_revocation_attack y concurrent_egui_two_movies_and_music, casos unitarios por componente y gate. Registrar límites físicos en evidence/PERF04.md.

### PERF05

- Con PERF04, aislar el salto a medio refresco en SDL3 físico. A/src/desktop/{mod,tests}.rs y D/src/sdl.rs.
- Solo el host elige el reloj y el diagnóstico. Medidas locales acotadas sin entradas ni rutas. Sin cambios de ABI, permisos, colas ni hilos. Reiniciar plazos tras inactividad y descartar al cerrar.
- Equipo local, casos desktop_pacing_deadlines y desktop_pacing_stall_attack en wasos-app con todas las features, clipboard_update_coalesces_attack en wasos-display y gate. Matriz de carga y límites en la fila y en docs/evidence/PERF05.md.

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
