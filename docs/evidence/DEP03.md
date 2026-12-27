# DEP03 · Avisos en CI

## Propiedad y alcance

`.github/workflows/deps-audit.yml` automatiza la sincronización semanal (`0 6 * * 1`), manual (`workflow_dispatch`) y por cambios en dependencias/scripts usando `python3 scripts/sync-deps-advisories.py --live-osv --out target/deps-advisories-live.json` (permisos `contents: read`, sin modificar el árbol versionado en CI). A continuación ejecuta:
1. `python3 scripts/audit-deps.py --advisories target/deps-advisories-live.json --out target/deps-audit-report.json`
2. `python3 scripts/check-release-gate.py --advisories target/deps-advisories-live.json`
3. `python3 scripts/test-deps-audit.py -v`

Publica ambos artefactos (`target/deps-audit-report.json` y `target/deps-advisories-live.json`) con `if: always()`.

Archivos modificados:
- `.github/workflows/deps-audit.yml`
- `scripts/test-deps-audit.py` (`test_ci_workflow_syncs_and_gate_blocks_stale_incomplete_and_flagged`)

## Verificación

```sh
python3 scripts/check-release-gate.py
python3 scripts/test-deps-audit.py -v
```
Resultado:
- Base vigente (`scripts/deps-advisories.json`, `updated_at: 2026-12-27`, 252 crates Rust + 8 dependencias nativas Debian 13): `status: "PASS"`, `dependency_audit_status: "OK"`, `human_release_approval: "APPROVED"`.
- `scripts/test-deps-audit.py`: `Ran 10 tests in 2.228s — OK`.
  - Verifica que el workflow CI invoca `sync-deps-advisories.py --live-osv`, `audit-deps.py` y `check-release-gate.py`.
  - Verifica que `check-release-gate.py` bloquea ante base caducada (`STALE_DB`), cobertura incompleta (`UNCOVERED_INVENTORY`) y aviso aplicable (`FLAGGED`).

## Relevo

La ejecución real en runners remotos GitHub/Gitea se disparará tras subir el commit. Próximo ID: `REL06`.
