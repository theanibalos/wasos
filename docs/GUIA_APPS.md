# Guía para crear apps en WasOS (`wasos_v0`)

> [!NOTE]
> Esta guía es para **quien crea y publica aplicaciones `.wasm`**. No necesitas compilar ni modificar el navegador WasOS. Si buscas compilar o publicar el **navegador/host**, consulta [DESARROLLO.md](DESARROLLO.md) y [PUBLICACION.md](PUBLICACION.md).

Una aplicación WasOS es **un único archivo `.wasm` sin WASI ni SDK obligatorio**. Puedes escribirla en Rust, C, Zig, AssemblyScript o WAT siempre que respete el contrato `wasos_v0`.

La fuente de verdad del validador está en [crates/wasos-worker/src/abi/validate.rs](../crates/wasos-worker/src/abi/validate.rs) y las demos de referencia en [examples/](../examples).

---

## 1. Contrato mínimo obligatorio

### Exports requeridos
| Export | Tipo | Descripción |
| --- | --- | --- |
| `memory` | `memory` | Memoria lineal perezosa del módulo (`64 MiB` por defecto; `256 MiB`–`1 GiB` con perfil pesado consentido, `RT02`) |
| `wasos_init` | `(i32, i32) -> ()` | Recibe `(width, height)`. **Provisional:** sin red, archivos, recursos ni portapapeles (timeout `1 000 ms` por defecto) |
| `wasos_frame` | `(i32) -> ()` | Recibe `dt_ms`. Se ejecuta en cada frame (tiempo real `epoch_interruption`: `250 ms`/frame por defecto + SIMD 128-bit, `RT01`) |

Export opcional:
- `wasos_on_demand () -> ()`: solo si la app no usa imports asíncronos y únicamente necesita redibujar tras eventos (ver [PERF01](evidence/PERF01.md)).

### Reglas clave
- **Sin WASI ambiental por defecto:** cualquier import fuera de `wasos_v0` o con firma distinta se rechaza antes de ejecutar (`AbiError::ForbiddenImport`). El shim opcional `wasi-lite` (`wasi_snapshot_preview1`, 8 funciones sin disco ni red, `WASI01`) está desactivado por defecto y solo se activa por pestaña bajo decisión explícita del host (`Ctrl+Shift+U`).
- **Memoria plana en RGBA little-endian:** cada píxel `u32` es `[R, G, B, A]` (`0xAA_BB_GG_RR`).
- **Atajos reservados por el navegador (con `Ctrl`):** `Ctrl+L` (URL), `Ctrl+R` (recargar), `Ctrl+H` (diálogo host), `Ctrl+T` (nueva pestaña), `Ctrl+D` (duplicar pestaña), `Ctrl+W` (cerrar pestaña), `Ctrl+1/2/3` (cambiar pestaña), `Ctrl+E` (selector de red `RED OK` / `LOCAL` / `ESTANCO`), `Ctrl+B` (segundo plano `PAUSA` / `FONDO`), `Ctrl+Shift+U` (toggle `wasi-lite` por pestaña), `Ctrl+Shift+X` (purgar caché AOT con modal de confirmación). `Esc` cierra la ventana (o libera `input_capture`). `F11` pantalla completa.

---

## 2. Imports permitidos (`wasos_v0`)

