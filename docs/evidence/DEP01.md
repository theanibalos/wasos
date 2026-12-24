# Evidencia DEP01

## Propiedad comprobada

Auditoría offline reproducible de `Cargo.lock` y dependencias nativas (`SDL3`, `ALSA`, `Vulkan`, `libavformat`, `libavcodec`, `libavutil`, `libswresample` y `libc`), con política explícita de frecuencia (en cada cambio de dependencias y semanal `0 6 * * 1`), responsable (`seguridad-wasos`), antigüedad máxima de base de avisos (`14` días) y caducidad máxima de excepciones (`30` días).

- `audit_clean_lock` genera un informe JSON fechado con SHA-256 de `Cargo.lock`, conteo de paquetes del workspace (`21`) y externos (`245`), versiones de crates críticos y sondeo `pkg-config` de dependencias nativas.
- `audit_stale_or_flagged_fixture` verifica que el control falla cerrado (`exit 1`, `status = "BLOCKED"`) ante base de avisos caducada (`STALE_DB`), aviso pendiente sin excepción (`FLAGGED`) o excepción caducada (`EXPIRED_EXCEPTION`), y permite una excepción vigente con responsable, motivo y caducidad dentro del límite.
- `test_remove_audit_control_preserves_cargo` demuestra que retirar `scripts/audit-deps.py`, `scripts/deps-*.json` y `.github/workflows/deps-audit.yml` no afecta `Cargo.toml`, `Cargo.lock` ni `cargo metadata --locked --offline --no-deps --format-version 1`.

## Archivos creados/modificados

- `scripts/audit-deps.py` (auditoría CLI usando solo stdlib de Python 3)
- `scripts/deps-audit-policy.json` (responsable, frecuencia, topes de vigencia, crates críticos, inventario nativo y lista de excepciones)
- `scripts/deps-advisories.json` (base local de avisos fechada en `2026-12-24`)
- `scripts/test-deps-audit.py` (`test_audit_clean_lock`, `test_audit_stale_or_flagged_fixture`, `test_remove_audit_control_preserves_cargo`)
- `.github/workflows/deps-audit.yml` (disparo en cambios de dependencias, cron semanal `0 6 * * 1` y `workflow_dispatch`)
- `scripts/build-workflow.sh` (ejecución de `python3 scripts/test-deps-audit.py -v` en `check_workspace()`)
- `docs/ENTREGAS.md`, `ROADMAP_CHECKLIST.md`, `SECURITY.md`

## Entorno

- Local (pruebas iniciales de script y generación de informe): `Python 3.14.10`, fecha UTC `2026-12-24`.
- Remoto (`./dev --remote check` y `./dev --remote gate`): `wasos-builder` (Debian/Xeon, `rustc 1.99.1`, `24` vCPU, `62` GiB RAM).

## Fallo previo observado

Antes de crear `scripts/audit-deps.py`:

- `python3 scripts/test-deps-audit.py -v` → exit `1` (`test_audit_clean_lock` FAIL por `can't open file scripts/audit-deps.py`; `test_audit_stale_or_flagged_fixture` ERROR por `FileNotFoundError: out-stale.json`; `test_remove_audit_control_preserves_cargo` ok).

## Comandos exactos y resultados

1. `chmod +x scripts/audit-deps.py && python3 scripts/test-deps-audit.py -v`
   - `test_audit_clean_lock ... ok`
   - `test_audit_stale_or_flagged_fixture ... ok`
   - `test_remove_audit_control_preserves_cargo ... ok`
   - Resultado: `Ran 3 tests in 0.398s — OK`.
2. `python3 scripts/audit-deps.py --out /tmp/wasos-dep01-report.json`
   - Exit `0`, `status = "OK"`, `generated_at = "2026-12-24T04:57:13Z"`, `sha256 = "9bf0655623b78c754859a4ccca5457956eb756d2f798bb6c7330db0fb97ed2a1"`, `workspace_packages = 21`, `external_packages = 245`.
   - Versiones nativas detectadas localmente: `SDL3 3.4.22`, `ALSA 1.2.16.1`, `Vulkan 1.4.363`, `libavformat 63.16.100`, `libavcodec 63.24.100`, `libavutil 61.19.100`, `libswresample 7.6.100`, `libc system`.
3. `python3 scripts/gen-ai-context.py --check`
   - Exit `0`.
4. `./dev --remote check`
   - Exit `0` (`test-deps-audit.py`: `Ran 3 tests in 0.390s — OK`).
5. `./dev --remote gate`
   - Exit `0` (`6m3s`). Regresión completa del workspace y doc-tests en verde (solo los 4 avisos preexistentes de `rustls::crypto::ring::default_provider`, cubiertos por `TLS01`).

## Ataques / fixtures simulados y observación

- **Base caducada (`STALE_DB`)**: `updated_at = "2026-11-01"` evaluado con `--as-of 2026-12-24` (`max_db_age_days = 14`) → exit `!= 0`, `status = "BLOCKED"`, `reasons = ["STALE_DB"]`.
- **Aviso pendiente sin excepción (`FLAGGED`)**: fixture con `demo-crate 1.2.3` y aviso `RUSTSEC-2026-9999` → exit `!= 0`, `status = "BLOCKED"`, `reasons = ["FLAGGED"]`, hallazgo citando ID y crate.
- **Excepción caducada (`EXPIRED_EXCEPTION`)**: `expires_on = "2026-12-20"` evaluado con `--as-of 2026-12-24` → exit `!= 0`, `status = "BLOCKED"`, `reasons = ["EXPIRED_EXCEPTION", "FLAGGED"]`.
- **Excepción vigente controlada**: `expires_on = "2027-01-10"` con `owner` y `reason` explícitos → exit `0`, `status = "OK"`, excepción registrada en el informe.
- **Retirada sin afectar Cargo**: copia temporal de `Cargo.toml`, `Cargo.lock`, `crates/` y `fixtures/` sin ninguno de los archivos del control → `cargo metadata --locked --offline --no-deps --format-version 1` termina con exit `0`.

## Limitaciones y próximo ID habilitado

- La base `scripts/deps-advisories.json` es local/offline; la sincronización periódica con feeds externos (RustSec / avisos de distribución Linux y licencias redistribuibles de FFmpeg) queda pendiente para `REL01` y la operación de CI.
- Los 4 avisos de deprecación de `rustls::crypto::ring::default_provider` en `wasos-https` siguen sin silenciar (cubiertos por `TLS01`).
- **Próximo ID habilitado**: `TLS01`.
