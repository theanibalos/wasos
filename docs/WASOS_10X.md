# WasOS 10× · Eficiencia frente a Chrome y entorno para apps de la comunidad

Objetivo: **no sustituir a Chrome en la web clásica**, sino ser el entorno donde **crear apps con IA, compartirlas y probar apps/juegos de la comunidad** (ligeros y pesados) cueste una fracción de los recursos de Chrome, con **mejor rendimiento, menor fricción y aislamiento estricto** (incluida ejecución local o en red cerrada donde nada salga afuera).

## Línea base medida (2026-12-31, Wayland, Linux 7.3.8)

Referencia local con perfiles limpios entre `target/wasos-desktop` (37 MB en disco, 4 binarios) y **Google Chrome for Testing 159.0.8154.6** (414 MB en disco), servidos por `127.0.0.1`:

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

## Metas realistas de la iniciativa 10×

Comparar por **carga equivalente** midiendo **PSS**, **`RssAnon`**, **VRAM**, **CPU**, **latencia p50/p95/p99**, **peso en disco** y **coste marginal por app**. En aplicaciones con ventana física SDL3/Vulkan, no fijar metas irreales por debajo del piso del driver nativo; medir por separado el host base, la app y la GPU.

| Escenario | Meta WasOS (memoria privada / PSS) | Meta frente a Chrome equivalente |
|---|---:|---:|
| WasOS vacío (`index.wasm`) | `≤ 45 MB` `RssAnon` · `≤ 70 MB` PSS | **≤ 10 % `RssAnon`**, ≤ 15 % PSS |
| App ligera (blog / notas / calculadora) | `≤ 45 MB` `RssAnon` · `≤ 75 MB` PSS | **≤ 10 % `RssAnon`**, ≤ 15 % PSS |
| UI rica 60 FPS (`egui_demo`) | `≤ 55 MB` `RssAnon` (bajar CPU/GPU) | **≤ 12 % `RssAnon`**, ≥ 2× menos CPU |
| Juego o escena 3D grande (con *streaming*) | Presupuesto acotado al tamaño real de assets + margen GPU | Menos RAM/CPU y mejor estabilidad de frame que WebGL/WebGPU en Chrome |
| Diez apps ligeras abiertas | Host compartido + `≤ 10 MB` incremental por app | **≤ 15 %** del árbol de Chrome con 10 pestañas |
| Arranque / peso de distribución | `≤ 40 MB` binarios nativos · apps `.wasm` en KB | **≤ 10 %** del peso de Chrome en disco |

## 1. Medir y reducir el consumo base

- [ ] Resolver la lectura fiable de PSS de `wasos-gpu-child` en pruebas de laboratorio sin relajar su aislamiento.
- [ ] Medir el host vacío al arrancar, en reposo y tras cerrar la última app. Desglosar interfaz SDL3, `wasos-abi-child`, driver Vulkan y memoria del módulo.
- [x] Verificar que `wasos-gpu-child` arranca bajo demanda (`index`, `blog` y `texto` corren con 2 procesos, sin hijo GPU).
- [ ] Probar la liberación o descarga de `wasos-gpu-child` y otros proveedores cuando ya no haya sesiones activas que los usen, sin interrumpir otras sesiones. Medir el costo de reactivación.
- [ ] Aplicar las mejoras seguras de [OPTIMIZACIONES.md](OPTIMIZACIONES.md) (caché de `chrome_texture`, `chrome_tabs`, `lto = "thin"`, `pread`, audio por bloques) midiendo cada una por separado.

## 2. Reducir copias y asignaciones por cuadro

- [ ] Medir las copias de framebuffer en `crates/wasos-app/src/wiring/surface.rs` y la composición en `crates/wasos-app/src/desktop/mod.rs` a 1080p y 4K.
- [ ] Probar reutilización por sesión y generación en 2D y pool por reproducción en `crates/wasos-media/src/protocol.rs`. Conservar la copia defensiva desde memoria compartida y comprobar que una escritura concurrente del auxiliar no altera el cuadro ya entregado.
- [ ] Alternar tamaños, cerrar y reabrir. Comprobar ausencia de datos residuales y liberación de exceso de capacidad. Separar bytes copiados por segundo de memoria residente.

## 3. Juegos grandes, 3D pesado y memoria GPU

WasOS no debe limitarse a juegos o demos pequeñas: debe escalar desde utilidades de 10 KB hasta juegos y herramientas 3D/cómputo grandes sin reventar la RAM ni la VRAM.

