# BUILD04 · Aislar compilaciones de navegación

## Propiedad y alcance

En `crates/wasos-app/tests/nav.rs`, `nav_feature` invocaba `cargo run --no-default-features --features ...` compartiendo el mismo directorio `target/` que el ejecutable de pruebas `CARGO_BIN_EXE_wasos-app`. Al ejecutar conjuntamente `--test nav --test release --all-features`, la última compilación interna (11 features, sin `abi`/`gpu`) sobrescribía `target/debug/wasos-app` y rompía `release_desktop_profile` y `release_desktop_override_rejected`.

La corrección aísla todos los `cargo run` de `boot_output` en `Path::new(env!("CARGO_TARGET_TMPDIR")).join("nav-boot")` (eliminando `CARGO_TARGET_DIR` del subproceso y pasando `--target-dir`) y comprueba la huella del binario `CARGO_BIN_EXE_wasos-app` (tamaño + hash completo en bloques de 64 KiB) antes y después de cada invocación, incluida la variante sin features (`""`).

Archivos modificados:
- `crates/wasos-app/tests/nav.rs`

## Entorno y reproducción previa

Debian 13 x86_64 (`wasos-builder`, Rust `1.99.1`, `CARGO_TARGET_DIR=$HOME/wasos/target`).

Antes del cambio:
```sh
./dev --remote case wasos-app _ --test nav --test release --all-features
```
Resultado: `nav` 3/3 OK, `release` 2/4 FAILED (`release_desktop_profile`: `compila con --all-features ... para usar --desktop`; `release_desktop_override_rejected`: sin mensaje `"perfil de terceros"`).

Huella SHA-256 de `/home/anibalos/wasos/target/debug/wasos-app` en Debian antes y después de `nav_feature`:
- Antes: `aeb84c33126c3e8f0b827617af926705a532c46db61f964fef2ae14f8370a4f9`
- Después: `017a894798fc0c96ffe2fc14b9da34d176bff8c09ac44a426b3fdb2283d871a2`

Control por separado antes del cambio:
```sh
./dev --remote case wasos-app _ --test release --all-features
```
Resultado: `4 passed; 0 failed; 0 ignored`.

## Verificación posterior

```sh
./dev --remote case wasos-app _ --test nav --test release --all-features
./dev --remote case wasos-app nav_feature --test nav --no-default-features
```
- `tests/nav.rs` (`--all-features`): `3 passed; 0 failed; 0 ignored` (incluye aserción de huella intacta de `CARGO_BIN_EXE_wasos-app` tras `""`, `"nav"`, `"alpha,nav"`, `"beta,nav"`, `"alpha,beta,nav"` y las 11 features; primera compilación fría de `nav-boot`: `80.14s`).
- `tests/release.rs` (`--all-features`): `4 passed; 0 failed; 0 ignored` (`release_desktop_profile`, `release_desktop_override_rejected`, `release_supported_profile`, `release_missing_control_rejected`).
- `tests/nav.rs` (`--no-default-features`): `1 passed; 0 failed; 0 ignored` (`nav_feature`).

## Notas y relevo

Se mantiene el resto de `cargo run` en otras suites (`cache.rs`, `https.rs`, etc.) fuera de este ID para no ampliar el alcance. Próximo ID: `BUILD05`.
