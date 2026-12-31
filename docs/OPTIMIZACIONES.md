# Registro de optimizaciones pendientes

> Documento de referencia y priorización técnica (no sustituye a [ROADMAP_CHECKLIST.md](../ROADMAP_CHECKLIST.md)).
> Cada punto que se implemente debe activarse como un único ID con pruebas válida/adversarial, retirada cuando aplique y evidencia propia según [AGENTS.md](../AGENTS.md).

## Línea base medida ([PERF05](evidence/PERF05.md))

| Escenario (Linux, Wayland, 60 Hz, binario optimizado) | FPS / Cadencia | Latencia (p95 / máx) | CPU (1 núcleo) | RSS sumado | Observación |
|---|---|---|---|---|---|
| `egui_demo.wasm` solo (`WASOS_FRAME_CLOCK=host`, DMA-BUF) | `59,69–60,01 FPS` | `16,71–16,89 ms` / `17,26 ms` (régimen) | `~18,7 %` | `~247 MiB` | Ya saturado en 60 Hz; `guest ~0,56 ms`, `input ~2–3 µs`. |
| `index.wasm` solo | — | — | — | `~164 MiB` | Ventana `1108 × 1173`. |
| Sesión concurrente (5 hijos ABI + 3 auxiliares multimedia) | `~59–60` ráfagas/s | `17,61 ms` / `33,76 ms` | `~88,5 %` | `~665,1 MiB` | Decodificador NVIDIA al `0 %` (decodificación en CPU). |

---

## 1. Checklist de optimizaciones seguras (0 aumento de superficie de ataque)

Cambios 100 % internos del host, de compilación o de reducción de trabajo/memoria, sin nuevas dependencias ni ampliación de syscalls, drivers o estado compartido entre sesiones.

