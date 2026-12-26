# DEP02 · Sincronización y validación fail-closed de avisos Rust y nativos

Destino remoto (`./dev --remote`, Debian 13 Xeon 24 vCPU), 25 de diciembre de 2026.

## Propiedad comprobada y cambios

Se añadió la sincronización y validación estricta de feeds externos de avisos Rust (`rustsec-advisory-db`) y nativos (`debian-13-security-tracker`), fallando cerrado ante fuentes vacías, incompletas, malformadas o caducadas (`EMPTY_FEED`, `INCOMPLETE_FEEDS`, `STALE_DB`).

Archivos tocados:

- `scripts/sync-deps-advisories.py` (Python stdlib, ejecutable): acepta `--rust-feed` y `--native-feed` (archivo local o `https://`, rechaza `http://`), exige `source`, `updated_at` ISO vigente, `record_count > 0`, lista `advisories` válida, normaliza `ecosystem` (`"rust"` / `"native"`) y escribe `schema_version: 2` de forma atómica (`os.replace`).
- `scripts/deps-advisories.json`: actualizado a `schema_version: 2` con metadatos de ambos feeds (`rust` y `native`).
- `scripts/audit-deps.py`: exige `schema_version >= 2`, valida ambos feeds (`rust` y `native`) contra `EMPTY_FEED`, `INCOMPLETE_FEEDS` y `STALE_DB`, empareja avisos tanto en `Cargo.lock` como en `native_dependencies` y expone `report["advisory_db"]["feeds"]`.
- `.github/workflows/deps-audit.yml`: añade `scripts/sync-deps-advisories.py` a las rutas vigiladas.
- `scripts/test-deps-audit.py`: añade `test_sync_rust_and_native_feeds` y `test_empty_incomplete_or_stale_feed_blocked` y comprueba la retirada limpia de `sync-deps-advisories.py`.

## Comandos exactos y resultados

```sh
python3 scripts/test-deps-audit.py -v
./dev --remote gate
```

- `python3 scripts/test-deps-audit.py -v`: **5/5 OK** (`test_audit_clean_lock`, `test_audit_stale_or_flagged_fixture`, `test_empty_incomplete_or_stale_feed_blocked`, `test_remove_audit_control_preserves_cargo`, `test_sync_rust_and_native_feeds`).
- `./dev --remote gate`: **código 0** (7 m 21 s).

## Ataque simulado y observación

- Feed vacío (`""`), `record_count: 0`, JSON inválido y `updated_at` caducado fueron rechazados por `sync-deps-advisories.py` con `EMPTY_FEED`, `INCOMPLETE_FEEDS` y `STALE_DB` sin escribir el archivo de salida.
- Una base `schema_version: 2` sin el feed `native` fue rechazada por `audit-deps.py` con `status = "BLOCKED"` y `INCOMPLETE_FEEDS`.
- Un aviso nativo coincidente (`CVE-2026-0001`, `package: "sdl3"`) fue bloqueado con `FLAGGED` y `ecosystem = "native"`.

## Límites y relevo

- El sincronizador opera con feeds `https://` o archivos locales; en entornos offline se conserva `scripts/deps-advisories.json` con fecha verificada.
- Estado: **Cerrado `[x]`.**
