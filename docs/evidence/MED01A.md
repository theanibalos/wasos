# Evidencia MED01A — Proveedor opcional `wasos-media` (ID `21`) y transporte con plazo absoluto

## Propiedad comprobada

Se creó el proveedor opcional `wasos-media` (ID `21`, sin códecs nativos y sin acoplamiento lateral) registrado exclusivamente desde `crates/wasos-app/src/wiring/`, y se validó el ciclo de vida completo de un proceso auxiliar de prueba controlado por el host:

- **Protocolo binario acotado (`crates/wasos-media/src/protocol.rs`):** cabecera fija little-endian de `20` bytes (`magic = b"WM01"`, `version = 1`, `tag`, `reserved = 0`, `correlation: u64`, `payload_len: u32`), una sola solicitud en vuelo por auxiliar, negociación de versión (`TAG_HELLO`/`TAG_HELLO_OK`), intercambio de rangos (`TAG_RANGE_REQ`/`TAG_RANGE_OK`) y cierre ordenado (`TAG_BYE`/`TAG_BYE_OK`). `HelperHeader::decode` valida magia, versión, byte reservado, tag conocido y `payload_len <= max_payload_bytes` **antes** de reservar memoria.
- **Transporte no bloqueante con plazo absoluto (`crates/wasos-media/src/transport.rs`):** subproceso lanzado con `Command::new(helper_path).env_clear()`, `stdin`/`stdout` en tuberías con `O_NONBLOCK` (`libc::fcntl`) y espera acotada con `libc::poll` usando un único `Instant` absoluto para escritura, lectura y cierre/recogida (`close_and_reap`). Sin hilos en segundo plano. Ante timeout, error de protocolo, cierre de sesión, `remove_media`, `shutdown` o `Drop`, el proceso hijo se termina (`kill`) y recoge (`wait`).
- **Autoridad y aislamiento (`crates/wasos-media/src/lib.rs`, `crates/wasos-app/src/host/media.rs`):** únicamente el host configura la ruta absoluta del auxiliar (`configure_media_helper`, rechaza rutas relativas), los límites de plazo (`<= 30 s`) y de payload (`<= MEDIA_MAX_PACKET_BYTES`). Cada auxiliar queda ligado a su `SessionId` (acceso cruzado devuelve `MediaError::WrongOwner`) y sujeto a las cuotas de `MediaLimits` (`2` por sesión, `4` globales). Sin feature `media` o sin auxiliar configurado, las operaciones devuelven `MediaError::Unavailable`.

## Archivos tocados

- `crates/wasos-media/Cargo.toml`: crate opcional dependiente solo de `wasos-protocol` y `libc = "0.2"` en Unix (sin códecs).
- `crates/wasos-media/src/protocol.rs`: codificación/decodificación de cabecera y payloads de prueba (`WM01`, versión `1`).
- `crates/wasos-media/src/transport.rs`: transporte por tuberías `O_NONBLOCK` + `poll` con plazo absoluto y recogida garantizada.
- `crates/wasos-media/src/lib.rs`: `MediaService` (`MEDIA_PROVIDER_ID = 21`), `MediaServiceStats`, cuotas y gestión por sesión.
- `crates/wasos-app/src/host/media.rs`: trait `MediaBackend`, `MediaStats`, fachada `Host` sin `#[cfg(feature)]` y `remove_media`.
- `crates/wasos-app/src/wiring/media.rs`: `MediaAdapter`, `Host::install_media` y `Host::install_media_with_limits`.
- `crates/wasos-app/src/{host/mod.rs,wiring/mod.rs,lib.rs}`: integración del backend y limpieza en `close`/`shutdown`.
- `Cargo.toml`, `crates/wasos-app/Cargo.toml`, `Cargo.lock` (+9 líneas offline, 0 paquetes externos nuevos).
- `crates/wasos-app/tests/media.rs`: `media_feature`, `media_helper_lifecycle` y `media_helper_stalled_or_oversize`.
- `crates/wasos-app/tests/removal.rs`: `remove_media` (retirada en caliente y retirada física del crate).
- `AI_CONTEXT.md` (regenerado), `SECURITY.md`, `ROADMAP_CHECKLIST.md` y `docs/evidence/MED01A.md`.
- Intactos: `crates/wasos-protocol`, `crates/wasos-kernel`, `OPEN_QUESTIONS.md`, `scripts/` y `dev`.

## Entorno

- Todo compilado y probado en **Debian remoto (Xeon)** mediante `./dev --remote` (`target/med01a-remote-gate.log`).
- Auxiliar de prueba temporal generado por `crates/wasos-app/tests/media.rs` usando la ruta absoluta de `python3` (compatible con `env_clear()`), sin códecs nativos ni scripts añadidos al binario de producción.

## Comandos exactos y resultados

