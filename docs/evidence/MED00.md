# Evidencia MED00 — Muestra MP4 reproducible, presupuesto y decisión frente a IS03

## Propiedad comprobada

Se fijó un arnés Python independiente (`scripts/test-media.py`, solo biblioteca estándar) que genera en un directorio temporal una muestra MP4 sintética H.264 + AAC de 3 s (`1280x720@30fps`, `yuv420p`, audio `48 kHz` estéreo, tono de `440 Hz`) y variantes incompletas/alteradas, sin dejar artefactos en el repositorio ni acoplarse al workspace de Cargo.

- `media_reference_av` verifica:
  - 1 pista de vídeo (`h264`, `1280x720`, `yuv420p`, `90` frames) y 1 pista de audio (`aac`, `48000 Hz`, `2` canales).
  - Decodificación estricta con `-xerror`: `90` frames YUV420p (`124 416 000` bytes; `1 382 400` bytes/frame `<= 32 MiB` de IS03) y `144 000` muestras por canal PCM `f32le` (`1 152 000` bytes).
  - Muestras PCM finitas (sin NaN/Inf) con energía audible (`RMS = 0.062474 > 0.05`) y movimiento real (3 hashes SHA-256 distintos para los frames `0`, `45` y `89`).
  - Índice `moov` al final del archivo (`moov_off=2824950`, `mdat_off=44`, tamaño total `2 828 890` bytes), útil para validar lectura por rangos en `FSR01` y `MED02`.
- `media_reference_incomplete` comprueba el rechazo explícito con `ReferenceError` ante:
  - Ausencia de pista AAC (`sin_audio.mp4`).
  - Recuento incorrecto por duración truncada (`corta.mp4`, 2 s / 60 frames).
  - Desajuste de un frame YUV420p (`89` frames) o una muestra PCM por canal (`143 999`).
  - Audio silencioso (todos ceros) o con `NaN`.
  - Vídeo estático sin variación entre frame inicial, intermedio y final.

## Versiones y presupuesto registrados

- **Entorno local de referencia (Linux):**
  - `ffmpeg` / `ffprobe`: `n9.1` (compilación local con `--enable-gpl --enable-shared`, GCC 16). **Solo** se usa para generar y validar referencias externas; no se incorpora al binario ni al paquete de distribución.
  - Bibliotecas del sistema detectadas por `pkg-config`: `libavformat 63.16.100`, `libavcodec 63.24.100`, `libavutil 61.19.100`, `libswresample 7.6.100`.
- **Muestra de referencia:** `2 828 890` bytes, `1280x720@30fps` H.264 `yuv420p` + AAC `48 kHz` estéreo, `3 s`.
  - Frame YUV420p individual: `1 382 400` bytes (`1.32 MiB`, dentro del techo de `32 MiB` de `wasos-protocol::media`).
  - Vídeo decodificado completo (control externo): `124 416 000` bytes (`90` frames).
  - Audio PCM `f32le` intercalado (control externo): `1 152 000` bytes (`144 000` muestras/canal).
  - `audio_rms`: `0.062474`.
  - Hashes SHA-256 (frames `0`, `45`, `89`):
    - `0`: `e305136d36a96e954af312c7964af50e127472f3719835ddb431a0914d495954`
    - `45`: `fe016b3dc7518a26432f736c10e30a9e528118e8e19efedb9d438927f562e856`
    - `89`: `3079bfc086006f353fab2495b9e4e3d7db539a6c5fb0dc6eb70bf3906bef4c3d`
- **Umbrales de referencia para `MED06` (propuesta de `docs/VIDEO_LOCAL.md`):** < 1 % de frames perdidos, cero cortes de audio y desfase absoluto p95 < 50 ms sobre una muestra de 60 s a 720p30.

## Revisión explícita del criterio de IS03

