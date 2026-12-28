# WasOS SDK (`wasos-sdk`)

Workspace independiente del navegador para crear y publicar aplicaciones `.wasm` para WasOS **sin `extern "C"`, sin `unsafe` y sin WASI**.

> [!NOTE]
> Este directorio tiene su propio `Cargo.toml` y **no depende del host ni modifica el binario del navegador**. Puedes copiar `sdk/wasos-sdk` y `sdk/template` a cualquier otro repositorio.

## Elegir un punto de partida

- Para una aplicación nueva con buffers fijos, usa [la plantilla mínima](template/src/lib.rs).
- Para usar colecciones dinámicas, parte de [la plantilla con alloc](template-alloc/src/lib.rs).
- Para reutilizar una biblioteca o una interfaz, consulta [Compatibilidad y portabilidad](COMPATIBILITY.md). Incluye el flujo del selector de archivos, la referencia gráfica y los límites de WASI e hilos.
- Para agentes de IA, empieza por [el contrato del SDK](AGENTS.md).

## Contenido

- **`wasos-sdk/`** — Crate `#![no_std]` con cero dependencias externas que envuelve los **67 imports estándar de `wasos_v0`** (el validador admite además `thread_spawn`/`thread_join` bajo perfil pesado `THR01`, total **69**):
  - Núcleo: `App`, `export_app!`, `use_default_allocator!`, `heap::{FreeListHeap, WasmLinearAllocator}`, `Canvas` (`copy_within`, `scroll_y`, `blit_row`, `get_pixel`, `pixels`, `pixels_mut`), `rgba`, `surface_present`, `time_now_ms`, `log`, `nav_request`
  - Entrada: `input::Event`, `input::poll`, `input::capture`, `input::gamepad_state`
  - Archivos y carpetas: `fs::{pick_open, pick_poll, pick_cancel, read, write, close, dir_pick_open, dir_pick_poll, dir_pick_cancel, dir_list, dir_open_file, dir_close}`
  - Portapapeles: `clipboard::{read, write}`
  - Almacenamiento por origen: `storage::{get, set, delete}`
  - Audio PCM: `audio::{open, write_pcm, clock_ms, close}`
  - Red: `net::{fetch_start, fetch_poll, fetch_cancel, ws_open, ws_send, ws_recv, ws_close}`
  - Recursos `.wasman`: `resources::{info, read_start, read_poll, read_cancel}`
  - Media: `media::{open, info, set_paused, set_volume, video_planes, seek, poll_frame, release_frame, close}`
  - GPU (WGSL/wgpu, `GP07`): `gpu::{CommandBuffer, VertexLayout, BufferUsage, TextureFormat, BindEntryKind, BindGroupEntry, PIPELINE_*, create_buffer, write_buffer, create_texture, write_texture, create_render_target, create_bind_group, create_bind_group_pipeline, create_compute_pipeline, create_shader, create_pipeline, create_texture_pipeline, submit, destroy}`
  - Servidor local loopback (`127.0.0.1`): `local::{listen, accept, recv, send, close_conn, close_listener}`
- **`template/`** — Plantilla mínima interactiva en Rust `#![no_std]` sin heap, lista para clonar y editar.
- **`template-alloc/`** — Plantilla opcional `no_std + alloc` (`Vec`, `String`) con `use_default_allocator!()` y `Canvas::scroll_y` (`copy_within`), para bibliotecas Rust compatibles con `no_std + alloc`.
- **`AGENTS.md`** — Guía autocontenida con contrato, cuotas modernas, helpers GPU/Canvas/heap, eventos, trampas reales de GPU/navegación/responsive y códigos de error para desarrolladores y agentes de IA ([AGENTS.md](AGENTS.md)).

## Compilar las plantillas

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path sdk/Cargo.toml --target wasm32-unknown-unknown --release
```

Los artefactos listos para ejecutar o publicar quedan en:

```text
sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm
sdk/target/wasm32-unknown-unknown/release/wasos_template_alloc.wasm
```

## Probar en WasOS

Abre WasOS y arrastra cualquiera de los dos archivos `.wasm` desde el gestor de archivos hasta la ventana. Cada aplicación se abre en una pestaña nueva. Puedes probar las plantillas directamente desde el directorio de compilación, sin copiar los archivos a `www/` ni iniciar Nginx.

Si tu aplicación carga recursos progresivamente mediante `.wasman`, abre la URL del módulo en un servidor que publique también el manifiesto y los recursos. Consulta la [guía de aplicaciones](../docs/GUIA_APPS.md).

```sh
cp sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm www/app.wasm
./dev lab
./dev run http://localhost:8080/app.wasm
```

Para publicar en un servidor HTTPS real, consulta la sección 4 de [docs/GUIA_APPS.md](../docs/GUIA_APPS.md).
