# Evidencia MED01 — Contrato multimedia de pistas, referencias opacas y control del guest

## Propiedad comprobada

Se completó el contrato `wasos-protocol::media` partiendo de [IS03](IS03.md) y [MED00](MED00.md), sin dependencias externas nuevas ni código `unsafe`, preservando intactos los tipos y límites previos de IS03 y el funcionamiento limpio sin proveedor (`MediaError::Unavailable` / `MEDIA_ABI_ERR_UNAVAILABLE`).

- **Separación de pistas MP4 y configuración H.264/AAC:** `MediaContainerFormat::Mp4`, `MediaTrackId`, `MediaTrackKind`, `MediaTimeBase` (aritmética racional `u128` comprobada en `ticks_to_ms` / `ms_to_ticks`), `MediaVideoConfig`, `MediaAudioConfig` (reutilizando `wasos_protocol::audio::AudioFormat` y `AudioLimits`), `MediaTrackConfig`, `MediaTrackInfo` y `MediaTrackLimits` (`8` pistas, `64 KiB` extra_data, `8` salidas pendientes, `16`/`32` leases por sesión/global).
- **Paquetes, reordenamiento, drenado, búsqueda y estados:** `MediaPacketMeta` (`pts`/`dts`/`duration_ticks`/`keyframe`/`byte_len`), `MediaStreamState`, `MediaSubmitStatus` (`Accepted`, `NeedMoreInput`, `OutputPending`, `Full`), `MediaPollStatus`, `MediaPollResult` (`Pending`, `Frame`, `EndOfStream`), `MediaSeekRequest`, `MediaPlaybackInfo` y `MediaControlBridge`.
- **Referencias opacas a planos y PCM (cero punteros nativos):** `MediaFrameLeaseId`, `MediaGeneration`, `MediaBufferLease`, `MediaPlaneLayout` (offset, stride >= row_bytes, filas, validación comprobada contra `capacity_bytes`), `MediaVideoFrame` (3 planos `Yuv420p` no solapados o 1 plano `Rgba8`, ambos dentro de `MediaLimits`), `MediaAudioFrame` (`frame_count` y `byte_len` exactos con `AudioFormat`) y `MediaOutputFrame`.
- **Contrato de control del guest previsto para `MED05` (`wasos_v0`):** firmas documentadas sin rutas, URLs ni píxeles (`media_open`, `media_info`, `media_set_paused`, `media_seek`, `media_poll_frame`, `media_release_frame`, `media_close`), constantes de versión y estado (`MEDIA_ABI_VERSION = 1`, `MEDIA_ABI_OK = 0`, `MEDIA_ABI_PENDING = 1`, `MEDIA_ABI_EOF = 2`, `MEDIA_ABI_ERR_*`), `MediaError::to_abi_code` y codificación/decodificación de ancho fijo little-endian (`MediaAbiInfo` de `48` bytes y `MediaAbiFrameMeta` de `32` bytes).
- **Re-exportación y mapa:** `crates/wasos-protocol/src/lib.rs` ya contiene `pub use media::*;`, por lo que todos los tipos nuevos quedan re-exportados automáticamente sin editar `lib.rs`.

## Archivos tocados

- `crates/wasos-protocol/src/media.rs`: ampliación del contrato IS03 con pistas, tiempos, configuración, referencias opacas, `MediaControlBridge` y codificación ABI de ancho fijo.
- `crates/wasos-protocol/tests/media.rs`: nuevas pruebas `media_track_frame_cycle` y `media_invalid_frame_lease` (manteniendo `media_contract_valid` y `malformed_media_and_quota_rejected`).
- `AI_CONTEXT.md`: regenerado con `python3 scripts/gen-ai-context.py` (sin violaciones de frontera).
- `SECURITY.md`, `ROADMAP_CHECKLIST.md` y `docs/evidence/MED01.md`.
- Intactos: `crates/wasos-kernel`, `crates/wasos-protocol/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, `OPEN_QUESTIONS.md` y los demás crates del workspace.

## Entorno

- Todo compilado y probado en **Debian remoto (Xeon)** mediante `./dev --remote` (`target/med01-remote-gate.log`).

## Comandos exactos y resultados

1. **Comprobación roja previa (antes de implementar)**:
   - `./dev --remote case wasos-protocol media_track_frame_cycle --test media`
   - Resultado: exit `101` (`E0432`: unresolved imports para todos los símbolos nuevos de `MED01`).
2. **Formato y mapa de arquitectura**:
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check`
   - Resultado: exit `0`. (Nota: en el primer intento `cargo fmt` detectó el identificador `gen` reservado en Rust 2024; se renombró a `generation_bytes`.)
