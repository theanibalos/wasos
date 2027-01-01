# Instrucciones para crear apps con `wasos-sdk` (`wasos_v1`)

Este archivo es autocontenido: contiene todo lo necesario para que una persona o un agente de IA desarrolle una aplicación `.wasm` válida para WasOS usando únicamente esta carpeta `sdk/` (sin necesitar el código fuente del navegador).

## 1. Contrato mínimo y reglas estrictas

- **Plantillas sin WASI, `env` ni `std`.** Para portar código existente, consulta [COMPATIBILITY.md](COMPATIBILITY.md). Comprueba las dependencias transitivas antes de elegir plantilla o adaptar un toolkit gráfico.
- **Monohilo por defecto.** Solo si el host autoriza el perfil pesado, usa [template-threads](template-threads/README.md) con la feature `threads`. No actives atomics en las plantillas estándar.
- **Sin `unsafe` ni `extern "C"` en la app:** implementa el trait `wasos_sdk::App` y exporta con `wasos_sdk::export_app!(MiApp, MiApp::new());`.
  - Si la app solo usa `surface_present`, `input_poll`, `input_capture` y `nav_request` (sin imports asíncronos ni red/archivos/media), puedes añadir `, on_demand` para exportar `wasos_on_demand()`.
- **Exports obligatorios en el `.wasm` resultante:**
  - `memory` (memoria lineal perezosa)
  - `wasos_init(width: i32, height: i32) -> ()` — **provisional:** no hagas llamadas de red, archivos, recursos ni portapapeles aquí.
  - `wasos_frame(dt_ms: i32) -> ()` — bucle por frame.
- **Formato de píxeles:** RGBA little-endian (`u32::from_le_bytes([r, g, b, a])`, helper `wasos_sdk::rgba`).

## 2. Cuotas vigentes, tiempo real y diagnóstico (`RT01` / `RT02` / `AOT01`–`AOT02` / `GP06`–`GP08` / `WASI01`)

El runtime usa interrupción por tiempo real (`epoch_interruption` con SIMD 128-bit activo y **0 wakeups en reposo**) en lugar de cortar por fuel bajo, asignación física perezosa de páginas y caché AOT verificada con entrega *zero-copy* por `memfd` sellado (`AOT02`). El shim opcional `wasi-lite` (`WASI01`, 8 funciones sin disco ni red) está **desactivado por defecto** y solo se activa por pestaña bajo decisión explícita del host (`Ctrl+Shift+U`). Cuando una pestaña supera su cuota, el host muestra un diagnóstico claro (`AbiError::diagnostic_es`) y permite activar el perfil pesado mediante **consentimiento explícito del usuario** desde la barra confiable.

| Límite | `AbiLimits::default()` *(por defecto)* | `AbiLimits::heavy_app_profile()` *(consentido por usuario)* |
| --- | --- | --- |
| Tamaño `.wasm` | **8 MiB** (`8_388_608` B) | **32 MiB** (`33_554_432` B) |
| Memoria lineal (perezosa) | **64 MiB** (`67_108_864` B) | **256 MiB** *(ampliable por host hasta **1 GiB**)* |
| Tiempo `wasos_init` | **1 000 ms** *(SIMD 128-bit)* | **5 000 ms** *(SIMD 128-bit)* |
| Tiempo `wasos_frame` | **250 ms** *(SIMD 128-bit)* | **1 000 ms** *(SIMD 128-bit)* |
| Superficie máx. | `1920 × 1080` | `1920 × 1080` |
| VRAM por sesión / global | **32 MiB** / **128 MiB** *(buffer `16 MiB`)* | **256 MiB** / **512 MiB** *(buffer `64 MiB`)* |
| Cómputo GPU (`GP08`) | **8** dispatches/frame · **256** wg/dim · **4 096** totales | **64** dispatches/frame · **1 024** wg/dim · **65 536** totales |
| Buffers / shaders / pipelines | `64` / `16` / `16` | `256` / `64` / `64` |
| Pestañas simultáneas | **32** *(presupuesto global `512 MiB` RAM / `256 MiB` VRAM)* | Mismo presupuesto global; suspensión automática `[Z]` de inactivas más antiguas (respeta activa y `[FONDO]`) |

### Heap opcional (`no_std + alloc`) sin WASI

