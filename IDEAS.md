# Ideas a explorar

> Documento exploratorio. Estas ideas **no forman parte del roadmap activo** ni añaden dependencias o compromisos al microkernel ni a [ROADMAP_CHECKLIST.md](ROADMAP_CHECKLIST.md). Para activar cualquiera habrá que concretar primero una ficha siguiendo la plantilla del checklist y revisar [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md).

La ventaja de empezar WasOS desde cero (memoria lineal acotada, ejecución por pasos `wasos_frame(dt)`, reloj e inputs controlados por el host, cero WASI ambiental, BLAKE3 y `wgpu`) es que varias capacidades casi imposibles de pegar a posteriori en un navegador con DOM/JS aparecen como consecuencias naturales del diseño.

---

## Cinco ideas base y su lectura de ingeniería

### 1. Datos vivos emparejados con datos verificables (más allá del formato muerto)
- **La idea**: En lugar de depender siempre de aplicaciones pesadas para abrir un archivo (`.pdf`, `.psd`, `.glb`, `.xlsx`), un artefacto puede empaquetar tanto los datos como el módulo Wasm ligero que los renderiza, simula e interactúa con el usuario.
- **Lo que WasOS ya habilita**: Apps `.wasm` autocontenidas y demos gráficas/de audio en pocos KiB.
- **Trampa real**: Los formatos pasivos (JSON, Parquet, PNG, MP4) siguen siendo esenciales para indexación, pipelines, inspección segura y archivo a décadas sin ejecutar código potencialmente hostil.
- **Camino práctico**: No abolir los datos pasivos, sino emparejarlos mediante manifiesto opcional y hashes BLAKE3 (`M23`): los datos siguen siendo inspeccionables sin ejecutar Wasm, y la cápsula viva añade experiencia interactiva cuando el usuario lo decide.

### 2. El tiempo como barra de reproducción universal y «Bifurcar realidad»
- **La idea**: Controlar pausa, rebobinado y bifurcación en dos pestañas paralelas desde cualquier instante exacto de una app, sin que el autor programe `Ctrl+Z` ni historial interno.
- **Lo que WasOS ya habilita**: Entre dos llamadas `wasos_frame(dt)` no existe pila de llamadas activa; el estado del guest vive en memoria lineal (≤ 8 MiB hoy) y globals Wasm, mientras que `dt_ms`, `time_now_ms` y `AbiEvent` los inyecta el host.
- **Trampas reales**:
  - Activar **canonicalización de NaN** en Wasmtime/Cranelift para determinismo entre arquitecturas (x86/ARM).
  - Rehidratar o reconstruir el estado que vive **fuera** de la memoria lineal (buffers/texturas GPU, streams de audio y lecturas de red en vuelo).
- **Experimento mínimo**: Guardar snapshots periódicos + log de eventos de una app pura 2D y rebobinar/bifurcar 100 frames en dos pestañas verificando igualdad bit a bit del framebuffer.

### 3. Teleportación de ejecución en vivo («Software líquido»)
- **La idea**: Pausar una herramienta o simulación en una máquina, enviar su snapshot verificado por BLAKE3 y continuar en la siguiente instrucción en otra máquina (x86 ↔ ARM) sin depender de la nube.
- **Lo que WasOS ya habilita**: Portabilidad de memoria lineal y globals entre arquitecturas.
- **Trampa real**: No trasladar nunca autoridad ni permisos del host (cada host decide de nuevo qué red, archivos o capacidades concede), y rehidratar recursos externos (GPU/audio/red) de forma explícita.
- **Experimento mínimo**: Serializar una instancia entre frames en disco, restaurarla en una nueva sesión limpia (o en otra arquitectura) y comprobar que produce los mismos frames siguientes.

### 4. Colaboración y multijugador en vivo por *lockstep / rollback* determinista
- **La idea**: Convertir sesiones deterministas de una herramienta o simulación en sesiones compartidas en vivo intercambiando únicamente `AbiEvent` y `dt_ms` con marca de tiempo sobre un transporte acotado (p. ej. QUIC).
- **Lo que WasOS ya habilita**: Reproducción determinista basada en eventos discretos e inputs bajo control del host.
- **Trampas reales**:
  - No sustituye a CRDTs para edición masiva offline ni decenas de cursores simultáneos.
  - Una app pensada para un solo usuario solo entiende un foco/puntero a la vez; exige turnos o soporte multicursor explícito.
