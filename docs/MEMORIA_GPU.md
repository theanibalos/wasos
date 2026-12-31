# Checklist de memoria GPU en WasOS

Fase GPU (`TEN05`) de [WasOS 10×](WASOS_10X.md), en espera. El objetivo es reducir la RAM y la VRAM de Chubasco manteniendo la imagen, la fluidez y el aislamiento. Los resultados del prototipo aislado sirven para elegir qué probar. El ahorro real se mide en WasOS.

## 1. Establecer una referencia reproducible

- [ ] Fijar binario release, hash del WASM, modo Cine, cámara, secuencia de entradas, resolución interna y de presentación, sincronización, controlador y transporte. Separar ventana y pantalla completa 4K.
- [ ] Medir AMD sola y NVIDIA con escritorio AMD por separado. Cerrar las otras cargas para la referencia. Reservar la ejecución simultánea con Chrome para una prueba adicional de contención.
- [ ] Registrar arranque, régimen estable, máximo y consumo tras cerrar. Separar PSS del árbol de procesos, RSS por proceso, VRAM por adaptador, bytes asignados y reservados por wgpu. Indicar datos inaccesibles y evitar sumar métricas superpuestas.
- [ ] Contar presentaciones reales, FPS, intervalos p50/p95/p99, CPU, bytes copiados e IPC por cuadro. Registrar cambios de transporte y comprobar píxeles en instantes fijos.
- [ ] Calibrar el ruido repitiendo el mismo binario y fijar tolerancias antes de comparar. Usar contadores acotados de laboratorio sin contenido de usuario. Medir su costo y mantener el aislamiento del hijo.

## 2. Probar un cambio por vez

Cada cambio requiere una comparación independiente con la referencia y con el padre. Los nombres de prueba son propuestas para la ficha de activación.

- [ ] Comparar `MemoryUsage`, `Manual` (bloques de dispositivo de 32 a 128 MiB) y `Performance` en `crates/wasos-gpu/src/lib.rs`. Medir también el primer cuadro y el p99 al ampliar reservas durante la ejecución. Probar anticipar asignaciones durante la carga. Exigir menor reserva estable con las mismas cuotas y sin pérdida de fluidez. Evaluar por separado el perfil pesado antes de elegir la política.
  - Probar con `gpu_memory_policy_scene` y `gpu_memory_policy_quota_attack`.

- [x] Crear el buffer de lectura al necesitar la copia a CPU *(implementado en `crates/wasos-gpu/src/lib.rs` como `Option<wgpu::Buffer>`; falta validación física AMD/NVIDIA junto con el resto de `TEN05`)*. Cero reservas de lectura en una sesión que solo usa DMA-BUF. Si falla la importación, presentar el cuadro una sola vez incluso sin cambiar de tamaño.
  - Probar con `gpu_lazy_readback_dmabuf` y `gpu_readback_fallback_resize_attack`.

- [ ] Reutilizar el destino de copia en `wasos-gpu/src/process.rs` si se confirma el costo. Menos asignaciones por cuadro. Conservar lectura volátil defensiva, límites y propiedad exclusiva por sesión y generación.
  - Probar con `gpu_frame_reuse` y `gpu_frame_stale_generation_attack`.

## 3. Verificar seguridad y recuperación en cada cambio

- [ ] Mantener Vulkan en el hijo confinado, los permisos y las cuotas bajo control del host y los identificadores nativos fuera del WASM.
- [ ] Agotar cuotas, alternar tamaños y forzar fallos de asignación. Comprobar rechazo sin efectos parciales y progreso de otra sesión.
- [ ] Escribir un patrón en una sesión, revocarla y abrir otra. Verificar que no se filtran píxeles, relleno ni respuestas de la generación anterior.
- [ ] Probar pérdida de foco, navegación, cancelación, timeout, cierre y caída del hijo con trabajo pendiente. Repetir ciclos y comprobar liberación de memoria, descriptores y procesos.
- [ ] Mantener la [validación GP05](evidence/GP05.md). Ante identidad gráfica desconocida o incompatible, comprobar la ruta de copia. Si todavía domina el costo, abrir un diseño independiente para interoperabilidad entre GPU antes de implementarla.
- [ ] Si hace falta romper la ABI o el IPC, definir antes la versión, el rechazo seguro de mensajes incompatibles y la migración de SDK y aplicaciones afectadas.

## 4. Decidir si se integra

- [ ] Seguir el [protocolo de medición](ENTREGAS.md#gw01) con Aurora y repetir con Chubasco. Alternar al menos cinco pares base/candidata por configuración, con 10 s de calentamiento y 60 s de medición por ejecución. Repetir con una sesión vecina hostil.
- [ ] Confirmar ahorro reproducible y paridad visual. Comprobar el objetivo de 60 FPS donde la base lo alcance. Bloquear cualquier regresión reproducible de latencia, rendimiento o aislamiento. Ampliar la muestra si hay dudas.
- [ ] Ejecutar cada caso con `./dev --remote case wasos-app NOMBRE --all-features`, validar escritorio físico local, `remove_gpu`, arranque sin GPU y salida CPU. Regenerar y comprobar AI_CONTEXT cuando corresponda y ejecutar `./dev --remote gate`.
- [ ] Registrar muestras, variaciones, límites y decisión por ID según la [plantilla](../ROADMAP_CHECKLIST.md#plantilla-para-activar-una-pieza). Dejar abierta cualquier prueba requerida pendiente.