### Núcleo (presentación, entrada, tiempo, log, navegación)
| Función | Firma | Notas |
| --- | --- | --- |
| `surface_present` | `(ptr: i32, width: i32, height: i32) -> i32` | Envía un framebuffer RGBA |
| `input_poll` | `(out_ptr: i32) -> i32` | Escribe 16 bytes (`[kind, a, b, c]` `u32` LE). Devuelve `1` si hubo evento, `0` si no |
| `input_capture` | `(enable: i32) -> i32` | `1` activa modo relativo de ratón (`MouseDelta`), `0` libera. `Esc` o cambiar de pestaña/foco libera la captura |
| `gamepad_state` | `(pad: i32, out_ptr: i32) -> i32` | Escribe el estado instantáneo (24 bytes) del mando `0..=3`. Devuelve `1` si está conectado |
| `time_now_ms` | `() -> i64` | Reloj monotónico en ms |
| `log` | `(ptr: i32, len: i32) -> i32` | Log de diagnóstico UTF-8 |
| `nav_request` | `(ptr: i32, len: i32, mode: i32) -> i32` | Solicita navegar a URL (`mode = 0` push) |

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
- `gpu_create_texture(width: i32, height: i32, format: i32) -> i32` (`1`=Rgba8Unorm, `2`=R8Unorm)
- `gpu_write_texture(handle: i32, bytes_per_row: i32, ptr: i32, len: i32) -> i32`
- `gpu_create_render_target(width: i32, height: i32, format: i32) -> i32` (`1`=Rgba8Unorm, `2`=R8Unorm, `3`=Depth32Float)
- `gpu_create_bind_group(entries_ptr: i32, entry_count: i32) -> i32` (máx. 8 entradas)
- `gpu_create_bind_group_pipeline(shader: i32, layout: i32, flags: i32, bgs_ptr: i32, bg_count: i32) -> i32` (máx. 2 grupos)
- `gpu_create_compute_pipeline(shader: i32, entry_ptr: i32, entry_len: i32, bgs_ptr: i32, bg_count: i32) -> i32`
- `gpu_create_shader(ptr: i32, len: i32) -> i32`
- `gpu_create_pipeline(shader: i32, layout: i32, flags: i32) -> i32` (`flags`: bit `0` = `depth_test`, bit `1` = `cull_back`, bit `2` = `alpha_blend`, bit `3` = `line_list`; `GPU04`)
- `gpu_create_texture_pipeline(shader: i32, layout: i32, flags: i32, planes_ptr: i32, plane_count: i32) -> i32` (mismos `flags`)
- `gpu_submit(ptr: i32, len: i32) -> i32` (opcodes `0..=8`: `Clear`, `SetPipeline`, `SetVertexBuffer`, `SetUniformBuffer`, `SetIndexBuffer`, `Draw`, `DrawIndexed`, `SetScissorRect`; opcodes `9..=16` de `GP07`: `BeginRenderPassOffscreen`, `EndRenderPass`, `SetViewport`, `SetBindGroup`, `BeginComputePass`, `SetComputePipeline`, `DispatchWorkgroups`, `EndComputePass`)
- `gpu_destroy(handle: i32) -> i32`

### Audio, recursos verificados, red y media
- **Audio:** `audio_open(rate, ch, fmt, ring_bytes) -> i32`, `audio_write_pcm(id, ptr, len) -> i32`, `audio_clock_ms(id) -> i64`, `audio_close(id) -> i32`
- **Recursos (`.wasman`):** `resource_info(index, out_ptr) -> i32`, `resource_read_start(res_id, offset, len) -> i64`, `resource_read_poll(req_id, out_ptr, out_cap) -> i32`, `resource_read_cancel(req_id) -> i32`
- **Fetch/WS:** `fetch_start`, `fetch_poll`, `fetch_cancel`, `ws_open`, `ws_send`, `ws_recv`, `ws_close`
- **Media:** `media_open(source_handle) -> i64`, `media_info`, `media_set_paused`, `media_set_volume(handle, vol_permille) -> i32`, `media_video_planes(handle, out_ptr, out_cap) -> i32`, `media_seek`, `media_poll_frame`, `media_release_frame`, `media_close`
- **Servidor local loopback (`127.0.0.1`):** `local_listen(host_ptr, host_len, port) -> i64`, `local_accept(listener_id) -> i64`, `local_recv(conn_id, out_ptr, out_cap) -> i32`, `local_send(conn_id, ptr, len) -> i32`, `local_close_conn(conn_id) -> i32`, `local_close_listener(listener_id) -> i32` *(solo loopback y bajo consentimiento explícito del host)*

