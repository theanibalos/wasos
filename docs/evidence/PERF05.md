# PERF05 · Cadencia física en Wayland (en curso)

Equipo local Linux, SDL3, Hyprland, 60 Hz. Binario optimizado, perfil de terceros, egui_demo.wasm de Nginx local. No se reinició la sesión del usuario. A/src/desktop/{mod,tests}.rs y D/src/sdl.rs, mapa y documentos de seguimiento. Se mide el intervalo entre comienzos de vuelta con presentación SDL, no el barrido del monitor. Los promedios se agrupan en 120 intervalos. El contador propio de egui se actualiza cada 500 ms y el planificador acepta cada turno activo.

## Diagnóstico físico

1. Cambiar solo el reloj dio inicialmente 59,18–59,95 FPS. Al invertir el orden reaparecieron 30,65 FPS con apenas 356 µs en SDL_RenderPresent. En otra muestra a 30,00 FPS la consulta de entradas tardó 28,187 ms de media y el guest 0,560 ms. El host solicitaba texto al portapapeles de SDL en cada vuelta.
2. Cambiar a lectura inicial y por notificación de SDL o recuperación del foco redujo la consulta de entradas a unos 2–3 µs en régimen estable. Una oferta nueva puede bloquear todavía. Una ráfaga de 64 eventos se consume una vez. Si el texto no existe o es rechazado se limpia el valor anterior. Se conserva la lectura directa al pegar en la barra.
3. Con ese cambio, a igual tamaño 946 × 1168, VSync de SDL confirmado en 1 produjo 30,49–57,15 FPS. A 30,49 FPS el promedio de presentación fue 25,184 ms. Con el reloj del host y SDL en 0, ocho bloques dieron 59,74–60,01 FPS, p95 por bloque entre 16,708 y 16,890 ms, máximo 25,431 ms. CPU acumulada de los tres procesos según ps al cabo de 17 s, 18,9 % y 18,7 % de un núcleo respectivamente. RSS sumado en ambas pruebas unos 247 MiB, incluye memoria compartida. Índice en otra ventana de 1108 × 1173, 164432 KiB RSS sumado a los 6 s. Estas mediciones no demuestran ahorro de memoria base.
4. Por defecto en Wayland se solicita intervalo cero a SDL y se duerme hasta un plazo monotónico basado en el refresco. Ante falta de confirmación se solicita volver a VSync. Otros sistemas conservan SDL por defecto. Sin espera activa ni colas de cuadros. Sin cambios en seccomp, DRM, dispositivos, ABI ni permisos de guest. Los diagnósticos son optativos y no registran texto ni archivos. DMA-BUF activo en estas muestras, sin deducir de ello aceleración de vídeo.

## Reproducción local

Ejecutar desde la raíz con Nginx ya activo. Cada ventana de prueba se cierra al terminar la muestra. Para comparar, repetir en orden inverso. Durante el desarrollo se usaron ventanas de 17–22 s y ps -o pid,ppid,comm,pcpu,rss sobre el proceso y sus hijos. El índice sustituye egui_demo.wasm por index.wasm.

```sh
./dev --local case wasos-app desktop_pacing_deadlines --lib --all-features
./dev --local case wasos-app desktop_pacing_stall_attack --lib --all-features
./dev --local case wasos-display clipboard_update_coalesces_attack --lib
./dev --local case wasos-app desktop_sdl_clipboard_roundtrip --test input_ime_clipboard --all-features
./dev --local case wasos-app desktop_clipboard_focus_attack --test input_ime_clipboard --all-features
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
python3 scripts/sync-deps-advisories.py --live-osv
python3 scripts/check-release-gate.py --quiet
./dev --local release
WASOS_FRAME_STATS=1 WASOS_FRAME_CLOCK=host timeout 22 ./target/wasos-desktop --desktop --third-party http://localhost:8080/egui_demo.wasm
WASOS_FRAME_STATS=1 WASOS_FRAME_CLOCK=sdl timeout 22 ./target/wasos-desktop --desktop --third-party http://localhost:8080/egui_demo.wasm
PATH="$PWD/target/tools:$PATH" bash scripts/package-appimage.sh PERF05 --skip-build
APPIMAGE_EXTRACT_AND_RUN=1 ./dist/WasOS-PERF05-x86_64.AppImage --check-profile
WASOS_FRAME_STATS=1 APPIMAGE_EXTRACT_AND_RUN=1 timeout 26 ./dist/WasOS-PERF05-x86_64.AppImage http://localhost:8080/egui_demo.wasm
./dev --local gate
```

Antes de implementar fallaron por falta del reloj (E0433) y del indicador SDL (E0599). Pasaron los cinco filtros. Se simularon una pausa de 900 ms, frecuencias inválidas, reloj extremo y ráfagas de eventos. Sin deuda de cuadros, sin desbordamiento y sin nuevas lecturas en 120 sondeos estables. Las pruebas de foco y gesto permanecen verdes. Mapa y control de release correctos, OSV sin avisos en las versiones consultadas. Perfil de terceros verificado. SHA256 de la AppImage de prueba 4ec51d6a71b876dc868de524856215f9a43021ed013a24b7aef143fbdbd198cf.

