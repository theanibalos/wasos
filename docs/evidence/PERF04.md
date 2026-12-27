# PERF04 · Reproducción concurrente y dibujo

## Alcance

Pruebas de laboratorio en Debian/Xeon remoto mediante `./dev --remote`. El host de escritorio activa la entrega asíncrona. Las llamadas directas de laboratorio conservan el modo síncrono por defecto.

- `crates/wasos-media/src/{lib,prefetch,transport}.rs` mantiene un hilo de transporte por auxiliar activo, con una sola petición pendiente. El proceso FFmpeg continúa en su aislamiento original. Se transfiere la propiedad exclusiva del mapeo de lectura. El hilo nunca recibe un puntero del guest. La cancelación interrumpe al hijo a través de su handle, cierra canales y recoge el hilo. Al buscar se descarta la respuesta anterior y se interrumpe el lote si tarda más de 50 ms en volver. La apertura y el seek del códec siguen siendo síncronos.
- `crates/wasos-app/src/{wiring/media,host/media/{mod,fixture,playback}}.rs` entrega al transporte solo una función de lectura por rangos sobre un descriptor ya fijado. El host descuenta del espacio disponible tanto los datos pendientes como la respuesta en tránsito. Máximo un fotograma y cuatro bloques PCM por lote, dentro de 4 fotogramas, 48 MiB de vídeo y 64 KiB de PCM pendientes por reproducción. Se eliminó una lista creciente de receptores de apertura que nunca se consumían.
- `crates/wasos-app/src/{host/audio,wiring/audio}.rs` y `crates/wasos-audio/src/{lib,system}.rs` reponen la salida física desde un hilo compartido mientras existan streams, consultando cada 5 ms la cola del dispositivo con objetivo de 20 ms en el mezclador. El reloj excluye las muestras pendientes. El fin de pista espera al anillo y al mezclador. Al silenciar se retira la cola correspondiente.
- `crates/wasos-app/src/{desktop/{mod,tests},host/abi}.rs` da prioridad rotativa a las pestañas autorizadas en FONDO. Tras un turno y 3 ms de trabajo se aplazan los demás turnos guest, conservando el avance multimedia. No hay preempción de un turno ya iniciado. Las películas ocultas con audio conservan la imagen vigente en la cola y evitan subir planos. Las pistas sin audio aún requieren el primer fotograma para inicializar el reloj.
- `crates/wasos-gpu/src/{lib,process}.rs` prioriza alto rendimiento al crear el dispositivo auxiliar con un perfil pesado autorizado. El host puede indicar `WASOS_GPU_HIGH_PERF=1` o `0`. Solo se propagan esos valores al hijo. Si falla la solicitud se prueba otra preferencia y después el adaptador de respaldo. Se mantiene la comprobación DRM. No hay migración de recursos vivos ni garantía de elegir una marca.
- Pruebas en `crates/wasos-app/tests/player.rs` y módulos unitarios. Documentación en ROADMAP_CHECKLIST.md, docs/ENTREGAS.md, AI_CONTEXT.md, SECURITY.md y esta ficha.

## Evidencia

El ensayo inicial de progreso falló porque el primer turno ya esperaba y presentaba un fotograma. Ahora despacha sin consumir la respuesta. Dos sesiones avanzan, tras buscar a 500 ms no se presenta un PTS anterior y la película oculta no copia planos durante la espera.

En Linux el ensayo adversarial detiene con SIGSTOP exclusivamente el auxiliar del primer reproductor de prueba. El host deniega al vecino la revocación del recurso ajeno, impide rebasar dos auxiliares globales y uno por sesión, acepta la revocación del titular y retira el auxiliar en menos de 3 s frente a un plazo de E/S de 10 s. El vecino progresa y al final no quedan hijos ni streams. La prueba de mezcla comprueba que silenciar una sesión deja intacta la cola de la vecina.

