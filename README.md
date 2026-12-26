# WasOS

Un navegador nativo para abrir aplicaciones WebAssembly desde una URL o un archivo local. La apuesta es que publicar software sea tan sencillo como compartir un enlace.

En este repositorio conviven **dos mundos separados**:

1. **El Navegador WasOS (Host / Runtime)** — el motor nativo, el aislamiento en subprocesos y los controles de seguridad.
2. **Herramientas para crear y publicar apps `.wasm` (Guest / Ecosistema)** — independientes del navegador; un autor de apps no necesita compilar el host ni depender de sus crates.

## 1. El Navegador WasOS (Host / Runtime)

- **Rutas:** `crates/` (runtime, ABI, sandbox, red, display, GPU, media), `scripts/` (auditoría, fuzzing, puerta de publicación) e `infra/` (laboratorio Nginx y VM de compilación).
- **Documentación:** [Manual de desarrollo](docs/DESARROLLO.md) · [Publicación del navegador](docs/PUBLICACION.md) · [Decisión humana](docs/DECISION_PUBLICACION.md) · [Arquitectura](ARCHITECTURE.md) · [Seguridad](SECURITY.md)

- **Distribución (Linux `x86_64`):** `./scripts/package-appimage.sh` genera un AppImage portable (`dist/WasOS-<ver>-x86_64.AppImage`) y `./scripts/package-release.sh` genera el tarball (`dist/wasos-<ver>-linux-x86_64.tar.gz`) con `SHA256SUMS.txt` (automatizados en `.github/workflows/release.yml`).
- **Ejecución local:** `./dev up` compila y abre WasOS en este equipo; `./dev run` reutiliza la última compilación.
- **Atajos útiles:** `Ctrl+T` nueva pestaña · `Ctrl+D` duplicar pestaña · `Ctrl+W` cerrar pestaña · `Ctrl+E` selector de red (`RED OK` / `LOCAL` / `ESTANCO`) · `Ctrl+B` segundo plano (`PAUSA` / `FONDO`) · `L` barra de direcciones (`Ctrl+C`/`Ctrl+X`/`Ctrl+V`) · `R` recargar · `F11` pantalla completa.
- **Licencia:** el núcleo de WasOS se distribuye bajo **`GPL-3.0-or-later`** ([LICENSE](LICENSE)). El SDK (`sdk/wasos-sdk`, `sdk/template`) se distribuye bajo **`MIT OR Apache-2.0`**.

## 2. Herramientas para crear y publicar apps `.wasm` (Guest / Ecosistema)

- **Rutas:** [sdk/](sdk/README.md) (workspace independiente `wasos-sdk` + plantilla `template` sin `extern "C"` ni `unsafe`), [examples/](examples/README.md) (apps `.wasm` de referencia en `wasm32-unknown-unknown`) y `www/` (binarios compilados servidos en el laboratorio).
- **Documentación:** [Guía para crear y publicar apps `.wasm`](docs/GUIA_APPS.md) · [SDK independiente (`wasos-sdk`)](sdk/README.md) · [Instrucciones para agentes (SDK)](sdk/AGENTS.md) · [Índice de ejemplos](examples/README.md)
- **Sin acoplamiento:** cualquier lenguaje que compile a `wasm32` (Rust `no_std`, C, Zig, AssemblyScript, WAT) puede publicar un `.wasm` compatible con `wasos_v0` sin WASI ni dependencias del host.

### Getting Started con IA (copiar y pegar)

Abre una carpeta vacía con tu agente de IA y pega este prompt sustituyendo la última línea por tu idea:

```text
Crea una aplicación WebAssembly independiente para WasOS en esta carpeta.

1. Lee primero la guía autocontenida del SDK y la plantilla de referencia:
   - https://raw.githubusercontent.com/theanibalos/wasos/main/sdk/AGENTS.md
   - https://raw.githubusercontent.com/theanibalos/wasos/main/sdk/template/src/lib.rs
2. Crea un proyecto Rust `#![no_std]` con `crate-type = ["cdylib"]` usando:
   `wasos-sdk = { git = "https://github.com/theanibalos/wasos", package = "wasos-sdk" }`
   (sin `std`, sin WASI, sin `unsafe` ni `extern "C"`, implementando `wasos_sdk::App` y `wasos_sdk::export_app!`).
3. Respeta estrictamente las cuotas por defecto de WasOS (`<= 1 MiB` de `.wasm`, `<= 8 MiB` de memoria lineal, sin llamadas de red/archivos/portapapeles dentro de `wasos_init`).
4. Instala el target si falta (`rustup target add wasm32-unknown-unknown`), compila con `cargo build --target wasm32-unknown-unknown --release`, verifica que el `.wasm` final pesa `<= 1 MiB` y muéstrame la ruta exacta del archivo `.wasm` generado para abrirlo en WasOS.

La app debe hacer lo siguiente: [DESCRIBE AQUÍ QUÉ QUIERES QUE HAGA TU APP]
```

### Crear tu primera app en 4 pasos (Rust `wasos-sdk`)

1. **Instalar el target `wasm32` (una vez):**
   ```sh
   rustup target add wasm32-unknown-unknown
   ```
2. **Editar la plantilla** en [sdk/template/src/lib.rs](sdk/template/src/lib.rs) (si usas un agente de IA, indícale que lea [sdk/AGENTS.md](sdk/AGENTS.md), que es autocontenido).
3. **Compilar a un único `.wasm`:**
   ```sh
   cargo build --manifest-path sdk/Cargo.toml --target wasm32-unknown-unknown --release
   ```
   Genera `sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm` (`<= 1 MiB` y `<= 8 MiB` de memoria lineal en el perfil por defecto).
4. **Probar o publicar:**
   ```sh
   cp sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm www/app.wasm
   ./dev run http://localhost:8080/app.wasm
   ```
   Para publicar, sube el archivo `.wasm` a cualquier servidor HTTPS estático con `Content-Type: application/wasm` (opcionalmente acompañado de un `.wasman` para recursos grandes verificados por SHA-256).

## Laboratorio local

Desde la raíz, inicia Nginx y abre el directorio de aplicaciones en WasOS.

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
