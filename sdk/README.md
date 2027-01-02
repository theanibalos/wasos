# WasOS SDK (`wasos-sdk`, ABI v1)

**[Crear una app paso a paso](GUIA.md)** · **[Buscar una función del SDK](FUNCIONES.md)** · [Eventos del host](GUIA.md#eventos) · [Usar la GPU](GUIA.md#gpu)

Workspace independiente del navegador para crear y publicar aplicaciones `.wasm` para WasOS **sin `extern "C"`, sin `unsafe` y sin WASI**.

> [!NOTE]
> Este directorio tiene su propio `Cargo.toml` y **no depende del host ni modifica el binario del navegador**. Para usarlo fuera de este repositorio, conserva `sdk/wasos-sdk/`, `sdk/<plantilla>/`, `crates/wasos-abi/` y las licencias del SDK de la misma revisión. El contrato `wasos-abi` es puro y sin dependencias externas; no es el host. Si copias el [Cargo.toml del workspace](Cargo.toml), conserva en `members` solo las carpetas que hayas copiado.

**Empieza por [Tu primera aplicación publicada](../docs/GUIA_APPS.md#tu-primera-aplicación-publicada).** La guía está en `docs/GUIA_APPS.md` de la misma revisión. Ejecuta los comandos desde la carpeta que contiene `sdk/` y `docs/`.

La [plantilla multihilo opcional](template-threads/README.md) habilita un cálculo auxiliar en Rust con autorización del perfil pesado.

## Compatibilidad con WasOS ABI v1

La versión de paquete Cargo del SDK sigue siendo `0.2.7-beta`, pero ese número no identifica la ABI del host. El código vigente usa `wasos_v1` (20 imports estándar + 2 opcionales), incompatible con los binarios anteriores hasta `v0.2.12-beta`. El protocolo GPU es `0x82`. Recompila las apps con la misma revisión que host y auxiliares; consulta el [contrato v1 del SDK](FUNCIONES.md#contrato-wasos_v1-del-sdk).

Para comprobar ambos espacios de trabajo desde la carpeta que contiene `sdk/`, instala el destino `wasm32-unknown-unknown` y ejecuta

```sh
cargo check --locked --manifest-path sdk/Cargo.toml --workspace --target wasm32-unknown-unknown
cargo check --locked --manifest-path sdk/wgpu-wasos/Cargo.toml --workspace --target wasm32-unknown-unknown
```

## Elegir un punto de partida

- Para una aplicación nueva con buffers fijos, usa [la plantilla mínima](template/src/lib.rs).
- Para usar colecciones dinámicas, parte de [la plantilla con alloc](template-alloc/src/lib.rs).
- Para combinar shaders y procesar una imagen en varias pasadas, prueba [Aurora](#aurora-en-dos-pasadas).
- Para reutilizar una biblioteca o una interfaz, consulta [Compatibilidad y portabilidad](COMPATIBILITY.md). Incluye el flujo del selector de archivos, la referencia gráfica y los límites de WASI e hilos.
- Para agentes de IA, empieza por [el contrato del SDK](AGENTS.md).

## Aurora en dos pasadas

![Lente circular que refracta una onda turquesa y violeta, renderizada por WasOS](template-gpu/aurora.png)

Desde la raíz del repositorio, compila solo la [plantilla GPU](template-gpu/src/lib.rs).

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path sdk/Cargo.toml -p wasos-template-gpu --target wasm32-unknown-unknown --release --locked
```

Arrastra `sdk/target/wasm32-unknown-unknown/release/wasos_template_gpu.wasm` a WasOS. Mueve el puntero sobre la aurora. Haz clic para congelar el fondo, desplaza la lente y vuelve a hacer clic para reanudar. Redimensiona la ventana y comprueba que la lente sigue siendo circular.

| Parte del ejemplo | Qué hace | Qué puedes cambiar |
|---|---|---|
| `Glass::new` | Crea un triángulo, un uniforme de 16 bytes, una textura RGBA de 640 × 360 y dos pipelines. | Ajusta la resolución del fondo y su viewport juntos. La textura de color ocupa 921 600 bytes, aparte de los recursos del controlador. |
| `SKY` | Genera el fondo en la textura intermedia. | Sustituye la función de ondas por un mapa de datos o una escena de tu motor. |
| `LENS` | Lee esa textura y desplaza las coordenadas dentro de la lente. | Cambia la refracción o dibuja una lupa para inspeccionar detalles. |
| `Glass::draw` | Sube centro, tiempo y aspecto con `gpu::write_f32`. Envía ambas pasadas en un solo `submit`. | Usa tus propias mallas o añade pasadas con texturas alternas. Evita leer y escribir la misma textura en una pasada. |

El ejemplo usa un fondo de resolución fija para acotar el coste. El tamaño de ventana cambia el aspecto y las coordenadas del puntero. Las funciones de creación devuelven un identificador positivo si tienen éxito. Las escrituras y el envío devuelven cero. Si un comando no cabe, se descarta la lista incompleta. Si falla la preparación o el envío, `Drop` libera los recursos adquiridos y la app dibuja bandas con `Canvas` a 320 × 180. La pausa y el puntero siguen funcionando. Esta alternativa la implementa la propia app.

Para integrar otro motor, puedes conservar solo la subida de datos y el codificador `gpu::CommandBuffer`. También puedes implementar [`wasos_v1`](../docs/ABI_V1.md) directamente, como [scene3d](../examples/scene3d/main.rs). Las plantillas son independientes entre sí.

Recompila las aplicaciones GPU anteriores a GW02. Reserva tres bytes adicionales por lote dentro de los 64 KiB. El SDK incluye la cabecera en `CommandBuffer::as_bytes()` y `len()` desde el primer comando válido. Comprueba el resultado de cada operación antes de llamar a `gpu::submit`.

## Contenido

- **`wasos-sdk/`** — Crate `#![no_std]` dependiente solo del contrato puro `wasos-abi`, sin dependencias externas, que envuelve los **20 imports estándar de `wasos_v1`** (el validador admite además `thread_spawn`/`thread_join` bajo perfil pesado `THR01`, total **22**):
  - Núcleo: `App`, `export_app!`, `use_default_allocator!`, `heap::{FreeListHeap, WasmLinearAllocator}`, `Canvas` (`copy_within`, `scroll_y`, `blit_row`, `get_pixel`, `pixels`, `pixels_mut`), `rgba`, `surface_present`, `time_now_ms`, `random_get`, `log`, `nav_request`
  - Entrada: `input::Event`, `input::poll`, `input::capture`, `input::gamepad_state`
  - Archivos y carpetas: `fs::{pick_open, pick_poll, pick_cancel, read, write, close, dir_pick_open, dir_pick_poll, dir_pick_cancel, dir_list, dir_open_file, dir_close}`
  - Portapapeles: `clipboard::{read, write}`
  - Almacenamiento por origen: `storage::{get, set, delete}`
  - Audio PCM: `audio::{open, write_pcm, clock_ms, close}`
  - Red: `net::{fetch_start, fetch_poll, fetch_cancel, ws_open, ws_send, ws_recv, ws_close}`
  - Recursos `.wasman`: `resources::{info, read_start, read_poll, read_cancel}`
  - Media: `media::{open, open_url, decode_image, info, set_paused, set_volume, video_planes, seek, poll_frame, release_frame, close}`
  - Transporte interno GPU: `gpu::{CommandBuffer, VertexLayout, BufferUsage, TextureFormat, BindEntryKind, BindGroupEntry, PIPELINE_*, create_buffer, write_buffer, read_buffer, upload_from_file, write_f32, create_texture, write_texture, write_texture_region, copy_buffer, copy_texture, create_render_target, create_bind_group, create_bind_group_pipeline, create_compute_pipeline, create_shader, create_pipeline, create_texture_pipeline, submit, submit_tracked, poll_ticket, caps, read_start, read_texture_start, read_poll, read_cancel, destroy}`
  - Servidor local loopback (`127.0.0.1`): `local::{listen, accept, recv, send, close_conn, close_listener}`
- **[`wgpu-wasos/`](wgpu-wasos/)** — Adaptador recomendado para Rust. Implementa un subconjunto de WebGPU. Consulta el [ejemplo del triángulo](wgpu-wasos/triangle/src/lib.rs).
- **`template/`** — Plantilla mínima interactiva en Rust `#![no_std]` sin heap, lista para clonar y editar.
- **`template-alloc/`** — Plantilla opcional `no_std + alloc` (`Vec`, `String`) con `use_default_allocator!()` y `Canvas::scroll_y` (`copy_within`), para bibliotecas Rust compatibles con `no_std + alloc`.
- **`template-gpu/`** — Lente interactiva con WGSL y alternativa en CPU.
- **`AGENTS.md`** — Guía autocontenida con contrato, cuotas modernas, helpers GPU/Canvas/heap, eventos, trampas reales de GPU/navegación/responsive y códigos de error para desarrolladores y agentes de IA ([AGENTS.md](AGENTS.md)).

## Compilar las plantillas

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path sdk/Cargo.toml --target wasm32-unknown-unknown --release --locked --target-dir sdk/target
```

Los artefactos listos para ejecutar o publicar quedan en:

```text
sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm
sdk/target/wasm32-unknown-unknown/release/wasos_template_alloc.wasm
sdk/target/wasm32-unknown-unknown/release/wasos_template_gpu.wasm
```

## Probar en WasOS

Abre WasOS y arrastra cualquiera de los tres archivos `.wasm` desde el gestor de archivos hasta la ventana. Cada aplicación se abre en una pestaña nueva. Puedes probar las plantillas directamente desde el directorio de compilación, sin copiar los archivos a `www/` ni iniciar Nginx.

Para probar una plantilla autocontenida por HTTP en el laboratorio de este repositorio, ejecuta desde la raíz los siguientes comandos.

```sh
cp sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm www/app.wasm
./dev lab
./dev run http://localhost:8080/app.wasm
```

Para la carga progresiva, sirve también el manifiesto `.wasman`, el índice y los recursos. El laboratorio solo sirve esos archivos auxiliares para las muestras de vídeo. Consulta la [guía de publicación](../docs/GUIA_APPS.md#4-cómo-publicar-tu-app-wasm).