1. **Formato, mapa y lockfile offline**:
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
   - `cargo generate-lockfile --offline` → exit `0` (`Cargo.lock`: +9 líneas, solo `wasos-media`).
2. **Casos de `MED01A` en Debian**:
   - `./dev --remote case wasos-app media_helper_lifecycle --test media --all-features` → `ok` (`0.04s`, `1 passed; 0 failed; 0 ignored; 2 filtered out`).
   - `./dev --remote case wasos-app media_helper_stalled_or_oversize --test media --all-features` → `ok` (`0.90s`, `1 passed; 0 failed; 0 ignored; 2 filtered out`).
   - `./dev --remote case wasos-app media_feature --test media --all-features` → `ok` (`1.21s`, `1 passed; 0 failed; 0 ignored; 2 filtered out`).
   - `./dev --remote case wasos-app media_feature --test media --no-default-features` → `ok` (`0.00s`, `1 passed; 0 failed; 0 ignored; 2 filtered out`).
3. **Puerta acumulativa en Debian (`target/med01a-remote-gate.log`, duración `5m45s`)**:
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2` (`0.282s`).
   - `Workflow`: `5/5` (`0.097s`).
   - `tests/ai_context.rs`: `2 passed; 0 failed; 0 ignored` (`0.78s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.20s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`9.33s`).
   - `tests/removal.rs`: `19 passed; 0 failed; 0 ignored` (`324.10s`, incluyendo `remove_media ... ok`).
   - `media_feature` (dentro de `gate` sin `--all-features`): `ok`.
   - Total acumulado en `gate`: `246 passed; 0 failed; 0 ignored` en `140` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Ciclo de vida y aislamiento (`media_helper_lifecycle`)**: sin auxiliar configurado devuelve `Err(MediaError::Unavailable)`; ruta relativa rechazada con `Err(MediaError::InvalidConfig)`; dos sesiones concurrentes negocian versión y cambian rangos; acceso/cierre cruzado devuelve `Err(MediaError::WrongOwner)`; cerrar una sesión mantiene viva la otra; tras cerrar la segunda quedan `active_helpers == 0`, `active_sessions == 0`, `timeouts == 0`, `protocol_errors == 0` y `/proc/self/task/*/children` vacío.
- **Auxiliar hostil o bloqueado (`media_helper_stalled_or_oversize`)**, con sesión vecina sana operativa durante toda la secuencia:
  - Versión errónea (`99`) en `HELLO_OK` → `Err(MediaError::Unsupported)` e hijo recogido.
  - Respuesta gigante declarada en cabecera (`100 MiB > 64 KiB`) → `Err(MediaError::QuotaExceeded)` antes de reservar memoria e hijo recogido.
  - Correlación alterada (`corr + 1`) → `Err(MediaError::InvalidPacket)` e hijo recogido.
  - Lector bloqueado tras `HELLO` enviando `256 KiB` (> buffer de tubería de `64 KiB`) → `Err(MediaError::Crashed)` dentro de plazo (`< 1.5 s`, timeout `200 ms`) e hijo recogido.
  - Auxiliar bloqueado sin responder a `HELLO` → `Err(MediaError::Crashed)` dentro de plazo e hijo recogido.
  - Auxiliar bloqueado sin responder a `RANGE_REQ` → `Err(MediaError::Crashed)` dentro de plazo e hijo recogido.
  - Auxiliar bloqueado en `TAG_BYE` → `media_close_helper_session` termina dentro de plazo e hijo recogido.
  - Sesión vecina responde correctamente al final (`timeouts == 3`, `protocol_errors == 3`), y tras `host.shutdown()` no queda ningún hijo vivo.
- **Retirada en caliente y física (`remove_media`)**: `host.remove_media()` desregistra `21`, devuelve `Err(MediaError::Unavailable)` y permite reinstalar; en copia aislada se borra `crates/wasos-media`, Cargo detecta la ausencia, se comprueba el fallo por `cfg(feature = "media")` huérfano, se recompila `--workspace --all-features` y pasan `bootstrap`, `providers` y `media_feature`.

## Limitaciones, bloqueos y próximo ID habilitado

- `wasos-media` aún no incluye demultiplexor ni códecs nativos (ni `libav*`) ni confinamiento seccomp/namespaces dentro del auxiliar (se introducen en `MED02` antes de procesar MP4).
- En plataformas no Unix el transporte usa `std::io` bloqueante sin `poll` (el destino de laboratorio es Linux/Unix).
- No se añadieron scripts de compilación nuevos porque `wasos-media` no enlaza aún bibliotecas nativas ni un binario auxiliar real.
- `configure_media_helper` exige ruta absoluta y archivo existente (`is_file()`); la validación estricta del binario instalado y su versión/licencia corresponde a `MED02` y `MPK01`.
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED02`** (`crates/wasos-media`, `A/src/{host,wiring,main.rs}`, scripts de compilación).
