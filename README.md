# WasOS

**Arrastra un archivo de 14,2 KiB. Arranca un servidor HTTP. Cierra la pestaña y se apaga.**

WasOS es un navegador nativo para aplicaciones WebAssembly. Abres una URL o arrastras un archivo compatible, decides qué permisos darle y usas la aplicación sin instalarla.

**[Demo histórica: WasOS Linux x86_64 v0.2.7-beta (ABI v0) ↓](https://github.com/theanibalos/wasos/releases/download/v0.2.7-beta/WasOS-v0.2.7-beta-x86_64.AppImage)** · [Descargar la demo ↓](https://raw.githubusercontent.com/theanibalos/wasos/v0.2.7-beta/www/devserver.wasm) · [Paquete tar.gz y sumas SHA-256](https://github.com/theanibalos/wasos/releases/tag/v0.2.7-beta)

> **Estado de compatibilidad:** el código vigente utiliza `wasos_v1` (20 imports estándar + 2 de hilos opcionales), sin compatibilidad binaria con `wasos_v0`. Los tags publicados hasta `v0.2.12-beta` usan v0. Para desarrollar con v1, usa el SDK y un host compilado de la misma revisión. No mezcles las descargas históricas con módulos v1. Consulta la [especificación](docs/ABI_V1.md).

### Prueba el servidor en una pestaña

1. Descarga los dos archivos. En las propiedades del AppImage, permite su ejecución y ábrelo.
2. Arrastra `devserver.wasm` a WasOS. Autoriza la escucha en `127.0.0.1:7788` si el puerto está libre. Deja activa la pestaña y espera a que indique **ESCUCHANDO 7788**.
3. En una terminal del mismo equipo, ejecuta este comando y mira cómo aparece la petición en WasOS.

```sh
curl --noproxy '*' --max-time 5 http://127.0.0.1:7788/health
```

La respuesta debe incluir `"service":"wasos-devserver"` y `"status":"ok"`. **Cierra la pestaña y repite el comando.** Ahora la conexión debería fallar.

La demo guarda los datos en memoria y los descarta al cerrar. Otros procesos locales pueden conectarse mientras está abierta. Usa datos de prueba. [Prueba a guardar y leer un valor](examples/README.md#un-servidor-en-una-pestaña).

### ¿Qué más cabe en un archivo?

[![Aurora, una lente sobre ondas de luz generadas por la GPU](sdk/template-gpu/aurora.png)](sdk/README.md#aurora-en-dos-pasadas)

[Aurora](sdk/README.md#aurora-en-dos-pasadas) ocupaba **5 589 bytes en la demo anterior a la migración ABI v1**. Mueve la lente sobre las ondas de luz y haz clic para congelar el fondo. La lente sigue respondiendo. La plantilla incluye el código y las instrucciones de compilación.

## Cómo está organizado WasOS

En este repositorio conviven **dos mundos separados**:

1. **El Navegador WasOS (Host / Runtime)** — el motor nativo, el aislamiento en subprocesos y los controles de seguridad.
2. **Herramientas para crear y publicar apps `.wasm` (Guest / Ecosistema)** — independientes del navegador; un autor de apps no necesita compilar el host; el SDK comparte únicamente el pequeño contrato puro `crates/wasos-abi`.

## 1. El Navegador WasOS (Host / Runtime)

- **Rutas:** `crates/` (runtime, ABI, sandbox, red, display, GPU, media), `scripts/` (auditoría, fuzzing, puerta de publicación) e `infra/` (laboratorio Nginx y VM de compilación).
- **Medios e imágenes (aislados en `wasos-media-helper` con `seccomp-bpf`):** `MP4/MOV`, `WebM/Matroska`, `MP3`, `H.264`, `HEVC`, `VP9`, `AV1`, `AAC` y `Opus` (con conversión `libswscale` para 10-bit/4:2:2/4:4:4 → `YUV420P`), streaming por rangos del mismo origen con `IoOp::MediaOpenUrl` y decodificación asíncrona de JPEG/WebP a RGBA8 con `IoOp::MediaDecodeImage`. HLS está desactivado.
- **Documentación:** [Manual de desarrollo](docs/DESARROLLO.md) · [Publicación del navegador](docs/PUBLICACION.md) · [Decisión humana](docs/DECISION_PUBLICACION.md) · [Arquitectura](ARCHITECTURE.md) · [Seguridad](SECURITY.md)

- **Distribución (Linux `x86_64`):** `./scripts/package-appimage.sh` genera un AppImage portable (`dist/WasOS-<ver>-x86_64.AppImage`) y `./scripts/package-release.sh` genera el tarball (`dist/wasos-<ver>-linux-x86_64.tar.gz`) con `SHA256SUMS.txt` (el workflow `.github/workflows/release.yml` genera una candidata; la publicación exige la revisión y aprobación exactas descritas en el [manual](docs/PUBLICACION.md#flujo-de-candidata-y-aprobación-por-artefacto-sec05sec06)).
- **Ejecución local:** `./dev up` compila y abre WasOS en este equipo; `./dev run` reutiliza la última compilación sin levantar Nginx.
- **Atajos útiles:** `Ctrl+T` nueva pestaña · `Ctrl+D` duplicar pestaña · `Ctrl+W` cerrar pestaña · `Ctrl+E` selector de red (`RED OK` / `LOCAL` / `ESTANCO`) · `Ctrl+B` segundo plano (`PAUSA` / `FONDO`) · `Ctrl+Shift+U` toggle `wasi-lite` por pestaña · `Ctrl+Shift+X` purgar caché AOT · `Ctrl+L` barra de direcciones (`Ctrl+C`/`Ctrl+X`/`Ctrl+V`) · `Ctrl+R` recargar · `F11` pantalla completa.
- **Licencia:** el núcleo de WasOS se distribuye bajo **`GPL-3.0-or-later`** ([LICENSE](LICENSE)). El SDK (`sdk/wasos-sdk`, `sdk/template`) se distribuye bajo **`MIT OR Apache-2.0`**.

## 2. Herramientas para crear y publicar apps `.wasm` (Guest / Ecosistema)

El [SDK de Rust](sdk/README.md) permite crear aplicaciones sin compilar el navegador. Elige la [plantilla mínima](sdk/template/src/lib.rs) para buffers fijos, la [plantilla con memoria dinámica](sdk/template-alloc/src/lib.rs) para `Vec`, `String` y `Box` o [Aurora](sdk/template-gpu/src/lib.rs) para shaders WGSL.

**¿Ya tienes una aplicación?** La [guía de compatibilidad](sdk/COMPATIBILITY.md) explica qué lógica puedes conservar, cómo adaptar archivos, red e interfaz y qué límites tienen WASI y los hilos. Para otros lenguajes, comprueba que el módulo generado cumple el contrato [`wasos_v1`](docs/ABI_V1.md).

[Crear una app](sdk/GUIA.md) · [Funciones del SDK](sdk/FUNCIONES.md) · [Guía de publicación](docs/GUIA_APPS.md) · [Instrucciones para agentes](sdk/AGENTS.md) · [Ejemplos](examples/README.md)

### Crear y probar una aplicación

Instala Rust y el destino `wasm32-unknown-unknown`. Desde una copia de la revisión v1, compila la plantilla del SDK sin compilar el host:

```sh
rustup target add wasm32-unknown-unknown
cargo build --manifest-path sdk/Cargo.toml --locked --release \
  --target wasm32-unknown-unknown --target-dir sdk/target -p wasos-template
# Alternativas: -p wasos-template-alloc o -p wasos-template-gpu
# Con un host v1 de la misma revisión ya compilado:
./target/wasos-desktop --check sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm --frames 5
```

Arrastra el módulo al escritorio v1. Para un proyecto independiente conserva las rutas del SDK y su dependencia `crates/wasos-abi` tal como indica el siguiente prompt; el generador antiguo `scripts/wasos-init.py` todavía no incluye esta dependencia y no es una ruta independiente verificada.

> **Para compartir tu app:** envía el archivo `.wasm` o súbelo a un servidor HTTPS. Quien tenga un host compatible con v1 puede abrirlo sin instalar la app. Revisa el modo de red de la pestaña.

### Getting Started con IA (copiar y pegar)

Abre el proyecto de tu aplicación con tu agente de IA y pega este prompt. También funciona en una carpeta vacía. Solo tienes que completar la última línea.

```text
Lleva esta aplicación a WasOS. Si la carpeta está vacía, crea la aplicación descrita al final. Haz el trabajo en este proyecto y entrega el archivo .wasm compilado.

1. Inspecciona el proyecto y sus instrucciones. En una aplicación existente, conserva la lógica y el funcionamiento original. Identifica qué depende del sistema operativo, del navegador o del motor gráfico y adapta esas partes para WasOS.

2. Obtén todos los archivos de una misma revisión que implemente wasos_v1 del repositorio https://github.com/theanibalos/wasos, preferiblemente fijada por SHA. Lee sdk/AGENTS.md, sdk/COMPATIBILITY.md, docs/ABI_V1.md y sdk/FUNCIONES.md. No uses un SDK de los tags v0 anteriores. Para Rust conserva estos archivos:
     crates/wasos-abi/Cargo.toml
     crates/wasos-abi/src/lib.rs
     sdk/wasos-sdk/Cargo.toml
     sdk/wasos-sdk/src/lib.rs
     sdk/wasos-sdk/src/raw.rs
     sdk/wasos-sdk/src/heap.rs
     sdk/wasos-sdk/src/threads.rs
     sdk/LICENSE-MIT
     sdk/LICENSE-APACHE
   - Elige sdk/template/, sdk/template-alloc/ o sdk/template-gpu/ (Cargo.toml y src/lib.rs). Para otros lenguajes, usa la tabla de imports reales y el contrato SQ/CQ de docs/ABI_V1.md, no las funciones de la ABI v0 retirada.

3. En una carpeta libre wasos/, conserva crates/wasos-abi/ y sdk/wasos-sdk/ exactamente en esas rutas; coloca la plantilla elegida en sdk/app/. Así la dependencia ../../crates/wasos-abi del SDK y ../wasos-sdk de la app se resuelven sin Git ni el host. Crea wasos/sdk/Cargo.toml con [workspace], members = ["wasos-sdk", "app"], resolver = "2", y el perfil release de sdk/Cargo.toml. Respeta el workspace existente; no sobrescribas archivos.

4. Implementa la función principal descrita al final. En Rust usa #![no_std], cdylib, wasos_sdk::App y export_app! sin unsafe ni extern "C" en la app. Importa exclusivamente wasos_v1, sin WASI. El SDK expone helpers de alto nivel; no todos son imports individuales. Gestiona permisos, espera, errores y cancelación durante los frames. Consulta las limitaciones vigentes de las operaciones asíncronas.

5. Instala el target Rust si falta con rustup target add wasm32-unknown-unknown. Ejecuta cargo build --manifest-path wasos/sdk/Cargo.toml --target wasm32-unknown-unknown --release. Comprueba los imports/exports con wasm-objdump -x si lo tienes. Usa un host v1 de la misma revisión para probar la función principal; si falta, comunica la limitación en vez de afirmar que la app funciona.

6. Entrega la ruta absoluta del .wasm, las pruebas realizadas y lo que quede pendiente. Para una app autocontenida, indica cómo arrastrar el archivo a la ventana de WasOS. Si requiere carga progresiva, entrega también el manifiesto .wasman y sus recursos con las instrucciones para servirlos y abrir la URL.

Objetivo de la aplicación o función que quiero portar: [DESCRIBE AQUÍ EL OBJETIVO]
```

### Crea y publica tu primera aplicación

El [tutorial de Cuadrado](docs/GUIA_APPS.md#tu-primera-aplicación-publicada) usa el SDK v1 de la misma revisión que el host. Los paquetes SDK de releases históricas v0 no son compatibles; la distribución v1 se validará con su propia candidata.

## Laboratorio local

Desde la raíz, compila y abre WasOS (por defecto abre `https://wasos.app/index.wasm` y levanta Nginx; pasa `http://localhost:8080/index.wasm` para abrir el directorio local).

```sh
./dev up
```

El directorio es otra aplicación Wasm. Usa la rueda o las flechas para ver todas las tarjetas. También puedes abrir directamente `http://localhost:8080/cyberrun.wasm` o `http://localhost:8080/scene3d.wasm`. La prueba de bloqueo abre deliberadamente un módulo inválido para WasOS. La demo progresiva requiere un recurso montado para mostrar datos.

- `examples/<nombre>/main.rs` contiene cada aplicación independiente. Para añadir una, crea su carpeta y añade una tarjeta en `examples/index/main.rs`.
- `www/` contiene los binarios publicados, incluido el caso de bloqueo `evil.wasm`. Las pruebas de integración usan estos mismos archivos sin necesitar Docker. Los módulos sintéticos específicos de las pruebas siguen en `crates/wasos-app/tests/fixtures/`.
- Nginx monta `www/` en solo lectura y solo publica rutas de la forma `/nombre.wasm` en la interfaz local. Negocia Brotli y gzip al vuelo. WasOS solicita `identity` y recibe los bytes originales, también en peticiones de rango.

Para recompilar las aplicaciones, comprobar el laboratorio y detener el servidor cuando termines, usa los siguientes comandos. La prueba de compresión utiliza el ejecutable `brotli`.

```sh
rustup target add wasm32-unknown-unknown
./dev wasm
./dev lab
./dev down
```

## Elegir la tarjeta gráfica en Linux

En el escritorio con GPU aislada, abre el indicador de seguridad de la barra superior o pulsa **Ctrl+I**. Pulsa **Elegir GPU** y selecciona una tarjeta por su nombre, **Automática**, **Rendimiento** o **Ahorro**. El menú marca la selección actual. La opción Software corresponde a un adaptador de CPU.

Guarda tu trabajo antes de confirmar **Reiniciar**. Se cerrarán todas las pestañas y WasOS volverá a abrir la página o archivo de arranque con el mismo perfil de seguridad. **Cancelar** conserva la sesión. La elección se mantiene hasta salir del programa.

También puedes consultar los adaptadores Vulkan por terminal. Para aplicaciones de terceros conserva `--third-party`.

```sh
./target/wasos-desktop --list-gpus
./target/wasos-desktop --desktop --third-party --gpu-adapter performance
```

| Opción de `--gpu-adapter` | Selección del auxiliar GPU |
|---|---|
| `auto` (predeterminada) | Al inicializar, prefiere bajo consumo salvo que haya una sesión con perfil pesado. Admite renderizado por software. El operador puede forzar la preferencia con `WASOS_GPU_HIGH_PERF=1` o `0`. |
| `performance` | Prueba primero las dedicadas y después las integradas. |
| `eco` | Prueba primero las integradas y después las dedicadas. |
| `10de:1f99` (ejemplo) | Solo tarjetas con el ID de fabricante y dispositivo indicado por `--list-gpus`. |
| `index:0` o `name:GeForce` | Solo el índice indicado o los nombres que contienen el texto. El índice puede cambiar al reiniciar. |

La tarjeta se elige al abrir el dispositivo, sin cambiarla durante la ejecución según los FPS. Los perfiles `performance` y `eco` respetan el orden de Vulkan dentro de cada tipo. Si ninguna dedicada o integrada puede abrirse, el servicio devuelve GPU no disponible. El tipo de tarjeta orienta la elección, pero los FPS y el consumo dependen de la aplicación y del transporte a la pantalla.

Con el auxiliar aislado, la opción de arranque prevalece sobre `WASOS_GPU_ADAPTER`. En el laboratorio también puedes usar `WASOS_GPU_ADAPTER=eco ./dev run`. Reinicia el escritorio para cambiar la selección.

## Compilación remota (opcional)

Con un host Debian remoto configurado en `infra/builder/` (ignorado por Git), ejecuta `./dev --remote build` y abre el resultado con `./target/wasos-desktop --desktop` (o `./dev --remote up` para compilar en remoto y abrir aquí). Los modos `check`, `browser` y `test` ejecutan las comprobaciones en el servidor sin compilar en el portátil.

## Compilación local

Los perfiles de desarrollo y pruebas omiten símbolos de depuración y conservan las aserciones y la detección de desbordamientos. Para depurar con símbolos completos, ejecuta `CARGO_PROFILE_DEV_DEBUG=2 cargo build --locked -p wasos-app --all-features`. Para una prueba usa `CARGO_PROFILE_TEST_DEBUG=2 cargo test --locked -p wasos-app --all-features --test browser`.

Por defecto Cargo usa cuatro trabajos y cada ejecutable de pruebas usa dos hilos. Cada prueba de retirada puede lanzar su propia compilación. Ajusta `CARGO_BUILD_JOBS` y `RUST_TEST_THREADS` según la memoria disponible. El script `scripts/test-cached.sh` usa un hilo de pruebas por defecto y aprovecha sccache cuando está instalado.

Para verificar los perfiles ejecuta `python3 scripts/check-build-profiles.py -v`. Cambiar de perfil conserva los artefactos anteriores en `target/`.

## Arranque mínimo y pruebas

El binario arranca sin proveedores por defecto. Las features alpha y beta activan los dobles de prueba.

```sh
cargo run --locked -p wasos-app
./dev test
cargo test --locked -p wasos-app --test scenario
```

| Para entender… | Leer |
|---|---|
| Qué queremos facilitar y cómo medirlo | [Visión](VISION.md) |
| Qué decisiones conservar al cambiar piezas | [Principios](PRINCIPLES.md) |
| Qué pertenece al núcleo | [Arquitectura](ARCHITECTURE.md) |
| Qué ataques debe resistir cada frontera | [Modelo de amenazas](SECURITY.md) |
| Qué construir ahora y cómo demostrarlo | [Checklist](ROADMAP_CHECKLIST.md) |
| Cómo retomar el trabajo con otro agente | [Instrucciones](AGENTS.md) |
| Qué falta investigar antes de decidir | [Preguntas abiertas](OPEN_QUESTIONS.md) |

Para continuar con otro agente

> Lee AGENTS.md y toma solo el primer ID abierto de la fase activa en ROADMAP_CHECKLIST.md.