El ensayo combinado ejecuta egui 3D fuera de pantalla junto a dos reproducciones de un MP4 sintético H.264/AAC 1920 × 1080 y una pista AAC de dos segundos. Antes de corregir el fin de pista, el estado Ended llegó a 1328 ms. Con el cambio alcanza al menos 1980 ms, cambia la imagen de egui y ambos relojes de película superan o igualan 1500 ms sin subir vídeo oculto. Se retira el proveedor en ejecución y se comprueba la limpieza. El ensayo usa tiempo de aplicación simulado y salida silenciosa. Las pruebas de lista y bucle son independientes.

## Comandos

```sh
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --remote case wasos-app concurrent_playback_progress --test player --all-features
./dev --remote case wasos-app concurrent_playback_revocation_attack --test player --all-features
./dev --remote case wasos-app concurrent_audio_without_desktop --lib --all-features
./dev --remote case wasos-app concurrent_background_budget --lib --all-features
./dev --remote case wasos-audio concurrent_mixer_clock_and_mute_attack --lib
./dev --remote case wasos-gpu concurrent_gpu_host_preference --lib
./dev --remote case wasos-app gpu_process_render --test gpu --all-features
./dev --remote case wasos-app background_pin_isolation_and_reset_attack --test input --all-features
./dev --remote case wasos-app media_helper_stalled_or_oversize --test media --all-features
./dev --remote case wasos-app local_picked_media_denied_and_revoked --test player --all-features
./dev --remote case wasos-app concurrent_egui_two_movies_and_music --test player --all-features
./dev --remote case wasos-app local_mp4_seek_close_attack --test player --all-features
./dev --remote case wasos-app local_audio_only_playback --test player --all-features
./dev --remote case wasos-app player_playlist_folder_and_loop_modes --test player --all-features
./dev --remote case wasos-app player_playlist_folder_security_attack --test player --all-features
./dev --remote case wasos-app local_mp4_fixture_playback --test player --all-features
./dev --remote gate
```

## Resultado y relevo

Pasaron los 16 filtros individuales con un caso por filtro. La puerta remota terminó con código 0, con 300 aprobados en los resúmenes de Cargo, 0 fallos y 0 ignorados. Incluye los 20 ensayos de retirada de proveedores. Los filtros y la puerta se cuentan por separado porque comparten casos. Mapa y `git diff --check` en verde.

```sh
./dev --remote build
ldd target/wasos-media-helper
ldd target/wasos-desktop
ldd target/wasos-abi-child
./target/wasos-desktop --desktop --third-party --check-profile
```

La compilación de desarrollo en Debian terminó correctamente. Se conservó una copia de los tres ejecutables previos en `target/pre-perf04.q7xpYH/`. El auxiliar Debian requiere libavformat.so.61, libavcodec.so.61, libavutil.so.59 y libswresample.so.5 ausentes aquí. Se guardó como `helper-debian` en esa copia y se restituyó el auxiliar local ya existente sin recompilar. No cambian el C ni el protocolo del auxiliar. Tras ello no faltan bibliotecas según ldd. La consulta de perfil del escritorio local devuelve 5–14, 16, 18, 19, 20, 21 y 22. No abre la ventana ni reproduce una película. La AppImage no se modificó.

Para inspeccionar la demo de laboratorio sin servidor desde la raíz, usar `./target/wasos-desktop --desktop "$PWD/www/egui_demo.wasm"`. El perfil de desarrollo carece de optimización. No comparar sus FPS con una AppImage optimizada para decidir una regresión.

Quedan en PERF05 las mediciones de pantalla y audio físicos, RAM en reposo, el sondeo inicial y las búsquedas que aún pueden bloquear. Un fichero en almacenamiento con E/S bloqueada puede retrasar la recogida del hilo. La prueba SIGSTOP cubre el auxiliar y no simula un bloqueo del núcleo en el sistema de archivos. PERF06 requiere aislamiento específico para VAAPI/NVDEC. No se modificaron el filtro seccomp ni el acceso a dispositivos del lector. No se ha medido la NVIDIA física con esta compilación. Sigue UX04 en el orden general del checklist.
