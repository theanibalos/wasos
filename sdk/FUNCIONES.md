# Funciones del SDK de WasOS (ABI v1)

[Primer programa y ejemplos](GUIA.md) · [Especificación de la ABI `wasos_v1`](../docs/ABI_V1.md)

Busca por nombre de Rust o por el mecanismo de la ABI v1. El nombre de un helper no implica un import individual. El SDK traduce las operaciones a 20 imports estándar de `wasos_v1` y dos [imports opcionales de hilos](#hilos).

[Canvas](#canvas) · [Entrada](#entrada) · [GPU](#gpu) · [Archivos](#archivos) · [Portapapeles](#portapapeles) · [Almacenamiento](#almacenamiento) · [Red](#red) · [Recursos](#recursos) · [Audio](#audio) · [Medios](#medios) · [TCP local](#tcp-local)

Un identificador pertenece a la sesión que lo obtuvo. Guárdalo mientras esté vigente y ciérralo al terminar. En las llamadas numéricas comprueba los negativos antes de convertir a un tipo sin signo. **El significado de cero depende de la función.** Los formatos binarios siguientes usan little-endian. Valida longitudes antes de leer y procesa solo los bytes devueltos.

## Contrato `wasos_v1` del SDK

El SDK correlaciona resultados de la CQ por `req_id` mediante un demultiplexor acotado (`MAX_IO_IN_FLIGHT = 64`) en `wasos_sdk::io::poll_for`, evitando que un wrapper consuma completaciones de otra operación pendiente:

- `net::fetch_start(method, url, body, out)` registra el buffer de salida `out` y el cuerpo opcional (empaquetado en `SqEntry::arg1`); `net::fetch_poll(req_id)` devuelve `Result<Option<FetchResponse>, i32>` con `{ http_status, len }`.
- `resources::read_start(res_id, offset, out)` registra `out` en la SQ y `resources::read_poll(req_id)` devuelve `Result<Option<usize>, i32>` correlacionado por `req_id`.
- `gpu::read_start(handle, offset, dst)` y `gpu::read_texture_start(handle, x, y, width, height, dst)` registran `dst` en la SQ; `gpu::read_poll(read_id)` devuelve `0` (pendiente), bytes escritos (`> 0`) o error negativo. No existe `gpu::read_take`.
- `media::info` devuelve `48` (bytes escritos), `media::video_planes` devuelve `1` con planos o `0` si no están disponibles, y `media::poll_frame` devuelve `1` listo, `0` pendiente o `2` fin.

Para la ABI cruda (por ejemplo C o Zig), consulta [ABI_V1.md](../docs/ABI_V1.md) y el [validador](../crates/wasos-worker/src/abi/v1/mod.rs).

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

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `surface_present(pixels: &[u32], width: u32, height: u32) -> i32` | `surface_present` | Número de frame positivo al aceptar la imagen RGBA. Tamaño inválido −1, memoria inválida −10. |
| `time_now_ms() -> i64` | `time_now_ms` | Tiempo monotónico en milisegundos del turno. Para animación usa también el delta de frame. |
| `random_get(dst: &mut [u8]) -> i32` | `random_get` | Rellena `dst` con bytes aleatorios criptográficos del host (máx. 64 KiB). Devuelve bytes escritos o negativo si es inválida. |
| `log(msg: &str) -> i32` | `log` | 0 al aceptar el registro; negativo en error. Evita caracteres de control y datos privados. |
| `nav_request(url: &str, mode: i32) -> i32` | `nav_request` | 0 añade al historial, 1 reemplaza. Devuelve 0 al registrar, −2 sin activación. |

## Entrada

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `input::poll() -> Option<Event>` | `input_poll` | Siguiente evento o None. También disponible como `input::poll_raw() -> Option<[u32; 4]>`. |
| `input::capture(enable: bool) -> bool` | `input_capture` | true si se registró la solicitud de activar o soltar el modo relativo. |
| `input::gamepad_state(pad: u8) -> Option<GamepadState>` | `gamepad_state` | Mando de 0 a 3. Consulta `is_pressed(button)` y `axis(axis)` si está conectado. |

[Los 13 eventos, ejemplos y permisos](GUIA.md#eventos). Para los datos crudos usa `input::mouse_button` y `input::key_mod` o la [tabla de códigos](../docs/GUIA_APPS.md#eventos-de-input_poll-kind-a-b-c).

## GPU

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `gpu::create_buffer(usage: BufferUsage, size: i32) -> i32` | `gpu_create` | Identificador positivo. Elige Vertex, Uniform, Index o Storage. Tamaño en bytes. |
| `gpu::write_buffer(handle: i32, offset: i32, data: &[u8]) -> i32` | `gpu_write` | Copia bytes al desplazamiento indicado. 0 al completar. Para flotantes usa `gpu::write_f32(handle, offset_bytes, values)`. |
| `gpu::read_buffer(handle: u32, offset: u32, dst: &mut [u8]) -> i32` | `io_submit / GpuReadBuffer` | Solicita readback en Storage propio; máximo 4 MiB. |
| `gpu::upload_from_file(file_handle: i64, file_offset: u64, gpu_buf: u32, gpu_offset: u32, len: u32) -> i32` | `io_submit / GpuUploadFromFile` | Solicita carga desde archivo con lectura concedida. Pasa `archivo.0`. Máximo 16 MiB por bloque. |
| `gpu::create_texture(width: i32, height: i32, format: i32) -> i32` | `gpu_create` | Identificador de textura. Formato 1 RGBA8 o 2 R8. |
| `gpu::write_texture(handle: i32, bytes_per_row: i32, data: &[u8]) -> i32` | `gpu_write` | Sube filas con el paso indicado en bytes. 0 al completar. |
| `gpu::write_texture_region(handle, x, y, width, height, bytes_per_row, data) -> i32` | `gpu_write` | Actualiza un rectángulo de textura de color propia. 0 al completar. |
| `gpu::copy_buffer(src, src_offset, dst, dst_offset, len) -> i32` | `gpu_copy` | Copia rangos alineados a 4 B desde `Storage` propio hacia otro búfer propio (`src != dst`). |
| `gpu::copy_texture(src, src_x, src_y, dst, dst_x, dst_y, width, height) -> i32` | `gpu_copy` | Copia una región entre texturas de color propias del mismo formato (`src != dst`). |
| `gpu::create_render_target(width: i32, height: i32, format: TextureFormat) -> i32` | `gpu_create` | Destino intermedio de color o profundidad. Admite también Depth32Float. |
| `gpu::create_shader(wgsl: &str) -> i32` | `gpu_create` | Compila WGSL. Conserva el identificador positivo o revisa el shader. |
| `gpu::create_pipeline(shader: i32, layout: i32, flags: i32) -> i32` | `gpu_create` | Pipeline gráfico. Elige VertexLayout y combina flags con OR. |
| `gpu::create_texture_pipeline(shader: i32, layout: i32, flags: i32, planes: &[i32]) -> i32` | `gpu_create` | Pipeline gráfico con identificadores de planos de textura. |
| `gpu::create_bind_group(entries: &[BindGroupEntry]) -> i32` | `gpu_create` | Hasta 8 entradas `BindGroupEntry::new(binding, kind, handle)` compatibles con WGSL. |
| `gpu::create_bind_group_pipeline(shader: i32, layout: i32, flags: i32, bind_groups: &[i32]) -> i32` | `gpu_create` | Pipeline gráfico con hasta 2 grupos de recursos. |
| `gpu::create_compute_pipeline(shader: i32, entry: &str, bind_groups: &[i32]) -> i32` | `gpu_create` | Pipeline de cálculo con nombre de entrada WGSL y grupos de recursos. |
| `gpu::submit(commands: &[u8]) -> i32` | `gpu_submit` | Envía `comandos.as_bytes()`. 0 si se acepta el lote. |
| `gpu::caps(out: &mut [u8]) -> i32` | `gpu_caps` | Escribe `136` bytes LE con las capacidades efectivas de la sesión (sin IDs físicos). |
| `gpu::submit_tracked(commands: &[u8]) -> i64` | `gpu_submit` | Envía un lote y devuelve un ticket monotónico positivo para consultar con `poll_ticket`. |
| `gpu::poll_ticket(ticket: i64) -> i32` | `io_submit / GpuWaitTicket` | Consulta no bloqueante: 0 pendiente, 1 completado, negativo en error. |
| `gpu::read_start(handle: i32, offset: i32, dst: &mut [u8]) -> i64` | `io_submit / GpuReadBuffer` | Inicia lectura asíncrona de `Storage` alineada a 4 B hacia `dst`. Devuelve `read_id > 0`. |
| `gpu::read_texture_start(handle, x, y, width, height, dst: &mut [u8]) -> i64` | `io_submit / GpuReadTexture` | Inicia exportación asíncrona de región de color propia hacia `dst` (filas compactas sin relleno, de arriba abajo). |
| `gpu::read_poll(read_id: i64) -> i32` | `io_poll` (demux `req_id`) | Consulta no bloqueante: `0` pendiente, `> 0` bytes escritos en `dst` o error negativo. |
| `gpu::read_cancel(read_id: i64) -> i32` | `io_cancel` | Solicita cancelar la lectura/exportación por su `req_id` y limpia el demultiplexor. |
| `gpu::destroy(handle: i32) -> i32` | `handle_close` | Libera un recurso propio. 0 al completar. No destruyas los planos de vídeo prestados. |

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

Los estados v1 incluyen −1 por shader/lote inválido, −4 por cuota, −2 por permiso, −8 por dispositivo no disponible y −7 por timeout. [Ejemplos y diferencias con wgpu](GUIA.md#gpu).

## Archivos

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `fs::pick_open(rights: FileRights) -> PickStatus` | `io_submit / FsPickFile` | Pide Read, Write o Export al procesar un gesto. |
| `fs::pick_poll() -> PickStatus` | `io_poll` | Consulta el selector pendiente en el siguiente frame. |
| `fs::pick_cancel() -> i32` | `io_cancel` | 0 al cancelar o si no había solicitud pendiente; negativo en error. |
| `fs::read(handle: FileHandle, offset: u64, out: &mut [u8]) -> i32` | `io_submit / FsRead` | Bytes leídos desde offset. 0 al final. |
| `fs::write(handle: FileHandle, data: &[u8]) -> i32` | `io_submit / FsWrite` | Bytes escritos con permiso Write o Export. |
| `fs::close(handle: FileHandle) -> i32` | `handle_close` | 0 al cerrar el archivo. |
| `fs::dir_pick_open(rights: FileRights) -> DirPickStatus` | `io_submit / FsPickDir` | Solicita una carpeta con un gesto. |
| `fs::dir_pick_poll() -> DirPickStatus` | `io_poll` | Consulta la selección de carpeta. |
| `fs::dir_pick_cancel() -> i32` | `io_cancel` | Cancela una selección de carpeta pendiente. |
| `fs::dir_list(dir: DirHandle, subpath: &str, out: &mut [u8]) -> i32` | `io_submit / FsDirList` | Bytes de listado. Usa una ruta relativa o cadena vacía para la raíz concedida. |
| `fs::dir_open_file(dir: DirHandle, rel_path: &str, rights: FileRights) -> Result<FileHandle, i64>` | `io_submit / FsDirOpenFile` | Abre una ruta relativa con permisos compatibles. Cierra el archivo por separado. |
| `fs::dir_close(dir: DirHandle) -> i32` | `handle_close` | 0 al cerrar la carpeta. |

Los selectores devuelven Pending, Ready(handle), Cancelled o Error(código). Sin gesto, devuelve Error(−2) (PermissionDenied). [Ejemplo completo de gestión de estados](GUIA.md#archivos).

El listado empieza con el número de entradas `u32`. Cada una incluye tipo `u8` (1 archivo, 2 carpeta), un byte reservado, longitud del nombre `u16`, tamaño `u64` y nombre UTF-8 de esa longitud.

## Portapapeles

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `clipboard::read(out: &mut [u8]) -> i32` | `io_submit / ClipboardRead` | Bytes UTF-8 copiados. Requiere gesto, máximo 64 KiB. |
| `clipboard::write(text: &str) -> i32` | `io_submit / ClipboardWrite` | Bytes UTF-8 escritos. Requiere otro gesto, máximo 64 KiB. |

## Almacenamiento

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `storage::get(key: &str, out: &mut [u8]) -> i32` | `io_submit / StorageGet` | Longitud en bytes. −3 si falta la clave, −4 si el buffer no basta. El wrapper no expone el tamaño que se entrega en CQ.value al exceder el buffer; usa la cola si lo necesitas. |
| `storage::set(key: &str, value: &[u8]) -> i32` | `io_submit / StorageSet` | Guarda bytes por origen. 0 al completar, −4 por cuota. |
| `storage::delete(key: &str) -> i32` | `io_submit / StorageDelete` | 1 si eliminó la clave, 0 si no existía. |

## Red

En el laboratorio RED01 el host puede habilitar HTTPS y WSS multiorigen para la navegación actual. La aplicación conserva su identidad y usa las mismas llamadas del SDK. La autorización se pierde al navegar o cambiar el modo de salida. En este perfil, Fetch y WSS resuelven nombres en segundo plano. Consultar también el resultado de la operación para detectar errores DNS o destinos bloqueados. El escritorio aún conserva su política de distribución.

En RED02 el host puede bloquear temporalmente un destino por esquema, nombre y puerto. La aplicación debe gestionar el rechazo o la cancelación sin reintentar en bucle. Las estadísticas y controles pertenecen al host y no requieren cambios en el SDK.

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `net::fetch_start(method: i32, url: &str, body: &[u8], out: &mut [u8]) -> i64` | `io_submit / Fetch` | ID de solicitud positivo. Métodos 1 GET, 2 HEAD, 3 POST, 4 PUT, 5 DELETE. Transmite `body` opcional (`arg1`) y escribe el cuerpo crudo en `out` (mantener vivo hasta completar o cancelar). |
| `net::fetch_poll(req_id: i64) -> Result<Option<FetchResponse>, i32>` | `io_poll` (demux `req_id`) | Devuelve `Ok(None)` si sigue pendiente, `Ok(Some(FetchResponse { http_status, len }))` al completar o `Err(status)`. |
| `net::fetch_cancel(req_id: i64) -> i32` | `io_cancel` | Cancela la petición identificada. |
| `net::ws_open(url: &str) -> i64` | `io_submit / WsOpen` | ID del canal solicitado. |
| `net::ws_send(id: i64, kind: i32, payload: &[u8]) -> i32` | `io_submit / WsSend` | Tipo 1 texto UTF-8, 2 binario. 0 al aceptar; −5 o −4 según el límite que se alcance. |
| `net::ws_recv(id: i64, out: &mut [u8]) -> i32` | `io_submit / WsRecv` | 0 sin resultado, positivo indica bytes incluido el primer byte de tipo. −12 cerrado. |
| `net::ws_close(id: i64) -> i32` | `handle_close` | Cierra el canal. |

**HTTP**. `wasos_v1` escribe el cuerpo crudo en el buffer `out` registrado en `fetch_start`, devuelve la longitud escrita en `CqEntry::value` (`FetchResponse::len`) y el código de estado HTTP en `CqEntry::aux` (`FetchResponse::http_status`). Un 404 puede llegar como respuesta válida. El cuerpo de respuesta admite **256 KiB** por defecto (y el de petición **64 KiB** por defecto, tope protocolo 2 MiB).

**WebSocket**. En una lectura positiva `datos[0]` es el tipo y `&datos[1..n]` es el mensaje. El host puede rechazar el destino (−2) o carecer del servicio (−8).

## Recursos

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `resources::info(index: i32, out: &mut [u8]) -> i32` | `io_submit / ResourceInfo` | Proporciona siempre al menos 16 bytes. 1 disponible, −3 si no hay entrada. ID y tamaño como dos u64. |
| `resources::read_start(res_id: i64, offset: i64, out: &mut [u8]) -> i64` | `io_submit / ResourceRead` | ID de solicitud de un rango del recurso verificado hacia `out`. |
| `resources::read_poll(req_id: i64) -> Result<Option<usize>, i32>` | `io_poll` (demux `req_id`) | `Ok(None)` pendiente, `Ok(Some(bytes))` al completar o `Err(status)`. |
| `resources::read_cancel(req_id: i64) -> i32` | `io_cancel` | Cancela una lectura obsoleta. |

**Importante**. `IoOp::ResourceInfo` usa `out_ptr` y `out_cap`. El wrapper SDK devuelve `-2` localmente si el destino tiene menos de 16 bytes. Usa `[0u8; 16]` aunque solo consultes el identificador.

## Audio

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `audio::open(sample_rate: i32, channels: i32, format: i32, ring_bytes: i32) -> i64` | `io_submit / AudioOpen` | ID positivo. Ejemplo PCM i16 estéreo a 48 kHz con formato 1 y anillo de 19 200 bytes. |
| `audio::write_pcm(id: i64, data: &[u8]) -> i32` | `audio_write_pcm` | Devuelve frames de audio aceptados. −5 (Busy) si se llenó el anillo. Reintenta más tarde. |
| `audio::clock_ms(id: i64) -> i64` | `audio_clock_ms` | Reloj del flujo en milisegundos. |
| `audio::close(id: i64) -> i32` | `handle_close` | 0 al cerrar el flujo. |

## Medios

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `media::open(source_handle: i64) -> i64` | `io_submit / MediaOpenFile` | ID positivo para una fuente autorizada por el host. |
| `media::open_url(url: &str) -> i64` | `io_submit / MediaOpenUrl` | Apertura asíncrona por rangos del mismo origen verificado. Solo HTTPS o HTTP en loopback. ESTANCO deniega ambos. Consulta el estado con `info`. Caché de hasta 8 MiB. HLS desactivado en distribución. |
| `media::decode_image(encoded: &[u8], max_width: u32, max_height: u32, dst_rgba: &mut [u8]) -> Result<(u32, u32, usize), i32>` | `io_submit / MediaDecodeImage` | JPEG/WebP a RGBA8. Entrada ≤ 2 MiB, cada lado ≤ 4096 y salida ≤ 4 MiB menos 12 bytes. Si devuelve `Ok((0,0,0))`, repetir con los mismos datos en el siguiente frame. Una imagen pendiente por sesión. |
| `media::info(handle: i64, out: &mut [u8]) -> i32` | `media_ctrl / Info` | 48 al escribir los 48 bytes de información; negativo en error. |
| `media::set_paused(handle: i64, paused: bool) -> i32` | `media_ctrl / SetPaused` | true pausa, false reanuda. 0 al completar. |
| `media::set_volume(handle: i64, vol_pct: i32) -> i32` | `media_ctrl / SetVolume` | El host espera **porcentaje 0–100**, 0 al completar. |
| `media::video_planes(handle: i64, out: &mut [u8]) -> i32` | `media_ctrl / VideoPlanes` | 1 y 20 bytes con planos de solo lectura; 0 si no están disponibles. |
| `media::seek(handle: i64, position_ms: i64) -> i32` | `io_submit / MediaSeek` | Posición en milisegundos. 0 al aceptar. |
| `media::poll_frame(handle: i64, out: &mut [u8]) -> i32` | `media_ctrl / PollFrame` | Reserva 32 bytes. 1 listo, 0 pendiente, 2 fin. |
| `media::release_frame(handle: i64, generation: i64, frame_id: i64) -> i32` | `media_ctrl / ReleaseFrame` | Devuelve una vez el frame listo con su generación e ID de préstamo. 0 al completar. |
| `media::close(handle: i64) -> i32` | `handle_close` | 0 al cerrar el medio. |

En el laboratorio público RED03, `media::open_url` admite también listas HTTPS `.m3u8` de hasta 32 KiB con un máximo de 32 entradas por ventana. Selecciona la primera variante y reproduce segmentos MP4 autónomos o fragmentos `.m4s` con `EXT-X-MAP` fijo (inicialización MP4 de hasta 32 KiB). Cada segmento admite hasta 256 KiB. Cada segmento reinicia el reloj y cambia la generación. Liberar el frame antes de pedir el siguiente. No hay salto en listas, cifrado ni MPEG-TS. Si el directo deja de avanzar durante tres renovaciones, la reproducción falla.

| Salida | Campos en orden |
| --- | --- |
| info | Seis `u32` para estado, flags (1 vídeo, 2 audio, 4 fin), ancho, alto, Hz y canales. Tres `u64` para posición en ms, duración en ms (`u64::MAX` desconocida) y generación. |
| poll_frame | Tres `u64` para préstamo, tiempo de presentación en ms y generación. Dos `u32` para tipo y estado. Pasa generación antes del préstamo a `release_frame`. |
| video_planes | Cinco `u32` para identificadores Y, U, V, ancho y alto. |

## TCP local

| Rust | Import / operación v1 | Resultado y uso |
| --- | --- | --- |
| `local::listen(host: &str, port: u16) -> i64` | `io_submit / LocalListen` | ID de escucha en 127.0.0.1. −2 si falta consentimiento. |
| `local::accept(listener: i64) -> i64` | `io_submit / LocalAccept` | 0 sin clientes nuevos o ID positivo de conexión. |
| `local::recv(conn: i64, out: &mut [u8]) -> i32` | `io_submit / LocalRecv` | 0 sin datos, positivo indica bytes recibidos, −12 cerrado. |
| `local::send(conn: i64, data: &[u8]) -> i32` | `io_submit / LocalSend` | Bytes enviados. Conserva el resto si el envío fue parcial. |
| `local::close_conn(conn: i64) -> i32` | `handle_close` | Cierra la conexión del cliente. |
| `local::close_listener(listener: i64) -> i32` | `handle_close` | Deja de aceptar conexiones. |

## Hilos

El SDK estándar es monohilo. Con la feature `threads`, [threads::parallel](template-threads/README.md) ejecuta una función `fn(u32) -> u32` en un auxiliar mientras el hilo principal ejecuta un cierre local. El host autoriza hasta cuatro auxiliares en el perfil pesado. Esta API solo usa uno a la vez.

| Import de wasos_v1 | Uso |
| --- | --- |
| `thread_spawn(arg: i32) -> i32` | Lanza la entrada con el argumento. ID positivo, −1 no disponible, −2 sin plaza. |
| `thread_join(handle: i32) -> i32` | Espera dentro del plazo del frame. 0 completado, −1 desconocido o deshabilitado, −2 interrupción o fallo, −3 bloqueado. |

Mantén entrada, GPU y demás servicios en el hilo principal. Los hilos de trabajo tienen memoria compartida, reloj y operaciones de hilos. [Contrato y pruebas](../docs/evidence/THR01.md).
