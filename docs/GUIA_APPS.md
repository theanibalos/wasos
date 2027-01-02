# Crear y publicar aplicaciones para WasOS (`wasos_v1`)

**[Empieza con un botón interactivo](../sdk/GUIA.md)** · [Eventos del host](../sdk/GUIA.md#eventos) · [WebGPU y cómputo](../sdk/GUIA.md#gpu) · [Buscar una función de Rust](../sdk/FUNCIONES.md)

Si ya tienes una app, ve a [compilar y probar](#3-compila-y-prueba) o [publicar por HTTPS](#4-publica-y-comprueba-la-url). La sección 2 y la [especificación ABI v1](ABI_V1.md) son la referencia de bajo nivel para implementar las llamadas desde cualquier lenguaje.

> [!NOTE]
> Esta guía es para **quien crea y publica aplicaciones `.wasm`**. No necesitas compilar ni modificar el navegador WasOS. Si buscas compilar o publicar el **navegador/host**, consulta [DESARROLLO.md](DESARROLLO.md) y [PUBLICACION.md](PUBLICACION.md).

Una aplicación WasOS es **un único archivo `.wasm` sin WASI ni SDK obligatorio**. Puedes escribirla en Rust, C, Zig, AssemblyScript o WAT siempre que respete el contrato `wasos_v1`.

La fuente de verdad es el [contrato ABI v1](ABI_V1.md), el [validador](../crates/wasos-worker/src/abi/v1/mod.rs) y las demos de referencia en [examples/](../examples).

---

## Tu primera aplicación publicada

Vas a crear **Cuadrado**, una aplicación que dibuja un cuadrado de 40 × 40 píxeles. Al hacer clic cambia de posición y de color. Al final podrás compartir una URL que se abre en WasOS.

### 1. Descarga y prepara el entorno

En Linux x86_64 instala [Rust con rustup](https://rustup.rs/). Usa una revisión del repositorio que implemente `wasos_v1`. Los tags publicados hasta `v0.2.12-beta` usan `wasos_v0` y no ejecutan estos módulos. Necesitas un host v1 compatible de la misma revisión para probarlos; si no tienes uno compilado, consulta [Desarrollo](DESARROLLO.md).

El SDK no necesita compilar el host: copia o descarga `sdk/` y `crates/wasos-abi/` de la misma revisión, conservando ambas rutas relativas y las licencias. No descargues el SDK antiguo de una release v0. En el repositorio ya tienes esas carpetas. Sitúate en la carpeta que las contiene.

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

**Diagnóstico opcional.** Si has construido el escritorio v1 de esta misma revisión, ejecuta el binario directamente con los auxiliares a su lado. Usa este diagnóstico solo con tu propio módulo de prueba, ya que ejecuta la aplicación.

```sh
./target/wasos-desktop --check public/cuadrado.wasm --frames 5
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
- **Sin WASI ambiental por defecto:** cualquier import fuera de `wasos_v1` o con firma distinta se rechaza antes de ejecutar (`AbiError::ForbiddenImport`). El shim opcional `wasi-lite` (`wasi_snapshot_preview1`, 8 funciones sin disco ni red, `WASI01`) está desactivado por defecto y solo se activa por pestaña bajo decisión explícita del host (`Ctrl+Shift+U`).
- **Memoria plana en RGBA little-endian:** cada píxel `u32` es `[R, G, B, A]` (`0xAA_BB_GG_RR`).
- **Atajos reservados por el navegador (con `Ctrl`):** `Ctrl+L` (URL), `Ctrl+R` (recargar), `Ctrl+H` (diálogo host), `Ctrl+T` (nueva pestaña), `Ctrl+D` (duplicar pestaña), `Ctrl+W` (cerrar pestaña), `Ctrl+1/2/3` (cambiar pestaña), `Ctrl+E` (selector de red `RED OK` / `LOCAL` / `ESTANCO`), `Ctrl+B` (segundo plano `PAUSA` / `FONDO`), `Ctrl+Shift+U` (toggle `wasi-lite` por pestaña), `Ctrl+Shift+X` (purgar caché AOT con modal de confirmación). `Esc` cierra la ventana (o libera `input_capture`). `F11` pantalla completa.

---

## 2. Imports permitidos (`wasos_v1`)

Hay **20 imports estándar y 2 opcionales de hilos (22 en total)**. Estos son los nombres y firmas reales del módulo `wasos_v1`; las operaciones de alto nivel como `fs::read` y `net::fetch_start` del SDK ya no se importan individualmente.

| Grupo | Import | Firma |
| --- | --- | --- |
| Cola | `io_submit` | `(i32, i32) -> i32` |
| Cola | `io_poll` | `(i32, i32) -> i32` |
| Cola | `io_cancel` | `(i64) -> i32` |
| Recursos | `handle_close` | `(i64) -> i32` |
| Núcleo | `surface_present` | `(i32, i32, i32) -> i32` |
| Núcleo | `input_poll` | `(i32) -> i32` |
| Núcleo | `input_capture` | `(i32) -> i32` |
| Núcleo | `gamepad_state` | `(i32, i32) -> i32` |
| Núcleo | `time_now_ms` | `() -> i64` |
| Núcleo | `random_get` | `(i32, i32) -> i32` |
| Núcleo | `log` | `(i32, i32) -> i32` |
| Núcleo | `nav_request` | `(i32, i32, i32) -> i32` |
| GPU | `gpu_caps` | `(i32, i32) -> i32` |
| GPU | `gpu_create` | `(i32, i32, i32) -> i64` |
| GPU | `gpu_write` | `(i64, i64, i32, i32, i32, i32) -> i32` |
| GPU | `gpu_copy` | `(i64, i64, i32, i32) -> i32` |
| GPU | `gpu_submit` | `(i32, i32, i32) -> i64` |
| Audio | `audio_write_pcm` | `(i64, i32, i32) -> i32` |
| Audio | `audio_clock_ms` | `(i64) -> i64` |
| Medios | `media_ctrl` | `(i64, i32, i64, i32, i32) -> i32` |
| Hilos opcionales | `thread_spawn` | `(i32) -> i32` |
| Hilos opcionales | `thread_join` | `(i32) -> i32` |

En la [especificación ABI v1](ABI_V1.md) están los layouts binarios de `SqEntry` (64 B) y `CqEntry` (32 B), los opcodes, códigos de estado y el flujo de solicitudes. Para GPU consulta el [contrato portable](abi/wasos_v1_gpu.json). Para Rust usa la [referencia del SDK](../sdk/FUNCIONES.md); sus wrappers y sus firmas pueden ser distintas de los imports. Los hilos requieren memoria compartida y perfil autorizado.

**Flujo de E/S:** prepara el descriptor en memoria lineal, con identificador de solicitud propio, campos reservados en cero y buffers de salida válidos hasta la finalización; envía con `io_submit`; recoge con `io_poll` y correlaciona `req_id`, nunca por orden de llegada. Comprueba `status` antes de `value` o los datos. Cancela con `io_cancel` y cierra handles con `handle_close`. No mezcles wrappers que consumen la CQ con un despachador propio sin coordinar la lectura de completions.

**Núcleo:** `surface_present` acepta RGBA LE; `input_poll` escribe 16 bytes (cuatro `u32` LE), `gamepad_state` escribe 24 bytes, `random_get` devuelve los bytes escritos, `log` y `nav_request` devuelven 0 si se aceptan. `nav_request` requiere gesto de usuario; `-2` significa permiso denegado.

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

### GPU y operaciones de alto nivel

El SDK ofrece Canvas, shaders WGSL y `wgpu-wasos` para el subconjunto gráfico soportado. Para cómputo usa `gpu::create_compute_pipeline`; la creación, escritura, copia y envío se traducen a los cinco imports GPU. El protocolo de comandos sigue siendo `0x82` (cabecera de tres bytes y cuerpo acotado, ver el [JSON](abi/wasos_v1_gpu.json)). Un handle del host en la ABI es `i64`; algunos wrappers GPU ofrecen identificadores `i32` de compatibilidad de la API Rust. No confundirlos con las firmas Wasm.

La migración v1 retiró los imports individuales de archivos, almacenamiento, red, recursos, audio, medios y servidor local. Usa los wrappers del SDK (que registran buffers de salida en la SQ y correlacionan `req_id`) o `IoOp` directamente junto con `media_ctrl`; consulta el [contrato v1 del SDK](../sdk/FUNCIONES.md#contrato-wasos_v1-del-sdk).

---

## 3. Cómo compilar y probar

Para Rust con Cargo puedes elegir una [plantilla del SDK](../sdk/README.md). [Aurora](../sdk/template-gpu/src/lib.rs) muestra cómo reutilizar una textura entre dos pasadas de GPU. Los comandos siguientes son para módulos que implementan la ABI directamente. Declara tus imports en el módulo `wasos_v1` y revisa el resultado con `wasm-objdump -x app.wasm` si tienes WABT.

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

Para probar la carga progresiva mediante `IoOp::ResourceRead`, abre la URL del módulo. Sirve `app.wasm.wasman`, el índice y el paquete que describe en un servidor con soporte de rangos de bytes. El [laboratorio](../infra/nginx.conf) solo expone esos archivos auxiliares para `player`, `player2`, `player3` y `player4`. Sigue la [receta de vídeo](DESARROLLO.md#vídeo-de-laboratorio-lab02) para probar una publicación completa.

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

## 5. Buenas prácticas y trampas reales (`wasos_v1` GPU / UI)

Estas reglas salen de apps reales en producción (`index-glass`, `voxel-world`, `player-3d`, `fluid-sim`, `stl-viewer`) y evitan fallos silenciosos:

1. **`nav_request` exige activación de usuario en el mismo frame.**
   En la pestaña enfocada, llama a `nav_request` al leer `MouseDown` o `KeyDown`. Un `MouseUp` aislado no concede activación. Navegación, selectores y portapapeles comparten una activación por frame. Sin ella, `nav_request` devuelve −2 (PermissionDenied); 0 al aceptar.
2. **Validación estricta de shaders WGSL (Naga).**
   El servidor GPU (`--gpu-child`) valida cada shader con Naga. Cualquier error (variable local sin inicializar, conversión implícita `i32`/`u32`/`f32`, o acceso indebido a un `uniform` desde un helper) hace que el helper `gpu::create_shader` devuelva `<= 0` y el draw falle. Comprueba siempre que todos los handles (`shader`, `buffer`, `bind_group`, `pipeline`) sean `> 0` y **verifica visualmente en `wasos-app --desktop`** antes de publicar.
3. **Evita la doble corrección gamma en WGSL.**
   Al usar tone mapping ACES en el swapchain actual de `wgpu`, aplicar `pow(col, vec3(1.0 / 2.2))` completo lava los negros y apaga el neón. Usa salida lineal o un ajuste muy suave (`1.0 / 1.12`).
4. **Responsive y relación de aspecto siempre dinámicos.**
   No asumas `1280×720`. Procesa siempre `Resize` (`kind = 8, a = w, b = h`) y recalcula:
   - la relación de aspecto (`aspect = w / h`) de la cámara 3D o del vídeo,
   - la proyección de la UI y el hit-testing del puntero.
   - Si usas `input_poll`, recuerda que el botón del ratón llega en `ev[3]` (`0`=izq, `1`=medio, `2`=der).
5. **Compute shaders + Storage buffers para mundos interactivos ultraligeros.**
   Con `gpu::create_buffer(BufferUsage::Storage, ...)` y `gpu::create_compute_pipeline` puedes simular fluidos o mundos vóxel destruibles (`64×48×64` = `196 608` vóxeles, `16×12×16 = 3 072` workgroups `< 4 096` por frame) en **~45 KB**, sin mallas ni texturas externas. Si usas raymarching volumétrico dentro de un AABB, aplica decaimiento radial suave para no mostrar los bordes de la caja en el cielo.
6. **Efectos de fusión/sombra por tarjeta en GPU.**
   Si renderizas tarjetas 3D independientes con `SHADOW_PAD`, no evalúes `smin` contra los rectángulos 2D sin proyectar de las vecinas: el borde se recorta en arcos dentro del padding. Prefiere repulsión física suave, curvatura de malla (`6×4`) y refracción Glass-over-Glass muestreando el render target base.

---

## 6. Prompt listo para copiar y pegar (cualquier lenguaje)

```text
Crea una aplicación compatible con el navegador WasOS (ABI `wasos_v1`) en [LENGUAJE: Rust no_std / C / Zig / WAT].

Consulta docs/GUIA_APPS.md de la revisión objetivo de WasOS. Si trabajas fuera del repositorio, puedes leer https://raw.githubusercontent.com/theanibalos/wasos/main/docs/GUIA_APPS.md y fijar la misma revisión para el resto de archivos.

- Elige las capacidades que necesita la aplicación. Usa las firmas de la sección 2 y comprueba los tipos de punteros, longitudes e identificadores. Importa solo de wasos_v1, sin WASI ni env.
- Exporta memory, wasos_init(width: i32, height: i32) y wasos_frame(dt_ms: i32). Mantén fuera de init la red, los archivos, los recursos y el portapapeles.
- Elige tu motor y la representación de la escena. Si usas Rust, sdk/README.md incluye ejemplos independientes de Canvas, memoria dinámica y GPU en dos pasadas. Puedes implementar la ABI directamente.
- Adapta la imagen y la entrada al redimensionar. Tramita en el mismo frame las acciones que requieren un gesto. Distribuye el trabajo entre frames y respeta las cuotas del perfil predeterminado.
- Maneja la denegación de permisos, cancelación y ausencia de servicios opcionales. Libera los recursos adquiridos también si una operación falla a medias.
- Entrega el Wasm, el comando de compilación y el resultado de verificar sus imports y exports. Prueba la interacción principal y un caso adverso en WasOS. Identifica las pruebas que queden pendientes.

Objetivo de la aplicación: [DESCRIBE TU APP O JUEGO AQUÍ]
```
