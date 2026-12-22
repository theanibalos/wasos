# IDX01 · Presupuesto de dibujo del índice

Corrección de la regresión comunicada en localhost, independiente del trabajo en curso de OS02.
El host conserva el control del presupuesto de 20 000 000 por frame y la interrupción por agotamiento de UI00.
En `examples/index/main.rs`, después del recorte, se pinta la primera fila de cada rectángulo y se copia dentro del propio framebuffer. El guest sigue presentando RGBA por la misma ABI sin permisos adicionales.

## Reproducción y comprobación

Debian/Xeon remoto, con el árbol de trabajo que incluye cambios previos de OS02.

1. `./dev --remote case wasos-worker index_ --lib -- --nocapture` sobre el binario anterior. Los dos casos de `crates/wasos-worker/src/abi.rs` consumieron las 20 000 000 unidades y fallaron con OutOfFuel.
2. `./dev --remote wasm` regeneró `www/index.wasm`. Al repetir la orden del paso 1 pasaron ambos casos. `index_frame_budget` a 1024 × 768 consumió 9 010 357. `index_resize_attack` arrancó a 320 × 200 e inyectó Resize con ambas dimensiones en i32::MAX. Consumió el evento y gastó 9 010 413. Ambos presentaron 1024 × 768 píxeles opacos con más de un color.
3. En local pasaron `python3 scripts/gen-ai-context.py`, `python3 scripts/gen-ai-context.py --check` y `curl -fsS http://localhost:8080/index.wasm | cmp - www/index.wasm`. Nginx entrega el mismo módulo probado.
4. `./dev --remote gate` terminó con código 0, 248 aprobadas en los resúmenes de Cargo y 0 ignoradas.

## Coste observado

Con instrumentación temporal ya retirada en check_index_frame, `./dev --remote case wasos-worker index_frame_budget --lib -- --nocapture` midió CLOCK_THREAD_CPUTIME_ID alrededor de dos bucles posteriores al primer dibujo. En perfil de pruebas, 20 000 llamadas sin eventos ni presentación dieron 4 807 ns por llamada. Otras 200 alternando MouseMove en (100,100) y (1,100), con presentación comprobada cada vez, dieron 1 167 420 ns por llamada. Incluye la copia del worker. Excluye SDL, composición y arranque. La memoria lineal inicial declarada es de 65 páginas de 64 KiB, incluido el framebuffer de 3 MiB. No se midió la memoria residente del proceso ni se probó la ventana física.

OS02 sigue en curso por separado.
