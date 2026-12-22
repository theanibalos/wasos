# Evidencia GAME01 · Juegos existentes con teclado y cambio de foco

- **Propiedad comprobada:** Las demos reales `www/paddle.wasm` y `www/scene3d.wasm` progresan con teclado, conservan su estado al cambiar de foco a otra pestaña y reanudan sin teclas atascadas ni fuga de entrada hacia la pestaña oculta.
- **Archivos tocados:**
  - `crates/wasos-app/tests/display.rs` (`desktop_game_resume`, `desktop_game_focus_loss`)
- **Entorno:** `./dev --remote` (Debian 13 Xeon).
- **Comandos y resultados:**
  - `./dev --remote case wasos-app desktop_game_ --test display --all-features` → `desktop_game_resume ... ok`, `desktop_game_focus_loss ... ok` (`0.36s`).
  - Retirada de `input` y `gpu`: verificada dentro de `./dev --remote gate`.
- **Ataque simulado y contención:** En `desktop_game_focus_loss` se pulsa una tecla en `paddle`, se cambia el foco a `scene3d`, se comprueba `Err(InputError::NotFocused)` para `paddle`, se envía una tecla a `scene3d` y al volver a `paddle` `poll_tab_input` devuelve `Ok(None)` sin entrada residual.
- **Limitaciones y próximo ID:** La sesión física en escritorio local (`./dev build && ./dev run`) con teclado real queda para verificación manual del usuario. Siguiente ID: `OS05`.
