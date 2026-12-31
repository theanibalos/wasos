# WasOS 10× · Eficiencia frente a Chrome y entorno para apps de la comunidad

Objetivo: **no sustituir a Chrome en la web clásica**, sino ser el entorno donde **crear apps con IA, compartirlas y probar apps/juegos de la comunidad** (ligeros y pesados) cueste una fracción de los recursos de Chrome, con **mejor rendimiento, menor fricción y aislamiento estricto** (incluida ejecución local o en red cerrada donde nada salga afuera).

## Línea base medida (2026-12-31, Wayland, Linux 7.3.8)

Referencia local con perfiles limpios entre `target/wasos-desktop` (37 MB en disco, 4 binarios) y **Google Chrome for Testing 159.0.8154.6** (414 MB en disco), servidos por `127.0.0.1`. Ya incluye `wasos-gpu-child` bajo demanda y la sección 1 de [OPTIMIZACIONES.md](OPTIMIZACIONES.md) (commit `12cb92d`).

| Escenario | WasOS (`procs` / RSS / PSS / **`RssAnon`** / CPU) | Chrome 159 (`procs` / RSS / PSS / **`RssAnon`** / CPU) | Relación WasOS / Chrome |
|---|---:|---:|---|
| Vacío (`index.wasm` vs `about:blank`) | `2` / `170.0` / `81.1` / **`44.0`** MB / `7.7%` | `15` / `1654.3` / `480.4` / **`426.8`** MB / `3.7%` | **10.3% `RssAnon`** (9.7× menos) · **16.9% PSS** (5.9× menos) |
| Blog (`blog.wasm` vs HTML) | `2` / `172.3` / `83.3` / **`45.9`** MB / `0.7%` | `15` / `1667.0` / `479.6` / **`428.7`** MB / `0.3%` | **10.7% `RssAnon`** (9.3× menos) · **17.4% PSS** (5.8× menos) |
| Texto (`texto.wasm` vs `<textarea>`) | `2` / `169.6` / `80.5` / **`43.8`** MB / `11.0%` | `15` / `1672.7` / `486.8` / **`430.3`** MB / `2.3%` | **10.2% `RssAnon`** (9.8× menos) · **16.5% PSS** (6.0× menos) |
| UI 60 FPS (`egui_demo` vs Canvas 2D) | `3` / `277.7` / `65.5`* / **`57.1`** MB / **`12.3%`** | `15` / `1672.1` / `481.9` / **`425.6`** MB / **`39.0%`** | **13.4% `RssAnon`** (7.5× menos) · **3.2× menos CPU** |
| 3D 60 FPS (`scene3d` vs WebGL) | `3` / `277.1` / `65.0`* / **`56.7`** MB / **`10.7%`** | `15` / `1696.9` / `489.6` / **`445.2`** MB / **`38.0%`** | **12.7% `RssAnon`** (7.9× menos) · **3.6× menos CPU** |
| 5 apps (`multi_5`†) | `10` / `826.7` / `294.4` / **`212.1`** MB / `5.0%` | `19` / `2123.9` / `521.0` / **`554.6`** MB / `0.3%` | *(5 instancias WasOS vs 5 pestañas Chrome)* |

- `*` En `ui_60fps` y `scene3d_60fps`, `smaps_rollup` de `wasos-gpu-child` (`rss=128.0 MB`, `anon=21.9 MB`) no es legible por el aislamiento del hijo; su `RssAnon` sí está incluido en los `57.1` / `56.7` MB, pero el PSS real total es superior a `65.5` / `65.0` MB.
- `†` En `multi_5`, WasOS abrió 5 procesos/ventanas independientes (`wasos-desktop`×5), mientras Chrome abrió 5 pestañas en 1 navegador. Por app individual, `wasos-abi-child` consumió **1.3–8.7 MB `RssAnon`** (`10.3–20.6 MB PSS`), frente a **~25.7 MB `RssAnon`** (`~13.2 MB PSS`, `~108 MB RSS`) por renderer mínimo extra en Chrome.
- `wasos-gpu-child` **ya arranca bajo demanda**: `index.wasm`, `blog.wasm` y `texto.wasm` corren con solo **2 procesos** y **43 FDs** (frente a 15 procesos y 678–687 FDs en Chrome).

## Metas realistas

Comparar por **carga equivalente** midiendo **PSS**, **`RssAnon`**, **VRAM**, **CPU**, **latencia p50/p95/p99**, **peso en disco** y **coste marginal por app**. En aplicaciones con ventana física SDL3/Vulkan, medir por separado el host base, la app y la GPU.

| Escenario | Meta WasOS (memoria privada / PSS) | Meta frente a Chrome equivalente |
|---|---:|---:|
| WasOS vacío (`index.wasm`) | `≤ 45 MB` `RssAnon` · `≤ 70 MB` PSS | **≤ 10 % `RssAnon`**, ≤ 15 % PSS |
| App ligera (blog / notas / calculadora) | `≤ 45 MB` `RssAnon` · `≤ 75 MB` PSS | **≤ 10 % `RssAnon`**, ≤ 15 % PSS |
| UI rica 60 FPS (`egui_demo`) | `≤ 55 MB` `RssAnon` (bajar CPU/GPU) | **≤ 12 % `RssAnon`**, ≥ 2× menos CPU |
| Juego o escena 3D grande (con *streaming*) | Presupuesto acotado al tamaño real de assets + margen GPU | Menos RAM/CPU y mejor estabilidad de frame que WebGL/WebGPU en Chrome |
| Diez apps ligeras abiertas (1 solo host) | Host compartido + `≤ 10 MB` incremental por app | **≤ 15 %** del árbol de Chrome con 10 pestañas |
| Arranque / peso de distribución | `≤ 40 MB` binarios nativos · apps `.wasm` en KB | **≤ 10 %** del peso de Chrome en disco |