- [ ] Ejecutar el [checklist GPU](MEMORIA_GPU.md) con AMD y NVIDIA. Medir las tres políticas de reserva (`MemoryUsage`, `Manual`, `Performance`), `readback_buf` perezoso y reutilización de buffers.
- [ ] Evaluar perfiles explícitos de cuota aprobados por el usuario: mínimo para 2D/texto, equilibrado para juegos y ampliado para juegos pesados/cómputo (ver `CMP04` en el roadmap). El host conserva la autoridad y las cuotas.
- [ ] Medir *streaming* de assets por rangos fuera del `.wasm` (texturas, mallas, audio, niveles) subiendo a GPU y liberando RAM lineal del guest, con cancelación al cambiar de escena o cerrar.
- [ ] Evaluar la aceleración de vídeo por hardware (`PERF06`, VA-API / NVDEC) en un servicio aislado separado cuando se requiera reproducción pesada concurrente.

## 4. Menor fricción para crear apps con IA y probar apps de la comunidad

El objetivo de adopción es que **una persona o un agente de IA** pase de una idea a una app compartible en un solo paso, y que **cualquier usuario** pueda probar apps de desconocidos con tranquilidad.

- [ ] Medir pasos manuales, tokens/complejidad y tiempo para crear, compilar y publicar una app nueva con IA usando [wasos-sdk](../sdk/wasos-sdk) (hoy 88 KB / 2.688 LOC) frente a una app web moderna (Vite + TypeScript + WebGL/WebGPU) o Electron/Tauri.
- [ ] Validar el flujo de **un solo archivo `.wasm` autocontenido** (local o HTTPS, sin bundler, sin `node_modules`, sin manifiesto obligatorio para el caso mínimo) y diagnósticos claros cuando falte un import o exceda un límite.
- [ ] Verificar la experiencia de **ejecución segura para apps de la comunidad**: arranque sin permisos ambientales, permisos explícitos por operación y recurso, revocación al cerrar y progreso de otras sesiones si una app falla o es hostil.
- [ ] Verificar el **modo cerrado / local / servidor propio** (`LOCAL` / `ESTANCO` y `wasos-app --serve`): comprobar que una app o herramienta de servidor local **no puede filtrar datos hacia fuera** aunque lo intente.

## 5. Suspender, escalar a múltiples apps y recuperar

- [ ] Medir **1, 5, 10, 20 y 30 apps** dentro de un mismo navegador multi-pestaña (no solo instancias separadas) y registrar el coste incremental por app frente a Chrome con el mismo número de pestañas.
- [ ] Definir qué trabajo necesita continuar en segundo plano (p. ej. audio o servidor local autorizado). Medir actividad, consumo y tiempo de reanudación.
- [ ] Probar suspensión con liberación de recursos reconstruibles, continuidad de la sesión activa y recuperación tras caída del auxiliar.
- [ ] Repetir ciclos de apertura, cierre y caída comprobando ausencia de crecimiento sostenido, descriptores sin liberar y procesos huérfanos.

## 6. Repetir la comparación con Chrome por versión

- [ ] Automatizar cargas equivalentes: vacío, artículo, editor/notas, UI a 60 FPS, escena/juego 3D a 60 FPS, vídeo y múltiples apps abiertas. Fijar resolución, GPU, controlador, versiones y perfiles limpios.
- [ ] Alternar al menos cinco pares base/candidata por escenario, con 10 s de calentamiento y 60 s de medición por ejecución (arranque en frío aparte).
- [ ] Publicar por escenario `RssAnon`, PSS, RSS, VRAM, CPU, arranque, FPS presentados, p50/p95/p99, FDs y recuperación al cerrar. Marcar explícitamente cualquier métrica inaccesible.
- [ ] Descartar mejoras obtenidas omitiendo trabajo o degradando imagen, latencia o aislamiento.

## Requisitos para cada cambio

- [ ] Activar una propiedad por ID según la [plantilla del roadmap](../ROADMAP_CHECKLIST.md#plantilla-para-activar-una-pieza). Si cambia la ABI o el IPC, planificar migración y rechazo seguro de versiones incompatibles.
- [ ] Conservar el aislamiento WASM y de auxiliares, la separación entre sesiones, los permisos, las cuotas y la validación de shaders y comandos. Probar una sesión hostil junto a otra sana, revocación, cancelación, retirada del proveedor y casos válidos.
- [ ] Seguir el [manual de verificación](DESARROLLO.md), registrar evidencia por ID y bloquear la integración ante fallos de seguridad o regresiones reproducibles.
