# Funciones del SDK de WasOS 0.2.7-beta

[Primer programa y ejemplos](GUIA.md) · [Especificación de la ABI `wasos_v1`](../docs/ABI_V1.md)

Busca por nombre de Rust o del host. El SDK traduce las operaciones a 20 imports estándar de `wasos_v1` y dos [imports opcionales de hilos](#hilos).

[Canvas](#canvas) · [Entrada](#entrada) · [GPU](#gpu) · [Archivos](#archivos) · [Portapapeles](#portapapeles) · [Almacenamiento](#almacenamiento) · [Red](#red) · [Recursos](#recursos) · [Audio](#audio) · [Medios](#medios) · [TCP local](#tcp-local)

Un identificador pertenece a la sesión que lo obtuvo. Guárdalo mientras esté vigente y ciérralo al terminar. En las llamadas numéricas comprueba los negativos antes de convertir a un tipo sin signo. **El significado de cero depende de la función.** Los formatos binarios siguientes usan little-endian. Valida longitudes antes de leer y procesa solo los bytes devueltos.

## Canvas

Implementa `App::init` y `App::frame`. `export_app!` expone las entradas al host. Para memoria dinámica opcional usa `use_default_allocator!` como en [template-alloc](template-alloc/src/lib.rs).

Crea `Canvas::new(&mut pixeles, ancho, alto)` con espacio para ancho × alto valores `u32`. Si devuelve `None`, comprueba el tamaño. Forma colores con `rgba(r, g, b, a)`. El píxel (x, y) ocupa el índice `y * ancho + x`.

| Método | Uso |
| --- | --- |
| `width()`, `height()`, `pixels()`, `pixels_mut()` | Dimensiones y acceso al almacenamiento. |
| `clear(color)`, `fill_rect(x, y, w, h, color)` | Fondo y rectángulos. |
| `set_pixel(x, y, color)`, `get_pixel(x, y)`, `blit_row(x, y, fila)` | Escribir un punto, consultar un color opcional o copiar una fila. |
| `copy_within(x, y, w, h, destino_x, destino_y)`, `scroll_y(dy, color)` | Mover una región o desplazar verticalmente y rellenar. |
| `present()` | Llama a `surface_present` con los píxeles actuales. |

## Núcleo

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `surface_present(pixels: &[u32], width: u32, height: u32) -> i32` | `surface_present` | Número de frame positivo al aceptar la imagen RGBA. Tamaño inválido −1, memoria inválida −2. |
| `time_now_ms() -> i64` | `time_now_ms` | Tiempo monotónico en milisegundos del turno. Para animación usa también el delta de frame. |
| `random_get(dst: &mut [u8]) -> i32` | `random_get` | Rellena `dst` con bytes aleatorios criptográficos del host (máx. 64 KiB). Devuelve bytes escritos o negativo si es inválida. |
| `log(msg: &str) -> i32` | `log` | Bytes UTF-8 registrados. Evita caracteres de control y datos privados. |
| `nav_request(url: &str, mode: i32) -> i32` | `nav_request` | 0 añade al historial, 1 reemplaza. Devuelve 1 al registrar, −4 sin activación, −5 si ya hay una pendiente. |

## Entrada

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `input::poll() -> Option<Event>` | `input_poll` | Siguiente evento o None. También disponible como `input::poll_raw() -> Option<[u32; 4]>`. |
| `input::capture(enable: bool) -> bool` | `input_capture` | true si se registró la solicitud de activar o soltar el modo relativo. |
| `input::gamepad_state(pad: u8) -> Option<GamepadState>` | `gamepad_state` | Mando de 0 a 3. Consulta `is_pressed(button)` y `axis(axis)` si está conectado. |

[Los 13 eventos, ejemplos y permisos](GUIA.md#eventos). Para los datos crudos usa `input::mouse_button` y `input::key_mod` o la [tabla de códigos](../docs/GUIA_APPS.md#eventos-de-input_poll-kind-a-b-c).

## GPU

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `gpu::create_buffer(usage: BufferUsage, size: i32) -> i32` | `gpu_create_buffer` | Identificador positivo. Elige Vertex, Uniform, Index o Storage. Tamaño en bytes. |
| `gpu::write_buffer(handle: i32, offset: i32, data: &[u8]) -> i32` | `gpu_write_buffer` | Copia bytes al desplazamiento indicado. 0 al completar. Para flotantes usa `gpu::write_f32(handle, offset_bytes, values)`. |
| `gpu::read_buffer(handle: u32, offset: u32, dst: &mut [u8]) -> i32` | `gpu_read_buffer` | 0 tras copiar de Storage propio al destino. Máximo 4 MiB por llamada. |
| `gpu::upload_from_file(file_handle: i64, file_offset: u64, gpu_buf: u32, gpu_offset: u32, len: u32) -> i32` | `gpu_upload_from_file` | 0 tras cargar desde un archivo con lectura concedida. Pasa `archivo.0`. Máximo 16 MiB por bloque. |
| `gpu::create_texture(width: i32, height: i32, format: i32) -> i32` | `gpu_create_texture` | Identificador de textura. Formato 1 RGBA8 o 2 R8. |
| `gpu::write_texture(handle: i32, bytes_per_row: i32, data: &[u8]) -> i32` | `gpu_write_texture` | Sube filas con el paso indicado en bytes. 0 al completar. |
| `gpu::write_texture_region(handle, x, y, width, height, bytes_per_row, data) -> i32` | `gpu_write_texture_region` | Actualiza un rectángulo de textura de color propia. 0 al completar. |
| `gpu::copy_buffer(src, src_offset, dst, dst_offset, len) -> i32` | `gpu_copy_buffer` | Copia rangos alineados a 4 B desde `Storage` propio hacia otro búfer propio (`src != dst`). |
| `gpu::copy_texture(src, src_x, src_y, dst, dst_x, dst_y, width, height) -> i32` | `gpu_copy_texture` | Copia una región entre texturas de color propias del mismo formato (`src != dst`). |
| `gpu::create_render_target(width: i32, height: i32, format: TextureFormat) -> i32` | `gpu_create_render_target` | Destino intermedio de color o profundidad. Admite también Depth32Float. |
| `gpu::create_shader(wgsl: &str) -> i32` | `gpu_create_shader` | Compila WGSL. Conserva el identificador positivo o revisa el shader. |
| `gpu::create_pipeline(shader: i32, layout: i32, flags: i32) -> i32` | `gpu_create_pipeline` | Pipeline gráfico. Elige VertexLayout y combina flags con OR. |
| `gpu::create_texture_pipeline(shader: i32, layout: i32, flags: i32, planes: &[i32]) -> i32` | `gpu_create_texture_pipeline` | Pipeline gráfico con identificadores de planos de textura. |
| `gpu::create_bind_group(entries: &[BindGroupEntry]) -> i32` | `gpu_create_bind_group` | Hasta 8 entradas `BindGroupEntry::new(binding, kind, handle)` compatibles con WGSL. |
| `gpu::create_bind_group_pipeline(shader: i32, layout: i32, flags: i32, bind_groups: &[i32]) -> i32` | `gpu_create_bind_group_pipeline` | Pipeline gráfico con hasta 2 grupos de recursos. |
| `gpu::create_compute_pipeline(shader: i32, entry: &str, bind_groups: &[i32]) -> i32` | `gpu_create_compute_pipeline` | Pipeline de cálculo con nombre de entrada WGSL y grupos de recursos. |
| `gpu::submit(commands: &[u8]) -> i32` | `gpu_submit` | Envía `comandos.as_bytes()`. 0 si se acepta el lote. |
| `gpu::caps(out: &mut [u8]) -> i32` | `gpu_caps` | Escribe `136` bytes LE con las capacidades efectivas de la sesión (sin IDs físicos). |
| `gpu::submit_tracked(commands: &[u8]) -> i64` | `gpu_submit_tracked` | Envía un lote y devuelve un ticket monotónico positivo para consultar con `poll_ticket`. |
| `gpu::poll_ticket(ticket: i64) -> i32` | `gpu_poll_ticket` | Consulta no bloqueante: 0 pendiente, 1 completado, 2 fallido, 3 cancelado. |
| `gpu::read_start(handle: i32, offset: i32, len: i32) -> i64` | `gpu_read_start` | Inicia lectura asíncrona de `Storage` alineada a 4 B. Devuelve `read_id > 0`. |
| `gpu::read_texture_start(handle, x, y, width, height) -> i64` | `gpu_read_texture_start` | Inicia exportación asíncrona de región de color propia (filas compactas sin relleno, de arriba abajo). |
| `gpu::read_poll(read_id: i64) -> i32` | `gpu_read_poll` | Consulta no bloqueante de lectura/exportación: 0 pendiente, 1 lista, 2 fallida. |
| `gpu::read_take(read_id: i64, dst: &mut [u8]) -> i32` | `gpu_read_take` | Recoge bytes exactos (sin relleno en texturas). Devuelve −3 si `dst` es corto sin perder la reserva. |
| `gpu::read_cancel(read_id: i64) -> i32` | `gpu_read_cancel` | Cancela lectura/exportación pendiente y libera cupo y staging inmediatamente. |
| `gpu::destroy(handle: i32) -> i32` | `gpu_destroy` | Libera un recurso propio. 0 al completar. No destruyas los planos de vídeo prestados. |

Especificación portable verificable (`wasos_v1`): [`docs/abi/wasos_v1_gpu.json`](../docs/abi/wasos_v1_gpu.json). En `wasos_v1` las operaciones GPU se consolidan en `gpu_caps`, `gpu_create`, `gpu_write`, `gpu_copy`, `gpu_submit` y las colas asíncronas `io_submit` / `io_poll` / `io_cancel` (con cierre uniforme vía `handle_close`). Usa `gpu::VertexLayout` según los atributos del vértice, con valores `Pos3Color3`, `Pos3Normal3Color3`, `Pos3Uv2` o `Pos3Normal3Uv2`. Los flags son `PIPELINE_DEPTH_TEST`, `PIPELINE_CULL_BACK`, `PIPELINE_ALPHA_BLEND` y `PIPELINE_LINE_LIST`. Para lectura y carga desde archivo, longitud positiva y tanto longitud como desplazamiento GPU múltiplos de cuatro.

### Grabar comandos

Crea `gpu::CommandBuffer::new(&mut bytes)`. Consulta `len()`, `is_empty()` y `as_bytes()`. Si un método de grabación devuelve false, descarta el lote o vuelve a grabarlo con espacio suficiente. Máximo 65 536 bytes con cabecera incluida.

| Operación | Métodos en orden de uso |
| --- | --- |
| Pantalla o destino intermedio | `clear(r,g,b,a)` o `begin_render_pass_offscreen(color,depth,r,g,b,a)` y, al acabar esa pasada, `end_render_pass()` |
| Región | `set_viewport(x,y,w,h,min_depth,max_depth)`, `set_scissor_rect(x,y,w,h)` |
| Recursos | `set_pipeline(id)`, `set_bind_group(grupo,id)`, `set_vertex_buffer(slot,id)`, `set_uniform_buffer(binding,id)`, `set_index_buffer(id)` |
| Geometría | `draw(cantidad,inicio,0..1)` o `draw_indexed(cantidad,inicio,0..1)` para una instancia |
| Cómputo | `begin_compute_pass()`, `set_compute_pipeline(id)`, `set_bind_group(grupo,id)`, `dispatch_workgroups(x,y,z)`, `end_compute_pass()` |

Los errores GPU incluyen −3 por shader o lote inválido, −4 por cuota, −5 por permiso y −12 por dispositivo no disponible o tiempo agotado. [Ejemplos y diferencias con wgpu](GUIA.md#gpu).

## Archivos

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `fs::pick_open(rights: FileRights) -> PickStatus` | `fs_pick_open` | Pide Read, Write o Export al procesar un gesto. |
| `fs::pick_poll() -> PickStatus` | `fs_pick_poll` | Consulta el selector pendiente en el siguiente frame. |
| `fs::pick_cancel() -> i32` | `fs_pick_cancel` | 1 si se canceló, 0 si no había solicitud que cancelar. |
| `fs::read(handle: FileHandle, offset: u64, out: &mut [u8]) -> i32` | `fs_read` | Bytes leídos desde offset. 0 al final. |
| `fs::write(handle: FileHandle, data: &[u8]) -> i32` | `fs_write` | Bytes escritos con permiso Write o Export. |
| `fs::close(handle: FileHandle) -> i32` | `fs_close` | 0 al cerrar el archivo. |
| `fs::dir_pick_open(rights: FileRights) -> DirPickStatus` | `fs_dir_pick_open` | Solicita una carpeta con un gesto. |
| `fs::dir_pick_poll() -> DirPickStatus` | `fs_dir_pick_poll` | Consulta la selección de carpeta. |
| `fs::dir_pick_cancel() -> i32` | `fs_dir_pick_cancel` | Cancela una selección de carpeta pendiente. |
| `fs::dir_list(dir: DirHandle, subpath: &str, out: &mut [u8]) -> i32` | `fs_dir_list` | Bytes de listado. Usa una ruta relativa o cadena vacía para la raíz concedida. |
| `fs::dir_open_file(dir: DirHandle, rel_path: &str, rights: FileRights) -> Result<FileHandle, i64>` | `fs_dir_open_file` | Abre una ruta relativa con permisos compatibles. Cierra el archivo por separado. |
| `fs::dir_close(dir: DirHandle) -> i32` | `fs_dir_close` | 0 al cerrar la carpeta. |

Los selectores devuelven Pending, Ready(handle), Cancelled o Error(código). Sin gesto devuelven Error(−9). [Ejemplo completo de gestión de estados](GUIA.md#archivos).

El listado empieza con el número de entradas `u32`. Cada una incluye tipo `u8` (1 archivo, 2 carpeta), un byte reservado, longitud del nombre `u16`, tamaño `u64` y nombre UTF-8 de esa longitud.

## Portapapeles

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `clipboard::read(out: &mut [u8]) -> i32` | `clipboard_read` | Bytes UTF-8 copiados. Requiere gesto, máximo 64 KiB. |
| `clipboard::write(text: &str) -> i32` | `clipboard_write` | Bytes UTF-8 escritos. Requiere otro gesto, máximo 64 KiB. |

## Almacenamiento

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `storage::get(key: &str, out: &mut [u8]) -> i32` | `storage_get` | Longitud en bytes. Con `&mut []` consulta tamaño. −1 si falta la clave, −7 si falta espacio. |
| `storage::set(key: &str, value: &[u8]) -> i32` | `storage_set` | Guarda bytes por origen. 0 al completar, −4 por cuota. |
| `storage::delete(key: &str) -> i32` | `storage_delete` | 1 si eliminó la clave, 0 si no existía. |

## Red

En el laboratorio RED01 el host puede habilitar HTTPS y WSS multiorigen para la navegación actual. La aplicación conserva su identidad y usa las mismas llamadas del SDK. La autorización se pierde al navegar o cambiar el modo de salida. En este perfil, Fetch y WSS resuelven nombres en segundo plano. Consultar también el resultado de la operación para detectar errores DNS o destinos bloqueados. El escritorio aún conserva su política de distribución.

En RED02 el host puede bloquear temporalmente un destino por esquema, nombre y puerto. La aplicación debe gestionar el rechazo o la cancelación sin reintentar en bucle. Las estadísticas y controles pertenecen al host y no requieren cambios en el SDK.

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `net::fetch_start(method: i32, url: &str, body: &[u8]) -> i64` | `fetch_start` | ID positivo. Métodos 1 GET, 2 HEAD, 3 POST, 4 PUT, 5 DELETE. |
| `net::fetch_poll(req_id: i64, out: &mut [u8]) -> i32` | `fetch_poll` | 0 pendiente, positivo indica bytes totales incluida la cabecera. −3 si la respuesta no cabe. |
| `net::fetch_cancel(req_id: i64) -> i32` | `fetch_cancel` | Cancela la petición identificada. |
| `net::ws_open(url: &str) -> i64` | `ws_open` | ID del canal solicitado. |
| `net::ws_send(id: i64, kind: i32, payload: &[u8]) -> i32` | `ws_send` | Tipo 1 texto UTF-8, 2 binario. 0 al aceptar. −11 si la cola está llena. |
| `net::ws_recv(id: i64, out: &mut [u8]) -> i32` | `ws_recv` | 0 pendiente, positivo indica bytes incluido el primer byte de tipo. −12 cerrado. |
| `net::ws_close(id: i64) -> i32` | `ws_close` | Cierra el canal. |

**HTTP**. Comprueba que hay al menos 16 bytes. Los bytes 0–3 son `WFN1`, 4–5 estado HTTP `u16`, 6–7 longitud N del tipo de contenido `u16`, 8–15 longitud M del cuerpo `u64`. Siguen N bytes de tipo y M de cuerpo. Comprueba que 16 + N + M coincide con el retorno sin desbordamientos. Un 404 puede llegar como respuesta válida. El cuerpo admite **256 KiB** por defecto.

**WebSocket**. En una lectura positiva `datos[0]` es el tipo y `&datos[1..n]` es el mensaje. El host puede rechazar el destino (−5) o carecer del servicio (−6).

## Recursos

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `resources::info(index: i32, out: &mut [u8]) -> i32` | `resource_info` | Proporciona siempre al menos 16 bytes. 1 disponible, 0 sin entrada. ID y tamaño como dos u64. |
| `resources::read_start(res_id: i64, offset: i64, len: i32) -> i64` | `resource_read_start` | ID de solicitud de un rango del recurso verificado. |
| `resources::read_poll(req_id: i64, out: &mut [u8]) -> i32` | `resource_read_poll` | 0 pendiente, positivo indica bytes leídos. Reserva espacio para el rango completo. |
| `resources::read_cancel(req_id: i64) -> i32` | `resource_read_cancel` | Cancela una lectura obsoleta. |

**Importante**. La ABI de `resource_info` recibe un puntero sin longitud. El SDK devuelve `-2` si el destino tiene menos de 16 bytes. Usa `[0u8; 16]` aunque solo consultes el identificador.

## Audio

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `audio::open(sample_rate: i32, channels: i32, format: i32, ring_bytes: i32) -> i32` | `audio_open` | ID positivo. Ejemplo PCM i16 estéreo a 48 kHz con formato 1 y anillo de 19 200 bytes. |
| `audio::write_pcm(id: i32, data: &[u8]) -> i32` | `audio_write_pcm` | Devuelve frames de audio aceptados. −7 si se llenó el anillo. Reintenta más tarde. |
| `audio::clock_ms(id: i32) -> i64` | `audio_clock_ms` | Reloj del flujo en milisegundos. |
| `audio::close(id: i32) -> i32` | `audio_close` | 0 al cerrar el flujo. |

## Medios

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `media::open(source_handle: i64) -> i64` | `media_open` | ID positivo para una fuente autorizada por el host. |
| `media::open_url(url: &str) -> i64` | `media_open_url` | Apertura asíncrona por rangos del mismo origen verificado. Solo HTTPS o HTTP en loopback. ESTANCO deniega ambos. Consulta el estado con `info`. Caché de hasta 8 MiB. HLS desactivado en distribución. |
| `media::decode_image(encoded: &[u8], max_width: u32, max_height: u32, dst_rgba: &mut [u8]) -> Result<(u32, u32, usize), i32>` | `media_decode_image` | JPEG/WebP a RGBA8. Entrada ≤ 2 MiB, cada lado ≤ 4096 y salida ≤ 4 MiB menos 12 bytes. Si devuelve `Ok((0,0,0))`, repetir con los mismos datos en el siguiente frame. Una imagen pendiente por sesión. |
| `media::info(handle: i64, out: &mut [u8]) -> i32` | `media_info` | 0 y 48 bytes de información. |
| `media::set_paused(handle: i64, paused: bool) -> i32` | `media_set_paused` | true pausa, false reanuda. 0 al completar. |
| `media::set_volume(handle: i64, vol_permille: i32) -> i32` | `media_set_volume` | El host espera **porcentaje 0–100**, aunque el parámetro del SDK se llama vol_permille. 0 al completar. |
| `media::video_planes(handle: i64, out: &mut [u8]) -> i32` | `media_video_planes` | 0 y 20 bytes con planos de solo lectura, 1 pendiente. |
| `media::seek(handle: i64, position_ms: i64) -> i32` | `media_seek` | Posición en milisegundos. 0 al aceptar. |
| `media::poll_frame(handle: i64, out: &mut [u8]) -> i32` | `media_poll_frame` | Reserva 32 bytes. 0 listo, 1 pendiente, 2 fin. |
| `media::release_frame(handle: i64, generation: i64, frame_id: i64) -> i32` | `media_release_frame` | Devuelve una vez el frame listo con su generación e ID de préstamo. 0 al completar. |
| `media::close(handle: i64) -> i32` | `media_close` | 0 al cerrar el medio. |

En el laboratorio público RED03, `media::open_url` admite también listas HTTPS `.m3u8` de hasta 32 KiB con un máximo de 32 entradas por ventana. Selecciona la primera variante y reproduce segmentos MP4 autónomos o fragmentos `.m4s` con `EXT-X-MAP` fijo (inicialización MP4 de hasta 32 KiB). Cada segmento admite hasta 256 KiB. Cada segmento reinicia el reloj y cambia la generación. Liberar el frame antes de pedir el siguiente. No hay salto en listas, cifrado ni MPEG-TS. Si el directo deja de avanzar durante tres renovaciones, la reproducción falla.

| Salida | Campos en orden |
| --- | --- |
| info | Seis `u32` para estado, flags (1 vídeo, 2 audio, 4 fin), ancho, alto, Hz y canales. Tres `u64` para posición en ms, duración en ms (`u64::MAX` desconocida) y generación. |
| poll_frame | Tres `u64` para préstamo, tiempo de presentación en ms y generación. Dos `u32` para tipo y estado. Pasa generación antes del préstamo a `release_frame`. |
| video_planes | Cinco `u32` para identificadores Y, U, V, ancho y alto. |

## TCP local

| Rust | Import del host | Resultado y uso |
| --- | --- | --- |
| `local::listen(host: &str, port: u16) -> i64` | `local_listen` | ID de escucha en 127.0.0.1. −13 si falta consentimiento. |
| `local::accept(listener: i64) -> i64` | `local_accept` | 0 sin clientes nuevos o ID positivo de conexión. |
| `local::recv(conn: i64, out: &mut [u8]) -> i32` | `local_recv` | 0 sin datos, positivo indica bytes recibidos, −12 cerrado. |
| `local::send(conn: i64, data: &[u8]) -> i32` | `local_send` | Bytes enviados. Conserva el resto si el envío fue parcial. |
| `local::close_conn(conn: i64) -> i32` | `local_close_conn` | Cierra la conexión del cliente. |
| `local::close_listener(listener: i64) -> i32` | `local_close_listener` | Deja de aceptar conexiones. |

## Hilos

El SDK estándar es monohilo. Con la feature `threads`, [threads::parallel](template-threads/README.md) ejecuta una función `fn(u32) -> u32` en un auxiliar mientras el hilo principal ejecuta un cierre local. El host autoriza hasta cuatro auxiliares en el perfil pesado. Esta API solo usa uno a la vez.

| Import de wasos_v1 | Uso |
| --- | --- |
| `thread_spawn(arg: i32) -> i32` | Lanza la entrada con el argumento. ID positivo, −1 no disponible, −2 sin plaza. |
| `thread_join(handle: i32) -> i32` | Espera dentro del plazo del frame. 0 completado, −1 desconocido o deshabilitado, −2 interrupción o fallo, −3 bloqueado. |

Mantén entrada, GPU y demás servicios en el hilo principal. Los hilos de trabajo tienen memoria compartida, reloj y operaciones de hilos. [Contrato y pruebas](../docs/evidence/THR01.md).
