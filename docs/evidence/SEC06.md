# SEC06 · Trazabilidad y decisión humana por candidata

## Propiedad y alcance

Un build candidato requiere revisión Git completa y árbol limpio, perfil, huellas de evidencia y avisos, inventario nativo, identificador de ejecución y huellas de ambos formatos de distribución y sus sidecars. La decisión histórica del perfil no sirve como aprobación de una candidata nueva. Un tag genera una candidata como artefacto del flujo CI, no una publicación automática en Releases. Solo la ejecución manual de publicación para el SHA-256 exacto de `release-candidate.json`, tag y ejecución exitosa de origen puede registrar aprobación y publicar los artefactos verificados; si cambian bytes, revisión, ejecución, cobertura o caducidad, se bloquea. El registro de decisión no es una firma criptográfica (REL07).

## Cambio

`scripts/release-provenance.py`, `scripts/{package-release,package-appimage}.sh`, `scripts/verify-release-package.py`, `scripts/build-workflow.sh`, `scripts/check-release-gate.py`, `.github/workflows/{release,release-publish}.yml`: manifiesto con revisión completa y estado del árbol; para publicación, candidata limpia con inventario, avisos exactos y evidencia; aprobación vinculada al manifiesto, tarball, AppImage y sumas, y registro de operador/ejecución. La referencia de desarrollo puede producir paquetes locales trazables sin afirmar aprobación. El release se crea en borrador y no se hace público hasta cargar el conjunto exacto (como prerelease, no como estable).

## Pruebas y observaciones

Base `41de5a9`. El artefacto existente v0.2.12 contenía `git_revision: "unknown"`; el documento de decisión pública refería la beta anterior del 27-12-2026. Esto no demuestra ausencia de una aprobación privada. En las pruebas de la nueva puerta se usa candidata sintética con ambos formatos, hashes, revisión, registro de avisos y evidencia; cambios del tar o AppImage, commit/ejecución, huella de candidata o aviso caducado bloquean la acción. No se crean decisiones humanas reales desde la prueba.

- `python3 scripts/test-release-provenance.py -v`: 6/6 pasaron, incluidos `test_approval_is_bound_to_both_artifacts_and_commit`, `test_blocked_or_stale_candidate_cannot_be_approved` y `test_release_workflow_requires_review_and_exact_hash`.
- `python3 scripts/test-dev.py -v`: 9/9 pasaron. Sintaxis shell de los scripts de empaquetado y los bloques de ejecución de los workflows de build/publicación: válida. `python3 scripts/check-release-gate.py --quiet`: exit 0, no autoriza publicación.
- `./dev --local case wasos-app release_package --test release --all-features`: 2/2 pasaron (`release_package_profile`, `release_package_tampered`), incluido rechazo de revisión desconocida.

## Limitaciones

El flujo GitHub es nuevo y solo se validó localmente con fixtures y sintaxis; falta ejecutarlo en la CI real de Debian 12 y revisar una candidata real. No se publicó ni aprobó ningún release. La compatibilidad con Gitea, la firma y actualización atómica conservan sus propios requisitos. Pendiente puerta compartida de la rama, revisión de operador y ejecución CI real.

## Primera puerta local · 2027-01-01

`./dev --local gate`: las 522 pruebas Rust registradas pasaron, sin fallos ni ignoradas en esa ejecución; incluidas 20 retiradas de proveedores. Los controles Python también pasaron. El proceso de gate devolvió exit 1 con `log: unbound variable` al terminar, después de editar su script durante la ejecución para incluir `security_network`. No se considera cierre formal; se repite el gate con el script definitivo, sin modificarlo durante la ejecución.

## Puerta local definitiva · 2027-01-01

`WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate`: **exit 0, 535 pruebas Rust aprobadas, cero fallos** (un caso manual: STAB01 de 24–72 h, fuera de la ejecución rápida). Se repitieron las 20 retiradas y las 11 regresiones de red. Controles de Python/arquitectura aprobados. Se comprobó que los 51 archivos revisados coincidían con sus huellas antes del cierre; no hubo modificaciones del código durante el gate. Implementado y verificado localmente; sigue abierto hasta la candidata real de Debian CI y su revisión humana. No autoriza distribución.
