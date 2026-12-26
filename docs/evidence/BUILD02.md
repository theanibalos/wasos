# BUILD02 · Paralelismo del compilador remoto

Debian, 24 vCPU, 62 GiB de RAM utilizables, tmpfs de 28 GiB y rustc 1.99.1. El ajuste de `scripts/remote-build.sh` distingue el navegador de las pruebas que lanzan Cargo por copia. Cambios asociados en `scripts/test-dev.py`, `docs/DESARROLLO.md`, el checklist y esta evidencia. Se conservan el flujo local, los perfiles, las pruebas Rust y la configuración de caché.

## Mediciones previas recuperadas del espacio de trabajo

Se reutilizaron los registros locales de `target/bench-xeon.py` en `target/bench-build.log` y `target/bench-removal.log`. Estos archivos de trabajo no se versionan. Las órdenes medidas en la VM fueron las siguientes, con `TMPDIR=/mnt/wasos-tmp`, `CARGO_NET_OFFLINE=true` y los valores de `CARGO_BUILD_JOBS` y `RUST_TEST_THREADS` de la tabla.

```sh
cargo build --locked -p wasos-app --all-features
./scripts/test-cached.sh --locked -p wasos-app --test removal -- --exact remove_abi remove_audio remove_blocks remove_cache remove_gpu remove_https remove_input remove_nav
```

| Carga | Trabajos × hilos | Segundos | Pico RAM VM (GiB) | Aciertos sccache |
|---|---:|---:|---:|---:|
| Navegador | 10 × 2 | 42,66 / 43,31 | 4,56 | — |
| Navegador | 16 × 2 | 41,42 / 42,91 | 4,55 | — |
| Navegador | 24 × 2 | 41,01 / 40,51 | 4,62 | — |
| Ocho retiradas | 4 × 4 | 177,39 | 15,10 | 54,03 % |
| Ocho retiradas | 4 × 6 | 170,33 | 17,01 | 57,28 % |
| Ocho retiradas | 3 × 8 | 138,99 | 22,15 | 52,97 % |

Cada compilación empezó con un `CARGO_TARGET_DIR` vacío, en orden 10, 16, 24, 24, 16, 10. Los seis binarios anunciaron 17 proveedores. Con 24 trabajos el promedio bajó de 42,99 a 40,76 s (5,2 %). Para las retiradas se partió en cada tanda de una copia de la misma caché persistente y una salida vacía. Pasaron los ocho casos en cada tanda. Con 3 × 8 el tiempo bajó un 21,6 % frente a 4 × 4 y el tmpfs alcanzó 8,34 GiB. Hubo una sola tanda por configuración de retirada. El resultado depende de la carga y tiene un coste adicional de memoria.

## Verificación

```sh
./dev --remote status
python3 scripts/test-dev.py -v Workflow.test_remote_nested_limit
python3 scripts/test-dev.py -v Workflow.test_remote_build_jobs Workflow.test_remote_nested_limit
time ./dev --remote gate >target/build02-gate.log 2>&1
```

Los casos son de unittest y se ejecutan también dentro de la puerta en Debian. El doble de SSH registra la orden y devuelve 42. La prueba válida comprueba 24 trabajos para build. La adversarial detecta que se propague un límite incorrecto a las compilaciones anidadas, donde reutilizar 24 trabajos con ocho retiradas permitiría solicitar 192. Al exigir 3 × 8 fallaron los tres subcasos con el valor anterior 4 × 4. Tras ajustar el script pasaron test, gate y case con remove_blocks. Se comprueba la orden generada con las opciones predeterminadas, sin imponer límites de sistema a procesos externos.

La puerta remota terminó con código 0 en 4 min 52,91 s. Pasaron formato, cargo check, las dos pruebas de perfiles, las cinco del flujo, la comprobación de fronteras y mapa, browser con todas las features y la regresión del workspace. El registro contiene 214 ejecuciones Rust aprobadas, incluidas las invocaciones anidadas, con cero fallidas o ignoradas. Las 17 pruebas de retirada tardaron 283,69 s frente a 313,57 s en el registro anterior de BUILD01 (`target/remote-gate.log`). Los aciertos globales de sccache fueron 65,48 % frente a 69,64 %. Esta comparación entre puertas no controla el estado de la caché. Persisten los avisos de obsolescencia de rustls en wasos-https. Queda habilitado TX01.
