# THR02 · Cálculo Rust con un auxiliar

El SDK expone `threads::parallel` bajo la feature opcional `threads`. El host conserva la autorización del perfil pesado, cuotas, plazo del frame y cierre de la sesión establecidos en [THR01](THR01.md). No hay cambios en el runtime ni en la ABI. La app principal mantiene la E/S y el auxiliar intercambia un par de escalares u32 sin referencias prestadas.

## Archivos y ejecución

- `sdk/wasos-sdk/Cargo.toml`, `src/{lib,raw,heap,threads}.rs`, `sdk/template-threads/`, guías del SDK y registro de seguridad. Pila de 16 páginas por instancia al primer uso, publicación atómica, acceso exclusivo al heap y estado de aplicación transferible entre hilos solo para tipos Send.
- `fixtures/thr02.wasm` compilado desde la plantilla con `--features probe`. Casos reales en `crates/wasos-app/tests/abi_process/thr01_tests.rs`.
- Debian/Xeon. Rust 1.99.1 para el proyecto estándar. Para la plantilla se usó rustup aislado en tmpfs con nightly 1.103.0 (6537fe452) y rust-src. Desde el espejo remoto se ejecutaron `bash sdk/template-threads/build.sh` y `bash sdk/template-threads/build.sh --features probe`. Se verificó con cmp la reproducción exacta de la muestra. SHA-256 `e0ea300e7c92d9785c1fc6d0198e05b05825f89b982aecc9f07b086fd3b7ed06`.
- Antes y después, `cargo build --manifest-path sdk/Cargo.toml --release --workspace --locked --target wasm32-unknown-unknown` con directorios de salida separados. cmp confirmó igualdad byte a byte de las tres plantillas estándar (básica, alloc y GPU). Esta comparación mide la ausencia de cambios en esos binarios, no una aceleración de las tareas paralelas.

## Pruebas y amenazas

- `./dev --remote case wasos-app abi_wasm_threads --test abi_process --all-features` pasó antes y después. Los casos THR01 cubren barrera, cierre, saturación y bloqueo de hilos.
- `./dev --remote case wasos-app sdk_threads_ --test abi_process --all-features` pasó los dos casos. `sdk_threads_denied` comprueba el rechazo sin autorización. `sdk_threads_parallel` verifica 32 frames con asignaciones y resultados distintos de ambos hilos, rechaza tareas anidadas y provoca una trampa en el auxiliar. El frame 33 solo muestra verde si la unión devuelve −2 y el SDK impide reutilizar la pila. Al cerrar se espera la desaparición del proceso y se comprueba que no queden hijos.
- `cargo fmt --manifest-path sdk/wasos-sdk/Cargo.toml`, `cargo fmt --manifest-path sdk/template-threads/Cargo.toml`, `python3 scripts/gen-ai-context.py` y `python3 scripts/gen-ai-context.py --check`.

## Límites y relevo

La plantilla tiene su propio workspace para evitar la unificación de features. Requiere nightly, permite un auxiliar simultáneo y fija un máximo de 64 MiB. La pila auxiliar de 1 MiB no tiene página de guarda dentro de la memoria compartida. Un fallo en la sección crítica del asignador puede detener el progreso de esa instancia hasta el límite del frame. No se garantiza compatibilidad con TLS, pthreads ni motores concretos. Al modificar la plantilla o el SDK, reconstruir y comparar la muestra antes de repetir los casos.

## Incidencias durante la validación

La primera ejecución de `./dev --remote gate` pasó los 59 casos de abi_process y se interrumpió durante release (143). Dos repeticiones fallaron con 58/59 en `br03_fetch::child_fetch_granted` (br03_fetch.rs, línea 238). Se reprodujo con `./dev --remote case wasos-app child_fetch_granted --test abi_process --all-features`. La cancelación de la segunda petición devolvió −3 en el hijo frente a 0 en local. Los cuatro casos de hilos pasaron. No se modificó el contrato de red ni la aserción.

Se ajustó `crates/wasos-app/tests/abi_process/br03_fetch.rs` para volver a bloquear el transporte antes de la segunda solicitud y exigir cancelación con resultado 0 en ambos modos. Pasaron rustfmt --check y la comprobación de AI_CONTEXT. El reintento remoto de `child_fetch_granted` quedó bloqueado antes de sincronizar por SSH (No route to host).

## Cierre · 2027-01-01

Recuperado Debian/Xeon, pasó `./dev --remote case wasos-app child_fetch_granted --test abi_process --all-features`. Tras sincronizar la auditoría de dependencias del bloque de red y repetir un timeout en la preparación de GPU sin cambiar plazos ni aserciones, pasó `./dev --remote gate`. Se verificaron los cuatro casos THR01/02, los 59 de abi_process, las 20 retiradas y los 9 del SDK. No se alteró la ABI de hilos.