- **Experimento mínimo**: Conectar dos hosts locales por loopback intercambiando solo inputs y comprobar que ambas instancias producen idéntico estado tras 500 frames.

### 5. *Hot-swap* de lógica asistido por IA en caliente
- **La idea**: Modificar o mejorar el comportamiento de una aplicación recompilando solo el módulo `.wasm` y sustituyendo la lógica en caliente sin perder el estado actual del usuario.
- **Trampa real**: Si un binario recompilado cambia la disposición de un `struct` o del *allocator*, reutilizar la memoria lineal en crudo corrompe el estado al instante.
- **Camino práctico**: Definir un contrato opcional y explícito de migración de estado (p. ej. `wasos_export_state` / `wasos_import_state` con esquema versionado), nunca copiar RAM cruda entre binarios distintos.

---

## Ideas fuera de la caja con efecto «wow»

### 6. Enlaces a un instante exacto (*Deep-links* de estado)
Compartir no solo la URL de una aplicación, sino una referencia verificada por BLAKE3 a un snapshot concreto (`https://ejemplo.org/sim.wasm#snap=<hash>`). Al abrir el enlace, la otra persona no llega a una pantalla vacía ni a una captura estática: **entra exactamente en el milisegundo y estado donde lo dejaste**, con la simulación lista para seguir jugando o analizando.

### 7. Caja negra de vuelo (reportes de bugs reproducibles al 100 %)
Cada pestaña mantiene un pequeño anillo circular en memoria con el último snapshot y los últimos `N` segundos de `(dt_ms, AbiEvent)`. Cuando una app falla, hace *trap* o el usuario pulsa «Guardar fallo», WasOS exporta un paquete mínimo de unos cientos de KiB que permite al autor (o a un agente) **reproducir el fallo exacto frame a frame**, sin vídeo ni pasos manuales ambiguos.

### 8. Control universal de velocidad del tiempo (`0.1x` / pausa / `50x`)
Como el host es quien decide `dt_ms` y `time_now_ms`, el navegador puede ofrecer cámara lenta, pausa cuadro a cuadro o avance rápido sobre **cualquier** simulación, animación o juego compatible, incluso si su autor no añadió controles de tiempo.

### 9. Vista previa de consecuencias (bifurcación antes de conceder un permiso)
Antes de que el usuario apruebe una operación sensible (por ejemplo, sobrescribir un archivo o enviar datos), el host puede **clonar la pestaña en una bifurcación efímera**, dejar que la app ejecute el paso contra un doble en memoria y mostrar el resultado real (qué bytes cambiarían o qué saldría) antes de confirmar el permiso definitivo. Respeta de lleno [PRINCIPLES.md](PRINCIPLES.md): cero autoridad implícita y decisiones informadas para el usuario.

### 10. Portales Wasm (composición sin DOM ni `<iframe>` inseguro)
Permitir que una aplicación Wasm incruste a otra como una superficie/textura aislada —por ejemplo, una calculadora interactiva dentro de una hoja de datos o un visor 3D dentro de un artículo— con **cuota propia, sesión propia, origen verificado independiente y cero memoria compartida**, mucho más simple y aislado que el modelo histórico de `<iframe>`.

### 11. Recibos verificables de ejecución (*Proof of Run*)
Un paquete con `(hash BLAKE3 del .wasm, hash del estado inicial, log de inputs/dt, hash del resultado)` permite a un tercero re-ejecutar el cálculo de forma determinista y confirmar que el resultado coincide sin necesidad de confiar en el equipo que lo generó. Aplicable a análisis de datos reproducibles, simulaciones científicas o puntuaciones/partidas verificables.

---

## La piedra angular común

Casi todas las ideas anteriores (2, 3, 4, 6, 7, 8, 9 y 11) convergen en una única pieza pequeña y bien acotada que podría evaluarse como hito futuro tras `M23` (siempre respetando el aislamiento por proceso de `M26` para contenido no confiable):

> **Determinismo + Snapshot/Restore entre frames en `wasos_v0`**
> 1. Canonicalización de NaN y modo determinista opcional en el motor Wasm.
> 2. Captura y restauración de memoria lineal + globals entre llamadas `wasos_frame`.
> 3. Log acotado de `(dt_ms, AbiEvent)` y política explícita de rehidratación de recursos externos del host (GPU, audio, bloques/red).
> 4. Regla de seguridad inviolable: **un snapshot jamás transporta permisos, tokens ni `VerifiedOrigin`**.