---

## 3. Cómo compilar y probar

### Rust (`#![no_std]`)
```sh
rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib \
    -C opt-level=s -C panic=abort -C strip=symbols main.rs -o app.wasm
```

### C (con Clang/LLD)
```sh
clang --target=wasm32 -O2 -nostdlib \
    -Wl,--no-entry -Wl,--export=memory -Wl,--export=wasos_init -Wl,--export=wasos_frame \
    -Wl,--allow-undefined -o app.wasm main.c
```

### Zig
```sh
zig build-exe -target wasm32-freestanding -O ReleaseSmall -fno-entry \
    --export=wasos_init --export=wasos_frame main.zig -femit-bin=app.wasm
```

### Ejecutar en WasOS

Abre WasOS y arrastra `app.wasm` desde el gestor de archivos hasta la ventana. La aplicación se abre en una pestaña nueva. Para un módulo autocontenido basta el archivo compilado.

Si quieres probar la carga progresiva con `resource_*`, sirve el módulo junto a `app.wasm.wasman` y los recursos que describe. Arrastrar el módulo solo carga el binario. Abre la URL del módulo en WasOS. Para el laboratorio local, copia los archivos a las rutas que sirve Nginx y ejecuta desde la raíz del repositorio:

```sh
./dev lab
./dev run http://localhost:8080/app.wasm
```

---

## 4. Cómo publicar tu app `.wasm`

1. **Alojamiento HTTPS:** sirve `app.wasm` por HTTPS con `Content-Type: application/wasm` (para pruebas locales vale `http://localhost:8080/`).
2. **Sin WASI ni scripts de build:** sube únicamente el artefacto `.wasm` compilado; el navegador no ejecuta `build.rs`, JavaScript ni instaladores.
3. **Respeta las cuotas modernas vigentes (`RT01` / `RT02` / `AOT01`–`AOT02` / `GP06`–`GP08`):**
   - **Perfil por defecto (`AbiLimits::default()`):** `.wasm` hasta `8 MiB`, memoria lineal perezosa hasta `64 MiB`, `1 000 ms` en `wasos_init`, `250 ms` por frame (SIMD 128-bit activo, 0 wakeups en reposo), VRAM `32 MiB`/sesión (`128 MiB` global), cómputo GPU `8` dispatches/frame (`256` wg/dim, `4 096` totales) y hasta `32` pestañas con presupuesto global (`512 MiB` RAM / `256 MiB` VRAM).
   - **Perfil pesado consentido (`AbiLimits::heavy_app_profile()`):** si una pestaña alcanza su cuota, la barra confiable ofrece diagnóstico claro (`AbiError::diagnostic_es`) y activación consentida por el usuario (`.wasm` hasta `32 MiB`, memoria lineal `256 MiB`–`1 GiB`, `5 000 ms` init / `1 000 ms` frame, VRAM `256 MiB`/sesión y `512 MiB` global, buffer `64 MiB`, cómputo GPU `64` dispatches/frame / `1 024` wg/dim / `65 536` totales).
4. **Recursos grandes (opcional):** si tu app necesita datos externos mayores, publícalos mediante manifiesto `.wasman` con bloques verificados por SHA-256.
5. **Libertad de arquitectura y SDK opcional (`wasos-sdk`):** WasOS no impone ningún toolkit gráfico. Usa [sdk/README.md](../sdk/README.md), [sdk/AGENTS.md](../sdk/AGENTS.md), la plantilla sin heap [sdk/template/](../sdk/template/src/lib.rs) o la plantilla opcional **`no_std + alloc`** [sdk/template-alloc/](../sdk/template-alloc/src/lib.rs) (`use_default_allocator!()` + `Canvas::copy_within`/`scroll_y`) para portar crates existentes como `egui`, SQLite o kernels geométricos sin WASI. Para UI basada en `egui`, tienes además la referencia `examples/egui_demo/egui_wasos.rs`.

