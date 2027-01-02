# Programar una app para WasOS

**WasOS llama a tu app. Tu app lee los eventos, decide qué cambia y dibuja.** Para empezar en Rust basta con implementar `App` y añadir `export_app!`. El SDK conecta las funciones con el host al cargar el archivo Wasm. Puedes trabajar sin JavaScript, DOM ni servidor local.

[Buscar una función](FUNCIONES.md) · [Eventos](#eventos) · [GPU](#gpu) · [Archivos](#archivos) · [Red y recursos](#red-y-recursos) · [Audio y vídeo](#audio-y-vídeo) · [Publicar](../docs/GUIA_APPS.md#4-publica-y-comprueba-la-url)

## Un botón que funciona

Usa el SDK del repositorio de la misma revisión que tu host v1 (incluido `crates/wasos-abi/`). Las descargas de tags v0 anteriores son incompatibles. En una copia de trabajo, reemplaza el contenido de [sdk/template/src/lib.rs](template/src/lib.rs) por este programa completo. El rectángulo cambia de azul a naranja al pulsarlo con el botón izquierdo o al presionar Espacio.

```rust
#![no_std]
use wasos_sdk::{App, Canvas, export_app, input, rgba};

struct Boton {
    activo: bool,
    pixeles: [u32; 320 * 200],
}

impl App for Boton {
    fn init(&mut self, _ancho: u32, _alto: u32) {}

    fn frame(&mut self, _dt_ms: u32) {
        while let Some(evento) = input::poll_raw() {
            match evento {
                [4, x, y, input::mouse_button::LEFT]
                    if (80..240).contains(&x) && (76..124).contains(&y) => {
                        self.activo = !self.activo;
                    }
                [1, 32, _, _] => self.activo = !self.activo,
                _ => {}
            }
        }

        if let Some(mut c) = Canvas::new(&mut self.pixeles, 320, 200) {
            c.clear(rgba(18, 22, 30, 255));
            let color = if self.activo { rgba(255, 160, 64, 255) }
                        else { rgba(64, 180, 255, 255) };
            c.fill_rect(80, 76, 160, 48, color);
            let _ = c.present();
        }
    }
}

export_app!(Boton, Boton { activo: false, pixeles: [0; 320 * 200] });
```

Desde la carpeta que contiene `sdk/`, con [Rust](https://rustup.rs/) instalado, ejecuta

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path sdk/Cargo.toml --locked --release \
  --target wasm32-unknown-unknown --target-dir sdk/target -p wasos-template
```

Arrastra `sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm` a WasOS. Pulsa en el centro, fuera del rectángulo y luego con el botón derecho. Solo la primera pulsación debe cambiar el color. Prueba también Espacio con la pestaña enfocada.

## Eventos

| Quién llama | Cuándo | Qué haces |
| --- | --- | --- |
| WasOS → `init(ancho, alto)` | Una vez al cargar | Prepara el estado y la escena. Deja archivos, portapapeles, red y recursos para después del arranque provisional. |
| WasOS → `frame(dt_ms)` | Cada actualización | Lee la entrada, avanza la simulación con el tiempo transcurrido en ms, consulta operaciones pendientes y presenta. Devuelve el control. |
| App → `input::poll()` | Dentro de `frame` | Recoge el siguiente evento. Cuando devuelve `None`, sigue con el dibujo. |
| App → `c.present()` o envío GPU | Al terminar de dibujar | Entrega la imagen o las órdenes. El host compone la ventana y su barra. |

WasOS convierte el puntero al espacio del contenido, con origen arriba a la izquierda, X hacia la derecha e Y hacia abajo. La barra del navegador queda fuera. En el botón, `80 + 160 = 240` es el primer píxel fuera del borde derecho. Si dibujas con zoom o desplazas la escena, aplica la transformación inversa al puntero antes de comprobar los límites. Si se solapan controles, prueba primero el que está encima y deja de repartir el evento cuando lo acepte.

### Dos formas de leer la misma cola

Usa `input::poll()` para recibir nombres y tipos. Por ejemplo, sustituye **solo el bucle** del botón por este si quieres aceptar cualquier botón del ratón y conservar Espacio.

```rust
while let Some(ev) = input::poll() {
    match ev {
        input::Event::MouseDown { x, y }
            if (80..240).contains(&x) && (76..124).contains(&y) => {
                self.activo = !self.activo;
            }
        input::Event::KeyDown(32) => self.activo = !self.activo,
        _ => {}
    }
}
```

Usa `input::poll_raw()` para distinguir botones, teclas físicas o modificadores. Devuelve cuatro enteros `[tipo, a, b, c]`. **Cada lectura retira un evento.** Llamar a ambas funciones seguidas lee dos eventos distintos si están disponibles. Centraliza la lectura y reparte los eventos a tus controles.

| Quiero… | Evento del SDK | Datos en bruto y uso |
| --- | --- | --- |
| Mantener pulsada una tecla | `KeyDown(k)`, `KeyUp(k)` | Tipos 1 y 2. Guarda un booleano hasta soltar. `a` es código lógico, `b` físico y `c` modificadores. Las flechas usan 1–4. |
| Arrastrar una pieza | `MouseDown { x, y }`, `MouseMove { x, y }`, `MouseUp { x, y }` | 4 → 3 → 5. Guarda la pieza y el desplazamiento del clic, actualiza su posición mientras arrastras y suéltala al final. `c` en 4 y 5 distingue izquierdo 0, central 1 y derecho 2. |
| Escribir texto | `Text(ch)` | 6. Añade el carácter Unicode de `c` al campo activo. Usa teclas para borrar o mover el cursor. |
| Hacer zoom | `Wheel(delta)` | 7. Interpreta `a` como `i32` con signo. |
| Adaptar la escena | `Resize { width, height }` | 8. Recalcula proyección y áreas de interacción. Si cambias la resolución del Canvas, ajusta también su memoria. |
| Mostrar composición IME | `ImePreedit { cursor_bytes, char_index, ch }`, `ImeCancel` | 9 y 10. Muestra la composición por separado, descártala al cancelar y confirma con `Text`. |
| Usar un mando | `GamepadButton { index, button, state }`, `GamepadAxis { index, axis, value }` | 11 y 12. Ejes de −1000 a 1000. También puedes consultar `input::gamepad_state(0)`. |
| Girar una cámara | `MouseDelta { dx, dy }` | 13. Solicita `input::capture(true)`, acumula deltas con signo y libera con `capture(false)`. Esc o perder el foco pueden liberar el puntero. |

Ignora variantes desconocidas. Para controles con texto y formularios, consulta la [demo de egui](../examples/egui_demo/). Para dibujar píxeles, usa [Canvas](FUNCIONES.md#canvas). Si necesitas `Vec` o `String`, empieza con [template-alloc](template-alloc/src/lib.rs).

### Qué autoriza un clic

En la pestaña enfocada, leer un `MouseDown` o `KeyDown` permite solicitar **una** acción protegida en ese frame. Navegar, abrir un selector y usar el portapapeles comparten esa oportunidad. Un `MouseUp` aislado, un temporizador o mover el ratón no la conceden. Solicita la acción al procesar el evento. El usuario y el host conservan la decisión final.

Por ejemplo, dentro de la rama del botón puedes sustituir el cambio de color por `self.activo = wasos_sdk::clipboard::write("Hola") == 4;`. Para navegar usa en su lugar `wasos_sdk::nav_request("https://example.org/app.wasm", 0)`. Un retorno de 0 indica solicitud registrada, no que la página ya esté cargada.

## GPU

La entrada sigue llegando por `input` con cualquier motor. Cambia la forma de entregar la imagen.

| Si necesitas… | Empieza aquí |
| --- | --- |
| Botones, mapas de píxeles o una alternativa sin GPU | `Canvas` como en el botón |
| Portar renderizado Rust con la API de wgpu | [Triángulo con wgpu-wasos](wgpu-wasos/triangle/src/lib.rs) |
| Texturas y uniformes con wgpu | [Ejemplo con dos grupos de recursos](wgpu-wasos/resources/src/lib.rs) |
| Shaders WGSL sin heap, dos pasadas y respuesta al ratón | [Aurora](template-gpu/src/lib.rs) con `wasos_sdk::gpu` |
| Cómputo, lectura de resultados o carga directa de un archivo | [Funciones GPU de WasOS](FUNCIONES.md#gpu) |

### Compilar los ejemplos

```sh
cargo build --manifest-path sdk/wgpu-wasos/Cargo.toml --locked --release \
  --target wasm32-unknown-unknown --target-dir sdk/target -p gateway-triangle
cargo build --manifest-path sdk/Cargo.toml --locked --release \
  --target wasm32-unknown-unknown --target-dir sdk/target -p wasos-template-gpu
```

Abre `gateway_triangle.wasm` y `wasos_template_gpu.wasm` en la misma carpeta de salida del botón. En Aurora mueve el ratón y pulsa para congelar el fondo. La lente debe seguir el puntero. Si falta GPU, Aurora usa Canvas.

### WebGPU desde Rust

Parte del [Cargo.toml del triángulo](wgpu-wasos/triangle/Cargo.toml). Conserva sus rutas relativas, la dependencia de `wgpu-wasos` y la variante `export_app!(…, std)`. El adaptador incluye su versión compatible de `wgpu`. No necesitas una ventana del navegador web ni `navigator.gpu`.

1. En `init`, llama a `wgpu_wasos::Gateway::open(wgpu_wasos::RENDER, 0, 72)`. Los parámetros son funciones obligatorias, opcionales y tamaño mínimo de búfer en bytes. El triángulo usa tres vértices de seis `f32`. Si falla, muestra una alternativa.
2. Guarda el gateway. Lee `gpu.profile` para conocer límites de búfer, comandos, dibujos y vértices. Crea shader WGSL, pipeline y búfer con `gpu.device`. Sube los vértices con `gpu.queue.write_buffer`.
3. Obtén la vista con `gpu.frame_view(ancho, alto)`. Adapta la vista y la proyección si cambia el tamaño de destino.
4. En `frame`, procesa eventos antes de dibujar. Crea un encoder, abre una pasada sobre la vista, vincula pipeline y vértices y llama a `pass.draw(0..3, 0..1)`. Termina la pasada antes de llamar a `gpu.queue.submit([encoder.finish()])`.
5. Comprueba `gpu.status()`. Corrige un error recuperable antes de usar `clear_error()`. Ante `DeviceLost`, deja de usar los objetos de ese dispositivo y ofrece recargar. Usa `VIDEO` si necesitas [planos de vídeo](wgpu-wasos/video/src/lib.rs).

El adaptador admite un subconjunto de WebGPU. En esta versión rechaza `device.create_compute_pipeline`. Para cómputo utiliza la ruta siguiente.

### API directa de WasOS

Para probar el envío más pequeño, usa Espacio para cambiar el color y sustituye el bloque `if let Some(mut c) = Canvas::new(...)` del botón por este fragmento. Ahora toda la pantalla cambia de color. Si falla el envío, el ejemplo presenta el mismo color con Canvas. La prueba por teclado funciona incluso si el destino GPU tiene otras dimensiones.

```rust
use wasos_sdk::gpu;
let mut bytes = [0u8; 64];
let mut comandos = gpu::CommandBuffer::new(&mut bytes);
let rojo = if self.activo { 1.0 } else { 0.1 };
if !comandos.clear(rojo, 0.2, 0.5, 1.0) || gpu::submit(comandos.as_bytes()) != 0 {
    if let Some(mut c) = Canvas::new(&mut self.pixeles, 320, 200) {
        c.clear(rgba((rojo * 255.0) as u8, 51, 128, 255));
        let _ = c.present();
    }
}
```

En una escena real, crea los recursos una vez. En [Aurora](template-gpu/src/lib.rs), busca `MouseMove`, luego `self.center`, `write_f32` y finalmente `scene.xy` en WGSL. Ese es el recorrido del ratón hasta el shader. Divide X e Y por las dimensiones del contenido, escribe esos valores en un uniforme y deja que el shader los use en el siguiente dibujo.

Para calcular datos sin dibujar, crea un búfer `Storage`, un grupo con `StorageBufferReadWrite`, un shader WGSL con entrada `@compute` y un pipeline con `gpu::create_compute_pipeline`. Encadena estos métodos de `CommandBuffer` comprobando cada booleano.

```text
begin_compute_pass() → set_compute_pipeline(pipeline) → set_bind_group(0, grupo)
→ dispatch_workgroups(x, y, z) → end_compute_pass() → gpu::submit(...)
```

Lee el resultado mediante `IoOp::GpuReadBuffer` con destino registrado y recogida de CQ; el wrapper `gpu::read_buffer` puede devolver Busy antes de que finalice. Un envío exclusivo de cómputo no presenta una imagen. Si necesitas dibujar, añade una pasada gráfica o presenta un Canvas. Libera tus identificadores con `gpu::destroy` al sustituirlos, incluso si la inicialización falla a medias. Consulta [cuotas](AGENTS.md) y [formato de comandos](FUNCIONES.md#grabar-comandos).

## Archivos

**Para preferencias pequeñas** usa `storage` por origen. Por ejemplo, guarda `wasos_sdk::storage::set("activo", &[self.activo as u8])`. Para recuperar el estado, reserva `let mut dato = [0u8; 1];` y usa `dato[0] != 0` solo si `wasos_sdk::storage::get("activo", &mut dato) == 1`.

**Para un documento del usuario** añade el campo `pendiente: bool` a `Boton` e inicialízalo en `false`. Importa `use wasos_sdk::fs;` y añade este método fuera de `impl App`.

```rust
impl Boton {
    fn recibir(&mut self, estado: fs::PickStatus) {
        self.pendiente = matches!(estado, fs::PickStatus::Pending);
        match estado {
            fs::PickStatus::Ready(archivo) => {
                let mut datos = [0u8; 256];
                let n = fs::read(archivo, 0, &mut datos);
                let _ = fs::close(archivo);
                if n > 0 {
                    self.activo = datos[0] != 0;
                } else if n < 0 {
                    let _ = wasos_sdk::log("Error de lectura");
                }
            }
            fs::PickStatus::Error(_) => { let _ = wasos_sdk::log("Selector no disponible"); }
            fs::PickStatus::Pending | fs::PickStatus::Cancelled => {}
        }
    }
}
```

- Al principio de `frame`, antes de leer eventos, añade `if self.pendiente { self.recibir(fs::pick_poll()); }`.
- En la rama de pulsación, sustituye el cambio de color por `if !self.pendiente { self.recibir(fs::pick_open(fs::FileRights::Read)); }`.
- Si el usuario abandona la operación pendiente, llama a `fs::pick_cancel()` y limpia el indicador. Comprueba también el caso de cancelar desde el selector.

El ejemplo usa solo el primer byte. Para archivos grandes, procesa los primeros `n` bytes de cada lectura positiva y avanza el desplazamiento en `n`. Para carpetas, usa el selector de directorio y abre rutas relativas dentro del permiso concedido. [Funciones de archivos](FUNCIONES.md#archivos).

## Red y recursos

Importa los módulos que uses con `use wasos_sdk::{net, resources, local};`. Guarda el identificador de cada operación en tu estructura. Inicia una sola vez, consulta en frames posteriores y vuelve al host mientras esperas. Evita un bucle que espere a que la red responda.

- **HTTP**. Usa `net::fetch_start(method, url, body, &mut out)` y sondea con `net::fetch_poll(req_id)` (o `IoOp::Fetch` directamente con `wasos_sdk::io`). Mantén `out` vivo y sin reutilizar hasta que `fetch_poll` devuelva `Ok(Some(FetchResponse { http_status, len }))`, `Err(_)` o se llame a `net::fetch_cancel(req_id)`. El host escribe el cuerpo crudo en `out`.
- **WebSocket**. Abre con `net::ws_open`, envía texto con `net::ws_send(id, 1, b"hola")`, lee con `net::ws_recv` y cierra con `net::ws_close`. El primer byte recibido identifica el tipo. Los destinos están sujetos a la política del host.
- **Recursos de la aplicación**. Para datos publicados con un manifiesto `.wasman`, usa `let mut info = [0u8; 16];` y `resources::info(0, &mut info)`. Si devuelve 1, decodifica identificador y tamaño como dos `u64` little-endian. Pide solo el rango necesario mediante `resources::read_start(res_id, offset, &mut buf)` y sondea con `resources::read_poll(req_id)`; cancela las lecturas obsoletas con `resources::read_cancel(req_id)`. [Ejemplo progresivo](../examples/progressive/main.rs).
- **Servidor local**. `local::listen("127.0.0.1", puerto)` requiere consentimiento. Acepta conexiones, lee y envía por partes. Cierra cada conexión y luego el listener. [Ejemplo HTTP](../examples/README.md#un-servidor-en-una-pestaña).

### Carga progresiva de un juego

Organiza el paquete para poder dibujar el menú con el módulo y un índice pequeño. Guarda juntos los datos que necesita la primera escena. Para un archivo con directorio al final, lee primero la cabecera y el directorio, valida cada posición y longitud contra el tamaño del recurso y solicita solo los rangos de la escena. El host verifica los bloques Bao de 64 KiB antes de entregarlos.

- Empieza por el rango que permite jugar. Agrupa datos contiguos hasta 1 MiB por lectura. El límite es un máximo, pedir un MiB para una cabecera pequeña retrasa el primer dibujo.
- Por defecto hay cuatro lecturas simultáneas por sesión. Conserva un hueco para la interacción si anticipas la escena siguiente. El presupuesto de bytes entregados es de 64 MiB por sesión y 256 MiB globales. También cuenta una lectura desde la caché.
- Consulta la CQ en los frames siguientes con `resources::read_poll(req_id)` (el demultiplexor interno correlaciona `req_id`). Si no hay resultado, sigue dibujando. Con estado 0, procesa únicamente los bytes entregados. Con `-4`, revisa las cuotas. Al cambiar de escena, cancela las solicitudes obsoletas mediante `io::cancel`. Consulta la [referencia v1 del SDK](FUNCIONES.md#contrato-wasos_v1-del-sdk).
- Mide por separado el tiempo hasta el menú y hasta la primera acción jugable, con caché fría y caliente. No dependas de que los datos persistan entre sesiones.

## Audio y vídeo

Los ejemplos usan los módulos de `wasos_sdk`. Importa `use wasos_sdk::{audio, media};` según necesites.

Para sonido estéreo abre una vez con `audio::open(48_000, 2, 1, 19_200)`. Envía muestras PCM i16 little-endian intercaladas izquierda/derecha con `write_pcm`. Cada frame de audio ocupa cuatro bytes. Si se aceptan 100 frames, avanza 400 bytes. Ante búfer lleno espera al siguiente turno. Usa `clock_ms` para sincronizar y `close` al terminar. [Ejemplo de audio](../examples/audio/main.rs).

Para vídeo abre un origen autorizado mediante `media::open`. Consulta `info` y después `poll_frame`. Aquí **1 significa listo, 0 pendiente y 2 fin**; `media::info` devuelve los bytes escritos (48), no 0 al éxito. Al recibir un frame listo, utiliza sus datos y devuelve el préstamo con `release_frame` incluso si el renderizado falla. Conserva la generación y el identificador del mismo frame. Tras un salto temporal descarta estado anterior. Cierra con `media::close`. [Formatos de salida](FUNCIONES.md#medios) · [Reproductor](../examples/player/main.rs).

## Antes de compartir

1. Ejecuta [la prueba de cinco frames](../docs/GUIA_APPS.md#3-compila-y-prueba) con la ruta de tu módulo en lugar de `public/cuadrado.wasm`. Un módulo válido todavía puede tener controles mal ubicados o un shader incorrecto.
2. Abre la app en el escritorio y comprueba cambios de tamaño, foco, cancelación, permisos denegados y ausencia de recursos. Para GPU, verifica la imagen en pantalla.
3. [Publica el Wasm por HTTPS](../docs/GUIA_APPS.md#4-publica-y-comprueba-la-url) y abre la URL en WasOS. Prueba el almacenamiento desde ese origen.

Para C, Zig o WAT consulta [el contrato del host](../docs/GUIA_APPS.md#1-contrato-mínimo-obligatorio). Para Rust, [busca la función por módulo](FUNCIONES.md).
