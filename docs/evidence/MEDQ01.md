# MEDQ01 · Límite de lecturas al inspeccionar un MP4

2026-12-30 · Debian/Xeon remoto, Linux x86_64.

En `crates/wasos-app/tests/media.rs` el auxiliar simulado terminaba tras 600 lecturas. El host veía un cierre anticipado y devolvía `Crashed` en tres de tres ejecuciones de `media_child_bad_container`. La prueba esperaba `QuotaExceeded`.

Ahora el auxiliar solicita una lectura más que `MEDIA_HELPER_MAX_SOURCE_READS`. El caso exige exactamente 4096 accesos de un byte al origen, rechazo del siguiente antes de acceder al origen, retirada del auxiliar y lectura de dos pistas en la sesión vecina. Al cerrar no quedan hijos. Se conserva el plazo de 1000 ms. El caso válido es `media_child_mp4_tracks`.

- `./dev --remote case wasos-app media_child_ --test media --all-features -- --test-threads=1` pasó ambos casos.
- `./dev --remote case wasos-app media_child_bad_container --test media --all-features` pasó en dos repeticiones adicionales.
- `python3 scripts/gen-ai-context.py` y `python3 scripts/gen-ai-context.py --check` sin cambios de mapa.
- `scripts/build-workflow.sh` incluye la suite multimedia con todas las funciones activadas y ejecución serial en la puerta completa. Se documenta en `docs/DESARROLLO.md`.

El exceso de solicitudes se simula a nivel de protocolo. No acredita que un MP4 real provoque la caída de una pestaña ni cubre la decodificación física. Sin cambios en producción. La prueba queda como regresión para futuras modificaciones del transporte.

Regresión completa con `./dev --remote gate` superada. 434 ejecuciones aprobadas, incluidas las 15 de multimedia con todas las funciones, cero fallos y cero omisiones.