Para bibliotecas Rust que necesitan `Vec`, `String` o `Box` sin WASI ni `std`, sigue estos pasos.

- Usa `wasos_sdk::use_default_allocator!();` en la raíz de tu app (ver **`sdk/template-alloc/`**).
- Respaldado por `wasos_sdk::heap::WasmLinearAllocator` (`FreeListHeap` con coalescencia de bloques vecinos y crecimiento en páginas de 64 KiB vía `memory.grow`).
- Si una asignación desbocada supera `AbiLimits::max_memory_bytes`, `memory.grow` falla, `GlobalAlloc::alloc` devuelve nulo y el trap `unreachable()` contiene el OOM dentro de la pestaña sin afectar al host ni a otras pestañas.

### Helpers rápidos de `Canvas` y GPU 3D

Elige el motor según la aplicación. La [plantilla GPU](template-gpu/src/lib.rs) muestra dos pasadas independientes de cualquier toolkit. `gpu::write_f32(handle, offset_bytes, values)` acepta una porción de `f32` para vértices o uniformes. El desplazamiento se expresa en bytes. Respeta la alineación y el relleno de WGSL. Comprueba cada booleano de `CommandBuffer` antes de enviar la lista.

- **`Canvas`:** además de `clear`, `set_pixel` y `fill_rect`, dispone de `draw_text(x, y, text, scale, color)` y `Canvas::text_width(text, scale)` (fuente bitmap 3×5 sin heap; soporta `\n`, `A-Z`, `0-9`, `: - + . ! / _ % ?`), `copy_within` (copia interna con soporte de solapamiento vertical y horizontal sin heap), `scroll_y`, `blit_row`, `get_pixel`, `pixels` y `pixels_mut`.
- **`gpu` (`GP07`):** además de los pipelines gráficos clásicos, dispone de `BufferUsage::Storage`, `TextureFormat::Depth32Float`, `BindEntryKind` / `BindGroupEntry`, `create_render_target`, `create_bind_group`, `create_bind_group_pipeline`, `create_compute_pipeline` y los comandos `CommandBuffer::{begin_render_pass_offscreen, end_render_pass, set_viewport, set_bind_group, begin_compute_pass, set_compute_pipeline, dispatch_workgroups, end_compute_pass}` (con validación Naga y `CompareFunction::LessEqual` para aristas CAD coplanares sin *z-fighting*).

## 3. Mapa completo de la ABI `wasos_v1` (histórico: `wasos_v0` tenía 83 imports)

La ABI tiene 20 imports estándar y 2 opcionales de hilos, 22 en total. El SDK agrupa las operaciones de la tabla mediante estos imports. Usa `threads::parallel` para el cálculo auxiliar bajo el perfil pesado.

