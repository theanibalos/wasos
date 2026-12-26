# Instrucciones para crear apps con `wasos-sdk` (`wasos_v0`)

Este archivo es autocontenido: contiene todo lo necesario para que una persona o un agente de IA desarrolle una aplicación `.wasm` válida para WasOS usando únicamente esta carpeta `sdk/` (sin necesitar el código fuente del navegador).

## 1. Contrato mínimo y reglas estrictas

- **Sin WASI, sin `env`, sin `std`:** `wasos-sdk` es `#![no_std]` y cero dependencias externas.
- **Monohilo obligatorio:** `wasos-sdk` rechaza en tiempo de compilación `wasm32` con `target_feature = "atomics"`.
- **Sin `unsafe` ni `extern "C"` en la app:** implementa el trait `wasos_sdk::App` y exporta con `wasos_sdk::export_app!(MiApp, MiApp::new());`.
  - Si la app solo usa `surface_present`, `input_poll` y `nav_request` (sin imports asíncronos ni red/archivos/media), puedes añadir `, on_demand` para exportar `wasos_on_demand()`.
- **Exports obligatorios en el `.wasm` resultante:**
  - `memory` (memoria lineal)
  - `wasos_init(width: i32, height: i32) -> ()` — **provisional:** no hagas llamadas de red, archivos, recursos ni portapapeles aquí.
  - `wasos_frame(dt_ms: i32) -> ()` — bucle por frame.
- **Formato de píxeles:** RGBA little-endian (`u32::from_le_bytes([r, g, b, a])`, helper `wasos_sdk::rgba`).

## 2. Cuotas vigentes del runtime

El navegador de escritorio (`wasos-desktop`) arranca por defecto con `AbiLimits::default()`. Existe un perfil ampliado `AbiLimits::heavy_app_profile()` en el motor, pero **solo es asignable por el host** (todavía no hay flag ni diálogo por defecto en el escritorio).

| Límite | `AbiLimits::default()` *(activo por defecto)* | `AbiLimits::heavy_app_profile()` *(solo host)* |
| --- | --- | --- |
| Tamaño `.wasm` | **1 MiB** (`1_048_576` B) | **16 MiB** (`16_777_216` B) |
| Memoria lineal | **8 MiB** (`8_388_608` B) | **256 MiB** (`268_435_456` B) |
| Fuel en `wasos_init` | **2 000 000** | **100 000 000** |
| Fuel por frame | **20 000 000** | **200 000 000** |
| Superficie máx. | `1920 × 1080` | `1920 × 1080` |

Consejo: en apps `#![no_std]` con buffers fijos en el estado (`struct App`), vigila que la suma de arrays estáticos + pila quepa holgadamente en **8 MiB** mientras el perfil por defecto siga activo.

## 3. Mapa completo de los 62 imports de `wasos_v0`

Todos están envueltos de forma segura en `wasos-sdk` (`wasos-sdk/src/raw.rs` + `wasos-sdk/src/lib.rs`).

| Módulo `wasos_sdk` | Imports `wasos_v0` | Total | Notas |
| --- | --- | --- | --- |
| Raíz | `surface_present`, `time_now_ms`, `log`, `nav_request` | 4 | Helpers: `App`, `export_app!`, `Canvas`, `rgba` |
| `input` | `input_poll`, `gamepad_state` | 2 | `input::poll() -> Option<Event>`, `input::gamepad_state(pad)` |
| `gpu` | `gpu_create_buffer`, `gpu_write_buffer`, `gpu_create_texture`, `gpu_write_texture`, `gpu_create_texture_pipeline`, `gpu_create_shader`, `gpu_create_pipeline`, `gpu_submit`, `gpu_destroy` | 9 | Vulkan/wgpu + WGSL; `BufferUsage::{Vertex, Uniform, Index}` |
| `resources` | `resource_info`, `resource_read_start`, `resource_read_poll`, `resource_read_cancel` | 4 | Recursos grandes verificados con manifiesto `.wasman` |
| `audio` | `audio_open`, `audio_write_pcm`, `audio_clock_ms`, `audio_close` | 4 | Salida PCM aislada por sesión |
| `net` | `fetch_start`, `fetch_poll`, `fetch_cancel`, `ws_open`, `ws_send`, `ws_recv`, `ws_close` | 7 | HTTP/HTTPS y WebSocket autorizados por el host |
| `fs` (archivos) | `fs_pick_open`, `fs_pick_poll`, `fs_pick_cancel`, `fs_read`, `fs_write`, `fs_close` | 6 | Requieren gesto de usuario |
| `fs` (directorios) | `fs_dir_pick_open`, `fs_dir_pick_poll`, `fs_dir_pick_cancel`, `fs_dir_list`, `fs_dir_open_file`, `fs_dir_close` | 6 | Tipos: `DirHandle`, `DirPickStatus`; `dir_open_file` devuelve `Result<FileHandle, i64>` |
| `clipboard` | `clipboard_read`, `clipboard_write` | 2 | UTF-8 acotado (`64 KiB`), con foco y gesto |
| `media` | `media_open`, `media_info`, `media_set_paused`, `media_set_volume`, `media_video_planes`, `media_seek`, `media_poll_frame`, `media_release_frame`, `media_close` | 9 | Decodificación aislada en subproceso |
| `storage` | `storage_get`, `storage_set`, `storage_delete` | 3 | Clave-valor aislado por origen |
| `local` | `local_listen`, `local_accept`, `local_recv`, `local_send`, `local_close_conn`, `local_close_listener` | 6 | TCP loopback (`127.0.0.1`) bajo consentimiento del host |

## 4. Eventos de `input::poll()`, teclas y atajos reservados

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
- `F11` (pantalla completa), `Esc` (cerrar ventana)

## 5. Códigos de retorno y error frecuentes

| Código | Significado habitual |
| --- | --- |
| `0` | En `fs_pick_*` / `fs_dir_pick_*`: operación pendiente (volver a hacer poll en el siguiente frame) |
| `> 0` | En `pick_*` / `dir_open_file` / `local_*`: handle válido listo para usar |
| `-5` | Operación prohibida / no autorizada por la política del host |
| `-7` | Generación obsoleta (recurso o handle ya reemplazado/cerrado) |
| `-8` | Operación cancelada por el usuario o por el host |
| `-9` | Gesto de usuario requerido (llamar desde `MouseDown` / `KeyDown` o equivalente) |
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

Artefacto generado:
```text
sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm
```

Probar en WasOS desde la raíz del repo:
```sh
cp sdk/target/wasm32-unknown-unknown/release/wasos_template.wasm www/app.wasm
./dev run http://localhost:8080/app.wasm
```

## 7. Checklist antes de entregar una app

- [ ] No contiene `extern "C"`, `unsafe`, WASI ni imports fuera de `wasos_v0`.
- [ ] No realiza red, archivos, recursos ni portapapeles dentro de `App::init`.
- [ ] Compila limpio con `cargo build --manifest-path sdk/Cargo.toml --target wasm32-unknown-unknown --release`.
- [ ] Tamaño `.wasm <= 1 MiB` y memoria lineal `<= 8 MiB` (para funcionar con `AbiLimits::default()`).