---

## 5. Buenas prácticas y trampas reales (`wasos_v0` GPU / UI)

Estas reglas salen de apps reales en producción (`index-glass`, `voxel-world`, `player-3d`, `fluid-sim`, `stl-viewer`) y evitan fallos silenciosos:

1. **`nav_request` exige activación de usuario en el mismo frame.**
   Si difieres la navegación esperando una animación o temporizador, el host **descarta la solicitud en silencio**. Lanza `nav_request` directamente al procesar el evento `MouseDown`/`MouseUp` o `KeyDown` (`Enter`/`Espacio`).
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

Reglas estrictas:
- Debe compilar a un único archivo `.wasm` sin WASI ni imports de `env`.
- Solo puede importar funciones del módulo `wasos_v0` con estas firmas exactas:
  - surface_present(ptr: i32, width: i32, height: i32) -> i32
  - input_poll(out_ptr: i32) -> i32   // llena 16 bytes u32 LE: [kind, a, b, c]. 1=evento, 0=vacío
  - time_now_ms() -> i64
  - log(ptr: i32, len: i32) -> i32
  - nav_request(ptr: i32, len: i32, mode: i32) -> i32   // llamar en el mismo frame del clic/tecla
  (Si necesita archivos: fs_pick_open(rights: i32) -> i64 [0=pendiente, >0=handle, -9=sin gesto], fs_pick_poll() -> i64, fs_read(h, off, ptr, cap) -> i32, fs_write(h, ptr, len) -> i32, fs_close(h) -> i32.)
  (Si necesita portapapeles: clipboard_read(ptr, cap) -> i32, clipboard_write(ptr, len) -> i32.)
  (Si necesita storage: storage_get(kp, kl, op, oc) -> i32, storage_set(kp, kl, vp, vl) -> i32, storage_delete(kp, kl) -> i32.)
  (Si usa GPU Vulkan/wgpu: gpu_create_buffer(usage, size), gpu_write_buffer, gpu_create_shader, gpu_create_bind_group, gpu_create_bind_group_pipeline, gpu_create_compute_pipeline, gpu_submit, gpu_destroy.)
- Debe exportar:
  - `memory` (<= 64 MiB por defecto; hasta 256 MiB–1 GiB con perfil pesado consentido)
  - `wasos_init(width: i32, height: i32)` (no usar red/archivos/portapapeles aquí; timeout 1 000 ms)
  - `wasos_frame(dt_ms: i32)` (tiempo real con `epoch_interruption`: 250 ms/frame y SIMD 128-bit activo)
- Sin toolkit gráfico impuesto: puedes usar `Canvas` (con `copy_within`/`scroll_y`), `gpu_*` (WGSL/wgpu con depth buffer, compute shaders y storage buffers; comprobar siempre handles > 0 y evitar doble gamma en swapchain sRGB) o tu propia librería con `no_std + alloc` (`sdk/template-alloc/`).
- El framebuffer es RGBA little-endian (u32 = [R, G, B, A]).
- Eventos de input_poll: 1=KeyDown, 2=KeyUp, 3=MouseMove, 4=MouseDown (c=botón 0/1/2), 5=MouseUp (c=botón), 6=Text (c=Unicode char), 7=Wheel (a=i32 delta), 8=Resize (a=w, b=h), 13=MouseDelta.
- Haz la app responsive manejando siempre Resize (aspecto, cámara y hit-testing del puntero).
- Teclas útiles en KeyDown: 1=Izq/A, 2=Der/D, 3=Arriba/W, 4=Abajo/S, 8=Backspace, 13=Enter, 32=Espacio.
- Atajos del navegador usan Ctrl (Ctrl+L/R/H/T/W/1/2/3), no teclas solas.
- Incluye el comando exacto para compilar el `.wasm` y verifica que no tenga imports fuera de `wasos_v0`.

Objetivo de la aplicación: [DESCRIBE TU APP O JUEGO AQUÍ]
```
