# Ejemplos de apps `.wasm` para WasOS (Guest)

Este directorio contiene **aplicaciones WebAssembly independientes** que se ejecutan *dentro* de WasOS.

> [!NOTE]
> **Separación clara:** aquí no va código del navegador ni dependencias del host (`crates/`). Cada carpeta compila a un único archivo `.wasm` (`wasm32-unknown-unknown`, sin WASI) que solo usa los imports de la ABI `wasos_v0`.
>
> - Para el contrato completo y cómo **publicar tu propia app `.wasm`**, lee [docs/GUIA_APPS.md](../docs/GUIA_APPS.md).
> - Para compilar o probar el **navegador WasOS**, lee [docs/DESARROLLO.md](../docs/DESARROLLO.md).

## Catálogo de ejemplos

| Categoría | Carpeta | Qué demuestra |
| --- | --- | --- |
| Catálogo y páginas | `index/`, `blog/`, `progressive/` | Menú principal, navegación y carga progresiva con `.wasman` |
| UI y texto | `canvas/`, `cursor/`, `texto/`, `egui_demo/` | Dibujo 2D, entrada de ratón/IME/portapapeles y adaptador `egui_wasos.rs` (`SDK01`) |
| Juegos | `paddle/`, `cyberrun/`, `pacman3d/` | Bucle de juego, entrada continua y 3D |
| Audio y vídeo | `audio/`, `player/` | Salida PCM por sesión y reproducción multimedia (`media_*`) |
| GPU / shaders | `scene3d/` | Shaders WGSL, buffers, texturas y `gpu_submit` |
| Servicios locales (M36) | `devserver/` | Almacén KV HTTP efímero en `127.0.0.1:7788` con inspector en vivo y cero disco |

## Compilar los ejemplos

Con el target de WebAssembly instalado:

```sh
rustup target add wasm32-unknown-unknown
./dev wasm
```

Abre WasOS y arrastra un archivo `.wasm` desde `www/` hasta la ventana. Por ejemplo, `www/paddle.wasm` se abre en una pestaña nueva sin levantar el servidor.

Para probar la carga progresiva, sirve el módulo, su manifiesto `.wasman` y los recursos asociados. Inicia el laboratorio con `./dev lab` y abre la URL del módulo, por ejemplo con `./dev run http://localhost:8080/progressive.wasm`. Si arrastras `progressive.wasm`, verás su modo autocontenido. Para preparar los recursos del reproductor, sigue la [guía de vídeo de laboratorio](../docs/DESARROLLO.md).

También puedes compilar tu propia app **fuera de este repositorio** usando `rustc`, `clang` o `zig` directamente (ver comandos en [docs/GUIA_APPS.md](../docs/GUIA_APPS.md)).

## SDK disponible

- **SDK independiente (`sdk/wasos-sdk`):** workspace separado del navegador con wrappers seguros para los 47 imports de `wasos_v0` y la plantilla mínima `sdk/template` (sin `extern "C"` ni `unsafe`). Ver [sdk/README.md](../sdk/README.md).
- **Adaptador `egui` (`SDK01`):** `examples/egui_demo/egui_wasos.rs` sirve como referencia adicional de UI.