Queda pendiente repetir con la mezcla real dentro de esta versión, evaluar cortes de audio y vídeo, apertura, búsqueda, almacenamiento lento y RAM al volver al índice. No se habilita el ID siguiente.

En el paquete final, 12 bloques completos de 120 intervalos en 26 segundos. Primer bloque 59,69 FPS, once siguientes 60,00 FPS, p95 de cada bloque entre 16,707 y 16,889 ms. Máximo 23,354 ms al inicio y 17,264 ms en los once siguientes. SDL confirmó intervalo cero a 60 Hz. El cierre registró cero permisos de selector activos.

## Regresión acumulada

La primera ejecución de ./dev --local gate falló en test_accepts_clean_accredited_db_and_rel01. Se reprodujo STALE_DB con python3 scripts/audit-deps.py --as-of 2026-12-26 --out /tmp/wasos05audit.json frente a los avisos sincronizados el 27. En scripts/test-deps-audit.py y crates/wasos-app/tests/release.rs los casos con la base del repositorio ahora usan la fecha real del auditor. Se mantienen los casos sintéticos con fechas fijas, las aserciones y la política de frescura. Las nueve pruebas de auditoría pasaron al repetir la puerta.

También pasó ./dev --local case wasos-app concurrent_egui_two_movies_and_music --test player --all-features en 5,07 s. Prueba funcional fuera de pantalla con vídeo generado, sin medir la entrega física.

## Sesión abierta de PERF05

Se confirmó la AppImage mediante la ruta y el SHA256 del ejecutable empaquetado frente a /proc/67645/exe (9d28a3d7253b20fee0eed511a8d620ea5ace927e234d35f99a206d2337b34180). Ventana sin foco, cinco hijos ABI y tres auxiliares multimedia durante la regresión local. En 20 s se observaron 1196 ráfagas de escritura en el hijo ABI con mayor CPU (PID 69504), 59–60 por segundo. Intervalo estimado p95 17,61 ms y máximo 33,76 ms. Es una aproximación al ritmo del guest por cambios de syscw separados por más de 6 ms, muestreo cada ~1 ms. No identifica el contenido ni prueba FPS físicos o resolución. No se repitió un tramo sostenido a 30. El hilo principal dormía unos 8,66 ms en los ciclos de 12–22 ms. CPU del conjunto 88,5 % de un núcleo, RSS sumado 665,1 MiB. PipeWire ERR 0 en la muestra y decodificador NVIDIA 0 %. No se infiere continuidad de audio de un solo contador.

Comandos para repetir con los PID de la sesión activa.

```sh
ps -eo pid,ppid,comm,pcpu,rss,etime | grep wasos
sha256sum /proc/67645/exe
python3 - <<'PY'
from pathlib import Path
import time, statistics
io = Path('/proc/69504/io')
last = None
prev = 0
bursts = []
start = time.monotonic()
while (now := time.monotonic()) - start < 20:
    writes = int(io.read_text().split()[7])
    if last is not None and writes > last:
        if now - prev > .006:
            bursts.append(now)
        prev = now
    last = writes
    time.sleep(.0009)
dt = sorted((b-a)*1000 for a,b in zip(bursts, bursts[1:]))
if dt:
    print(len(bursts)/20, dt[int(.95*len(dt))], max(dt))
PY
nvidia-smi --query-gpu=utilization.gpu,utilization.decoder,power.draw --format=csv
timeout 4 pw-top -b -n 2 | grep -E 'ERR|wasos|alsa_output'
```

En la segunda ejecución de ./dev --local gate pasaron las 20 retiradas y falló audio_system_sink_fallback_or_open en la salida de audio del equipo. El reloj marcaba 0 justo al entregar 480 frames al mezclador, antes del callback. Reproducido con ./dev --local case wasos-audio audio_system_sink_fallback_or_open --test audio. En crates/wasos-audio/tests/audio.rs se verifica entrega inmediata de los 480 frames, progreso monótono acotado y el mismo resultado final exacto de 10 ms tras consumir la cola, con límite de un segundo. Sin cambios en el código de audio del producto. Pasaron el mismo comando, ./dev --local case wasos-audio audio_system_sink_muted_and_drop_attack --test audio y cargo fmt --all -- --check.

CARGO_BUILD_JOBS=8 ./dev --local gate pasó audio y falló solo remove_display. rustc recibió SIGSEGV al compilar serde_derive en la copia temporal, antes de ejecutar la comprobación. ./dev --local case wasos-app remove_display --test removal --all-features pasó por separado en 127,14 s. Se repite la puerta con menor paralelismo en el mismo equipo.

CARGO_BUILD_JOBS=5 ./dev --local gate terminó con código 0, 302 pruebas Rust aprobadas, 0 fallidas y 0 ignoradas según la suma de informes, incluidas las 20 retiradas. git diff --check y python3 scripts/gen-ai-context.py --check pasaron al final. PERF05 sigue abierto por la matriz física pendiente, sin avanzar al ID siguiente.
