# BUILD03 · Hijo ABI actualizado en pruebas del escritorio

## Alcance

Debian x86_64 por SSH, Rust 1.99.1. Base `7b2b83b` con los cambios locales de pruebas de ABI y red presentes al comenzar. El host de pruebas da preferencia al hijo del directorio de perfil de Cargo. Compilar solo el paquete de la aplicación puede dejar allí una versión anterior de `wasos-abi-child`.

En `scripts/build-workflow.sh`, las rutas de prueba de escritorio de `./dev` piden a Cargo el binario de `wasos-worker` con el lockfile antes de las pruebas. `scripts/test-dev.py` verifica el orden y simula un fallo de compilación con un ejecutable anterior presente. Debe devolver 42 sin iniciar los tests. En `crates/wasos-app/tests/abi_process.rs`, DIR01 usa el turno aislado que utiliza el escritorio al recibir un trap Wasm. Se exige ExecutionFailed, instancia retirada, hijo recogido, cero permisos de carpeta y archivo y contenido intacto. La prueba adversarial comprueba que las rutas prohibidas y la salida de red en ESTANCO se rechazan. No se modificaron las políticas de ejecución, las cuotas ni el protocolo.

## Reproducción en Debian

```sh
./dev --remote case wasos-app release_supported_profile --test release --all-features
./dev --remote case wasos-app _ --test abi_process --all-features -- --test-threads=1
./dev --remote case wasos-app abi_process_dir_ --test abi_process --all-features
./dev --remote gate
./dev --remote case wasos-app _ --test abi_process --all-features -- --test-threads=1
./dev --remote case wasos-app controlled_network --test net --all-features -- --test-threads=1
./dev --remote case wasos-app gpu_attack_cases --test gpu --all-features -- --test-threads=1
./dev --remote case wasos-app release_supported_profile --test release --all-features -- --test-threads=1
```

Antes del ajuste, `release_supported_profile` fallaba en su primer frame con ExecutionFailed. Se repitió el mismo comando después de añadir la compilación del hijo y pasó. La batería ABI pasó de 21/55 en la revisión previa a 54/55. El caso restante de DIR01 esperaba la salida del proceso tras llamar a la función de bajo nivel que comunica el trap. Tras usar `step_tab_frame_isolated`, ambos casos de carpetas pasaron (2/2).

## Resultado y relevo

`./dev --remote gate` terminó con código 0. La suma de informes Rust fue 310 aprobaciones, cero fallos y cero ignoradas, incluidas 20 retiradas y las cuatro pruebas de publicación. Pasaron 21 pruebas Python, incluida `test_stale_abi_child_build_failure_stops_tests`. Tras la puerta se verificaron por separado, con todas las funcionalidades, los 55 casos ABI (0 filtrados), el observador de red (1/1), las tres denegaciones GPU (3/3) y el perfil de terceros (1/1). Estos resultados se solapan con la puerta. `git diff --check` pasó.

La verificación cubre el perfil de depuración de las órdenes indicadas y el flujo de pruebas de `./dev`. No certifica combinaciones de binarios de distintas revisiones ni una instalación de producción. El observador de red usa loopback controlado. La prueba de carpetas provoca un trap Wasm, no una señal del sistema operativo. Sigue pendiente PERF05 con su matriz física. No se inició otra tarea.
