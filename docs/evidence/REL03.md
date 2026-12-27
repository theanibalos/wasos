# REL03 · Artefactos de distribución

## Propiedad y alcance

Sobre el paquete final `wasos-<version>-linux-x86_64.tar.gz`, `scripts/package-release.sh` genera `manifest.json` con:
- `schema_version: 1`, `version`, `profile_id` (`linux-x86_64-third-party-v1`), `platform` (`linux-x86_64`), `git_revision`, `rustc_version`.
- `protocol_versions` (`abi_ipc` extraído de `crates/wasos-worker/src/abi_ipc.rs` y `media_helper` de `crates/wasos-media/src/protocol.rs`).
- `binaries` (`wasos-desktop`, `wasos-abi-child`, `wasos-media-helper`) y `files` (`LICENSE`, `run-wasos.sh`, `README.md`, `RELEASE_NOTES.md`) con `sha256` y `size_bytes`.

`scripts/verify-release-package.py` realiza extracción segura (rechazando rutas absolutas, `..`, enlaces simbólicos/duros, dispositivos, duplicados y ejecutables no declarados), valida `SHA256SUMS.txt` y cada huella de `manifest.json`, comprueba versiones de protocolo y ejecuta `<paquete>/wasos-desktop --desktop --third-party --check-profile` exigiendo igualdad exacta con `scripts/release-profile.json` (`providers.desktop_ids`). `package-release.sh` invoca el verificador antes de finalizar.

Archivos modificados/creados:
- `scripts/verify-release-package.py` (nuevo)
- `scripts/package-release.sh`
- `scripts/remote-build.sh` (incluye `/LICENSE` en el espejo de Debian)
- `crates/wasos-app/tests/release.rs` (`release_package_profile`, `release_package_tampered`)

## Verificación

```sh
./dev --remote case wasos-app release_package_ --test release --all-features
```
Resultado (Debian 13 x86_64):
- `release_package_profile ... ok` (perfil `linux-x86_64-third-party-v1`, `abi_ipc=1`, `media_helper=1`, huellas SHA-256 de 64 hex para los 3 binarios y `provider_ids` exactos de `scripts/release-profile.json`).
- `release_package_tampered ... ok` (rechaza `TARBALL_SUM_MISMATCH`, sustitución de `wasos-media-helper`, `wasos-abi-child`, modificación de `manifest.json`, ausencia de auxiliar y enlace simbólico `UNSAFE_MEMBER_TYPE`; confirma que el paquete original sigue pasando).

Tiempo total: `86.62s` (empaquetado/desempaquetado repetido de binarios debug).

## Notas y relevo

El empaquetado sobre binarios `--release` reales y el registro de sus huellas finales se ejecuta en `REL06`. Próximo ID: `REL04`.
