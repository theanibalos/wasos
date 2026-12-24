# Evidencia TLS01

## Propiedad comprobada
Los cuatro usos obsoletos de `rustls::crypto::ring::default_provider` en `wasos-https` (cliente `HttpsClient`, `secure_random_bytes` de WebSocket, `LocalDirTlsServer` y `TestTlsServer`) se sustituyeron por `rustls::crypto::aws_lc_rs::default_provider()` con la feature `prefer-post-quantum` sin silenciar advertencias (`#[allow(deprecated)]`). Un helper interno `tls_crypto_provider()` con `OnceLock<Arc<rustls::crypto::CryptoProvider>>` centraliza el proveedor. La compilación de `wasos-https` y `./dev --remote gate` quedan libres de los cuatro avisos `deprecated`.

## Archivos tocados
- [crates/wasos-https/Cargo.toml](../../crates/wasos-https/Cargo.toml) (`features = ["aws_lc_rs", "prefer-post-quantum", "std", "tls12"]`)
- [crates/wasos-https/src/lib.rs](../../crates/wasos-https/src/lib.rs) (`tls_crypto_provider()` y `HttpsClient::new`)
- [crates/wasos-https/src/ws.rs](../../crates/wasos-https/src/ws.rs) (`secure_random_bytes`)
- [crates/wasos-https/src/local_server.rs](../../crates/wasos-https/src/local_server.rs) (`LocalDirTlsServer::start`)
- [crates/wasos-https/src/test_support.rs](../../crates/wasos-https/src/test_support.rs) (`TestTlsServer::start_mode`)
- [crates/wasos-https/tests/ws.rs](../../crates/wasos-https/tests/ws.rs) (nueva prueba `ws_tls_provider_handshake_and_masking`)
- [Cargo.lock](../../Cargo.lock) (`+69/-2`: añade `aws-lc-rs v1.20.0`, `aws-lc-sys v0.48.0`, `cmake v0.1.58`, `dunce v1.0.5`, `getrandom v0.4.4`, `jobserver v0.1.35`, `r-efi v7.1.0`)
- [scripts/deps-audit-policy.json](../../scripts/deps-audit-policy.json) (`"ring"` → `"aws-lc-rs"` en `critical_crates`)
- [docs/ENTREGAS.md](../ENTREGAS.md), [SECURITY.md](../../SECURITY.md) y [ROADMAP_CHECKLIST.md](../../ROADMAP_CHECKLIST.md)

## Entorno
- Destino de compilación y pruebas: `./dev --remote` (`wasos-builder`, Debian/Xeon, `rustc 1.99.1`, `cmake`/`cc` disponibles).

## Avisos previos observados
Antes del cambio, `./dev --remote case wasos-https https_tls_download --test tls` emitía 4 advertencias `#[warn(deprecated)]` (`no support for post-quantum algorithms`):
1. `crates/wasos-https/src/lib.rs:51:80`
2. `crates/wasos-https/src/ws.rs:20:27`
3. `crates/wasos-https/src/local_server.rs:58:80`
4. `crates/wasos-https/src/test_support.rs:286:80`

## Comandos exactos y resultados
1. `cargo check -p wasos-https` (local, para actualizar `Cargo.lock`)
   - Exit `0` (`6.44s`), 0 advertencias.
2. `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check && python3 scripts/test-deps-audit.py -v`
   - Exit `0`, `Ran 3 tests in 0.374s OK`.
3. `./dev --remote case wasos-https https_tls_download --test tls`
   - Exit `0` (`0.11s`, compilación `18.25s`), **0 warnings** en `wasos-https`.
4. `./dev --remote case wasos-https https_tls_reject --test tls`
   - Exit `0` (`0.26s`), **0 warnings**.
5. `./dev --remote case wasos-https ws_tls_provider_handshake_and_masking --test ws`
   - Primera ejecución: falló en `recv_message(1024)` devolviendo `Ok(None)` por `IO_POLL_TIMEOUT_MS = 20`. Se ajustó el test para sondear en un bucle acotado (`0..50`).
   - Segunda ejecución: Exit `0` (`0.13s`), **0 warnings**.
6. `./dev --remote case wasos-https ws_rfc6455_invalid_frames_rejected --test ws`
   - Exit `0` (`0.04s`), **0 warnings**.
7. `./dev --remote case wasos-app remove_https --test removal --all-features`
   - Exit `0` (`85.18s`).
8. `./dev --remote check`
   - Exit `0` (`3.95s` check + perfiles + `test-dev.py` 5/5 + `test-deps-audit.py` 3/3 + `gen-ai-context.py --check`), **0 warnings** en `wasos-https`.
9. `./dev --remote gate`
   - Exit `0` (`7m11s`): `browser` (`13 passed`), regresión completa del workspace y doc-tests en verde, **0 warnings** en `wasos-https`.

## Ataque / rechazo simulado y observación
- **`https_tls_reject`**: CA no confiable → `HttpsError::InvalidCertificate`; SAN/SNI incorrecto con CA confiable → `HttpsError::InvalidCertificate`; `Content-Length` excesivo → `HttpsError::TooLarge` antes de reservar; descarga truncada sin `close_notify` → `HttpsError::IncompleteDownload`; HTTP `404` → `HttpsError::HttpStatus(404)`.
- **`ws_rfc6455_invalid_frames_rejected`**: `Sec-WebSocket-Accept` inválido → `WsError::HandshakeFailed`; trama de servidor enmascarada, RSV≠0, control fragmentado y longitud no canónica → `WsError::InvalidFrame`; trama gigante → `WsError::MessageTooLarge` antes de reservar; UTF-8 inválido → `WsError::InvalidMessage`.
- **`ws_tls_provider_handshake_and_masking`**: dos conexiones reales consecutivas sobre `OwnedWsTransport` comprueban `Sec-WebSocket-Key` de 24 caracteres base64 distintos entre sí (entropía real de `tls_crypto_provider().secure_random`), bit de máscara cliente `0x80` activo, intercambio `ping-tls01`/`pong-tls01` intacto.

## Limitaciones y relevo
- `ring` aún figura en `Cargo.lock` como entrada inactiva de resolución previa (no aparece en `cargo tree -p wasos-https -i ring`).
- Sin uso de `#[allow(deprecated)]` en `crates/wasos-https`.
- Queda pendiente el aislamiento del puente en proceso hijo (`BR03`–`BR04`) y la prueba física de `UX01` (segundo equipo limpio).
- **Próximo ID habilitado**: `FZ01`.
