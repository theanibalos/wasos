# Fichas para ejecutar las cuatro prioridades

El [checklist](../ROADMAP_CHECKLIST.md) es la única fuente de orden, alcance y estado. Leer solo la sección del ID activo después de AGENTS.md. Cada ficha complementa su fila. Los nombres de pruebas de las filas abiertas son objetivos por implementar. No contar un demo, una prueba de consola o un doble como evidencia de una integración física.

[Vídeo y música](#m27) · [Aplicaciones locales](#m28) · [Juegos](#m29) · [Publicación](#m30) · [Verificación y relevo](#verificacion)

Para Helium (Antigravity) o Luna (OpenAI), empezar en la raíz con esta instrucción reproducible en una sesión nueva.

> Lee AGENTS.md y los documentos que indica. Toma únicamente el primer ID habilitado, lee su ficha aquí y comprueba sus dependencias. Ejecuta las pruebas indicadas y registra la evidencia. Si no puedes verificar algún requisito, deja la fila abierta e indica qué falta. Termina con el relevo.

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

**Primera prueba MP4 dentro de WasOS.** El operador pasa la muestra original al arrancar junto al player local mediante una opción de laboratorio documentada en este ID. El host abre solo ese archivo en lectura para esa instancia y entrega una referencia que caduca al cerrar. Si no se solicita la opción, preservar el flujo de AV03. Construir con `./dev wasm` y `./dev build`. Ejecutar directamente `./target/wasos-desktop --desktop www/player.wasm` con la nueva opción. `./dev run` levanta Nginx y no sirve para demostrar independencia del servidor.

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

**Relevo** · Escribir en `docs/evidence/ID.md` el fallo inicial, archivos, entorno, comandos, resultados por nombre, qué se observó en la ventana si procede, contadores tras cerrar, limitación y siguiente ID. Enlazar la evidencia en la fila y actualizar [SECURITY.md](../SECURITY.md#registro-por-componente). Ante la discrepancia local de filtros seccomp, consultar [la revisión](REVISION_M25_M26.md). No reducir aserciones, omitir pruebas ni cambiar de máquina. Si falla la puerta, el ID queda abierto.

M31–M34 son fases posteriores. Antes de activarlas, concretar solo la siguiente ficha con la plantilla del checklist y los resultados de uso obtenidos hasta entonces.
