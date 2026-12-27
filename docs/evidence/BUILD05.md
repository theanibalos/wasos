# BUILD05 · Regresión conjunta

## Propiedad y alcance

Tras [BUILD04](BUILD04.md), la puerta acumulativa en `scripts/build-workflow.sh` ejecuta `tests/nav.rs` y `tests/release.rs` en la misma invocación (`cargo test --locked -p wasos-app --all-features --test nav --test release`). `scripts/test-dev.py` verifica que la puerta incluye ambas suites juntas y propaga un fallo deteniendo la ejecución antes de `test-cached.sh`.

Archivos modificados:
- `scripts/build-workflow.sh`
- `scripts/test-dev.py`
- `crates/wasos-app/tests/nav.rs` (ajuste `rustfmt`)

## Verificación

```sh
python3 scripts/test-dev.py -v
./dev --remote case wasos-app _ --test nav --test release --all-features
./dev --remote case wasos-app _ --test release --all-features
```

Resultados:
- `scripts/test-dev.py`: `Ran 8 tests in 0.405s — OK` (incluye `test_gate_runs_nav_and_release_together_and_propagates_failure`).
- `wasos-app` `--test nav --test release --all-features` (Debian 13 x86_64):
  - `tests/nav.rs`: `3 passed; 0 failed; 0 ignored` (`3.12s`).
  - `tests/release.rs`: `4 passed; 0 failed; 0 ignored` (`0.81s`).
- `wasos-app` `--test release --all-features` (aislada): `4 passed; 0 failed; 0 ignored` (`0.83s`).

## Relevo

La puerta completa se reejecuta en `REL06`. Próximo ID: `REL03`.
