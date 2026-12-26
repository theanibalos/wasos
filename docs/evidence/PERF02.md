# PERF02 · Fluidez y medición en la demo egui

Destino local de laboratorio, 24 de diciembre de 2026. La demo usa el reloj y los eventos de su instancia. El botón FPS arranca desactivado. Al apagarlo se descartan el último tiempo y los acumuladores. Cada muestra de al menos 500 ms informa de la frecuencia, el intervalo medio y el pico. El tiempo incluye esperas entre llamadas y no permite certificar presentaciones físicas.

## Cambios

- `examples/egui_demo/main.rs` mantiene el ángulo acotado y refleja el argumento antes de aproximar seno y coseno. La prueba sobre 20 001 ángulos falló con el cálculo previo y pasa con error absoluto inferior a 0,00001.
- `examples/egui_demo/meter.rs` dibuja el interruptor y los valores con la misma interfaz local. `examples/egui_demo/egui_wasos.rs` reutiliza los buffers cuando el panel permanece igual, vuelve a escribir ante cambios y reintenta tras un fallo de escritura.
- `www/egui_demo.wasm` es el único ejecutable de esta entrega. No hay atajos globales ni cambios del host o de la ABI. Se actualizan el checklist, la ficha, el manual y el registro de riesgos.

## Verificación

```sh
rustc --edition=2024 --test examples/egui_demo/main.rs -o target/egui-tests
target/egui-tests
rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib -C opt-level=s -C panic=abort -C strip=symbols examples/egui_demo/main.rs -o www/egui_demo.wasm
./dev --local case wasos-app egui_wasos_ --test gpu --all-features
./dev --local gate
```

- 4/4 locales. `demo_frame_meter` mide 25 intervalos de 20 ms y una pausa de 500 ms. `demo_frame_meter_isolation` simula un retroceso del reloj y la desactivación para comprobar que la siguiente muestra no hereda tiempos. `demo_rotation_continuity` comprueba la rotación. `demo_fps_button_and_vertex_reuse` comprueba clic, reutilización, cambio de cifras y retirada.
- 2/2 GPU. `egui_wasos_panel_and_3d_viewport` conserva la geometría y los controles. `egui_wasos_isolation_attack` comprueba importaciones, aislamiento y denegación del selector sin gesto.
- Comprobación adicional local con `target/release/deps/egui-switch`, auxiliar temporal de prueba. A 320 × 240, pulsar en (64, 178), soltar y avanzar 25 intervalos de 20 ms dibujó 50 FPS, MS 20 y MAX 20. Un segundo clic retiró las cifras. La prueba usa tiempos simulados. El fichero servido por localhost:8080 coincide con el generado (SHA-256 `5bc938fd078ff98078118fde9eec140584e1a34d27b94553b6ae3bc14c70bf3b`).
- La regresión local inicial pasó los casos de navegador y publicación antes de interrumpirse en las retiradas (salida 130). Posteriormente, la regresión completa del workspace y las retiradas se ejecutaron y pasaron sobre `8c6aa30` durante el cierre de [GP04](GP04.md) (con `abi_child::tests::abi_child_sandboxed_roundtrip` verificado con FDs limpios en 0,06 s). **PERF02 cerrado `[x]`.**
