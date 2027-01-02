# Desarrollo de WasOS

Desde la raíz, ejecuta `./dev --help`. Sin bandera, `./dev` usa el equipo local. Los agentes siguen el destino de [AGENTS.md](../AGENTS.md). El destino se elige para cada orden y no queda guardado entre sesiones.

| Objetivo | En este equipo | En Debian por SSH |
|---|---|---|
| Consultar recursos y estado | `./dev status` | `./dev --remote status` |
| Compilar el navegador | `./dev build` | `./dev --remote build` |
| Compilar el escritorio optimizado | `./dev release` | `./dev --remote release` |
| Compilar y abrir el índice | `./dev up` | `./dev --remote up` |
| Recompilar las demos | `./dev wasm` | `./dev --remote wasm` |
| Formato, compilación y arquitectura | `./dev check` | `./dev --remote check` |
| Navegación con todas las features | `./dev browser` | `./dev --remote browser` |
| Regresión de todo el workspace | `./dev test` | `./dev --remote test` |
| Comprobación rápida sin retirada | `./dev fast-gate` | `./dev --remote fast-gate` |
| Comprobación acumulativa | `./dev gate` | `./dev --remote gate` |

`--local` hace explícito el destino predeterminado. Si falla SSH, el proceso termina con error. No hay selección automática por disponibilidad, carga, variables de entorno ni historial. La elección de destino es determinista. Los binarios de dos sistemas pueden diferir.

## Probar la aplicación

1. Necesitas Docker Compose y curl para el servidor local, y SDL3 y ALSA para el escritorio Linux. Para compilar localmente usa Rust con rustfmt, Python 3, pkg-config y las bibliotecas de desarrollo de SDL3 y ALSA. El entorno de referencia usa Rust 1.99.1.
2. Ejecuta `./dev up` o `./dev --remote up`. Ambos levantan Nginx y abren WasOS en este equipo (por defecto `https://wasos.app/index.wasm`; pasa `http://localhost:8080/index.wasm` para abrir el directorio local).
3. Si ya tienes el navegador compilado, `./dev run` lo abre sin invocar Cargo ni levantar Nginx. Arrastra un módulo local como `www/scene3d.wasm` desde el gestor de archivos hasta la ventana de WasOS para abrirlo en una pestaña nueva.
4. Al editar una demo en `examples/`, recompílala con el comando wasm del destino elegido. La primera compilación local de demos necesita `rustup target add wasm32-unknown-unknown`. Vuelve a arrastrar el archivo actualizado. Para probar la carga progresiva con `.wasman`, prepara la muestra de vídeo de la sección siguiente. El laboratorio solo sirve manifiestos e índices de esa familia de módulos. Nginx lee los cambios de `www/` directamente.
5. `./dev lab` inicia Nginx y verifica los módulos, el catálogo, los rangos y la compresión. Requiere el comando brotli. Tras modificar el Dockerfile usa `docker compose -f infra/docker-compose.yml up -d --build`. Para detener Nginx usa `./dev down`.

## Vídeo de laboratorio (LAB02)

Desde la raíz, antes del primer arranque de Docker, crea el directorio con tu usuario. Si ya hay una muestra preparada, basta con `./dev lab` y la última orden para abrirla con el binario existente.

```sh
mkdir -p target/player-media
cargo run --locked -p wasos-blocks --example player
./dev lab
./dev build
./dev run http://localhost:8080/player.wasm
```

El ejemplo usa FFmpeg local para preparar cinco segundos de imagen y tono. **Cada publicación reemplaza la muestra anterior**. Para preparar en su lugar un archivo de confianza con vídeo y audio usa `cargo run --locked -p wasos-blocks --example player -- "$HOME/Videos/hamster.mp4"`. Hazlo con el reproductor cerrado. El original permanece fuera del servidor. Los derivados en `target/player-media/` son accesibles desde otros procesos locales mientras Nginx esté activo. No subirlos. `./dev down` detiene el servicio y conserva los archivos.

Player Media abre la primera parte desde el índice. Espacio o clic pausa y reanuda. Cada parte dura hasta 11 s y hay un máximo de cuatro (primeros 44 s). Para continuar, cambia el nombre en la URL por `player2.wasm`, `player3.wasm` o `player4.wasm`. Todas usan el mismo reproductor. La conversión a WASAV01 a 64 × 64 y 25 fps pierde detalle. La [reproducción directa de MP4](evidence/MED06.md) usa el proveedor de medios y sigue una ruta distinta de esta muestra.

## Pruebas y entrega

Para ejecutar un caso por nombre se usa el paquete, un filtro y después las opciones de Cargo. Comprueba el nombre del caso en la salida. Un filtro que no ejecute ninguna prueba aprobada falla.

```sh
./dev case wasos-app hyperlink_same_and_cross_origin --test browser --all-features
./dev --remote case wasos-app hyperlink_silent_redirect_attack --test browser --all-features
```

`check` incluye `python3 scripts/test-docs.py -v`. Comprueba los enlaces relativos de la raíz y de `docs/` (sin el historial de cierres), los comandos de este manual frente a `./dev --help` y los binarios y versiones de [Publicación](PUBLICACION.md) frente al [perfil](../scripts/release-profile.json) y a `Cargo.lock`.

`fast-gate` ejecuta `check`, `browser` y las suites `abi_process`, `security_network`, `nav` y `release` con todas las features. `gate` añade las suites `media` y `stability` con todas las features en un solo hilo (la campaña STAB01 de 24–72 h se ejecuta explícitamente) y la regresión del workspace y del SDK, incluidas las pruebas de retirada. Antes de cerrar un ID, ejecuta sus casos y la puerta completa en el mismo destino.

