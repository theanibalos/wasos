# REL06 · Validación de la candidata beta (`linux-x86_64-third-party-v1`)

Estado técnico: **PASS** · Revisión humana del paquete final antes de distribuir: **APROBADA** (2026-12-27, riesgos residuales aceptados por el usuario en sesión)

## Alcance reunido

Misma revisión base (`f94ff60` + cambios locales de beta pública; cambios preexistentes en `README.md` y `sdk/` no modificados):
- [BUILD04](BUILD04.md) · Aislamiento de `cargo run` en `crates/wasos-app/tests/nav.rs`.
- [BUILD05](BUILD05.md) · Regresión conjunta `--test nav --test release` en `scripts/build-workflow.sh` y `scripts/test-dev.py`.
- [REL03](REL03.md) · `manifest.json` y `scripts/verify-release-package.py` (`release_package_profile`, `release_package_tampered`).
- [REL04](REL04.md) · Sondas de protocolo fail-closed `abi_ipc=1` y `media_helper=1` sin fallback local (`release_helpers_compatible`, `release_helpers_mismatch`).
- [REL05](REL05.md) · `scripts/install-release.py` con actualización atómica y `rollback` (`release_clean_upgrade`, `release_interrupted_recovery`).
- [DEP03](DEP03.md) · `.github/workflows/deps-audit.yml` automatizado con `sync-deps-advisories.py --live-osv` y `check-release-gate.py`.

## Puerta acumulativa (`./dev --remote gate`)

Entorno: Debian 13 `x86_64` (`wasos-builder`, Rust `1.99.1`, `CARGO_BUILD_JOBS=3`, `RUST_TEST_THREADS=8`).

Comando:
```sh
./dev --remote gate
```
Resultado: **exit 0** (`8m17s`), **0 fallos**, **0 ignoradas**, **0 advertencias**:
- **Rust**: `373 passed; 0 failed; 0 ignored`
  - `tests/browser.rs`: `13 passed; 0 failed; 0 ignored` (`2.13s`)
  - `tests/abi_process.rs`: `55 passed; 0 failed; 0 ignored` (`16.63s`)
  - `tests/nav.rs`: `3 passed; 0 failed; 0 ignored` (`7.47s`)
  - `tests/release.rs`: `10 passed; 0 failed; 0 ignored` (`88.41s`) — ejecutada junto con `nav`
  - `wasos-sdk`: `6 passed; 0 failed; 0 ignored` (`0.00s`)
  - Resto del workspace (`test-cached.sh --workspace --locked --no-fail-fast`): todo aprobado sin omisiones.
- **Python**: `23 passed; 0 failed`
  - `scripts/check-build-profiles.py`: `2/2`
  - `scripts/test-dev.py`: `8/8`
  - `scripts/test-deps-audit.py`: `10/10`
  - `scripts/test-fuzz.py`: `3/3`
- **Controles adicionales**: `cargo fmt --all -- --check`, `cargo check --workspace --locked`, SDK (`host` + `wasm32-unknown-unknown`), `scripts/check-release-gate.py --quiet` (`PASS`, `updated_at: 2026-12-27`, 252 crates Rust + 8 nativas Debian 13) y `scripts/gen-ai-context.py --check`.

## Artefacto release empaquetado y verificado (Debian 13 `x86_64`)

Compilado con `./dev --remote release` (`26s`) y empaquetado/verificado en Debian con `scripts/package-release.sh v0.2.2-beta --skip-build` y `scripts/install-release.py`.

| Artefacto | Tamaño | SHA-256 |
|---|---|---|
| `wasos-v0.2.2-beta-linux-x86_64.tar.gz` | `13M` | `dfe45b36f5578fe620fcd53c9f17fa5b39bba38fc2ef3a1b2b56480357083f7c` |
| `wasos-desktop` | `24 897 432 B` | `522813f94054976b72228415c9a56be291dd79cedd4183b870f721aee89a670b` |
| `wasos-abi-child` | `12 789 088 B` | `b59b7091c9e75fa7d3787764db5ebfea643f83ff929dc5de035682ca6533933d` |
| `wasos-media-helper` | `36 176 B` | `cc7fd95facfc89b56be1dcaaa307f88f21f875f7648a22e86ab8123b92e0f8b3` |

Verificaciones directas sobre el paquete instalado:
- `verify-release-package.py`: `status: "PASS"`, `profile_id: "linux-x86_64-third-party-v1"`, `abi_ipc: 1`, `media_helper: 1`.
- `install-release.py install` + `verify`: `INSTALLED` / `PASS`.
- `wasos-desktop --desktop --third-party --check-profile`: `[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 19, 20, 21, 22]`.
- `wasos-abi-child --abi-child --protocol-version`: `abi_ipc=1`.
- `wasos-media-helper` handshake real `WM01`: `TAG_HELLO_OK` (`protocol_version=1`, `negotiated_max=65536`).

## Riesgos aceptados y límites residuales

- **Matriz soportada:** únicamente `linux-x86_64-third-party-v1` (Debian 13 `x86_64`, FFmpeg `7.1.6`). Otras distribuciones y versiones se validan en `REL09`.
- **Firma criptográfica y actualización atómica total:** diferidas a `REL07` y `REL08` (fase Estable). El paquete beta actual usa SHA-256 sin firma PGP/minisign.
- **GPU física:** AMD Radeon Vega y NVIDIA GeForce GTX 1650 (`620.85.02`) verificadas en [GP05](GP05.md) y [GP08](GP08.md). Pendiente Intel (`GP09`). Matar `--gpu-child` no acredita preempción instantánea en hardware ni acota la memoria interna del driver propietario; `seccomp-bpf` de GPU es *denylist* y `/dev/shm` permanece RW en Landlock.
- **Fuzzing y resistencia:** fuzzing prolongado con sanitizers (`FZ02`), resistencia 24–72 h (`STAB01`), liberación prolongada (`STAB02`), ensayo de respuesta a vulnerabilidades (`STAB03`) y auditoría independiente (`STAB04`) corresponden a la fase Estable.
- **Revisión humana aprobada (2026-12-27):** el usuario aprobó el cierre de `REL06` aceptando los riesgos residuales documentados arriba y las huellas del paquete candidato (`wasos-v0.2.2-beta-linux-x86_64.tar.gz`, SHA-256 `dfe45b36f5578fe620fcd53c9f17fa5b39bba38fc2ef3a1b2b56480357083f7c`). Pendiente aparte (cuando se decida publicar): commit/tag oficial y despliegue en entorno autorizado (sin mezclar cambios ajenos en `README.md`/`sdk/`).
