# REL05 · Instalación y recuperación

## Propiedad y alcance

`scripts/install-release.py` implementa instalación, actualización atómica (`current` / `previous` por enlaces simbólicos reemplazados con `os.replace`), verificación de integridad/perfil y reversión (`rollback`) de paquetes REL03 manteniendo los datos de usuario fuera de `versions/`.

Comportamiento:
- `install`: verifica el tarball con `verify-release-package.py` antes de tocar el prefijo; extrae de forma segura en `.staging-<version>-<pid>`; conmuta `current` atómicamente actualizando `previous`; re-verifica el conjunto instalado y revierte a `previous` si falla la comprobación posterior. Admite `--fail-after-phase {verify,stage,post_switch}` para pruebas de interrupción.
- `rollback`: verifica integridad y perfil de `previous` antes de restaurar `current` atómicamente.
- `verify`: valida hashes SHA-256 contra `manifest.json` y ejecuta `--desktop --third-party --check-profile`.

Archivos modificados/creados:
- `scripts/install-release.py` (nuevo)
- `crates/wasos-app/tests/release.rs` (`release_clean_upgrade`, `release_interrupted_recovery`)

## Verificación

```sh
./dev --remote case wasos-app release_clean_upgrade --test release --all-features
./dev --remote case wasos-app release_interrupted_recovery --test release --all-features
```
Resultado (Debian 13 x86_64):
- `release_clean_upgrade ... ok` (`14.79s`): instalación limpia de `v0.2.1-prev`, actualización a `v0.2.2-beta`, `verify` `PASS` y datos de usuario intactos.
- `release_interrupted_recovery ... ok` (`18.13s`): interrupción en fase `stage` conserva `v0.2.1-prev` sin mezcla de binarios; interrupción en `post_switch` con binario corrompido detecta fallo en `verify` y `rollback` recupera atómicamente `v0.2.1-prev` (`PASS`) conservando los datos de usuario.

## Relevo

La firma criptográfica del paquete (`REL07`) y las interrupciones de todas las fases con paquetes firmados (`REL08`) corresponden a la fase Estable. Próximo ID: `DEP03` / `REL06`.
