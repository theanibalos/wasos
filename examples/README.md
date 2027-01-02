# Ejemplos de apps `.wasm` para WasOS (Guest)

Este directorio contiene **aplicaciones WebAssembly independientes** que se ejecutan *dentro* de WasOS.

> [!NOTE]
> **Separación clara:** aquí no va código del navegador ni dependencias del host, salvo el contrato puro compartido `crates/wasos-abi`. Cada carpeta compila a un único archivo `.wasm` (`wasm32-unknown-unknown`, sin WASI) que solo usa los imports de la ABI `wasos_v1`.
>
> - Para el contrato completo y cómo **publicar tu propia app `.wasm`**, lee [docs/GUIA_APPS.md](../docs/GUIA_APPS.md).
> - Para compilar o probar el **navegador WasOS**, lee [docs/DESARROLLO.md](../docs/DESARROLLO.md).

## Catálogo de ejemplos

| Categoría | Carpeta | Qué demuestra |
| --- | --- | --- |
| Catálogo y páginas | `index/`, `blog/`, `progressive/` | Menú principal, navegación y carga progresiva con `.wasman` |
| UI y texto | `canvas/`, `cursor/`, `texto/`, `egui_demo/` | Dibujo 2D, entrada de ratón/IME/portapapeles y adaptador `egui_wasos.rs` (`SDK01`) |
| Juegos | `paddle/`, `cyberrun/`, `pacman3d/` | Bucle de juego, entrada continua y 3D |
| Audio y vídeo | `audio/`, `player/` | Salida PCM por sesión y reproducción multimedia (`media_ctrl` / `IoOp::Media*`) |
| GPU / shaders / cómputo | `scene3d/`, `chat/` | Shaders WGSL, buffers, texturas y `gpu_submit`; inferencia local sandboxed en `ESTANCO` (`CMP03`) |
| Servicios locales (M36) | `devserver/` | Almacén KV HTTP efímero en `127.0.0.1:7788` con inspector en vivo y cero disco |

## Compilar los ejemplos

Con el target de WebAssembly instalado:

```sh
rustup target add wasm32-unknown-unknown
./dev wasm
```

Abre WasOS y arrastra un archivo `.wasm` desde `www/` hasta la ventana. Por ejemplo, `www/paddle.wasm` se abre en una pestaña nueva sin levantar el servidor.

La muestra `progressive.wasm` funciona en modo autocontenido si falta su manifiesto. El [Nginx del laboratorio](../infra/nginx.conf) sirve los archivos auxiliares de `player` a `player4`. Para probar la carga por rangos con datos reales, prepara la [muestra de vídeo](../docs/DESARROLLO.md#vídeo-de-laboratorio-lab02). Para tu propia aplicación, consulta la [guía de publicación](../docs/GUIA_APPS.md).

## Un servidor en una pestaña

Abre `www/devserver.wasm` en WasOS y deja la pestaña activa. La [demo](devserver/main.rs) solicita permiso para escuchar en `127.0.0.1:7788`. Mientras espera autorización no abre el puerto. Al autorizarlo, la pestaña pasa a modo local y queda sin acceso a Internet. Espera a que el inspector indique que escucha en el puerto solicitado. Desde otra terminal del mismo equipo, prueba con datos ficticios.

```sh
curl --noproxy '*' --max-time 5 http://127.0.0.1:7788/health
```

Comprueba que la respuesta identifica a `wasos-devserver` antes de escribir.

```sh
curl --noproxy '*' --max-time 5 -X PUT --data-binary 'wasos-m36' http://127.0.0.1:7788/kv/proyecto
curl --noproxy '*' --max-time 5 http://127.0.0.1:7788/kv/proyecto
```

La última devuelve `wasos-m36`. Observa las peticiones en la pestaña y ciérrala. La sesión libera el puerto y descarta sus datos. Otros procesos locales pueden conectarse mientras escucha. Evita datos privados.

Para reutilizar la idea, el SDK expone TCP mediante `local::{listen, accept, recv, send, close_conn, close_listener}`. La demo interpreta HTTP en el propio Wasm. Puedes cambiar el protocolo y la interfaz por separado.

También puedes compilar tu propia app **fuera de este repositorio** usando `rustc`, `clang` o `zig` directamente (ver comandos en [docs/GUIA_APPS.md](../docs/GUIA_APPS.md)).

## SDK disponible

- El [SDK independiente](../sdk/README.md) ofrece funciones seguras sobre los [imports estándar](../docs/ABI_V1.md). Compara [Aurora](../sdk/template-gpu/src/lib.rs) con [scene3d](scene3d/main.rs) para ver dos formas de enviar comandos GPU. Aurora se compila con Cargo desde el SDK.
- **Adaptador `egui` (`SDK01`):** `examples/egui_demo/egui_wasos.rs` sirve como referencia adicional de UI.
