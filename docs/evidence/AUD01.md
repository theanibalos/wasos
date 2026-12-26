# Evidencia AUD01 · Mezclador multi-pestaña en salida de audio

- **Propiedad comprobada:** `SystemAudioSink` sustituye la única cola FIFO global compartida por `AudioMixer`, con colas independientes acotadas por `(SessionId, AudioStreamId)` (`MAX_STREAM_QUEUE_SAMPLES = 96_000`, `MAX_MIXER_STREAMS = 32`). En el callback de `cpal` (`F32`, `I16`, `U16`) se suma una muestra de cada stream activo con *clamp* a `[-1.0, 1.0]`, evitando cortes/intercalado al reproducir dos pestañas simultáneamente (p. ej. música en `FONDO` + `pacman3d.wasm`). `on_stream_closed` y `on_session_closed` borran únicamente las colas de la sesión/stream afectados sin interrumpir a las demás pestañas.
- **Archivos tocados:**
  - `crates/wasos-audio/src/system.rs` (`AudioMixer`, `MAX_STREAM_QUEUE_SAMPLES`, `MAX_MIXER_STREAMS`, `SystemAudioSink`, `audio_mixer_concurrent_tabs_sum_and_clamp`, `audio_mixer_session_isolation_and_quota_attack`).
  - `SECURITY.md`, `ROADMAP_CHECKLIST.md`.
- **Entorno:** `./dev --local` en `animachine` (CachyOS Linux `x86_64`, Ryzen 7 4800H).
- **Comandos exactos y resultados:**
  - `./dev --local case wasos-audio audio_mixer_concurrent_tabs_sum_and_clamp --lib` → `ok` (`0.00s`).
  - `./dev --local case wasos-audio audio_mixer_session_isolation_and_quota_attack --lib` → `ok` (`0.02s`).
  - `./dev --local case wasos-app remove_audio --test removal --all-features` → `ok` (`94.17s`).
  - `./dev --local build` → `exit 0`.
  - `python3 scripts/gen-ai-context.py --check` → `exit 0`.
  - `./dev --local gate` → `exit 0` (`11m11s`, `browser` 13/13, `release` 4/4, workspace + doc-tests + `wasos-sdk` 2/2 en verde, `sccache` 97.00 % hit rate).
- **Ataque simulado y contención:** En `audio_mixer_session_isolation_and_quota_attack`, una sesión hostil inunda con `NaN`, `Infinity` y `100.0` por encima de `MAX_STREAM_QUEUE_SAMPLES`: la cola queda acotada a `96_000` muestras y las muestras de la sesión sana permanecen intactas. Al ejecutar `remove_session`, las muestras hostiles desaparecen al instante mientras la sesión sana sigue sonando (`0.25`, finita). Al intentar superar `MAX_MIXER_STREAMS` (`32`), devuelve `Err(AudioError::QuotaExceeded)`.
- **Limitaciones y relevo:** Sin cambios en `wasos-protocol` ni nuevas dependencias externas. Pendiente únicamente comprobación auditiva local (música en `FONDO` + `pacman3d.wasm`). No quedan IDs abiertos en `ROADMAP_CHECKLIST.md` (`M39` completada).