## Plan alineado con Atomic Microkernel (`TEN01`–`TEN08`)

Reformula el plan antiguo sobre la arquitectura `host/` + `wiring/` (`RH01`–`RH27`), ordenado por impacto real. Las pruebas de resistencia (24–72 h) y los ciclos de fugas de RAM/VRAM/FDs/procesos huérfanos viven en `STAB01` y `STAB02` de [ROADMAP_CHECKLIST.md](../ROADMAP_CHECKLIST.md) y no se duplican aquí.

### Bloque A · Multi-pestaña y descarga en reposo (`TEN01`–`TEN03`)

- [ ] **TEN01 · Línea base multi-pestaña real y lectura PSS de GPU**. Medir **1, 5, 10 y 20 pestañas** dentro de un **único `wasos-desktop`** (reemplazando `multi_5` de 5 instancias) frente a Chrome con el mismo número de pestañas. Resolver en laboratorio la lectura fiable de PSS de `wasos-gpu-child` sin relajar su aislamiento. Desglosar SDL3, `wasos-abi-child`, driver Vulkan y memoria del módulo.
- [ ] **TEN02 · Descarga en reposo de proveedores auxiliares**. Aprovechar `ProviderMeta` y [host/shutdown.rs](../crates/wasos-app/src/host/shutdown.rs) para descargar `wasos-gpu-child`, `wasos-media-helper` y `wasos-audio` cuando **0 sesiones activas** los usen, sin interrumpir otras sesiones. Medir memoria liberada y costo de reactivación.
- [ ] **TEN03 · Suspensión de pestañas inactivas**. Apoyarse en [host/abi_cleanup.rs](../crates/wasos-app/src/host/abi_cleanup.rs) y [host/diagnostics.rs](../crates/wasos-app/src/host/diagnostics.rs) para liberar recursos reconstruibles en pestañas en segundo plano, preservando únicamente trabajo explícito autorizado (audio o servidor local). Medir consumo en reposo, tiempo de reanudación y recuperación ante caída del auxiliar.

### Bloque B · Cero copias innecesarias y VRAM (`TEN04`–`TEN06`)

- [ ] **TEN04 · Pool de buffers YUV y subida agrupada**. Implementar el pool acotado por `(sesión, generación)` en [wasos-media/src/protocol.rs](../crates/wasos-media/src/protocol.rs) y agrupar la subida de planos Y/U/V (`OP_WRITE_TEXTURE_SHM`) junto con la liberación en `prefetch.rs`, conservando la copia *snapshot* defensiva desde `memfd` frente a escritura concurrente del auxiliar. Detalles técnicos en [OPTIMIZACIONES.md](OPTIMIZACIONES.md).
- [ ] **TEN05 · Fase GPU (AMD y NVIDIA)**. Ejecutar [MEMORIA_GPU.md](MEMORIA_GPU.md): comparar las tres políticas de reserva `wgpu` (`MemoryUsage`, `Manual`, `Performance`), validar `readback_buf` perezoso (ya implementado), reutilizar el destino de copia en `wasos-gpu/src/process.rs` y evaluar doble búfer DMA-BUF / `madvise` de `memfd`.
- [ ] **TEN06 · Streaming de assets grandes y aceleración opcional**. Medir *streaming* por rangos fuera del `.wasm` (texturas, mallas, audio, niveles) subiendo a GPU y liberando RAM lineal del guest, con cancelación al navegar o cerrar y perfiles explícitos de cuota. Evaluar `PERF06` (VA-API / NVDEC) en un servicio aislado separado solo cuando se requiera reproducción pesada concurrente.

### Bloque C · Benchmark automatizado y fricción IA/comunidad (`TEN07`–`TEN08`)

- [ ] **TEN07 · Benchmark automatizado WasOS vs Chrome**. Automatizar cargas equivalentes (vacío, blog, editor, UI 60 FPS, 3D 60 FPS, vídeo y multi-pestaña) con 5 pares alternados base/candidata, 10 s de calentamiento y 60 s de medición por ejecución (arranque en frío aparte). Publicar `RssAnon`, PSS, RSS, VRAM, CPU, arranque, FPS, p50/p95/p99 y FDs, marcando explícitamente métricas inaccesibles.
- [ ] **TEN08 · Fricción IA/comunidad y modo cerrado**. Medir pasos manuales, tokens y tiempo para crear, compilar y publicar una app nueva con IA usando [wasos-sdk](../sdk/wasos-sdk) (**83 funciones estándar `wasos_v0`** en un único `.wasm` autocontenido) frente a Vite/TypeScript o Electron/Tauri. Validar permisos explícitos por operación y el modo cerrado `LOCAL`/`ESTANCO` (`wasos-app --serve`).

## Requisitos para cada cambio

- [ ] Activar una propiedad por ID según la [plantilla del roadmap](../ROADMAP_CHECKLIST.md#plantilla-para-activar-una-pieza). Si cambia la ABI o el IPC, planificar migración y rechazo seguro de versiones incompatibles.
- [ ] Conservar el aislamiento WASM y de auxiliares, la separación entre sesiones, los permisos, las cuotas y la validación de shaders y comandos. Probar una sesión hostil junto a otra sana, revocación, cancelación, retirada del proveedor y casos válidos.
- [ ] Descartar mejoras obtenidas omitiendo trabajo o degradando imagen, latencia o aislamiento.
- [ ] Seguir el [manual de verificación](DESARROLLO.md), registrar evidencia por ID y bloquear la integración ante fallos de seguridad o regresiones reproducibles.
