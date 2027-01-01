# Un cálculo Rust en paralelo

Esta plantilla se compila aparte para que Cargo no unifique la feature `threads` con las plantillas monohilo. El host debe autorizar el perfil pesado antes de instanciar el módulo. Si no está autorizado, usa una compilación monohilo distinta. No se puede pedir el permiso desde el módulo rechazado.

Desde la raíz del proyecto, con Rust nightly y el componente rust-src (probado con 1.103.0-nightly, 6537fe452):

```sh
rustup toolchain install nightly --profile minimal --component rust-src
bash sdk/template-threads/build.sh
```

El script reconstruye core y alloc con atomics, importa memoria compartida de `wasos_v1` con máximo de 64 MiB y exporta la entrada auxiliar. Sin CARGO_TARGET_DIR el resultado queda en `sdk/template-threads/target/wasm32-unknown-unknown/release/wasos_template_threads.wasm`. Mantén el directorio de compilación fuera del árbol sincronizado al trabajar con el builder remoto.

Desde el frame, pasa una función sin capturas y un entero. El cierre local puede tomar referencias a los datos del hilo principal.

```rust
let (auxiliar, local) = wasos_sdk::threads::parallel(
    |x| x.wrapping_mul(2), 21, || 7,
)?;
```

El SDK admite una tarea simultánea por instancia. El auxiliar recibe y devuelve un u32. Mantén en el principal los servicios del host, la entrada y la GPU. El SDK reserva al primer uso una pila descendente de 1 MiB que conserva hasta el cierre. Evita la recursión y los arrays grandes en la pila. La memoria lineal compartida no tiene páginas de guarda entre pilas. Usa el asignador de la plantilla para datos dinámicos. No presupongas soporte para TLS de terceros ni para `std::thread`.

`Busy` rechaza la reentrada. `Memory` y `Spawn` indican fallo antes de ejecutar el cierre local. Tras `Join` o `Incomplete` deja de programar tareas y reinicia la instancia. El host aplica el plazo del frame. No esperes desde el auxiliar a que el principal complete la unión.

Para regenerar la muestra de integración ejecuta el script con `--features probe` y copia el Wasm resultante a `fixtures/thr02.wasm`. Esta variante comprueba el rechazo anidado y provoca un fallo deliberado con dt=33 para verificar que la pila no se vuelve a usar. No la distribuyas como aplicación.
