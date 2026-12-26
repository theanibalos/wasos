# Evidencia MED02 — Auxiliar nativo aislado para demultiplexado MP4 con `libav*`

## Propiedad comprobada

Aplicando la decisión de [MED00](MED00.md) y el transporte de [MED01A](MED01A.md), se añadió el ejecutable auxiliar nativo independiente `wasos-media-helper` (en C, compilado con `-O2 -Wall -Wextra -Werror -fstack-protector-strong -D_FORTIFY_SOURCE=2 -fPIE -pie`) que enlaza `libavformat`/`libavcodec`/`libavutil` fuera del host Rust (`wasos-app` / `wasos-desktop` no enlazan `libav*` ni `libswresample`).

- **Confinamiento antes de procesar datos (`crates/wasos-media/helper/wasos_media_helper.c`):** antes de entrar en el bucle de protocolo se aplican `RLIMIT_CORE = 0`, `RLIMIT_CPU = 15 s`, `RLIMIT_AS = 512 MiB`, `RLIMIT_NOFILE = 16`, `RLIMIT_FSIZE = 0`, `prctl(PR_SET_NO_NEW_PRIVS, 1)` y filtro `seccomp-bpf` con verificación de arquitectura (`x86_64`/`aarch64`) y lista blanca mínima (`read`, `write`, `close`, `fstat`, `lseek`, `brk`, `mmap`, `munmap`, `mprotect`, `mremap`, `madvise`, `rt_sigreturn`, `rt_sigprocmask`, `exit`, `exit_group`, `getrandom`, `clock_gettime`, `futex`, `rseq`, `getpid`, `gettid`, `sched_yield`); el resto de syscalls (red, `open`/`openat`, escritura a disco, `execve`, `fork`/`clone`) devuelve `EPERM`.
- **Lectura exclusiva por rangos autorizados (`AVIOContext` personalizado):** el auxiliar nunca recibe rutas ni URLs. Abre explícitamente el demultiplexor `mov,mp4,m4a,3gp,3g2,mj2` con `AVFMT_FLAG_CUSTOM_IO`, `protocol_whitelist=none`, `enable_drefs=0`, `probesize = 256 KiB` y `max_analyze_duration = 5 s`. Cada lectura (`TAG_SOURCE_READ_REQ`) y respuesta (`TAG_SOURCE_READ_RES`) se valida en el host bajo un único plazo absoluto `Instant`, límite de peticiones (`512`), límite por chunk (`256 KiB`), bytes acumulados (`16 MiB`) y rango `offset + len <= source_size`.
- **Validación de salida y errores distinguibles:** `TAG_TRACKS_OK` (`12 + N * 48` bytes LE) se valida íntegramente con los tipos de `wasos-protocol` (`MediaTimeBase`, `MediaVideoConfig`, `MediaAudioConfig`, `MediaTrackInfo`). Se distinguen `MediaError::Unavailable` (proveedor ausente o auxiliar no configurado), `MediaError::Unsupported` (formato incompatible o versión errónea), `MediaError::InvalidPacket`/`InvalidRange` (contenedor truncado, datos inválidos o rango fuera de límites), `MediaError::QuotaExceeded` (exceso de lecturas/bytes/pistas/tamaño) y `MediaError::Crashed` (caída o timeout).
- **Aislamiento de bibliotecas y construcción:** `scripts/build-media-helper.sh` compila `wasos-media-helper` por separado e integrado en `scripts/build-workflow.sh` (`build`) y `scripts/remote-build.sh` (rsync del binario junto a `wasos-desktop`).

## Archivos tocados

- `crates/wasos-media/helper/wasos_media_helper.c`: ejecutable auxiliar confinado con `seccomp-bpf` y demultiplexado MP4 por rangos (`AVIOContext`).
- `crates/wasos-media/src/{protocol,transport,lib}.rs`: mensajes `TAG_OPEN_MP4`, `TAG_SOURCE_READ_REQ`, `TAG_SOURCE_READ_RES`, `TAG_TRACKS_OK`, `decode_helper_err`, `decode_tracks_ok`, `Mp4ProbeResult` y `MediaService::probe_mp4_tracks`.
- `crates/wasos-app/src/{host/media.rs,wiring/media.rs,host/mod.rs,lib.rs}`: `Mp4ProbeResult` y `Host::media_probe_mp4_tracks`.
- `scripts/build-media-helper.sh` (nuevo), `scripts/build-workflow.sh` y `scripts/remote-build.sh`.
- `crates/wasos-app/tests/media.rs`: `media_child_mp4_tracks` y `media_child_bad_container`.
- `docs/evidence/MED02.md`, `SECURITY.md` y `ROADMAP_CHECKLIST.md`.
- Intactos: `crates/wasos-protocol`, `crates/wasos-kernel`, `Cargo.toml`, `Cargo.lock` (0 dependencias externas nuevas), `crates/wasos-app/src/main.rs` (sin flags especulativas) y `OPEN_QUESTIONS.md`.

## Entorno y revisión de distribución y actualizaciones

- **Remoto Debian 13 (trixie, x86_64)** mediante `./dev --remote` (`target/med02-remote-gate.log`).
- Con aprobación del usuario se instalaron `--no-install-recommends`: `ffmpeg`, `libavformat-dev`, `libavcodec-dev`, `libavutil-dev`, `libswresample-dev` **`7:7.1.6-0+deb13u1`** (`trixie-security/main`):
  - `libavformat 61.7.103` (`libavformat.so.61`)
  - `libavcodec 61.19.101`
  - `libavutil 59.39.100` (`libavutil.so.59`)
  - `libswresample 5.3.100`
