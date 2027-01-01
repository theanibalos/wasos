# Portar una aplicación a WasOS

Para Rust, empieza por una función que puedas probar sin abrir ventanas, leer archivos ni acceder a la red. Conserva esa lógica en una biblioteca y conecta las operaciones externas desde `App::frame`. El [contrato del SDK](AGENTS.md) reúne las firmas de entrada, las cuotas y los permisos.

## Elegir una plantilla

| Necesidad | Punto de partida | Qué comprobar |
|---|---|---|
| Cálculos con `core`, arrays o buffers de tamaño fijo | [template](template/src/lib.rs) | El tamaño máximo de cada entrada cabe en los buffers. |
| Colecciones dinámicas, texto o imágenes con `Vec`, `String` o `Box` | [template-alloc](template-alloc/src/lib.rs) | La aplicación registra una sola vez `use_default_allocator!()`. Limita las dimensiones y la memoria antes de reservar. |
| Motor gráfico o shaders WGSL | [template-gpu](template-gpu/src/lib.rs) | Conserva tu modelo de escena. Adapta los vértices, bindings y comandos. Prueba también el rechazo de recursos y el cambio de tamaño. |
| Biblioteca Rust que activa `std` por defecto | Inspecciona sus features y dependencias transitivas | Prueba `default-features = false` si la biblioteca lo admite. Activa `alloc` solo si ofrece esa feature y la necesitas. |
| Código C o Zig | Aísla las funciones de cálculo y compílalas para Wasm de 32 bits | Revisa símbolos pendientes, tamaños y propiedad de los buffers. El asignador de Rust no proporciona por sí solo `malloc`, `free` ni libc. |
| Aplicación web o de escritorio | Conserva el modelo de datos y adapta la interfaz | El host no proporciona DOM, JavaScript, ventanas nativas ni un bucle de eventos propio de la biblioteca. |

## Adaptar las operaciones externas

| Operación original | En la aplicación WasOS |
|---|---|
| Leer una ruta con `std::fs` | Pide al usuario un archivo con `fs::pick_open`. Entrega a la biblioteca los bytes leídos con `fs::read`. |
| Guardar preferencias | Usa `storage::get` y `storage::set` por origen. Para exportar un documento utiliza el selector de archivos. |
| Esperar una petición HTTP | Conserva el identificador de `net::fetch_start`, consulta `net::fetch_poll` en frames posteriores y cancela con `net::fetch_cancel`. |
| Dormir o ejecutar un bucle bloqueante | Usa `dt_ms` o `time_now_ms()` y reparte el trabajo entre frames. |
| Leer teclado y ratón | Consume cada evento una vez con `input::poll()` o `input::poll_raw()` si necesitas scancode, modificadores o botón físico. |
| Dibujar una interfaz | Empieza con `Canvas` para píxeles RGBA o usa `gpu` para comandos y shaders WGSL. |

**Ejemplo de lectura por etapas.** Para portar un analizador que recibía una ruta, cambia su entrada a bloques de bytes. Tras un gesto en `frame`, llama a `fs::pick_open(fs::FileRights::Read)` y trata el resultado inmediato igual que el de `fs::pick_poll()`.

- `PickStatus::Pending` guarda la espera para el siguiente frame. Si el usuario desiste, llama a `fs::pick_cancel()`.
- `PickStatus::Ready(handle)` permite leer por bloques acotados. Avanza el desplazamiento solo por los bytes recibidos y cierra con `fs::close(handle)` al terminar, cancelar o fallar.
- `PickStatus::Cancelled` o `PickStatus::Error(_)` devuelve la interfaz al estado inicial sin reabrir el selector automáticamente.

Evita `on_demand` mientras haya operaciones que requieran sondeo. Mantén las solicitudes de permisos fuera de `init`.

## Dónde termina el SDK

- **Interfaz gráfica.** En el repositorio completo, [egui_wasos.rs](../examples/egui_demo/egui_wasos.rs) muestra controles propios, entrada y dibujo GPU. [La demo](../examples/egui_demo/main.rs) muestra cómo se ensamblan. Es una referencia con llamadas directas a la ABI. El SDK no exporta ese módulo ni ofrece compatibilidad directa con aplicaciones `egui` o `eframe`.
- **Hilos.** El SDK estándar requiere wasm32 monohilo. [template-threads](template-threads/README.md) habilita un auxiliar de cálculo con memoria compartida y la feature `threads`. Requiere autorización del perfil pesado. No convierte una biblioteca basada en pthreads en un módulo WasOS.
- **WASI.** Las plantillas usan `wasm32-unknown-unknown`. La opción explícita `wasi-lite` del host cubre un subconjunto de `wasi_snapshot_preview1` para reloj, salida, aleatoriedad, argumentos, entorno y salida del proceso. No concede acceso general a disco ni red. Una dependencia que exige WASI completo requiere adaptación.
- **Versiones.** Conserva juntos SDK y plantilla de la misma revisión. Comprueba el módulo en cada versión de WasOS que declares compatible. El nombre `wasos_v1` por sí solo no garantiza que estén disponibles todas las funciones o permisos.

## Verificar el port

Desde el directorio `sdk/` del repositorio, para la plantilla con memoria dinámica, ejecuta

```sh
rustup target add wasm32-unknown-unknown
cargo tree -p wasos-template-alloc --target wasm32-unknown-unknown -e features
cargo build -p wasos-template-alloc --target wasm32-unknown-unknown --release --locked
```

El resultado por defecto es `target/wasm32-unknown-unknown/release/wasos_template_alloc.wasm`. Si tienes WABT, usa `wasm-objdump -x` sobre el archivo para revisar imports y exports. En una app estándar del SDK comprueba que solo se importan funciones de `wasos_v1` y que se exportan `memory`, `wasos_init` y `wasos_frame`.

Abre el archivo en la versión objetivo de WasOS. Prueba una entrada válida y comprueba el resultado. Repite con cancelación, permiso denegado y una entrada que supere el límite de la aplicación. Verifica que la interfaz sigue respondiendo y que puedes iniciar una operación nueva. Registra la versión del host, el perfil utilizado y las pruebas pendientes.