| Módulo `wasos_sdk` | Operaciones (antes `wasos_v0`) | Total | Notas |
| --- | --- | --- | --- |
| Raíz | `surface_present`, `time_now_ms`, `random_get`, `log`, `nav_request` | 5 | Helpers: `App`, `export_app!`, `use_default_allocator!`, `Canvas` (`draw_text`, `text_width`, `copy_within`, `scroll_y`, `blit_row`), `rgba`, `heap`; `random_get` CSPRNG (máx. 64 KiB) |
| `input` | `input_poll`, `input_capture`, `gamepad_state` | 3 | `input::poll() -> Option<Event>`, `input::capture(enable)`, `input::gamepad_state(pad)` |
| `gpu` | `gpu_create_buffer`, `gpu_write_buffer`, `gpu_read_buffer`, `gpu_upload_from_file`, `gpu_create_texture`, `gpu_write_texture`, `gpu_write_texture_region`, `gpu_copy_buffer`, `gpu_copy_texture`, `gpu_create_texture_pipeline`, `gpu_create_render_target`, `gpu_create_bind_group`, `gpu_create_bind_group_pipeline`, `gpu_create_compute_pipeline`, `gpu_create_shader`, `gpu_create_pipeline`, `gpu_submit`, `gpu_caps`, `gpu_submit_tracked`, `gpu_poll_ticket`, `gpu_read_start`, `gpu_read_texture_start`, `gpu_read_poll`, `gpu_read_take`, `gpu_read_cancel`, `gpu_destroy` | 26 | Vulkan/wgpu + WGSL en `--gpu-child` confinado; batch `0x82`, `Draw`/`DrawIndexed` con instancing `count \| (instances << 24)` (`GW06`), readback acotado `gpu_read_buffer` (`CMP01`, `<= 4 MiB`), carga directa `gpu_upload_from_file` (`CMP02`, `<= 16 MiB`/bloque), `gpu_caps` (`136 B`), tickets/lecturas asíncronas (`GQ01`–`GQ13`) y cómputo WGSL |
| `resources` | `resource_info`, `resource_read_start`, `resource_read_poll`, `resource_read_cancel` | 4 | Recursos grandes verificados con manifiesto `.wasman` |
| `audio` | `audio_open`, `audio_write_pcm`, `audio_clock_ms`, `audio_close` | 4 | Salida PCM aislada por sesión |
| `net` | `fetch_start`, `fetch_poll`, `fetch_cancel`, `ws_open`, `ws_send`, `ws_recv`, `ws_close` | 7 | HTTP/HTTPS y WebSocket autorizados por el host |
| `fs` (archivos) | `fs_pick_open`, `fs_pick_poll`, `fs_pick_cancel`, `fs_read`, `fs_write`, `fs_close` | 6 | Requieren gesto de usuario |
| `fs` (directorios) | `fs_dir_pick_open`, `fs_dir_pick_poll`, `fs_dir_pick_cancel`, `fs_dir_list`, `fs_dir_open_file`, `fs_dir_close` | 6 | Tipos: `DirHandle`, `DirPickStatus`; `dir_open_file` devuelve `Result<FileHandle, i64>` |
| `clipboard` | `clipboard_read`, `clipboard_write` | 2 | UTF-8 acotado (`64 KiB`), con foco y gesto |
| `media` | `media_open`, `media_open_url`, `media_decode_image`, `media_info`, `media_set_paused`, `media_set_volume`, `media_video_planes`, `media_seek`, `media_poll_frame`, `media_release_frame`, `media_close` | 11 | Decodificación aislada en subproceso (`MP4`, `WebM/Matroska`, `MP3`, `H.264`, `HEVC`, `VP9`, `AV1`, `AAC`, `Opus`, fallback `libswscale` 10-bit), streaming por rangos del mismo origen y decodificación asíncrona de `JPEG`/`WebP` a `RGBA8` |
| `storage` | `storage_get`, `storage_set`, `storage_delete` | 3 | Clave-valor aislado por origen |
| `local` | `local_listen`, `local_accept`, `local_recv`, `local_send`, `local_close_conn`, `local_close_listener` | 6 | TCP loopback (`127.0.0.1`) bajo consentimiento del host |

## 4. Eventos de `input::poll()`, teclas y atajos reservados

Para conservar scancode, modificadores y botón físico, usa `input::poll_raw()` en lugar de `input::poll()`. Ambas funciones consumen eventos de la misma cola.

### Eventos (`wasos_sdk::input::Event`)
| `kind` | Variante | Campos (`a`, `b`, `c`) |
| --- | --- | --- |
| `1` | `KeyDown(code)` | `a`: código de tecla |
| `2` | `KeyUp(code)` | `a`: código de tecla |
| `3` | `MouseMove { x, y }` | `a=x`, `b=y` |
| `4` | `MouseDown { x, y }` | `a=x`, `b=y` |
| `5` | `MouseUp { x, y }` | `a=x`, `b=y` |
| `6` | `Text(char)` | `c`: codepoint Unicode |
| `7` | `Wheel(delta)` | `a`: delta `i32` |
| `8` | `Resize { width, height }` | `a=width`, `b=height` |
| `9` | `ImePreedit { cursor_bytes, char_index, ch }` | `a=cursor_bytes`, `b=char_index`, `c=codepoint` |
| `10` | `ImeCancel` | — |
| `11` | `GamepadButton { index, button, state }` | `a=mando`, `b=botón`, `c=estado` |
| `12` | `GamepadAxis { index, axis, value }` | `a=mando`, `b=eje`, `c=-1000..=1000` |
| `13` | `MouseDelta { dx, dy }` | `a=dx (i32)`, `b=dy (i32)` |

