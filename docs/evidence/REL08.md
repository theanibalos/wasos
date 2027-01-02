# REL08 · Actualización atómica con paquetes firmados

**Cerrado** (`2027-01-02`, rama `fix/security-audit`, commit `cd5e8e2`). No autoriza publicación (`REL10`).

## Propiedad y alcance

Amplía `REL05` exigiendo paquetes verificados por `REL07` (firma Ed25519). Al interrumpir cualquiera de las 5 fases (`verify`, `stage`, `replace_target`, `update_previous`, `post_switch`) o ante binarios mezclados/alterados, el arranque (`verify --auto-recover`) resuelve a la versión anterior o la nueva **completa**, sin mezclar binarios ni requerir reparación manual.

## Cambios

- `scripts/install-release.py`:
  - Limpieza automática de `.staging-*` huérfanos al iniciar `install`.
  - Rechazo de reinstalación sobre la versión actualmente activa (`VERSION_ALREADY_ACTIVE`).
  - Verificación completa (`verify_installed_dir`) en staging **antes** de mover a `versions/<ver>` o tocar `previous`/`current`.
  - Reemplazo seguro de `target` existente mediante respaldo `.old-<ver>-<pid>` y rollback si falla `os.replace`.
  - Solo actualiza `previous` cuando la versión previa pasa verificación íntegra.
  - Nuevos puntos de interrupción `--fail-after-phase {verify,stage,replace_target,update_previous,post_switch}` y limpieza de `target` corrupto en rollback de `post_verify`.
  - Modo `verify --auto-recover`: si `current` falta, cuelga o falla integridad (binario mezclado/alterado), conmuta atómicamente a `previous` íntegra sin intervención manual.
- `crates/wasos-app/tests/release.rs`: añadidos `rel08_atomic_upgrade_interrupted_phases` y `rel08_mixed_binaries_auto_recovery_attack`.
- `docs/PUBLICACION.md` y `SECURITY.md` actualizados.

## Verificación

Entorno local Linux x86_64 (Debian remoto ocupado con la campaña de 24 h `STAB01`), subproceso con FDs limpios (`close_fds=True`).

- `cargo fmt --all -- --check` · OK.
- `python3 scripts/test-release-provenance.py -v` · **6/6 OK**.
- `python3 scripts/check-release-gate.py --quiet` · OK.
- `python3 scripts/test-docs.py` · **5/5 OK**.
- `python3 scripts/gen-ai-context.py --check` · OK.
- `cargo test --locked -p wasos-app --all-features --test release` · **17/17 OK** (`74.38 s`), incluidos:
  - `rel08_atomic_upgrade_interrupted_phases`: rechazo `VERSION_ALREADY_ACTIVE`, interrupción en `verify` (10), `stage` (11), `replace_target` (13), `update_previous` (14) y `post_switch` (12) con `verify --auto-recover` devolviendo siempre versión anterior o nueva completa sin tocar datos del usuario, y limpieza de `.staging-*` huérfanos en la siguiente instalación.
  - `rel08_mixed_binaries_auto_recovery_attack`: un binario mezclado/alterado en la versión activa se rechaza sin `--auto-recover` (`BINARY_TAMPERED`) y con `--auto-recover` conmuta atómicamente de vuelta a `v0.2.1-prev` intacta sin reparación manual.

- `WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate` con FDs limpios (`close_fds=True`): **exit 0, 540 pruebas Rust aprobadas, 0 fallos, 1 ignorada** (`stab01_headless_soak` manual de 24 h).

## Relevo

Solo se modificó `scripts/install-release.py`, `crates/wasos-app/tests/release.rs` y documentación (cero cambios en crates de runtime ni `Cargo.lock`). Cerrado; siguiente validación `REL09`.
