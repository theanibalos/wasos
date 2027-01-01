# SEC05 · Cobertura nativa de la candidata real

## Propiedad y alcance

Una consulta de avisos de una dependencia no acredita otra versión o paquete fuente. El inventario nativo de la política es una referencia Debian 13, no la prueba sobre los binarios publicados. En una candidata se registra cada ELF, los `DT_NEEDED`, la resolución transitiva, versiones de paquetes fuente, hashes, SDL compilada desde fuente acreditada y el cargador Vulkan cargado dinámicamente. Se consulta OSV para las identidades exactas. Si se desconoce el origen, falta cobertura, hay avisos o se altera el inventario, la publicación queda bloqueada. Las bibliotecas agrupadas en el AppImage se vinculan al inventario de build antes de parchear y se registran después del parcheo.

## Cambio

`scripts/{audit-deps,sync-deps-advisories,check-release-gate,release-provenance}.py`, `scripts/package-appimage.sh`, `.github/workflows/{deps-audit,release,release-publish}.yml` y pruebas de scripts: cobertura por tupla exacta (nombre, pkg-config, paquete fuente, versión objetivo), actualización del feed, inventario ELF y auditoría por versión/commit, incluidas bibliotecas transitivas. La referencia de desarrollo no se confunde con publicación real.

## Pruebas y observaciones

Base `41de5a9`. En la auditoría inicial cambiar la versión de SDL en la política (sin cambiar la cobertura) todavía producía PASS. Se inspeccionó el paquete v0.2.12 con SHA-256 `764e706005c4bccd6af8094ab80f5d4e46381457d9f6d7f3773a7e8be010dae1`: el auxiliar real requería `libavcodec.so.59`, `libavformat.so.59`, `libavutil.so.57`, `libswresample.so.4`, mientras la referencia Debian 13 usaba FFmpeg 7.1.6 (`libavcodec.so.61`). No se infiere que hubiera una vulnerabilidad conocida.

En Linux físico local (CachyOS), `python3 scripts/release-provenance.py inventory --bin-dir target --out target/security-native-inventory.json` inventarió 145 bibliotecas y no faltó ninguna arista `DT_NEEDED`; detectó FFmpeg del sistema 2:9.1-2.1 / `libavcodec.so.63` y SDL3 3.4.22-1.1. No se asignó cobertura Debian a CachyOS. Los casos con versiones exactas de Debian 12 y revisión de SDL en pruebas sintéticas pasan; se bloquean versión cambiada, origen desconocido, aviso y fuente SDL alterada.

- `python3 scripts/test-deps-audit.py -v`: 11/11 pasaron, incluido `test_rejects_native_version_or_source_drift`.
- `python3 scripts/test-release-provenance.py -v`: 6/6 pasaron, incluidos `test_native_actual_versions_and_upstream_commit`, `test_missing_package_and_advisory_fail_closed` y `test_old_sdl_source_record_cannot_cover_changed_library`.
- `python3 scripts/check-release-gate.py --quiet`: exit 0 para la referencia de desarrollo.

## Limitaciones

No se construyó ni publicó una candidata nueva en Debian 12 CI, ni se consultó su inventario real completo contra OSV en esa CI. Las versiones de las bibliotecas del sistema del usuario final y drivers físicos no quedan cubiertas por el inventario de construcción. La verificación exacta queda exigida para la candidata, no para el gate de desarrollo. Pendiente puerta compartida de la rama y ejecución real del flujo CI antes de publicar.

## Primera puerta local · 2027-01-01

`./dev --local gate`: las 522 pruebas Rust registradas pasaron, sin fallos ni ignoradas en esa ejecución; incluidas 20 retiradas de proveedores. Los controles Python también pasaron. El proceso de gate devolvió exit 1 con `log: unbound variable` al terminar, después de editar su script durante la ejecución para incluir `security_network`. No se considera cierre formal; se repite el gate con el script definitivo, sin modificarlo durante la ejecución.

## Puerta local definitiva · 2027-01-01

`WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate`: **exit 0, 535 pruebas Rust aprobadas, cero fallos** (un caso manual: STAB01 de 24–72 h, fuera de la ejecución rápida). Se repitieron las 20 retiradas y las 11 regresiones de red. Controles de Python/arquitectura aprobados. Se comprobó que los 51 archivos revisados coincidían con sus huellas antes del cierre; no hubo modificaciones del código durante el gate. Implementado y verificado localmente; sigue abierto hasta la candidata real de Debian CI y su revisión humana. No autoriza distribución.
