# PERF03 · Pausa tras el dibujo

En Debian/Xeon remoto se verifica el cálculo de la espera adicional. En el escritorio se inicia la medición tras obtener los eventos, antes de procesar las pestañas. Se incluye el tiempo de presentación. El cálculo deja intactas la espera por eventos, el sondeo multimedia sin cambios y la pausa tras fallo gráfico.

Cambios en `crates/wasos-display/src/sdl.rs`, `crates/wasos-app/src/desktop/{mod,tests}.rs`, AI_CONTEXT.md, ROADMAP_CHECKLIST.md, docs/ENTREGAS.md, SECURITY.md y esta evidencia. El host consulta SDL3 sin conservar el puntero al modo. No se modifica la ABI, seccomp, cuotas ni revocación.

```sh
./dev --remote case wasos-app desktop_refresh_budget --lib --all-features
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --remote case wasos-app desktop_refresh_budget --lib --all-features
./dev --remote case wasos-app desktop_refresh_invalid_attack --lib --all-features
./dev --remote case wasos-app desktop_idle_wakeup --lib --all-features
./dev --remote case wasos-app remove_display --test removal --all-features
./dev --remote gate
```

Antes de implementar, el primer caso no compiló por falta de `frame_delay_ms` (E0425). Tras el cambio pasaron el mapa y los tres casos de escritorio, uno por filtro. A 60 Hz, 2, 14 y 17 ms de trabajo dejan 4, 2 y 0 ms de pausa respectivamente. También se comprueban 59,94 y 120 Hz. La prueba adversarial simula frecuencia nula, negativa, infinita, NaN y extrema. Conserva 4 ms de respaldo y el tiempo extremo u64::MAX con frecuencia válida no desborda ni provoca espera.

## Límites

Las pruebas de cálculo no miden el refresco real. La AppImage abierta sigue sin cambios. Repetir en el equipo de 3840 × 2160 a 60 Hz con el mismo perfil de compilación, índice solo, egui 3D sola y dos películas más lista en FONDO. Comparar FPS, MS, MAX, cortes y memoria al cerrar. No se han añadido colas ni hilos. Quedan la espera síncrona de vídeo y la alimentación del audio desde el bucle gráfico. No se ha habilitado NVDEC.

## Resultado y relevo

Pasó remove_display (102,26 s), incluida la compilación sin el proveedor. La primera puerta señaló formato en desktop/mod.rs. Tras ajustar la llamada y repetir los dos comandos del mapa se repitió `./dev --remote gate` con salida 0. La suma de resultados de Cargo fue 298 aprobados, 0 fallos y 0 ignorados, incluidos 20 casos de retirada. Se cierra solo la propiedad de espera acotada. Sigue UX04 en el orden del checklist. La continuación de fluidez queda en Piezas en espera, empezando por la petición síncrona de vídeo en crates/wasos-app/src/host/media/fixture.rs y crates/wasos-media/src/transport.rs.