Los módulos de [abi_process](../crates/wasos-app/tests/abi_process/) comparten un solo ejecutable. Usa `--test abi_process --all-features` y el filtro del caso o módulo. Añade las pruebas específicas y la evidencia del ID. Si cambió la estructura, regenera el mapa localmente con `python3 scripts/gen-ai-context.py` antes de sincronizar. El mapa se verifica también en la VM.

El script local usa dos trabajos de compilación y un hilo de pruebas por defecto. Puedes reducirlo con `CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 ./dev test`. La regresión incluye reconstrucciones completas por servicio y puede mantener la CPU ocupada varios minutos. Si el equipo se apaga por temperatura, evita repetir la carga hasta revisar la refrigeración. Elige explícitamente `--remote` para descargar el trabajo.

## Infraestructura y recuperación

La configuración local de `infra/builder/` permanece fuera de Git. Para trabajar por red hacen falta SSH, rsync y flock. La VM recibe un espejo de los archivos del proyecto, incluidos cambios sin commit. Evita editar la copia remota. `build` y `release` recuperan en `target/` el escritorio y sus auxiliares de ABI, GPU y multimedia. `wasm` recupera las demos en `www/`.

Si falla el acceso, revisa `./dev --remote status` y comprueba que el host remoto esté encendido y accesible con la configuración local de `infra/builder/`. Si hay otro trabajo remoto en curso, espera a que termine antes de sincronizar. No publiques los archivos privados de infra/builder.

### Paralelismo en Debian

En la VM de 24 vCPU, `build` y `release` permiten 24 trabajos de Cargo. Las órdenes remotas `test`, `fast-gate`, `gate` y `case` usan tres trabajos por Cargo y ocho hilos de pruebas. Cada prueba de retirada compila su propia copia y hereda el límite de tres trabajos. Así, ocho retiradas simultáneas pueden solicitar hasta 24 trabajos de compilación en conjunto. Es un presupuesto de concurrencia, no una cuota de CPU del sistema. Las mediciones están en [BUILD02](evidence/BUILD02.md).

## Crear y publicar una app mínima (PUB01)

Una aplicación WasOS no necesita SDK ni manifiesto opcional (`.wasman`). Como referencia, [examples/build.sh](../examples/build.sh) compila cada `examples/*/main.rs` a un único binario `.wasm`:

```sh
rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib \
    -C opt-level=s -C panic=abort -C strip=symbols main.rs -o app.wasm
```

Contrato mínimo de las demos estándar según la [ABI wasos_v1](ABI_V1.md)

- **Memoria y exports requeridos**: `memory`, `wasos_init(width: i32, height: i32)` y `wasos_frame(dt_ms: i32)`.
- **Export opcional**: `wasos_on_demand()` si la app solo necesita redibujar tras eventos (ver [PERF01](evidence/PERF01.md)).
- **Imports admitidos en las demos estándar**. Usa únicamente los 20 imports estándar de `wasos_v1` que necesites. Las funciones de archivos y almacenamiento de [abi_v1.rs](../examples/abi_v1.rs) son auxiliares locales que usan la cola de E/S y los handles de la ABI.
- **Apertura sin manifiesto**: arrastra `app.wasm` a la ventana de WasOS. Para probar la publicación, copia `app.wasm` a un servidor HTTPS (o HTTP en loopback para laboratorio) y ábrelo en WasOS. Un `404` al consultar `app.wasm.wasman` se trata como ausencia normal de manifiesto.
- **Publicación de laboratorio**: todas las demos actuales de `examples/` (`audio`, `blog`, `canvas`, `cursor`, `cyberrun`, `devserver`, `egui_demo`, `pacman3d`, `paddle`, `player`, `progressive`, `scene3d`, `texto`) están en `examples/`. Las principales están enlazadas en `examples/index/main.rs` (`index.wasm`).

## Demo de interfaz inmediata `egui-wasos` (SDK01)

[egui_wasos.rs](../examples/egui_demo/egui_wasos.rs) implementa controles propios en `#![no_std]` sobre `wasos_v1`. Es un ejemplo independiente del SDK. No integra las bibliotecas `egui` ni `eframe`.

- Traduce `input_poll`, `time_now_ms`, `gpu_*` (incluyendo *alpha blending*, `SetScissorRect` y `LineList` de `GPU04`) y el selector no bloqueante (helpers `fs::pick_open`/`fs::pick_poll`/`fs::read`/`fs::close`; ABI v1: `IoOp::FsPickFile`, `IoOp::FsRead`, `io_poll`, `handle_close`).
- `examples/egui_demo/main.rs` lo demuestra renderizando un panel inmediato interactivo sobre un viewport 3D con aristas wireframe en la misma pestaña (`www/egui_demo.wasm`).
- Pulsa **FPS** debajo del botón azul de la demo para iniciar o detener la medición. Cada medio segundo se actualizan los fotogramas por segundo, el intervalo medio (**MS**) y el más largo (**MAX**) en milisegundos. La demo mide el tiempo entre llamadas a `wasos_frame`. Un valor superior a 999 aparece como `>999`.
- **Dependencias de pruebas**. Las pruebas de [GPU](../crates/wasos-app/tests/gpu.rs) y [reproducción](../crates/wasos-app/tests/player/mp4_playback.rs) incluyen `www/egui_demo.wasm` en la compilación. Para retirar la demo hay que sustituir primero esa muestra en ambas suites.
