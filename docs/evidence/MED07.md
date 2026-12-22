# Evidencia MED07 · Material de vídeo en malla 3D en movimiento

- **Propiedad comprobada:** Una app distinta de `player` aplica una textura de vídeo dinámica sobre una malla 3D con `GpuVertexLayout::Pos3Normal3Uv2` (`4`), `depth_test` y `cull_back`. Al girar 180° en Y la cara trasera con el material queda oculta por oclusión/culling; no se duplica el flujo de audio; cerrar la app invalida su material y libera VRAM inmediatamente.
- **Archivos tocados:**
  - `examples/scene3d/main.rs` (añade personaje 3D original en movimiento; `MAX_FLOATS = 8640`) y `www/scene3d.wasm` recompilado
  - `crates/wasos-app/tests/player.rs` (`video_material_on_moving_mesh`, `video_material_stale_frame`)
- **Entorno:** `./dev --remote` (Debian 13 Xeon).
- **Comandos y resultados:**
  - `./dev --remote case wasos-app video_material_ --test player --all-features` → `video_material_on_moving_mesh ... ok`, `video_material_stale_frame ... ok` (`0.14s`).
  - `./dev --remote wasm` → compilación de demos Wasm `ok` (`www/scene3d.wasm`).
- **Ataque simulado y contención:** `video_material_stale_frame` destruye la app A con textura activa, confirma `total_vram_bytes == 0` y comprueba que la app B no puede reutilizar el handle `1` anterior (devuelve `InvalidHandle` = `-1`).
- **Limitaciones y próximo ID:** Ninguna para la ruta automatizada de MED07. La verificación visual interactiva en ventana local sigue disponible con `./dev build && ./dev run`.
