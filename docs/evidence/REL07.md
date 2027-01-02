# REL07 · Firma e integridad del paquete

**Cerrado** (`2027-01-02`, rama `fix/security-audit`, commit `cfbc230`). No autoriza publicación (`REL10`).

## Propiedad y alcance

Antes de extraer un paquete o modificar `prefix/`, el verificador y el instalador exigen una firma Ed25519 raw (`64 B`) válida sobre `SHA256SUMS.txt` frente a una clave pública de confianza pasada explícitamente (`--pubkey`). Nunca se acepta una clave pública embebida en el tarball. Firma ausente, clave ausente, tamaño inválido, clave ajena, `SHA256SUMS.txt` alterado o tarball alterado se rechazan de forma *fail-closed* dejando intacta la instalación previa.

## Cambios

- `scripts/verify-release-package.py`: nueva función `verify_sums_signature` usando `openssl pkeyutl -verify -pubin -rawin` (sin nuevas dependencias Rust ni Python), flags `--sig`, `--pubkey`, `--require-signature`, campo `signature_verified` en el informe JSON y retorno inmediato antes de extraer cuando falla la firma o la suma.
- `scripts/install-release.py`: exige verificación de firma por defecto (`require_signature=not args.allow_unsigned`), flags `--sig`, `--pubkey`, `--allow-unsigned`, autodescubrimiento de `<sums>.sig` y bloqueo en fase `verify` sin crear `staging/` ni tocar `prefix/`.
- `crates/wasos-app/tests/release.rs`: helpers `generate_ed25519_keypair` y `sign_sums` con claves efímeras en `tmp/`; actualizados `release_clean_upgrade` y `release_interrupted_recovery` para instalar paquetes firmados; añadidos `release_signature_verified_install` y `release_signature_attack_rejected`.
- `docs/PUBLICACION.md` y `SECURITY.md`: documentados los comandos de generación offline/cifrada (`-aes-256-cbc`), firma y verificación; sin almacenar ninguna clave privada en el repositorio.

## Verificación

Entorno local Linux x86_64 (Debian remoto ocupado con la campaña de 24 h `STAB01`), subproceso con FDs limpios (`close_fds=True`).

- `cargo fmt --all -- --check` · OK.
- `python3 scripts/test-release-provenance.py -v` · **6/6 OK**.
- `python3 scripts/check-release-gate.py --quiet` · OK.
- `python3 scripts/test-docs.py` · **5/5 OK**.
- `python3 scripts/gen-ai-context.py --check` · OK.
- `WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local case wasos-app release_signature --test release --all-features` · **2/2 OK** (`release_signature_verified_install`, `release_signature_attack_rejected`: `MISSING_SIGNING_KEY`, `MISSING_SIGNATURE`, `INVALID_SIGNATURE` por clave ajena, `INVALID_SIGNATURE_SIZE`, `INVALID_SIGNATURE` por `SHA256SUMS.txt` alterado y `TARBALL_SUM_MISMATCH` por tarball alterado; instalación base intacta en todos los rechazos).
- `cargo test --locked -p wasos-app --all-features --test release` · **15/15 OK** (incluye `release_clean_upgrade` y `release_interrupted_recovery` ya firmados con par Ed25519 efímero).

- `WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate` con FDs limpios (`close_fds=True`): **exit 0, 540 pruebas Rust aprobadas, 0 fallos, 1 ignorada** (`stab01_headless_soak` manual de 24 h).

## Relevo

Solo se tocaron scripts de verificación/instalación, tests de `release.rs` y documentación (cero cambios en crates de runtime ni `Cargo.lock`). Cerrado; pendiente únicamente que el operador genere su clave privada real offline/USB/hardware al publicar una release estable (`REL10`).
