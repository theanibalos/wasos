# Registro de optimizaciones pendientes

> Documento técnico de referencia (no sustituye a [ROADMAP_CHECKLIST.md](../ROADMAP_CHECKLIST.md)). El plan priorizado está en [WASOS_10X.md](WASOS_10X.md) (`TEN01`–`TEN08`).
> Cada punto que se implemente debe activarse como un único ID con pruebas válida/adversarial, retirada cuando aplique y evidencia propia según [AGENTS.md](../AGENTS.md).

## Línea base medida ([PERF05](evidence/PERF05.md))

| Escenario (Linux, Wayland, 60 Hz, binario optimizado) | FPS / Cadencia | Latencia (p95 / máx) | CPU (1 núcleo) | RSS sumado | Observación |
|---|---|---|---|---|---|
| `egui_demo.wasm` solo (`WASOS_FRAME_CLOCK=host`, DMA-BUF) | `59,69–60,01 FPS` | `16,71–16,89 ms` / `17,26 ms` (régimen) | `~18,7 %` | `~247 MiB` | Ya saturado en 60 Hz; `guest ~0,56 ms`, `input ~2–3 µs`. |
| `index.wasm` solo | — | — | — | `~164 MiB` | Ventana `1108 × 1173`. |
| Sesión concurrente (5 hijos ABI + 3 auxiliares multimedia) | `~59–60` ráfagas/s | `17,61 ms` / `33,76 ms` | `~88,5 %` | `~665,1 MiB` | Decodificador NVIDIA al `0 %` (decodificación en CPU). |

---

## 1. Optimizaciones seguras ya integradas (commit `12cb92d`)

Las 7 mejoras de bajo riesgo (0 aumento de superficie de ataque) ya están cerradas en código:

- **Texturas de chrome cacheadas** (`chrome_texture`, `popover_texture`, `toast_texture`, `modal_texture` con claves sucias en `SdlWindow` y `gpu_local`).
- **Reutilización de `chrome_tabs`** en `desktop/mod.rs` (sin `format!` ni `String` clonados por frame; `last_badge_was_hit: bool`).
- **`readback_buf` perezoso** en `crates/wasos-gpu/src/lib.rs` (`Option<wgpu::Buffer>`, reservado solo en `render_session_offscreen`).
- **Perfil `release` con `lto = "thin"` y `codegen-units = 1`** en `Cargo.toml`.
- **`FileExt::read_at` (`pread`)** en Unix en `host/media/fixture.rs` y `wiring/media.rs` (pendiente cabecera conjunta en `encode_source_read_res`).
- **Audio por bloques y sin asignaciones por llamada** (`mix_block_f32`, `drain_buf` reutilizable, `scaled_buf` con `scale_pcm_f32le_in_place`).
- **Lectura prestada `with_framebuffer`** en `SurfaceBackend` y `Host::with_surface_framebuffer` (sin `.to_vec()` por frame).

---

## 2. Checklist de optimizaciones internas pendientes (cuidado de estado/concurrencia)

No amplían el perímetro externo ni añaden dependencias ni syscalls de red/dispositivos, pero exigen pruebas específicas de aislamiento, cancelación y generaciones para evitar carreras o fugas internas.

- [ ] **Pool de buffers YUV por sesión/playback en `decode_video_frame_shm_ok`** (`TEN04`) · *Impacto: medio–alto en vídeo 1080p/4K · Esfuerzo: bajo–medio*
  - **Problema:** Aunque el auxiliar entrega los píxeles por `memfd` (`TAG_VIDEO_FRAME_SHM_OK`), el host ejecuta `shm_slice[..capacity_bytes].to_vec()` en cada frame en [protocol.rs](../crates/wasos-media/src/protocol.rs). A 60 FPS eso genera ~`180 MiB/s` de churn de memoria en 1080p y ~`715 MiB/s` en 4K **por cada película**.
  - **Propuesta:** Mantener un *pool* acotado de buffers reutilizables devolviéndolos al consumir o descartar el frame.
  - **Invariante obligatoria:** Pool estrictamente **por sesión/playback** (nunca compartido entre pestañas) y **conservar la copia snapshot** desde `memfd` frente a mutación concurrente del auxiliar.
  - **Métrica:** p95/máx de frame y asignaciones por segundo durante reproducción 1080p/4K.