### Códigos de tecla útiles (`KeyDown` / `KeyUp`)
- `1` = Izquierda / `A`
- `2` = Derecha / `D`
- `3` = Arriba / `W`
- `4` = Abajo / `S`
- `8` = Backspace
- `13` = Enter
- `32` = Espacio
- ASCII en minúscula para teclas de letra (`c`, `e`, `m`, `o`, `p`, `t`, `v`, ...)

### Atajos reservados por el navegador
No dependas de estos atajos dentro de la app porque el host los intercepta:
- `Ctrl+L` (barra de URL), `Ctrl+R` (recargar), `Ctrl+H` (diálogo del host)
- `Ctrl+T` (nueva pestaña), `Ctrl+D` (duplicar pestaña), `Ctrl+W` (cerrar pestaña), `Ctrl+1`/`2`/`3` (cambiar pestaña)
- `Ctrl+E` (selector de red), `Ctrl+B` (política de segundo plano)
- `Ctrl+Shift+U` (toggle `wasi-lite` por pestaña), `Ctrl+Shift+X` (purgar caché AOT con modal de confirmación), `Ctrl+Shift+G` (toggle `Perfil GPU Compute` dinámico por pestaña)
- `F11` (pantalla completa), `Esc` (cerrar ventana)

## 5. Códigos de retorno y error frecuentes

Consulta [el resultado específico de cada función](FUNCIONES.md). Los códigos dependen del servicio. Para `resources::info` reserva al menos 16 bytes. En `media::set_volume` usa 0–100.

| Código | Significado habitual |
| --- | --- |
| `0` | En `fs_pick_*` / `fs_dir_pick_*`: operación pendiente (volver a hacer poll en el siguiente frame) |
| `> 0` | En `pick_*` / `dir_open_file` / `local_listen` / `local_accept`: handle válido listo para usar |
| `-5` | Operación prohibida / no autorizada por la política del host |
| `-7` | Generación obsoleta (recurso o handle ya reemplazado/cerrado) |
| `-8` | Operación cancelada por el usuario o por el host |
| `-9` | En selectores y portapapeles se requiere `MouseDown` o `KeyDown` |
| `-12` | Handle o conexión cerrada |
| `-13` | Consentimiento explícito del host requerido (p. ej. `local::listen`) |

## 6. Compilar, verificar y probar

```sh
# 1. Instalar target wasm32 (solo una vez)
rustup target add wasm32-unknown-unknown

# 2. Formatear y ejecutar pruebas host del SDK
cargo fmt --manifest-path sdk/Cargo.toml --all
cargo test --manifest-path sdk/Cargo.toml -p wasos-sdk --locked

# 3. Compilar la app en release (.wasm monohilo)
cargo build --manifest-path sdk/Cargo.toml --target wasm32-unknown-unknown --release
```

Artefactos generados:
```text
sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm
sdk/target/wasm32-unknown-unknown/release/wasos_template_alloc.wasm
sdk/target/wasm32-unknown-unknown/release/wasos_template_gpu.wasm
```

## Probar en WasOS

Antes de arrastrar al escritorio, valida ABI, `wasos_init`, primeros frames, logs y uso GPU en menos de un segundo:

```sh
./target/wasos-desktop --check ruta/a/tu_app.wasm --frames 5
./target/wasos-desktop --check ruta/a/tu_app.wasm --frames 5 --compute
```

Abre WasOS y arrastra cualquiera de los tres archivos `.wasm` desde el gestor de archivos hasta la ventana. Cada aplicación se abre en una pestaña nueva. Puedes probar las plantillas directamente desde el directorio de compilación, sin copiar los archivos a `www/` ni iniciar Nginx.

Si tu aplicación carga recursos progresivamente mediante `.wasman`, abre la URL del módulo en un servidor que publique también el manifiesto y los recursos. Consulta la [guía de aplicaciones](../docs/GUIA_APPS.md).

## 7. Trampas críticas en apps GPU, navegación y responsive