3. **Casos específicos de `MED01` y estructura en Debian**:
   - `./dev --remote case wasos-protocol media_track_frame_cycle --test media` → `ok` (`0.00s`, `1 passed; 0 failed; 0 ignored; 3 filtered out`).
   - `./dev --remote case wasos-protocol media_invalid_frame_lease --test media` → `ok` (`0.00s`, `1 passed; 0 failed; 0 ignored; 3 filtered out`).
   - `./dev --remote case wasos-protocol media_ --test media` → `ok` (`0.00s`, `4 passed; 0 failed; 0 ignored`).
   - `./dev --remote case wasos-protocol protocol_ --test structure` → `ok` (`0.00s`, `2 passed; 0 failed; 0 ignored`).
4. **Puerta acumulativa en Debian (`target/med01-remote-gate.log`, duración `5m55s`)**:
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2` (`0.293s`).
   - `Workflow`: `5/5` (`0.098s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.17s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`10.72s`).
   - `tests/removal.rs`: `18 passed; 0 failed; 0 ignored` (`310.43s`).
   - `media_track_frame_cycle`, `media_invalid_frame_lease`, `media_contract_valid`, `malformed_media_and_quota_rejected`, `protocol_domain_modules_reexport_api` y `protocol_zero_dependencies_and_no_service_coupling`: todos `ok` dentro de la puerta.
   - Total acumulado en `gate`: `244 passed; 0 failed; 0 ignored` en `137` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Ciclo válido (`media_track_frame_cycle`)**: pistas MP4 H.264 (`1280x720`, `Yuv420p`, `1/30`) y AAC (`48 kHz`, estéreo, `PcmF32`, `1/48000`); reordenamiento B-frame (`dts != pts`) con salida diferida (`NeedMoreInput` → `Pending` → `OutputPending` en orden `pts = 0, 1, 2`); stride alineado mayor que ancho; drenado al finalizar (`Draining` → frame residual → `EndOfStream` → `Ended`); múltiples salidas PCM por paquete AAC; pausa/reanudación; búsqueda avanzando generación; codificación/decodificación de `MediaAbiInfo` (incl. `MEDIA_DURATION_UNKNOWN`) y `MediaAbiFrameMeta`; error explícito `Unavailable` sin proveedor; cero leases y decodificadores tras `close_session`.
- **Referencias y rangos inválidos (`media_invalid_frame_lease`)**:
  - `MediaTimeBase` con `num = 0` o `den = 0` → `InvalidTimeBase`; `ticks_to_ms(u64::MAX)` con base enorme → `None`.
  - `MediaTrackLimits` con cero, `extra_data > 64 KiB` o `per_session > total` → `InvalidLimits`.
  - Códec de audio en pista de vídeo, códec de vídeo en pista de audio → `InvalidCodec`; `Yuv420p` con ancho impar → `InvalidDimensions`; `extra_data` excesivo → `InvalidConfig`; `track = 0` → `InvalidTrack`; `byte_len = 0` → `InvalidPacket`.
  - `MediaPlaneLayout` con `stride < row_bytes` u overflow `offset + stride * rows` → `InvalidRange`; planos `Yuv420p` solapados → `InvalidRange`.
  - `MediaAudioFrame` con `byte_len` desalineado → `InvalidPacket`; fuera de `capacity_bytes` → `InvalidRange`.
  - `MediaBufferLease` con `lease_id = 0` → `InvalidLease`.
  - Búsqueda fuera de duración → `InvalidRange`; liberación desde otra sesión → `WrongOwner`; `lease_id = 0` → `InvalidLease`; `lease_id` inexistente → `LeaseExpired`; doble liberación → `LeaseAlreadyReleased`; liberación tras `seek` con generación anterior → `StaleGeneration`; envío tras `drain()` → `InvalidState`.
  - Agotamiento de cuota de leases (`QuotaExceeded`) y recuperación total (`active_lease_count() == 0`) tras `close_session`.
  - Tramas ABI corruptas (`state` desconocido → `InvalidState`; `status == Ready` con `lease_id == 0` → `InvalidLease`).

## Limitaciones, bloqueos y próximo ID habilitado

- `MED01` define y valida el contrato en `wasos-protocol` con un doble local en `tests/media.rs`; aún no existe el crate proveedor `wasos-media` (ID `21`), el transporte con proceso auxiliar ni los códecs nativos.
- La conexión con el host (`audio`/`gpu`/`nav`) corresponde a `MED04A` y la exposición de `media_*` en `wasos_v0` corresponde a `MED05`.
- No existe retirada aplicable a `wasos-protocol` porque no se añadió ningún proveedor ni crate nuevo.
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED01A`** (`crates/wasos-media`, `A/src/{host,wiring,lib.rs}`, manifiestos, scripts de compilación).