- [ ] **Agrupar subida Y/U/V (`OP_WRITE_TEXTURE_SHM`) y reducir `release_*` en `prefetch.rs`** (`TEN04`) · *Impacto: medio–alto en vídeo 1080p/4K · Esfuerzo: medio*
  - **Estado:** `packed` ya se reutiliza entre planos Y/U/V en [playback.rs](../crates/wasos-app/src/host/media/playback.rs); falta agrupar las **3 llamadas IPC bloqueantes** (`OP_WRITE_TEXTURE_SHM`) por frame en [process.rs](../crates/wasos-gpu/src/process.rs) y agrupar/implicar `release_audio_frame`/`release_video_frame` en [prefetch.rs](../crates/wasos-media/src/prefetch.rs).
  - **Invariante obligatoria:** Validar longitudes antes de reservar en `WM01` y `--gpu-child`, y preservar verificación de `lease`/`generation`.
  - **Métrica:** `before_gpu_avg_us`, roundtrips/s del auxiliar y tiempo por frame en `concurrent_egui_two_movies_and_music`.

- [ ] **Desacoplar turnos guest (`TabFrameQueue`) y `open`/`seek` multimedia asíncronos** · *Impacto: alto en fluidez percibida (sin parones) · Esfuerzo: medio–alto*
  - **Problema:** `TabFrameQueue` ya existe en [desktop/mod.rs](../crates/wasos-app/src/desktop/mod.rs), pero el bucle principal ejecuta `step_active_tab_frame` síncronamente. Además, como documenta [PERF04](evidence/PERF04.md), `open` y `seek` del códec siguen bloqueando el hilo principal.
  - **Propuesta:** Conectar la cola acotada (máx. 1 frame en vuelo por `TabId`) y mover `probe`/apertura/`seek` a un trabajo cancelable.
  - **Invariante obligatoria:** Descarte estricto de resultados tardíos tras cambio de `(session, instance, frame_gen)`, `NavGeneration`, revocación de `FileHandle` o cambio de `EgressMode`.
  - **Métrica:** `max_us` del bucle UI bajo turnos guest variables y apertura/búsqueda sobre almacenamiento lento simulado.

- [ ] **Doble búfer DMA-BUF (evitar `poll(wait_indefinitely)`) y reserva perezosa/`madvise` de `memfd` en `wasos-gpu`** (`TEN05`) · *Impacto: medio en escenas 3D/CAD pesadas y RAM · Esfuerzo: medio*
  - **Problema:** `state.device.poll(wgpu::PollType::wait_indefinitely())` en [wasos-gpu/src/lib.rs](../crates/wasos-gpu/src/lib.rs) serializa CPU y GPU en cada frame DMA-BUF. Además, [process.rs](../crates/wasos-gpu/src/process.rs) reserva dos `memfd` de `16 MiB` (`GPU_SHM_BYTES` y `GPU_UPLOAD_SHM_BYTES`) cuyas páginas tocadas permanecen residentes hasta cerrar `--gpu-child`.
  - **Propuesta:** Evaluar doble búfer DMA-BUF / sincronización por fence y liberar páginas no usadas con `madvise(MADV_DONTNEED)` o dimensionar bajo demanda.
  - **Invariante obligatoria:** Validar FDs y estado EGL/GL entre `--gpu-child` y el host, manteniendo la guardia DRM (`GP05`) y `glGetError()`.
  - **Métrica:** Tiempo de frame p95/máx en escenas 3D/CAD pesadas y RSS de `--gpu-child`.

---

## 3. Optimizaciones con aumento de superficie de ataque (requieren diseño de seguridad propio)

Fuera del checklist seguro: no implementarlas como simples mejoras de rendimiento. Cada una requiere análisis de amenazas, contención dedicada y pruebas adversariales antes de activarse.

### Decodificación de vídeo acelerada por hardware (`PERF06`, VA-API / NVDEC)

> [!WARNING]
> **Riesgo ALTO — Expone drivers GPU/multimedia del kernel a bitstreams hostiles.**
> Permitir VA-API / NVDEC implica abrir `/dev/dri/renderD*` y ejecutar `ioctl` de Mesa/NVIDIA/VA-API sobre flujos H.264/HEVC/AV1 no confiables. Hoy `wasos-media-helper` bloquea ese acceso mediante `seccomp-bpf`.

- **Ubicación:** `crates/wasos-media/helper/wasos_media_helper.c` y seguimiento en `PERF06` de [ROADMAP_CHECKLIST.md](../ROADMAP_CHECKLIST.md).
- **Condiciones antes de activar:** Servicio aislado independiente del lector multimedia base, sin red ni acceso al disco, cuotas de memoria/sesión, validación de identidad DRM, cancelación por generación y *fallback* automático a software.
- **Impacto potencial:** El mayor salto de CPU, consumo y fluidez en reproducción concurrente 1080p/4K (en [PERF05](evidence/PERF05.md) el decodificador NVIDIA permaneció al `0 %`).

