# Inferencia LLM local 100% en `.wasm` (M49)

**Objetivo** · El usuario abre una app `.wasm` de chat/inferencia, elige un modelo local (p. ej. `.gguf`) con el selector nativo del host y conversa en modo **`ESTANCO`** (`AIR01`, 0 bytes salientes), sin instalar Python, Ollama ni `llama.cpp`, y sin acoplar WasOS a ningún motor de inferencia. El [checklist M49](../../ROADMAP_CHECKLIST.md) mantiene el orden y las pruebas. Este documento conserva la decisión de diseño y el plan histórico anterior a ABI v1; M49 se cerró con CMP01–04 según el checklist vigente. No describe todos los imports actuales; consulta [ABI v1](../ABI_V1.md) y el [contrato del SDK](../../sdk/FUNCIONES.md#contrato-wasos_v1-del-sdk).

## Por qué se descartó el helper nativo (`exp/llm`)

En un prototipo previo (rama experimental `exp/llm`, descartada sobre `main`) se probó un subproceso nativo `wasos-llm-helper` enlazado contra `llama.cpp` + CUDA con protocolo IPC `WL01`. Funcionó en vivo, pero dejó claras tres desventajas estructurales:

1. **Peso y mantenimiento:** el helper nativo con CUDA ocupaba ~95 MB y exigía distribuir/mantener binarios nativos por plataforma y backend (CPU, Vulkan, CUDA, ROCm).
2. **Acoplamiento en la ABI:** aunque el contrato se mantuvo agnóstico, había que definir en `wasos_v0` una API de alto nivel específica para LLMs (`llm_load_model`, `llm_generate_*`, KV cache, muestreo, offload).
3. **Tensión entre flags y seguridad:** pasar flags arbitrarios de `llama.cpp` desde un `.wasm` no confiable no es seguro, pero cerrarlos por completo deja una experiencia rígida tipo Ollama.

Al llevar el motor completo dentro del `.wasm` sandboxed, WasOS **no sabe qué es un LLM ni qué es un `.gguf`**. Cada aplicación elige su propio motor, formato, tokenizer y optimizaciones, y las mismas primitivas de plataforma sirven también para audio, vídeo, física, difusión de imágenes y ciencia.

## Base ya disponible en WasOS (`GP07`)

El subconjunto universal WebGPU ya implementado en [crates/wasos-protocol/src/gpu.rs](../../crates/wasos-protocol/src/gpu.rs) y aislado en `wasos-gpu-child` (validado por `naga`) cubre la mayor parte de la ejecución de cómputo:

- Buffers de almacenamiento: `GpuBufferUsage::Storage`, `StorageBufferReadOnly` y `StorageBufferReadWrite`.
- Enlace y compilación: `create_bind_group` y `create_compute_pipeline` validado por `naga`.
- Ejecución de cómputo: `BeginComputePass`, `SetComputePipeline`, `SetBindGroup`, `DispatchWorkgroups` y `EndComputePass`.

No hace falta adaptar WebGPU desde cero.

## Las 3 piezas que faltan sobre `GP07`

1. **`read_buffer` (readback acotado GPU → `.wasm`):** hoy `GpuBridge` tiene `write_buffer`, pero no lectura de vuelta. Sin readback, un compute shader puede calcular pero la app no puede leer el resultado (p. ej. el token generado). Debe añadirse en `GpuBridge`, `wasos-gpu-child` y `wasos_v0` con validación de titularidad, rango y cuotas.
2. **Perfil de cuotas de VRAM, buffer y compute aprobado por el usuario:** los límites actuales en [gpu.rs](../../crates/wasos-protocol/src/gpu.rs) son `16 MiB` por buffer, `32 MiB` de VRAM por sesión, `128 MiB` de VRAM global y hasta `64` dispatches por frame (`GPU_HEAVY_MAX_COMPUTE_DISPATCHES_PER_FRAME`). Para modelos de 1–4 GiB hace falta un perfil de cómputo opt-in con consentimiento del usuario, timeout por dispatch, cancelación y recuperación limpia ante caída de `wasos-gpu-child`.
3. **`gpu_upload_from_file` (`FileHandle` → GPU buffer por rangos):** permite subir bloques `(offset, len)` desde un `FileHandle` read-only (`O_NOFOLLOW`) elegido por el usuario directamente a un buffer GPU sin copiar gigabytes a la RAM lineal de `wasm32`. Debe respetar titularidad, cuotas de VRAM, revocación y liberación al cerrar la pestaña.

Ver garantías generales y amenazas en [Seguridad por componente](../../SECURITY.md#registro-por-componente).

## Rendimiento esperado y escenarios

| Escenario | Estrategia | Rendimiento / alcance estimado |
|---|---|---|
| **GPU dedicada, modelo cabe en VRAM** (1B–14B Q4/Q8) | Motor en `.wasm` + compute shaders WGSL sobre Vulkan/Metal/DX12 | **~50–75% de CUDA nativo**, muy fluido y portable a NVIDIA, AMD e Intel sin descargar CUDA/ROCm. |
| **Modelo mayor que la VRAM** | Streaming de capas por rangos con `gpu_upload_from_file` (`FileHandle` → GPU) sin pasar por la RAM lineal de `wasm32` | Más lento que todo en VRAM (limitado por PCIe), pero funcional sin helper nativo. |
| **Solo CPU (sin GPU), base** | `wasm-simd` en 1 hilo (ya estándar en Wasmtime) | Modelos pequeños (0.5B–3B Q4) a ~5–15 tok/s en CPU moderna. |
| **Solo CPU (hoja de ruta futura)** | Primitivas genéricas de Wasmtime: `wasm-threads` (con cuota de hilos) + `memory64` (con cuota de RAM aprobada) | **~60–75% de `llama.cpp` nativo en CPU**, además de permitir offload híbrido GPU + CPU. |

## Orden recomendado

1. **Cerrar `GP09`** (validación en GPU física y recuperación ante caída de `wasos-gpu-child`).
2. **`CMP01`** — Partir de `GP07` para añadir `read_buffer` (readback acotado) y el perfil de cuotas de VRAM/buffer/compute aprobado por el usuario.
3. **`CMP02`** — Añadir `gpu_upload_from_file` (`FileHandle` read-only → GPU buffer por bloques).
4. **`CMP03`** — Montar `examples/chat/` → `www/chat.wasm` con motor embebido compilado a Wasm, funcionando íntegramente en modo **`ESTANCO`** (`AIR01`) con 0 bytes salientes.