- **Criterio anterior ([IS03](IS03.md)):** mantener decodificación Wasm como predeterminada y diferir `wasos-media` (proveedor 21) hasta medir insuficiencia de CPU en Wasm.
- **Estado actual del repositorio:** no existe ningún decodificador H.264, AAC ni demultiplexor MP4 en Wasm ni en `Cargo.toml`/`Cargo.lock` (solo `WASAV01` raw en `examples/player` y `LAB02`). Por tanto, **no se pudo comparar CPU frente a un decodificador Wasm equivalente** ni se afirma insuficiencia de CPU de Wasm.
- **Decisión registrada para M27:** se revisa explícitamente el criterio de IS03 para la ruta de MP4 H.264 + AAC por razones de **compartición de códecs entre apps, mantenibilidad/actualizaciones independientes del binario `.wasm` y alineación con el diseño de `VIDEO_LOCAL.md`**:
  - Mantener la app reproductora (`player.wasm`) y la UI **fuera del microkernel y del host**, usando lectura por rangos (`wasos-blocks` para red, `FSR01` para archivo local).
  - Introducir **opcionalmente** `wasos-media` (proveedor 21) en un **ejecutable auxiliar independiente** con `libavformat`/`libavcodec`/`libswresample` (`MED01A` → `MED02` → `MED03` → `MED04`), sin red ni escritura a disco, retirable con `remove_media` y sin enlazar codecs dentro de `wasos-app`.
  - **Coste asumido:** mayor complejidad de empaquetado, confinamiento del proceso auxiliar, auditoría de CVEs/licencias (revisar compilación LGPL/patentes antes de distribuir; la build GPL local sirve solo para ensayos) y verificación separada de ausencia de proveedor.
  - **Reversibilidad:** si antes de iniciar `MED01A`/`MED02` se decide mantener la decodificación dentro de Wasm, no se ha añadido aún ninguna dependencia nativa ni crate nuevo.

## Archivos tocados

- `scripts/test-media.py`: nuevo arnés Python independiente (executable, solo stdlib).
- `docs/evidence/MED00.md`, `SECURITY.md` (fila `Media`) y `ROADMAP_CHECKLIST.md`.
- Intactos: todos los crates Rust, `Cargo.toml`, `Cargo.lock`, `AI_CONTEXT.md`, `OPEN_QUESTIONS.md`, `dev` y `scripts/build-workflow.sh` / `remote-build.sh`.

## Comandos exactos y resultados

1. **Arnés de referencia (local, con `ffmpeg n9.1`):**
   - `chmod +x scripts/test-media.py && python3 scripts/test-media.py -v`
   - Resultado: exit `0` (`Ran 2 tests in 1.156s`, `OK`):
     - `media_reference_av` → `ok`
     - `media_reference_incomplete` → `ok`
2. **Aislamiento del arnés respecto al workspace:**
   - `rg -n "test-media\.py" Cargo.toml Cargo.lock crates/ dev scripts/build-workflow.sh scripts/remote-build.sh`
   - Resultado: `sin referencias en workspace` (retirar `scripts/test-media.py` no afecta al workspace).
3. **Puerta acumulativa (Debian remoto, `./dev --remote`, `target/med00-remote-gate.log`):**
   - `./dev --remote gate` → exit `0` en `5m32s`.
   - `BuildProfiles`: `2/2` (`0.287s`).
   - `Workflow`: `5/5` (`0.104s`).
   - `tests/browser.rs` (`--all-features`): `9 passed; 0 failed; 0 ignored` (`2.25s`).
   - Total acumulado en `gate`: `242 passed; 0 failed; 0 ignored` en `137` bloques `test result: ok.`.
   - Cero warnings nuevos (solo los 4 warnings `deprecated` preexistentes en `wasos-https` por `rustls::crypto::ring::default_provider`).

## Limitaciones, bloqueos y próximo ID habilitado

- El arnés usa FFmpeg CLI local con `--enable-gpl`; prohibido empaquetarlo para distribución sin revisión de licencias.
- Aún no existe `crates/wasos-media` ni lectura local por rangos (`FSR01`); no se midió CPU frente a un decodificador Wasm porque no existe ninguno en el repositorio.
- Sin bloqueos activos.
- **Próximo ID habilitado**: **`FSR01`** (`P/src/fs.rs`, `wasos-fs`, `A/src/{host,wiring}/fs.rs`, `W`).