- **Hallazgo real de distribución/actualizaciones (`MPK01`):** `ldd target/wasos-media-helper` muestra enlace dinámico a `libavformat.so.61` y `libavutil.so.59` (Debian 13 `7.1.6`), mientras que el equipo local tiene FFmpeg `n9.1` (`libavformat 63.16.100`, `libavutil 61.19.100`). Al distribuir, el auxiliar debe compilarse/empaquetarse por plataforma/versión o junto con bibliotecas compatibles; además la build Debian incluye `--enable-gpl`, por lo que antes de redistribuir hay que revisar compilación LGPL y fuentes correspondientes (`MPK01`).
- **Aislamiento del escritorio:** `ldd target/wasos-desktop` → **`NONE (clean)`** (cero referencias a `libav*` ni `libswresample`).

## Comandos exactos y resultados

1. **Formato y mapa de arquitectura**:
   - `cargo fmt --all && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check` → exit `0`.
2. **Casos de `MED02` y regresión `MED01A` en Debian**:
   - `./dev --remote case wasos-app media_child_mp4_tracks --test media --all-features` → `ok` (`0.98s`, `1 passed; 0 failed; 0 ignored; 4 filtered out`).
   - `./dev --remote case wasos-app media_child_bad_container --test media --all-features` → `ok` (`0.80s`, `1 passed; 0 failed; 0 ignored; 4 filtered out`).
   - `./dev --remote case wasos-app media_helper_ --test media --all-features` → `ok` (`0.94s`, `2 passed; 0 failed; 0 ignored; 3 filtered out`).
3. **Compilación remota y comprobación de enlace dinámico**:
   - `./dev --remote build` → exit `0` (`build-media-helper: /home/anibalos/wasos/target/wasos-media-helper`).
   - `ldd target/wasos-desktop | grep -E "libav|libswresample"` → vacío (`NONE (clean)`).
   - `ldd target/wasos-media-helper | grep -E "libav|libswresample"` → solo `libavformat.so.61` y `libavutil.so.59`.
4. **Puerta acumulativa en Debian (`target/med02-remote-gate.log`, duración `5m52s`)**:
   - `./dev --remote gate` → exit `0`.
   - `BuildProfiles`: `2/2` (`0.278s`).
   - `Workflow`: `5/5` (`0.094s`).
   - `tests/ai_context.rs`: `2 passed; 0 failed; 0 ignored` (`0.78s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.20s`).
   - `tests/bootstrap.rs`: `8 passed; 0 failed; 0 ignored` (`10.33s`).
   - `tests/removal.rs`: `19 passed; 0 failed; 0 ignored` (`330.04s`, incluyendo `remove_media ... ok`).
   - `media_feature` (dentro de `gate` sin `--all-features`): `ok`.
   - Total acumulado en `gate`: `245 passed; 0 failed; 0 ignored` en `139` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Ataques simulados y contención observada

- **Reconocimiento MP4 real con `moov` al inicio y al final (`media_child_mp4_tracks`)**: ambos archivos sintéticos (`1280x720@30fps` H.264 `yuv420p` + AAC `48 kHz` estéreo, `1 s`) verificaron posición de átomo (`fast`: `moov < mdat`; `end`: `moov > mdat`), lectura exclusiva por rangos (`<= 256 KiB/chunk`), detección de ambas pistas y duración (`900..=1250 ms`), ausencia de `libav*` en el binario Rust y cero hijos vivos al cerrar.
- **Contenedores corruptos, tamaños falsos, caída y abuso de rangos (`media_child_bad_container`)**, manteniendo operativa una sesión vecina real:
  - MP4 truncado (`256` bytes), tamaños de átomo falsos (`0xffffffff` / `0x7fffffff`) y datos basura → rechazados con `Unsupported`/`InvalidPacket` e hijo recogido.
  - Auxiliar que cae (`exit 42`) al recibir `TAG_OPEN_MP4` → `Err(MediaError::Crashed)` e hijo recogido.
  - Auxiliar malicioso que solicita `offset = u64::MAX - 4, len = 16` → `Err(MediaError::InvalidRange)` antes de leer e hijo recogido.
  - Auxiliar malicioso que supera `512` peticiones de lectura (`600` lecturas) → `Err(MediaError::QuotaExceeded)` e hijo recogido.
  - Sesión vecina sana vuelve a inspeccionar `valid.mp4` correctamente (`2` pistas) y tras `host.shutdown()` no queda ningún hijo vivo.

## Limitaciones, bloqueos y próximo ID habilitado

- `MED02` solo abre y reconoce pistas MP4; aún no decodifica frames H.264 (`MED03`) ni muestras AAC (`MED04`).
- El auxiliar de Debian 13 enlaza `libavformat.so.61`/`libavutil.so.59` (build GPL de la distro); no es directamente portable al equipo local con FFmpeg `n9.1` ni redistribuible sin completar la revisión de licencias/empaquetado de `MPK01`.
- El `seccomp-bpf` actual bloquea red, apertura de archivos, escritura en disco, `execve` y `fork`/`clone` con `EPERM`; `infra/builder/playbook.yml` no se modificó (se anotó la instalación de paquetes en esta evidencia).
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`MED03`** (`wasos-media`, `A`).