- [x] **Cachear `chrome_texture` y `modal_texture` en `SdlWindow` y `gpu_local`** *(hecho: `chrome_texture`, `popover_texture`, `toast_texture` y `modal_texture` cacheados con claves sucias en `SdlWindow`)* · *Impacto: medio (mayor en ventanas anchas/4K) · Esfuerzo: bajo*
  - **Problema:** `SdlWindow::render_chrome` ([sdl.rs:2087](../crates/wasos-display/src/sdl.rs#L2087)) se invoca incondicionalmente en `present_browser_dmabuf` ([sdl.rs:1993](../crates/wasos-display/src/sdl.rs#L1993)), `present_browser_composited` ([sdl.rs:1622](../crates/wasos-display/src/sdl.rs#L1622)) y `present_empty_browser` ([sdl.rs:2065](../crates/wasos-display/src/sdl.rs#L2065)), re-asignando el RGBA, re-rasterizando texto SDF/iconos en CPU y llamando a `SDL_UpdateTexture` cada frame aunque la barra no cambie (~`250 KB–1 MB` 60×/s). `render_modal_overlay` ([sdl.rs:2131](../crates/wasos-display/src/sdl.rs#L2131)) repite el proceso cuando el modal ya terminó su animación. En la ruta `gpu_local` ([desktop/mod.rs:1953](../crates/wasos-app/src/desktop/mod.rs#L1953)) se recalculan barra y modal cuando `need_gpu_render` es `true`, aunque `chrome_changed` sea `false`.
  - **Propuesta:** Rastrear una clave sucia (estado visual + tamaño) en `SdlWindow` y `desktop/mod.rs`, subiendo de nuevo la textura solo cuando cambie.
  - **Métrica:** `render_avg_us` y CPU del hilo principal con vídeo o egui en ventana ancha / 4K.

- [x] **Reutilizar `chrome_tabs` y evitar `format!` / clonados innecesarios por frame** *(hecho: `chrome_tabs` y sus `label` se reutilizan en `desktop/mod.rs`, `last_badge_for_flash: String` pasó a `last_badge_was_hit: bool`)* · *Impacto: pequeño (µs) · Esfuerzo: muy bajo*
  - **Problema:** [desktop/mod.rs:1765](../crates/wasos-app/src/desktop/mod.rs#L1765) reconstruye `Vec<ChromeTabBarItem>` con `format!` en cada vuelta y [desktop/mod.rs:1915](../crates/wasos-app/src/desktop/mod.rs#L1915) clona `address_text`, `badge` y `alert` en `gpu_frame_key`.
  - **Propuesta:** Reutilizar el buffer `chrome_tabs` y reconstruir etiquetas solo cuando cambie el estado de alguna pestaña (flag sucia o comparación previa sin asignar).
  - **Métrica:** `before_gpu_avg_us` y asignaciones del bucle principal.

- [x] **No reservar `readback_buf` (`MAP_READ`) cuando DMA-BUF está activo** *(hecho en `crates/wasos-gpu/src/lib.rs`: `OffscreenTargets::readback_buf` es `Option<wgpu::Buffer>` reservado bajo demanda en `render_session_offscreen`)* · *Impacto: medio en RAM base · Esfuerzo: bajo*
  - **Problema:** En [wasos-gpu/src/lib.rs:730-738](../crates/wasos-gpu/src/lib.rs#L730), `render_session_dmabuf` crea igualmente `readback_buf` (`MAP_READ`, hasta ~`16 MiB`) aunque DMA-BUF esté activo y no se haga readback a CPU.
  - **Propuesta:** Reservar `readback_buf` de forma perezosa solo cuando se solicite `render_session_offscreen` / fallback a `memfd`.
  - **Métrica:** RSS de `--gpu-child` y memoria asignada en `egui_demo.wasm` con DMA-BUF activo.

- [x] **Perfil `release` / AppImage con `lto = "thin"` y `codegen-units = 1`** *(ya activo en `Cargo.toml`)* · *Impacto: pequeño–medio (~5–15 % en host Rust) · Esfuerzo: muy bajo*
  - **Problema:** [Cargo.toml:13-14](../Cargo.toml#L13) solo define `strip = "symbols"`.
  - **Propuesta:** Usar un perfil dedicado para empaquetado/AppImage (o `[profile.release]`) con `lto = "thin"` y `codegen-units = 1` sin penalizar el ciclo de desarrollo.
  - **Métrica:** Comparar `WASOS_FRAME_STATS=1`, CPU (`ps`) y tamaño de binario antes/después en las mismas condiciones.

- [x] **Lectura `FileExt::read_at` (`pread`) con cabecera en el mismo buffer en `wasos-media`** *(hecho: `pread` en Unix en `fixture.rs` y `wiring/media.rs`, 1 syscall en lugar de `seek`+`read_exact`, conservando validación de rango; falta cabecera conjunta en `encode_source_read_res`)* · *Impacto: medio en vídeo/almacenamiento · Esfuerzo: bajo*
  - **Problema:** `read_fixture_range` ([fixture.rs:35](../crates/wasos-app/src/host/media/fixture.rs#L35)) y el adaptador de [wiring/media.rs:63-70](../crates/wasos-app/src/wiring/media.rs#L63) hacen `seek` + `read_exact` (2 syscalls) y reservan un `Vec<u8>` nuevo que `encode_source_read_res` ([protocol.rs:305](../crates/wasos-media/src/protocol.rs#L305)) vuelve a copiar para anteponer los 8 bytes de offset.
  - **Propuesta:** En Unix usar `FileExt::read_at` (`pread`, 1 syscall) sobre un buffer reutilizable con espacio reservado para el offset de cabecera.
  - **Métrica:** Tiempo de lectura y CPU en el hilo `wasos-av` con ficheros de bitrate alto.

- [x] **Mezcla de audio por bloques, buffer reutilizable en `drain_stream` y escalado PCM *in-place*** *(hecho: `mix_block_f32` con `as_slices()`/`drain`, `drain_buf` reutilizable en `AudioService`, `scaled_buf` reutilizable con `scale_pcm_f32le_in_place` y `drain(..written_bytes)` sin `.to_vec()` en `playback.rs`)* · *Impacto: pequeño en CPU, mejor estabilidad RT · Esfuerzo: bajo*
  - **Problema:**
    - `AudioMixer::mix_next_sample` ([system.rs:94](../crates/wasos-audio/src/system.rs#L94)) itera un `BTreeMap` y llama `pop_front()` muestra a muestra (96 000 iteraciones/s por stream a 48 kHz estéreo).
    - `AudioService::drain_stream` ([wasos-audio/src/lib.rs:421](../crates/wasos-audio/src/lib.rs#L421)) reserva `let mut chunk = Vec::new();` en cada llamada del hilo `wasos-pcm` (cada 5 ms).
    - `scale_pcm_f32le` ([playback.rs:24](../crates/wasos-app/src/host/media/playback.rs#L24)) asigna un `Vec<u8>` nuevo cuando `volume_pct < 100`, y el volcado parcial al anillo copia el sobrante con `.to_vec()`.
  - **Propuesta:** Mezclar usando `VecDeque::as_slices()` sobre un buffer de bloque en `AudioMixer` (conservando `clamp(-1.0, 1.0)` y aislamiento por `(SessionId, AudioStreamId)`), mantener un `Vec` scratch reutilizable en `AudioService`, escalar *in-place* cuando el chunk no se comparte y usar índice/rebanado en lugar de realocar el resto.
  - **Métrica:** Tiempo del callback de `cpal` y `ERR` en `pw-top` con múltiples pestañas reproduciendo audio.

- [x] **Lectura prestada en `surface_framebuffer` (sin `.to_vec()`)** *(hecho: `SurfaceBackend::with_framebuffer` y `Host::with_surface_framebuffer` usados en las tres rutas de presentación de `desktop/mod.rs`, conservando `surface_framebuffer` para pruebas/API)* · *Impacto: pequeño (relevante solo en apps 2D grandes) · Esfuerzo: bajo*
  - **Problema:** [wiring/surface.rs:103](../crates/wasos-app/src/wiring/surface.rs#L103) clona el framebuffer completo con `.to_vec()` en cada lectura (apps 2D y overlays 2D sobre vídeo/GPU).
  - **Propuesta:** Exponer lectura prestada (`with_framebuffer`) o reutilizar un buffer staging en el host.
  - **Métrica:** Asignaciones y `render_avg_us` en apps 2D de alta resolución.

---

## 2. Checklist de optimizaciones internas (cuidado de estado/concurrencia)

No amplían el perímetro externo ni añaden dependencias ni syscalls de red/dispositivos, pero exigen pruebas específicas de aislamiento, cancelación y generaciones para evitar carreras o fugas internas.

- [ ] **Pool de buffers YUV por sesión/playback en `decode_video_frame_shm_ok`** · *Impacto: medio–alto en vídeo 1080p/4K · Esfuerzo: bajo–medio*
  - **Problema:** Aunque el auxiliar entrega los píxeles por `memfd` (`TAG_VIDEO_FRAME_SHM_OK`), el host ejecuta `shm_slice[..capacity_bytes].to_vec()` en cada frame ([protocol.rs:611-684](../crates/wasos-media/src/protocol.rs#L611)). A 60 FPS eso genera ~`180 MiB/s` de churn de memoria en 1080p y ~`715 MiB/s` en 4K **por cada película**.
  - **Propuesta:** Mantener un *pool* acotado de buffers reutilizables devolviéndolos al consumir o descartar el frame.
  - **Invariante obligatoria:** Pool estrictamente **por sesión/playback** (nunca compartido entre pestañas) y **conservar la copia snapshot** desde `memfd` frente a mutación concurrente del auxiliar.
  - **Métrica:** p95/máx de frame y asignaciones por segundo durante reproducción 1080p/4K.

- [ ] **Reutilizar `packed`, agrupar subida Y/U/V (`OP_WRITE_TEXTURE_SHM`) y reducir `release_*` en `prefetch.rs`** *(parcial: `packed` ya se reutiliza entre planos Y/U/V en `upload_yuv_planes`; falta agrupar IPC `OP_WRITE_TEXTURE_SHM` y `release_*`)* · *Impacto: medio–alto en vídeo 1080p/4K · Esfuerzo: medio*
  - **Problema:**
    - `upload_yuv_planes` ([playback.rs:1005-1057](../crates/wasos-app/src/host/media/playback.rs#L1005)) reserva un `Vec` `packed` nuevo por plano cuando `stride_bytes != row_bytes` (habitual por alineación en H.264/HEVC) y ejecuta **3 llamadas IPC bloqueantes** (`OP_WRITE_TEXTURE_SHM`) por frame en [process.rs:1357](../crates/wasos-gpu/src/process.rs#L1357).
    - [prefetch.rs:106-135](../crates/wasos-media/src/prefetch.rs#L106) envía `release_audio_frame` y `release_video_frame` de forma síncrona inmediatamente después de recibir cada bloque/frame.
  - **Propuesta:** Reutilizar el buffer `packed` (o empaquetar fila a fila directo en `upload_shm`), subir los 3 planos (Y, U, V) en una sola operación IPC y agrupar o implicar el release en la siguiente petición `TAG_NEXT_*`.
  - **Invariante obligatoria:** Validar longitudes antes de reservar en `WM01` y `--gpu-child`, y preservar verificación de `lease`/`generation`.
  - **Métrica:** `before_gpu_avg_us`, roundtrips/s del auxiliar y tiempo por frame en `concurrent_egui_two_movies_and_music`.

- [ ] **Desacoplar turnos guest (`TabFrameQueue`) y `open`/`seek` multimedia asíncronos** · *Impacto: alto en fluidez percibida (sin parones) · Esfuerzo: medio–alto*
  - **Problema:** [TabFrameQueue](../crates/wasos-app/src/desktop/mod.rs#L256) ya existe en el código (`#[allow(dead_code)]`), pero el bucle principal ejecuta `step_active_tab_frame` síncronamente para la pestaña activa y las `[FONDO]`. Además, como documenta [PERF04](evidence/PERF04.md), `open` y `seek` del códec siguen bloqueando el hilo principal.
  - **Propuesta:** Conectar la cola acotada (máx. 1 frame en vuelo por `TabId`) y mover `probe`/apertura/`seek` a un trabajo cancelable.
  - **Invariante obligatoria:** Descarte estricto de resultados tardíos tras cambio de `(session, instance, frame_gen)`, `NavGeneration`, revocación de `FileHandle` o cambio de `EgressMode`.
  - **Métrica:** `max_us` del bucle UI bajo turnos guest variables y apertura/búsqueda sobre almacenamiento lento simulado.

- [ ] **Doble búfer DMA-BUF (evitar `poll(wait_indefinitely)`) y reserva perezosa/`madvise` de `memfd` en `wasos-gpu`** · *Impacto: medio en escenas 3D/CAD pesadas y RAM · Esfuerzo: medio*
  - **Problema:**
    - [wasos-gpu/src/lib.rs:791](../crates/wasos-gpu/src/lib.rs#L791) ejecuta `state.device.poll(wgpu::PollType::wait_indefinitely())` en cada frame DMA-BUF, serializando CPU y GPU.
    - [process.rs:55-59](../crates/wasos-gpu/src/process.rs#L55) reserva dos `memfd` de `16 MiB` (`GPU_SHM_BYTES` y `GPU_UPLOAD_SHM_BYTES`) cuyas páginas tocadas permanecen residentes hasta cerrar `--gpu-child`.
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
> Hoy `wasos-https` solo depende de `rustls` y envía `Accept-Encoding: identity` en [lib.rs:137](../crates/wasos-https/src/lib.rs#L137), [lib.rs:609](../crates/wasos-https/src/lib.rs#L609) y [ranges.rs:292](../crates/wasos-https/src/ranges.rs#L292). Añadir descompresión introduce código de parsing complejo expuesto directamente a respuestas hostiles de internet.

- **Condiciones antes de activar:** Descompresión en *streaming* con corte estricto contra la cuota máxima de bytes **descomprimidos**, sin `Content-Length` confiable como única cota, y pruebas adversariales con payloads bomba y corruptos. Revisar además el impacto en `scripts/deps-advisories.json` y la puerta de publicación.
- **Impacto potencial:** Reduce `3×–4×` el tamaño de descarga de binarios `.wasm` por internet.

### HTTP/1.1 Keep-Alive (pool de conexiones) en `wasos-https`

> [!WARNING]
> **Riesgo MEDIO — Fuga entre sesiones, *request smuggling*, desvío anti-SSRF y sockets residuales tras `ESTANCO`/`LOCAL`.**
> Hoy [lib.rs:137](../crates/wasos-https/src/lib.rs#L137), [lib.rs:609](../crates/wasos-https/src/lib.rs#L609) y [ranges.rs:292](../crates/wasos-https/src/ranges.rs#L292) envían siempre `Connection: close`. Reutilizar sockets entre pestañas o sin vaciar el pool puede filtrar estado, desincronizar respuestas o mantener tráfico activo tras cambiar `EgressMode`.

- **Condiciones antes de activar:** Pool estrictamente particionado por `(SessionId, Origin)` (nunca compartido entre pestañas), respeto estricto al *pinning* IP anti-SSRF, validación rigurosa de delimitación HTTP (`Content-Length` / rechazo de respuestas ambiguas) y cierre inmediato del pool al navegar, cerrar pestaña o activar `LOCAL`/`ESTANCO` (`AIR01`/`AIR02`).
- **Impacto potencial:** Ahorra `50–200 ms` de handshake TCP+TLS por petición repetida al mismo origen.

### Caché AOT (`AOT01` / `AOT02`) persistente en disco — *ya activada en escritorio*

> [!NOTE]
> Actualizado tras `20b01d1` ([AOT02](evidence/AOT02.md), [GP08](evidence/GP08.md)): la caché AOT **ya está activada por defecto** en [desktop/mod.rs](../crates/wasos-app/src/desktop/mod.rs#L60-L73) (`enable_default_aot_cache`, directorio `$XDG_CACHE_HOME/wasos/aot` o `$HOME/.cache/wasos/aot`, con entrega *zero-copy* por `memfd` sellado `ABI_AOT_FD = 5` en Linux `x86_64`).

- **Controles de privacidad y limpieza (`GP08`, `WASAO02\0`):** los artefactos en disco se autentican con **BLAKE3 keyed-MAC** usando una clave de 256 bits almacenada fuera de `~/.cache` (`$XDG_STATE_HOME/wasos/aot.key`, modo `0600` en dir `0700`). Puede desactivarse con `WASOS_NO_AOT_CACHE=1` (`Host::disable_aot_cache`), purgarse al iniciar con `WASOS_PURGE_AOT_CACHE=1` o en caliente con el atajo confiable `Ctrl+Shift+X` (`Host::clear_aot_cache`, respeta temporales `.tmp-<pid_vivo>-*` de otras instancias activas y no sigue enlaces simbólicos).
- **Pendiente de seguridad/privacidad:** evaluar si se requiere cuota por espacio libre del disco o modo efímero solo en RAM (sin rastro local de hashes BLAKE3 de módulos `.wasm` abiertos).

---

## Copias y barreras que **no** se deben eliminar

- **Lectura volátil defensiva desde `memfd`** (`ptr::read_volatile` en [process.rs:2015](../crates/wasos-gpu/src/process.rs#L2015) y `wasos-abi-child`): evita UB/TOCTOU frente a mutación concurrente del subproceso no confiable ([SECURITY.md](../SECURITY.md)).
- **Guardia DRM (`GP05`) y `glGetError()`** antes/después de importar DMA-BUF: evita `SIGABRT` y errores GL silenciosos en GPU híbridas/NVIDIA.
- **`seccomp-bpf`, namespaces, `O_NOFOLLOW`, verificación `(dev, ino)` y límites `RLIMIT_*`**.

---

## Protocolo de medición antes y después

Ejecutar con el mismo binario/perfil, resolución y carga antes de atribuir una mejora:

```sh
WASOS_FRAME_STATS=1 timeout 22 ./target/wasos-desktop --desktop --third-party http://localhost:8080/egui_demo.wasm
ps -eo pid,ppid,comm,pcpu,rss,etime | grep wasos
nvidia-smi --query-gpu=utilization.gpu,utilization.decoder,power.draw --format=csv
timeout 4 pw-top -b -n 2 | grep -E 'ERR|wasos|alsa_output'
```

Orden sugerido dentro del bloque seguro/interno: **caché de `chrome_texture` + `chrome_tabs`** → **`readback_buf` perezoso + `lto = "thin"`** → **`pread` + audio por bloques** → **pool YUV por sesión + subida Y/U/V agrupada** → **`TabFrameQueue` + `open`/`seek` asíncronos**.