### Compresión HTTP (`gzip` / `zstd` / `brotli`) en `wasos-https`

> [!WARNING]
> **Riesgo MEDIO–ALTO — Nueva dependencia descompresora sobre bytes de red y bombas de descompresión (*zip bombs*).**
> Hoy `wasos-https` solo depende de `rustls` y envía `Accept-Encoding: identity` en [lib.rs](../crates/wasos-https/src/lib.rs) y [ranges.rs](../crates/wasos-https/src/ranges.rs). Añadir descompresión introduce parsing complejo expuesto a respuestas hostiles de internet.

- **Condiciones antes de activar:** Descompresión en *streaming* con corte estricto contra la cuota máxima de bytes **descomprimidos**, sin `Content-Length` confiable como única cota, y pruebas adversariales con payloads bomba y corruptos. Revisar además el impacto en `scripts/deps-advisories.json` y la puerta de publicación.
- **Impacto potencial:** Reduce `3×–4×` el tamaño de descarga de binarios `.wasm` por internet.

### HTTP/1.1 Keep-Alive (pool de conexiones) en `wasos-https`

> [!WARNING]
> **Riesgo MEDIO — Fuga entre sesiones, *request smuggling*, desvío anti-SSRF y sockets residuales tras `ESTANCO`/`LOCAL`.**
> Hoy [lib.rs](../crates/wasos-https/src/lib.rs) y [ranges.rs](../crates/wasos-https/src/ranges.rs) envían siempre `Connection: close`. Reutilizar sockets entre pestañas o sin vaciar el pool puede filtrar estado, desincronizar respuestas o mantener tráfico activo tras cambiar `EgressMode`.

- **Condiciones antes de activar:** Pool estrictamente particionado por `(SessionId, Origin)` (nunca compartido entre pestañas), respeto estricto al *pinning* IP anti-SSRF, validación rigurosa de delimitación HTTP (`Content-Length` / rechazo de respuestas ambiguas) y cierre inmediato del pool al navegar, cerrar pestaña o activar `LOCAL`/`ESTANCO` (`AIR01`/`AIR02`).
- **Impacto potencial:** Ahorra `50–200 ms` de handshake TCP+TLS por petición repetida al mismo origen.

### Caché AOT (`AOT01` / `AOT02`) persistente en disco — *ya activada en escritorio*

> [!NOTE]
> Actualizado tras `20b01d1` ([AOT02](evidence/AOT02.md), [GP08](evidence/GP08.md)): la caché AOT **ya está activada por defecto** en [desktop/mod.rs](../crates/wasos-app/src/desktop/mod.rs) (`enable_default_aot_cache`, `$XDG_CACHE_HOME/wasos/aot` o `$HOME/.cache/wasos/aot`, entrega *zero-copy* por `memfd` sellado `ABI_AOT_FD = 5` en Linux `x86_64`).

- **Controles de privacidad y limpieza (`GP08`, `WASAO02\0`):** artefactos autenticados con **BLAKE3 keyed-MAC** (clave de 256 bits en `$XDG_STATE_HOME/wasos/aot.key`, modo `0600` en dir `0700`). Desactivable con `WASOS_NO_AOT_CACHE=1`, purgable al iniciar con `WASOS_PURGE_AOT_CACHE=1` o en caliente con `Ctrl+Shift+X`.
- **Pendiente de seguridad/privacidad:** evaluar si se requiere cuota por espacio libre del disco o modo efímero solo en RAM.

---

## Copias y barreras que **no** se deben eliminar

- **Lectura volátil defensiva desde `memfd`** (`ptr::read_volatile` en [process.rs](../crates/wasos-gpu/src/process.rs) y `wasos-abi-child`): evita UB/TOCTOU frente a mutación concurrente del subproceso no confiable ([SECURITY.md](../SECURITY.md)).
- **Guardia DRM (`GP05`) y `glGetError()`** antes/después de importar DMA-BUF: evita `SIGABRT` y errores GL silenciosos en GPU híbridas/NVIDIA.
- **`seccomp-bpf`, namespaces, `O_NOFOLLOW`, verificación `(dev, ino)` y límites `RLIMIT_*`**.

---

## Protocolo de medición antes y después

Ejecutar con el mismo binario/perfil, resolución y carga antes de atribuir una mejora:

```sh
WASOS_FRAME_STATS=1 timeout 22 ./target/wasos-desktop --desktop --third-party http://localhost:8080/egui_demo.wasm
ps -eo pid,ppid,comm,pcpu,rss,etime | grep wasos
```