- En la pestaña enfocada, llama a `nav_request` al leer `MouseDown` o `KeyDown`. Un `MouseUp` aislado no concede activación. Navegación, selectores y portapapeles comparten una activación por frame. Sin ella, `nav_request` devuelve −4.
- **Shaders WGSL y Naga:** inicializa siempre variables locales, evita conversiones implícitas y comprueba que todos los handles (`shader`, `buffer`, `bind_group`, `pipeline`) sean `> 0`. `--gpu-child` valida con Naga y no emite error visible en pantalla si falla.
- **No doble gamma:** en swapchains sRGB evita aplicar `pow(col, 1/2.2)` completo tras tone mapping ACES (lava negros y neón). Usa lineal o `~1.0/1.12`.
- **Responsive obligatorio:** actualiza tamaño, aspecto de cámara/vídeo y hit-testing en `Event::Resize` (`kind = 8`). Para distinguir clic izquierdo/medio/derecho usa `input::poll_raw()` y lee `c` (`0`/`1`/`2`).
- **Evitar `.data` llena de ceros (`.bss` vs `.data`):** `export_app!` guarda todo el `struct` de la app en un único `static`. Si mezclas un buffer grande inicializado a `0` (`fb: [0; W * H]`) con cualquier campo no-cero en `const fn new()`, LLVM vuelca **todo** el array en la sección `.data` del `.wasm` (p. ej. `1.2 MiB` de ceros para `640×480` en vez de `~8 KiB`). Inicializa `new()` **todo a cero** y asigna los valores iniciales en `App::init` (o usa `use_default_allocator!()` + `Vec` como en `sdk/template-alloc/`).
- **Compute + Storage (`GP07` / `CMP01`–`CMP04`):** una grilla `64×48×64` con workgroups `4×4×4` equivale a `3 072` workgroups (cabe en el límite por defecto de `4 096`/frame). En niebla volumétrica dentro de un AABB usa decaimiento radial suave para ocultar los bordes de la caja. Con **`Ctrl+Shift+G`** (o desde el popover `Ctrl+I`) el usuario activa el **Perfil GPU Compute** dinámico (`85%` de la VRAM física detectada, mínimo `512 MiB`/sesión, respaldo estático `16 GiB`/sesión y `24 GiB` global en 64-bit si no se detecta VRAM, `256 MiB`/buffer, `256` dispatches/frame). Mantén cada buffer `storage` en `<= 120 MiB` para respetar `max_storage_buffer_binding_size = 128 MiB` de `wgpu::Limits::default()`.
- **Carga cooperativa (`< 250 ms/frame`):** nunca reserves decenas de buffers grandes ni compiles 10+ pipelines WGSL dentro de un mismo `wasos_frame` ni en `wasos_init`. Divide la inicialización en una máquina de estados (p. ej. 1 slab/frame, 1 pipeline/frame, subida `gpu_upload_from_file` por bloques de `16 MiB`/frame).
- **Formato GPU `0x82` e instancing (`GW06`):** si empaquetas lotes GPU a mano (sin `wasos_sdk::gpu::CommandBuffer`), usa cabecera `[0x82, payload_len_lo, payload_len_hi]` y codifica `count | (instances << 24)` en `Draw` (`6`) / `DrawIndexed` (`7`).
- **`fs_pick_open` puede ser síncrono o asíncrono:** si devuelve `> 0`, ya es un `FileHandle` listo para usar; solo si devuelve `0` debes sondear `fs_pick_poll()`.
- **`Event::Text` usa el campo `c`:** el codepoint Unicode viene en `c` (`bytes[12..16]`), no en `a`. Si usas `wasos_sdk::input::poll()`, el SDK ya lo decodifica correctamente.

## 8. Checklist antes de entregar una app

- [ ] No contiene `extern "C"`, `unsafe`, WASI ni imports fuera de `wasos_v1`.
- [ ] No realiza red, archivos, recursos ni portapapeles dentro de `App::init`.
- [ ] `nav_request` se invoca en el mismo frame del gesto de usuario.
- [ ] Maneja `Event::Resize` para aspecto, layout y hit-testing del puntero.
- [ ] Si usa GPU/WGSL, comprueba handles `> 0`, divide cargas grandes en varios frames y ha sido verificada con `wasos-desktop --check app.wasm`.
- [ ] Compila limpio con `cargo build --manifest-path sdk/Cargo.toml --target wasm32-unknown-unknown --release`.
- [ ] `const fn new()` queda todo en ceros (o los buffers grandes viven en `Vec`) para no inflar la sección `.data` del `.wasm`.
- [ ] Tamaño `.wasm <= 8 MiB` y memoria lineal `<= 64 MiB` (para funcionar con `AbiLimits::default()`; o documentar si requiere perfil pesado consentido).
