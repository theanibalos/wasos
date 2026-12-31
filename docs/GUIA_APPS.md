# Crear y publicar aplicaciones para WasOS v0.2.7-beta (`wasos_v0`)

**[Empieza con un botón interactivo](../sdk/GUIA.md)** · [Eventos del host](../sdk/GUIA.md#eventos) · [WebGPU y cómputo](../sdk/GUIA.md#gpu) · [Buscar una función de Rust](../sdk/FUNCIONES.md)

Si ya tienes una app, ve a [compilar y probar](#3-compila-y-prueba) o [publicar por HTTPS](#4-publica-y-comprueba-la-url). La sección 2 es la referencia de bajo nivel para implementar las llamadas desde cualquier lenguaje.

> [!NOTE]
> Esta guía es para **quien crea y publica aplicaciones `.wasm`**. No necesitas compilar ni modificar el navegador WasOS. Si buscas compilar o publicar el **navegador/host**, consulta [DESARROLLO.md](DESARROLLO.md) y [PUBLICACION.md](PUBLICACION.md).

Una aplicación WasOS es **un único archivo `.wasm` sin WASI ni SDK obligatorio**. Puedes escribirla en Rust, C, Zig, AssemblyScript o WAT siempre que respete el contrato `wasos_v0`.

La fuente de verdad del validador está en [crates/wasos-worker/src/abi/validate.rs](../crates/wasos-worker/src/abi/validate.rs) y las demos de referencia en [examples/](../examples).

---

## Tu primera aplicación publicada

Vas a crear **Cuadrado**, una aplicación que dibuja un cuadrado de 40 × 40 píxeles. Al hacer clic cambia de posición y de color. Al final podrás compartir una URL que se abre en WasOS.

### 1. Descarga y prepara el entorno

En Linux x86_64 instala [Rust con rustup](https://rustup.rs/) y ten a mano `curl`, `tar` y `sha256sum`. Descarga el [AppImage de WasOS](https://github.com/theanibalos/wasos/releases/download/v0.2.7-beta/WasOS-v0.2.7-beta-x86_64.AppImage), permite su ejecución y ábrelo. Para desarrollar basta con el SDK. Si ya lo descomprimiste, sitúate en la carpeta que contiene `sdk/` y `docs/` y pasa al segundo paso.

Desde una carpeta vacía descarga y verifica el SDK con manual. Si falla la comprobación, detente y vuelve a descargar ambos archivos.

```sh
base=https://github.com/theanibalos/wasos/releases/download/v0.2.7-beta
curl -fLO "$base/wasos-sdk-v0.2.7-beta-docs.tar.gz"
curl -fLO "$base/SDK-DOCS-SHA256SUMS.txt"
sha256sum -c SDK-DOCS-SHA256SUMS.txt && tar -xzf wasos-sdk-v0.2.7-beta-docs.tar.gz
```

### 2. Personaliza la plantilla

Abre [sdk/template/src/lib.rs](../sdk/template/src/lib.rs). En `TemplateApp::new`, elige el color inicial del cuadrado. En `frame`, el bucle de entrada mueve el cuadrado y `canvas.clear` pinta el fondo. Para darle un fondo azul oscuro, cambia esa línea por

```rust
canvas.clear(rgba(12, 32, 64, 255));
```

Los cuatro números representan rojo, verde, azul y opacidad. Guarda el archivo. Conserva la última línea con `export_app!` para que WasOS pueda iniciar la aplicación.

### 3. Compila y prueba

Ejecuta estos comandos desde la carpeta que contiene `sdk/`. La primera orden solo hace falta una vez por toolchain.

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path sdk/Cargo.toml --locked --release \
  --target wasm32-unknown-unknown --target-dir sdk/target -p wasos-template
mkdir -p public
cp sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm public/cuadrado.wasm
```

Arrastra `public/cuadrado.wasm` a WasOS. Comprueba el color del fondo, haz clic en dos lugares distintos y mueve el cuadrado con las flechas. Si cambias el código, vuelve a compilar y copiar el archivo antes de abrirlo de nuevo.

**Diagnóstico opcional.** Si descargaste y extrajiste también el paquete tar.gz del escritorio en esta carpeta, ejecuta el binario directamente con los auxiliares a su lado. Usa este diagnóstico solo con tu propio módulo de prueba, ya que ejecuta la aplicación.

```sh
./wasos-v0.2.7-beta-linux-x86_64/wasos-desktop --check public/cuadrado.wasm --frames 5
```

Busca `[check] ABI OK` y al final `[check] OK`. Si falla la ABI, comprueba los [exports](#exports-requeridos) y los imports del módulo. La prueba automática ejecuta cinco frames sin ventana. Comprueba el dibujo y la entrada también en la pestaña.

### 4. Publica y comprueba la URL

Sube **solo `public/cuadrado.wasm`** a la carpeta pública de tu alojamiento HTTPS. Por ejemplo, si el panel de tu servidor muestra `public_html/` como raíz del dominio, sube allí el archivo. Configura la extensión `.wasm` con el tipo MIME `application/wasm`. Para esta aplicación no necesitas HTML, JavaScript ni manifiesto.

Sustituye el dominio de ejemplo por el tuyo. Descarga la copia pública y compárala con el archivo que probaste.

```sh
url=https://ejemplo.org/cuadrado.wasm
curl -fsS -D - "$url" -o descargado.wasm && cmp public/cuadrado.wasm descargado.wasm
```

Espera un estado HTTP `200`, la cabecera `Content-Type: application/wasm` y ninguna diferencia de `cmp`. Abre esa misma URL en WasOS y repite la prueba de clics antes de compartirla.

| Síntoma | Qué revisar |
|---|---|
| El servidor devuelve 404 para el módulo | Comprueba la carpeta pública, la URL y las mayúsculas del nombre. Un 404 solo para `cuadrado.wasm.wasman` es normal en esta plantilla. |
| Recibes HTML en vez del módulo | Excluye la ruta del archivo de las redirecciones a la página de inicio o de acceso. |
| Se abre una versión anterior | Compara los bytes con `cmp`, revisa la caché del alojamiento o publica con un nombre nuevo. |
| Tu aplicación necesita recursos externos | Sigue la [guía de publicación de recursos](#4-cómo-publicar-tu-app-wasm) para servir el manifiesto, el índice y el paquete. |

---

## 1. Contrato mínimo obligatorio

### Exports requeridos
| Export | Tipo | Descripción |
| --- | --- | --- |
| `memory` | `memory` | Memoria lineal perezosa del módulo (`64 MiB` por defecto; `256 MiB`–`1 GiB` con perfil pesado consentido, `RT02`) |
| `wasos_init` | `(i32, i32) -> ()` | Recibe `(width, height)`. **Provisional:** sin red, archivos, recursos ni portapapeles (timeout `1 000 ms` por defecto) |
| `wasos_frame` | `(i32) -> ()` | Recibe `dt_ms`. Se ejecuta en cada frame (tiempo real `epoch_interruption`: `250 ms`/frame por defecto + SIMD 128-bit, `RT01`) |

Export opcional:
- `wasos_on_demand () -> ()`: para redibujar tras eventos, el [validador](../crates/wasos-worker/src/abi/validate.rs) solo activa este modo si todos los imports pertenecen al conjunto `surface_present`, `input_poll`, `input_capture`, `nav_request` (ver [PERF01](evidence/PERF01.md)).

### Reglas clave
- **Sin WASI ambiental por defecto:** cualquier import fuera de `wasos_v0` o con firma distinta se rechaza antes de ejecutar (`AbiError::ForbiddenImport`). El shim opcional `wasi-lite` (`wasi_snapshot_preview1`, 8 funciones sin disco ni red, `WASI01`) está desactivado por defecto y solo se activa por pestaña bajo decisión explícita del host (`Ctrl+Shift+U`).
- **Memoria plana en RGBA little-endian:** cada píxel `u32` es `[R, G, B, A]` (`0xAA_BB_GG_RR`).
- **Atajos reservados por el navegador (con `Ctrl`):** `Ctrl+L` (URL), `Ctrl+R` (recargar), `Ctrl+H` (diálogo host), `Ctrl+T` (nueva pestaña), `Ctrl+D` (duplicar pestaña), `Ctrl+W` (cerrar pestaña), `Ctrl+1/2/3` (cambiar pestaña), `Ctrl+E` (selector de red `RED OK` / `LOCAL` / `ESTANCO`), `Ctrl+B` (segundo plano `PAUSA` / `FONDO`), `Ctrl+Shift+U` (toggle `wasi-lite` por pestaña), `Ctrl+Shift+X` (purgar caché AOT con modal de confirmación). `Esc` cierra la ventana (o libera `input_capture`). `F11` pantalla completa.

---

## 2. Imports permitidos (`wasos_v0`)

Hay 83 funciones estándar y dos para hilos opcionales (85 total). En Rust consulta [funciones, retornos y formatos de salida](../sdk/FUNCIONES.md).

### Hilos opcionales

Solo para módulos preparados con memoria compartida y perfil con hilos habilitado. Las plantillas Rust del SDK son monohilo. Consulta [requisitos, punto de entrada y códigos de error](../sdk/FUNCIONES.md#hilos).

| Función | Firma | Uso |
| --- | --- | --- |
| `thread_spawn` | `(arg: i32) -> i32` | Ejecuta `wasos_thread_entry(arg)` y devuelve el identificador positivo o un error. |
| `thread_join` | `(handle: i32) -> i32` | Espera dentro del plazo del frame. Devuelve 0 al completar. |

### Núcleo (presentación, entrada, tiempo, log, navegación)
| Función | Firma | Notas |
| --- | --- | --- |
| `surface_present` | `(ptr: i32, width: i32, height: i32) -> i32` | Envía un framebuffer RGBA |
| `input_poll` | `(out_ptr: i32) -> i32` | Escribe 16 bytes (`[kind, a, b, c]` `u32` LE). Devuelve `1` si hubo evento, `0` si no |
| `input_capture` | `(enable: i32) -> i32` | `1` activa modo relativo de ratón (`MouseDelta`), `0` libera. `Esc` o cambiar de pestaña/foco libera la captura |
| `gamepad_state` | `(pad: i32, out_ptr: i32) -> i32` | Escribe el estado instantáneo (24 bytes) del mando `0..=3`. Devuelve `1` si está conectado |
| `time_now_ms` | `() -> i64` | Reloj monotónico en ms |
| `random_get` | `(dst_ptr: i32, dst_len: i32) -> i32` | Rellena `dst` con entropía del host (`0` al completar) |
| `log` | `(ptr: i32, len: i32) -> i32` | Log de diagnóstico UTF-8 |
| `nav_request` | `(ptr: i32, len: i32, mode: i32) -> i32` | Solicita navegar a URL (`0` añade al historial, `1` reemplaza). Devuelve 1 al registrar y −4 sin activación |

#### Eventos de `input_poll` (`[kind, a, b, c]`)
| `kind` | Nombre | `a` | `b` | `c` |
| --- | --- | --- | --- | --- |
| `1` | `KeyDown` | código lógico (`1`=Izq/A, `2`=Der/D, `3`=Arriba/W, `4`=Abajo/S, `8`=Backspace, `9`=Tab, `13`=Enter, `27`=Esc, `32`=Espacio, `127`=Delete, ASCII para `a–z`/`0–9`/puntuación, `0x4000_0000 \| scancode` para `F1–F12`, `Insert/Home/End/PgUp/PgDn` y modificadores) | scancode físico USB HID/SDL (distingue p. ej. `A=4` de `Izq=80`) | máscara de modificadores (`1`=Shift, `2`=Ctrl, `4`=Alt) |
| `2` | `KeyUp` | igual que `KeyDown` | scancode físico | máscara de modificadores |
| `3` | `MouseMove` | `x` | `y` | `0` |
| `4` | `MouseDown` | `x` | `y` | botón (`0`=izq, `1`=medio, `2`=der, `3`=X1, `4`=X2) |
| `5` | `MouseUp` | `x` | `y` | botón (`0`=izq, `1`=medio, `2`=der, `3`=X1, `4`=X2) |
| `6` | `Text` | `0` | `0` | codepoint Unicode (`char`) |
| `7` | `Wheel` | delta (`i32`) | `0` | `0` |
| `8` | `Resize` | `width` | `height` | `0` |
| `9` | `ImePreedit` | `cursor_bytes` | índice char | codepoint |
| `10` | `ImeCancel` | `0` | `0` | `0` |
| `11` | `GamepadButton` | índice mando | botón | estado |
| `12` | `GamepadAxis` | índice mando | eje | valor `-1000..=1000` |
| `13` | `MouseDelta` | `dx` (`i32`) | `dy` (`i32`) | `0` |

### Archivos y portapapeles (con gesto del usuario)
| Función | Firma | Notas |
| --- | --- | --- |
| `fs_pick_open` | `(rights: i32) -> i64` | `0`=Read, `1`=Write, `2`=Export. Devuelve `0` si **pendiente**, `>0` handle listo, `<0` error (`-9` sin gesto) |
| `fs_pick_poll` | `() -> i64` | `0` pendiente, `>0` handle listo, `-8` cancelado |
| `fs_pick_cancel` | `() -> i32` | Cancela la solicitud pendiente |
| `fs_read` | `(handle: i64, offset: i64, out_ptr: i32, out_cap: i32) -> i32` | Lee bytes desde `offset` |
| `fs_write` | `(handle: i64, ptr: i32, len: i32) -> i32` | Escribe (solo con permiso `Write`/`Export`) |
| `fs_close` | `(handle: i64) -> i32` | Cierra el handle |
| `fs_dir_pick_open` | `(rights: i32) -> i64` | Abre selector de carpeta (`0`=pendiente, `>0`=handle, `-9`=sin gesto) |
| `fs_dir_pick_poll` | `() -> i64` | `0` pendiente, `>0` handle de carpeta listo, `-8` cancelado |
| `fs_dir_pick_cancel` | `() -> i32` | Cancela la selección de carpeta pendiente |
| `fs_dir_list` | `(dir: i64, sub_ptr: i32, sub_len: i32, out_ptr: i32, out_cap: i32) -> i32` | Lista entradas dentro de la carpeta concedida |
| `fs_dir_open_file` | `(dir: i64, path_ptr: i32, path_len: i32, rights: i32) -> i64` | Abre un archivo relativo dentro de la carpeta concedida |
| `fs_dir_close` | `(dir: i64) -> i32` | Cierra el handle de carpeta |
| `clipboard_read` | `(out_ptr: i32, out_cap: i32) -> i32` | Lee UTF-8 (máx. `64 KiB`) |
| `clipboard_write` | `(ptr: i32, len: i32) -> i32` | Escribe UTF-8 (máx. `64 KiB`) |

### Almacenamiento clave-valor por origen
| Función | Firma |
| --- | --- |
| `storage_get` | `(key_ptr: i32, key_len: i32, out_ptr: i32, out_cap: i32) -> i32` |
| `storage_set` | `(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32` |
| `storage_delete` | `(key_ptr: i32, key_len: i32) -> i32` |

### GPU (Vulkan/wgpu + WGSL en `--gpu-child` aislado, `GP07`–`GP08`)
- `gpu_create_buffer(usage: i32, size: i32) -> i32` (`1`=Vertex, `2`=Uniform, `3`=Index, `4`=Storage)
- `gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32`
- `gpu_read_buffer(handle: i32, offset: i32, dst_ptr: i32, len: i32) -> i32` copia hasta 4 MiB de un búfer `Storage` propio a memoria del módulo.
- `gpu_upload_from_file(file_handle: i64, file_offset: i64, gpu_buf: i32, gpu_offset: i32, len: i32) -> i32` carga hasta 16 MiB por llamada desde un archivo con permiso de lectura de la sesión. Usa el identificador autorizado por el host. La transferencia evita copiar los datos a la memoria del módulo.
- `gpu_create_texture(width: i32, height: i32, format: i32) -> i32` (`1`=Rgba8Unorm, `2`=R8Unorm)
- `gpu_write_texture(handle: i32, bytes_per_row: i32, ptr: i32, len: i32) -> i32`
- `gpu_write_texture_region(handle: i32, x: i32, y: i32, width: i32, height: i32, bytes_per_row: i32, ptr: i32, len: i32) -> i32`
- `gpu_copy_buffer(src: i32, src_offset: i32, dst: i32, dst_offset: i32, len: i32) -> i32`
- `gpu_copy_texture(src: i32, src_x: i32, src_y: i32, dst: i32, dst_x: i32, dst_y: i32, width: i32, height: i32) -> i32`
- `gpu_create_render_target(width: i32, height: i32, format: i32) -> i32` (`1`=Rgba8Unorm, `2`=R8Unorm, `3`=Depth32Float)
- `gpu_create_bind_group(entries_ptr: i32, entry_count: i32) -> i32` (máx. 8 entradas)
- `gpu_create_bind_group_pipeline(shader: i32, layout: i32, flags: i32, bgs_ptr: i32, bg_count: i32) -> i32` (máx. 2 grupos)
- `gpu_create_compute_pipeline(shader: i32, entry_ptr: i32, entry_len: i32, bgs_ptr: i32, bg_count: i32) -> i32`
- `gpu_create_shader(ptr: i32, len: i32) -> i32`
- `gpu_create_pipeline(shader: i32, layout: i32, flags: i32) -> i32` (`flags`: bit `0` = `depth_test`, bit `1` = `cull_back`, bit `2` = `alpha_blend`, bit `3` = `line_list`; `GPU04`)
- `gpu_create_texture_pipeline(shader: i32, layout: i32, flags: i32, planes_ptr: i32, plane_count: i32) -> i32` (mismos `flags`)
- `gpu_submit(ptr: i32, len: i32) -> i32` (opcodes `1..=8`: `Clear`, `SetPipeline`, `SetVertexBuffer`, `SetUniformBuffer`, `SetIndexBuffer`, `Draw`, `DrawIndexed`, `SetScissorRect`; opcodes `9..=16` de `GP07`: `BeginRenderPassOffscreen`, `EndRenderPass`, `SetViewport`, `SetBindGroup`, `BeginComputePass`, `SetComputePipeline`, `DispatchWorkgroups`, `EndComputePass`)
- `gpu_caps(out_ptr: i32, out_cap: i32) -> i32` (escribe 136 bytes LE con capacidades efectivas de la sesión)
- `gpu_submit_tracked(ptr: i32, len: i32) -> i64` (devuelve ticket monotónico positivo)
- `gpu_poll_ticket(ticket: i64) -> i32` (`0` pendiente, `1` completado, `2` fallido, `3` cancelado)
- `gpu_read_start(handle: i32, offset: i32, len: i32) -> i64` (lectura asíncrona de `Storage` alineada a 4 B)
- `gpu_read_texture_start(handle: i32, x: i32, y: i32, width: i32, height: i32) -> i64` (exportación asíncrona de región de color propia)
- `gpu_read_poll(read_id: i64) -> i32` (`0` pendiente, `1` lista, `2` fallida)
- `gpu_read_take(read_id: i64, dst_ptr: i32, dst_cap: i32) -> i32` (recoge bytes exactos sin relleno)
- `gpu_read_cancel(read_id: i64) -> i32` (cancela lectura/exportación pendiente)
- `gpu_destroy(handle: i32) -> i32`

Para aplicaciones Rust usa [wgpu-wasos](../sdk/wgpu-wasos/) para el subconjunto de WebGPU disponible. El adaptador admite renderizado. Para cómputo usa `wasos_sdk::gpu::create_compute_pipeline`. La lectura y la carga desde archivo corresponden a `gpu::read_buffer` y `gpu::upload_from_file` del transporte interno. En ambas, la longitud debe ser positiva y tanto la longitud como el desplazamiento GPU deben ser múltiplos de cuatro bytes. Cero indica éxito. Ante un error negativo descarta el resultado. Divide las cargas grandes entre varios frames y libera los identificadores al terminar.

El usuario puede activar **GPU Compute** con Ctrl+Shift+G para ampliar las cuotas de cómputo de la pestaña. La aplicación debe gestionar el rechazo. Para probar ese perfil con tu módulo, añade `--compute` al comando `--check` del tutorial.

Cada envío GPU comienza por `0x82` y la longitud exacta del cuerpo como `u16` little-endian. El cuerpo contiene al menos un comando. Los tres bytes de cabecera cuentan en `len` y en la cuota de 65 536 bytes. Un único `Clear` usa la cabecera `82 11 00` seguida del opcode `01` y cuatro `f32` little-endian, 20 bytes en total. Las versiones desconocidas, los lotes truncados y las operaciones desconocidas dan `-3` sin ejecutar el prefijo válido. Recompila los módulos anteriores con el SDK actual.

En `Draw` y `DrawIndexed`, los 24 bits inferiores de cada palabra LE indican cantidad e inicio de la geometría. Los ocho superiores indican cantidad de instancias e instancia inicial, respectivamente. Para una sola instancia se usa `0..1`.

### Audio PCM

Usa el reloj del stream para sincronizar la animación y libera el stream al terminar.

| Función | Firma |
|---|---|
| `audio_open` | `(rate: i32, channels: i32, format: i32, ring_bytes: i32) -> i32` |
| `audio_write_pcm` | `(id: i32, ptr: i32, len: i32) -> i32` |
| `audio_clock_ms` | `(id: i32) -> i64` |
| `audio_close` | `(id: i32) -> i32` |

### Recursos verificados

Reserva **16 bytes** para `resource_info` (identificador y tamaño como dos `u64` LE). Conserva el identificador de cada lectura entre frames. Si deja de ser necesaria, cancélala. Consulta [progressive](../examples/progressive/main.rs) para el flujo completo.

| Función | Firma |
|---|---|
| `resource_info` | `(index: i32, out_ptr: i32) -> i32` |
| `resource_read_start` | `(res_id: i64, offset: i64, len: i32) -> i64` |
| `resource_read_poll` | `(req_id: i64, out_ptr: i32, out_cap: i32) -> i32` |
| `resource_read_cancel` | `(req_id: i64) -> i32` |

### HTTP y WebSocket

El host decide qué destinos están permitidos. Consulta las peticiones pendientes en frames posteriores y cierra las conexiones al terminar.

| Función | Firma |
|---|---|
| `fetch_start` | `(method: i32, url_ptr: i32, url_len: i32, body_ptr: i32, body_len: i32) -> i64` |
| `fetch_poll` | `(req_id: i64, out_ptr: i32, out_cap: i32) -> i32` |
| `fetch_cancel` | `(req_id: i64) -> i32` |
| `ws_open` | `(url_ptr: i32, url_len: i32) -> i64` |
| `ws_send` | `(id: i64, kind: i32, ptr: i32, len: i32) -> i32` |
| `ws_recv` | `(id: i64, out_ptr: i32, out_cap: i32) -> i32` |
| `ws_close` | `(id: i64) -> i32` |

### Medios

El origen es un identificador autorizado por el host. El volumen se expresa en porcentaje de 0 a 100. Consulta [los formatos de los tres bloques de salida](../sdk/FUNCIONES.md#medios). Libera cada frame adquirido con su generación e identificador. Consulta [player](../examples/player/main.rs).

| Función | Firma |
|---|---|
| `media_open` | `(source_handle: i64) -> i64` |
| `media_open_url` | `(url_ptr: i32, url_len: i32) -> i64` |
| `media_decode_image` | `(src_ptr: i32, src_len: i32, max_w: i32, max_h: i32, dst_ptr: i32, dst_cap: i32, meta_ptr: i32) -> i32` |
| `media_info` | `(handle: i64, out_ptr: i32, out_cap: i32) -> i32` |
| `media_set_paused` | `(handle: i64, paused: i32) -> i32` |
| `media_set_volume` | `(handle: i64, volume_pct: i32) -> i32` |
| `media_video_planes` | `(handle: i64, out_ptr: i32, out_cap: i32) -> i32` |
| `media_seek` | `(handle: i64, position_ms: i64) -> i32` |
| `media_poll_frame` | `(handle: i64, out_ptr: i32, out_cap: i32) -> i32` |
| `media_release_frame` | `(handle: i64, generation: i64, frame_id: i64) -> i32` |
| `media_close` | `(handle: i64) -> i32` |

### Servidor TCP local

El host exige consentimiento para escuchar en `127.0.0.1`. Cierra las conexiones y el socket de escucha cuando dejen de ser necesarios. Prueba [el servidor HTTP de ejemplo](../examples/README.md#un-servidor-en-una-pestaña).

| Función | Firma |
|---|---|
| `local_listen` | `(host_ptr: i32, host_len: i32, port: i32) -> i64` |
| `local_accept` | `(listener_id: i64) -> i64` |
| `local_recv` | `(conn_id: i64, out_ptr: i32, out_cap: i32) -> i32` |
| `local_send` | `(conn_id: i64, ptr: i32, len: i32) -> i32` |
| `local_close_conn` | `(conn_id: i64) -> i32` |
| `local_close_listener` | `(listener_id: i64) -> i32` |

---

## 3. Cómo compilar y probar

Para Rust con Cargo puedes elegir una [plantilla del SDK](../sdk/README.md). [Aurora](../sdk/template-gpu/src/lib.rs) muestra cómo reutilizar una textura entre dos pasadas de GPU. Los comandos siguientes son para módulos que implementan la ABI directamente. Declara tus imports en el módulo `wasos_v0` y revisa el resultado con `wasm-objdump -x app.wasm` si tienes WABT.

### Rust (`#![no_std]`)
```sh
rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib \
    -C opt-level=s -C panic=abort -C strip=symbols main.rs -o app.wasm
```

### C (con Clang/LLD)
```sh
clang --target=wasm32 -O2 -nostdlib \
    -Wl,--no-entry -Wl,--export-memory -Wl,--export=wasos_init -Wl,--export=wasos_frame \
    -Wl,--allow-undefined -o app.wasm main.c
```

### Zig
```sh
zig build-exe -target wasm32-freestanding -O ReleaseSmall -fno-entry \
    --export=wasos_init --export=wasos_frame main.zig -femit-bin=app.wasm
```

### Ejecutar en WasOS

Abre WasOS y arrastra `app.wasm` desde el gestor de archivos hasta la ventana. La aplicación se abre en una pestaña nueva. Para un módulo autocontenido basta el archivo compilado.

Para probar la carga progresiva con `resource_*`, abre la URL del módulo. Sirve `app.wasm.wasman`, el índice y el paquete que describe en un servidor con soporte de rangos de bytes. El [laboratorio](../infra/nginx.conf) solo expone esos archivos auxiliares para `player`, `player2`, `player3` y `player4`. Sigue la [receta de vídeo](DESARROLLO.md#vídeo-de-laboratorio-lab02) para probar una publicación completa.

---

## 4. Cómo publicar tu app `.wasm`

1. **Alojamiento HTTPS:** sirve `app.wasm` por HTTPS con `Content-Type: application/wasm` (para pruebas locales vale `http://localhost:8080/`).
2. **Sin WASI ni scripts de build:** sube únicamente el artefacto `.wasm` compilado; el navegador no ejecuta `build.rs`, JavaScript ni instaladores.
3. **Respeta las cuotas modernas vigentes (`RT01` / `RT02` / `AOT01`–`AOT02` / `GP06`–`GP08`):**
   - **Perfil por defecto (`AbiLimits::default()`):** `.wasm` hasta `8 MiB`, memoria lineal perezosa hasta `64 MiB`, `1 000 ms` en `wasos_init`, `250 ms` por frame (SIMD 128-bit activo, 0 wakeups en reposo), VRAM `32 MiB`/sesión (`128 MiB` global), cómputo GPU `8` dispatches/frame (`256` wg/dim, `4 096` totales) y hasta `32` pestañas con presupuesto global (`512 MiB` RAM / `256 MiB` VRAM).
   - **Perfil pesado consentido (`AbiLimits::heavy_app_profile()`):** si una pestaña alcanza su cuota, la barra confiable ofrece diagnóstico claro (`AbiError::diagnostic_es`) y activación consentida por el usuario (`.wasm` hasta `32 MiB`, memoria lineal `256 MiB`–`1 GiB`, `5 000 ms` init / `1 000 ms` frame, VRAM `256 MiB`/sesión y `512 MiB` global, buffer `64 MiB`, cómputo GPU `64` dispatches/frame / `1 024` wg/dim / `65 536` totales).
4. **Recursos grandes (opcional)**. El [formato WASMAN01](../crates/wasos-protocol/src/manifest.rs) usa UTF-8, tabuladores entre campos y LF al final de cada fila. La cabecera contiene versión, número de recursos y título. Cada recurso declara nombre, URL del paquete, raíz BLAKE3 hexadecimal, tamaño en bytes y URL del índice. El [publicador de muestra](../crates/wasos-blocks/examples/player.rs) genera el paquete Bao, su índice y el manifiesto. El límite es de 16 recursos y 16 KiB de manifiesto.
5. **Elección del motor**. Puedes implementar la ABI directamente o usar [el SDK](../sdk/README.md). Comprueba las dependencias de tu motor para el destino Wasm con la [guía de compatibilidad](../sdk/COMPATIBILITY.md). La plantilla con `alloc` ofrece memoria dinámica. Las bibliotecas que dependen de ventanas, archivos o hilos del sistema necesitan adaptación.

---

## 5. Buenas prácticas y trampas reales (`wasos_v0` GPU / UI)

Estas reglas salen de apps reales en producción (`index-glass`, `voxel-world`, `player-3d`, `fluid-sim`, `stl-viewer`) y evitan fallos silenciosos:

1. **`nav_request` exige activación de usuario en el mismo frame.**
   En la pestaña enfocada, llama a `nav_request` al leer `MouseDown` o `KeyDown`. Un `MouseUp` aislado no concede activación. Navegación, selectores y portapapeles comparten una activación por frame. Sin ella, `nav_request` devuelve −4.
2. **Validación estricta de shaders WGSL (Naga).**
   El servidor GPU (`--gpu-child`) valida cada shader con Naga. Cualquier error (variable local sin inicializar, conversión implícita `i32`/`u32`/`f32`, o acceso indebido a un `uniform` desde un helper) hace que `gpu_create_shader` devuelva `<= 0` y el draw falle. Comprueba siempre que todos los handles (`shader`, `buffer`, `bind_group`, `pipeline`) sean `> 0` y **verifica visualmente en `wasos-app --desktop`** antes de publicar.
3. **Evita la doble corrección gamma en WGSL.**
   Al usar tone mapping ACES en el swapchain actual de `wgpu`, aplicar `pow(col, vec3(1.0 / 2.2))` completo lava los negros y apaga el neón. Usa salida lineal o un ajuste muy suave (`1.0 / 1.12`).
4. **Responsive y relación de aspecto siempre dinámicos.**
   No asumas `1280×720`. Procesa siempre `Resize` (`kind = 8, a = w, b = h`) y recalcula:
   - la relación de aspecto (`aspect = w / h`) de la cámara 3D o del vídeo,
   - la proyección de la UI y el hit-testing del puntero.
   - Si usas `input_poll`, recuerda que el botón del ratón llega en `ev[3]` (`0`=izq, `1`=medio, `2`=der).
5. **Compute shaders + Storage buffers para mundos interactivos ultraligeros.**
   Con `gpu_create_buffer(4 /* Storage */, ...)` y `gpu_create_compute_pipeline` puedes simular fluidos o mundos vóxel destruibles (`64×48×64` = `196 608` vóxeles, `16×12×16 = 3 072` workgroups `< 4 096` por frame) en **~45 KB**, sin mallas ni texturas externas. Si usas raymarching volumétrico dentro de un AABB, aplica decaimiento radial suave para no mostrar los bordes de la caja en el cielo.
6. **Efectos de fusión/sombra por tarjeta en GPU.**
   Si renderizas tarjetas 3D independientes con `SHADOW_PAD`, no evalúes `smin` contra los rectángulos 2D sin proyectar de las vecinas: el borde se recorta en arcos dentro del padding. Prefiere repulsión física suave, curvatura de malla (`6×4`) y refracción Glass-over-Glass muestreando el render target base.

---

## 6. Prompt listo para copiar y pegar (cualquier lenguaje)

```text
Crea una aplicación compatible con el navegador WasOS (ABI `wasos_v0`) en [LENGUAJE: Rust no_std / C / Zig / WAT].

Consulta docs/GUIA_APPS.md de la revisión objetivo de WasOS. Si trabajas fuera del repositorio, puedes leer https://raw.githubusercontent.com/theanibalos/wasos/main/docs/GUIA_APPS.md y fijar la misma revisión para el resto de archivos.

- Elige las capacidades que necesita la aplicación. Usa las firmas de la sección 2 y comprueba los tipos de punteros, longitudes e identificadores. Importa solo de wasos_v0, sin WASI ni env.
- Exporta memory, wasos_init(width: i32, height: i32) y wasos_frame(dt_ms: i32). Mantén fuera de init la red, los archivos, los recursos y el portapapeles.
- Elige tu motor y la representación de la escena. Si usas Rust, sdk/README.md incluye ejemplos independientes de Canvas, memoria dinámica y GPU en dos pasadas. Puedes implementar la ABI directamente.
- Adapta la imagen y la entrada al redimensionar. Tramita en el mismo frame las acciones que requieren un gesto. Distribuye el trabajo entre frames y respeta las cuotas del perfil predeterminado.
- Maneja la denegación de permisos, cancelación y ausencia de servicios opcionales. Libera los recursos adquiridos también si una operación falla a medias.
- Entrega el Wasm, el comando de compilación y el resultado de verificar sus imports y exports. Prueba la interacción principal y un caso adverso en WasOS. Identifica las pruebas que queden pendientes.

Objetivo de la aplicación: [DESCRIBE TU APP O JUEGO AQUÍ]
```
