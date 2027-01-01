# STAB02 · Liberación de recursos tras apertura, cierre y caída

## Propiedad y criterio previo

`crates/wasos-app/tests/stability.rs`: ocho ciclos de calentamiento y 24 medidos por escenario. Un documento sano de control (procesado en el auxiliar ABI 20) mantiene su PID/identidad y emite una señal de avance tras cada ciclo. Los ciclos abren y cierran una aplicación real (`www/canvas.wasm`), conceden un archivo temporal y hacen E/S HTTP real solo contra loopback; uno de cada tres destruye deliberadamente el proceso ABI de la aplicación de prueba y comprueba la recuperación. El caso GPU/media usa el perfil real `--third-party`, un módulo Wasm controlado que crea un buffer de 1 MiB y presenta, y decodifica un MP4 sintético H.264 en el auxiliar real. Se deja el recurso abierto para que el cierre lo retire, se mata solo el auxiliar GPU propio de una sesión de prueba, el documento sano avanza y se verifica recuperación posterior. No hay acceso a ficheros personales ni redes públicas.

Medición por `/proc` estrictamente del proceso del ensayo y sus descendientes, identidad `(pid,starttime)`. Se exige número/identidad de procesos vivos, cero sesiones inesperadas, cero concesiones, cero handles GPU y auxiliares multimedia tras cada retirada, y ningún proceso huérfano al apagar. RSS agregado puede contar páginas compartidas. Tolerancias fijadas antes de ejecutar: mediana tardía RSS ≤ línea base + 64 MiB y ≤ mediana temprana + 16 MiB; FDs host y descendientes observables ≤ línea base + 2. VRAM de recursos WasOS vuelve a 0; si se puede observar contador de dispositivo global, mediana tardía ≤ base + 32 MiB y ≤ mediana inicial + 32 MiB. El contador global incluye otros procesos; no equivale a VRAM privada del auxiliar. `drm-resident-vram` por proceso no se toma como 0 si no está accesible.

## Observaciones (2027-01-01)

Linux físico local, Cargo 1.99.1, rama `fix/security-audit` base `41de5a9` con correcciones SEC01–SEC06. Casos sin otros tests concurrentes. Cada escenario tiene 8 ciclos de calentamiento + 24 medidos; el de GPU/media además prueba una caída del hijo GPU y su recuperación. En todos los casos: 8 FDs host, 5 FDs totales del hijo sano en reposo, solo el hijo de control vivo entre ciclos y cero al apagar; la sesión sana avanzó. Todos los ciclos GPU adquirieron ≥ 1 048 576 B de VRAM contabilizada y volvieron a cero tras el cierre, y media decodificó y liberó una muestra real.

| Escenario | RSS base (KiB) | Mediana final (KiB) | Diferencia (KiB) | VRAM global base → final (KiB) |
|---|---:|---:|---:|---:|
| CPU, canvas + HTTP loopback | 49 904 | 50 168 | +264 | No aplica |
| AMD Radeon `1002:1636`, perfil tercero | 57 164 | 57 432 | +268 | 450 616 → 446 456 |
| NVIDIA GTX 1650 `10de:1f99`, perfil tercero | 57 244 | 57 572 | +328 | 135 168 → 135 168 |

Selección por ID confirmada en listado Vulkan confinado ejecutado con acceso a los dispositivos físicos; el auxiliar informó capacidad Vulkan de 10 391 236 608 B (AMD memoria integrada/computada por Vulkan, no equivalencia con VRAM dedicada) y 3 967 614 976 B (NVIDIA). El contador global AMD se leyó desde sysfs; NVIDIA desde `nvidia-smi` por ID PCI. El contador residente por proceso (`drm-resident-vram`) no fue observable; no se atribuyen los totales globales exclusivamente a WasOS.

Comandos del ensayo:

- `./dev --local case wasos-app stab02_cpu_close_and_crash --test stability --no-default-features --features abi,shell,surface,input,nav,fs,net,https,storage,cache -- --nocapture --test-threads=1` — PASS (1/1, 24 ciclos medidos).
- `WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local case wasos-app stab02_physical_gpu_media_cleanup --test stability --all-features -- --nocapture --test-threads=1` — PASS (1/1).
- `WASOS_STAB_GPU_ADAPTER=id:10de:1f99 ./dev --local case wasos-app stab02_physical_gpu_media_cleanup --test stability --all-features -- --nocapture --test-threads=1` — PASS (1/1); incluye contador NVIDIA.

## Limitaciones y relevo

Este ensayo breve no acredita estabilidad 24–72 h, hardware Intel ni memoria interna del controlador por proceso. Los contadores globales del dispositivo pueden variar debido a otras aplicaciones. No se halló crecimiento sostenido en estas pruebas. La campaña STAB01 debe comprobar tiempo real y continuidad prolongada; cierre de STAB02 sujeto a puerta completa de la rama y revisión del alcance físico. No autoriza distribución.

## Cierre local · 2027-01-01

Puerta definitiva `WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate`: exit 0, 535 pruebas Rust aprobadas, cero fallos; incluidos ambos casos STAB02, 11 regresiones de red y 20 retiradas. STAB01 manual se ejecuta por separado. Se cierra STAB02 dentro del alcance medido; se mantienen límites del contador global, falta de contador DRM por PID y ampliación física Intel.
