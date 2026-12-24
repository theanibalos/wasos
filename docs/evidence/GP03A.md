# GP03A · Presentación continua de juegos y vídeo

## Entorno y alcance

Pruebas locales por la necesidad de abrir ventanas reales SDL3/Vulkan en el escritorio Linux con Wayland. El auxiliar multimedia se enlazó localmente con libavformat 63, libavcodec 63, libavutil 61 y libswresample 7. El binario del auxiliar de Debian requiere otras versiones.

Cambios en `crates/wasos-gpu/src/{lib,bridge,present}.rs`, `crates/wasos-app/src/host/{abi,media/fixture}.rs`, `crates/wasos-app/tests/gpu_window.rs`, el mapa, checklist, ficha, registro de seguridad y esta evidencia. Se conserva el perfil de terceros sin GPU.

## Reproducción y causa

- En una ventana de 320 × 200 más la barra, `gpu_window_continuous` falló en `frame 64: QuotaExceeded` (65.º envío, sin teclado). La ruta de presentación en ventana acumulaba cada lista enviada como trabajo pendiente. Al faltar un envío 3D, el escritorio podía componer el último framebuffer 2D, incluido el índice.
- Tras corregir los envíos, `gpu_window_video` detectó imágenes idénticas en los fotogramas 12 y 104. El reloj de vídeo dependía de una pista PCM inexistente. Los MP4 sin audio usan el delta del host una vez presentado el primer fotograma y hasta pausa, búsqueda, fin o cierre. Los archivos con audio conservan el reloj PCM.

## Control de recursos

Cada sesión conserva su propio contador de finalizaciones de wgpu. Solo se registran listas nuevas al presentar. Se recupera el cupo de los lotes de ventana finalizados al procesar nuevos envíos. Una ventana oculta o sin imagen disponible cancela únicamente las listas aún sin enviar. Un error no acredita una presentación. Al cerrar, las notificaciones tardías quedan vinculadas al contador antiguo. La lectura fuera de pantalla sincroniza la cola antes de retirar ese contador.

Se conservan los topes de trabajo sin finalizar, las cuotas de memoria y los controles del proceso auxiliar. En ventana los envíos completados dejan de consumir presupuesto, de modo que el límite de 4096 no impone una duración máxima a una reproducción normal. El límite de 64 simultáneos se mantiene.

## Comandos y resultados

```sh
./dev --local case wasos-app gpu_window_continuous --test gpu_window --all-features
./dev --local case wasos-app gpu_window_quota_guard --test gpu_window --all-features
./dev --local case wasos-app gpu_window_desktop_apps --test gpu_window --all-features
./dev --local case wasos-app gpu_window_video --test gpu_window --all-features
./dev --local case wasos-app gpu_budget_recovery --test gpu --all-features
./dev --local case wasos-app gpu_watchdog_timeout_attack --test gpu --all-features
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --local build
./target/wasos-desktop --desktop --third-party --check-profile
./dev --local gate
```

Pasaron los seis filtros individuales. La ventana presentó 128 iteraciones. El caso adversarial saturó una sesión y el cupo global, comprobó que una presentación inválida no liberaba capacidad y que al cerrar la primera sesión se conservaba el consumo de la otra. Se repitieron los controles del auxiliar de GP03.

El escritorio de laboratorio con ABI 20 ejecutó los módulos existentes cyberrun y pacman3d durante 96 frames cada uno en la misma pestaña con pulsación y liberación de dirección. Cada frame registró envío GPU. La lectura final de cada escena mostró píxeles distintos. El reproductor usó un patrón H.264 sintético sin audio y comprobó imágenes distintas, avance superior a un segundo y pausa. Se comprobó el binario reconstruido con los 15 proveedores previstos para terceros, sin 17 ni 22.

## Límites

El test de vídeo usa un archivo de prueba y no el archivo del usuario. La comprobación de imagen lee el render fuera de pantalla en puntos concretos. No comprueba cada píxel del monitor ni certifica controladores distintos. Mantener el modo laboratorio para estas pruebas. La integración de GPU aislada para ventana sigue pendiente en GP04.

## Cierre

`./dev --local gate` terminó con código 0. Pasaron 269 pruebas de Rust, incluidas las 20 de retirada (714,92 s), y 13 de Python. Cero fallos y cero pruebas ignoradas. Los casos con ventana se ejecutaron por separado con todas las features. Mapa y `git diff --check` correctos. GP04 habilitado, sin iniciar.
