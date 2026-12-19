# TX02B · Acceso a texturas mediante GpuBridge

## Motivo y alcance

Al iniciar TX03 se comprobó que `wasos-worker` recibe un `&mut dyn GpuBridge` y que las operaciones de TX02 solo existían en el tipo concreto `GpuService`. El alcance W y A de TX03 no incluye cambios de contrato P ni del servicio Q. Se separó este requisito previo para mantener la independencia entre servicios y poder probar la frontera antes de exponerla a Wasm.

- `crates/wasos-protocol/src/gpu.rs` incorpora tres métodos obligatorios al puente, con sesión explícita. Cualquier implementación externa de este trait Rust deberá implementar los tres.
- `crates/wasos-gpu/src/lib.rs` delega creación, escritura y enlace a las operaciones validadas de TX02.
- `crates/wasos-app/src/wiring/gpu.rs` transmite sesión, descriptor, datos, planos y errores. Incluye los dos casos de puente bajo la feature gpu.
- `AI_CONTEXT.md` regenerado y `ROADMAP_CHECKLIST.md` actualizado. Sin dependencias nuevas ni cambios en el ABI de invitados.

## Pruebas

Debian en Xeon, 24 vCPU, rustc 1.99.1. El generador se ejecutó localmente antes de sincronizar.

```sh
./dev --remote case wasos-app gpu_texture_bridge_planes --lib --features gpu
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --remote case wasos-app gpu_texture_bridge_planes --lib --features gpu
./dev --remote case wasos-app gpu_texture_bridge_owner_attack --lib --features gpu
time ./dev --remote case wasos-app remove_gpu --test removal --features gpu
time ./dev --remote gate
```

Antes del cambio, el compilador emitió E0599 por las tres operaciones ausentes en `&mut dyn GpuBridge`. Después pasó el caso válido. El puente que devuelve el adaptador creó y escribió tres planos R8 de 2 × 2 y los enlazó a un shader WGSL. Se observaron 12 bytes de VRAM lógica y una pipeline, ambos contadores a cero tras cerrar la sesión.

El caso hostil pasó. Otra sesión intentó escribir un plano ajeno e introducirlo al final de una lista con dos planos propios. Ambas operaciones devolvieron PermissionDenied. No se instaló ninguna pipeline. Al cerrar la sesión atacante quedaron los cuatro bytes del propietario, que pudo seguir escribiendo y liberarlos al cerrar.

Pasó remove_gpu con gpu activada en 63,02 s. La puerta completa terminó en 4 min 47,11 s con código 0. Pasaron formato, cargo check, controles de perfiles y destino, fronteras y mapa, siete casos de navegador, las 17 retiradas y el workspace. Se registraron 218 líneas de casos Rust aprobados sin fallos ni ignorados. Los dos casos específicos del adaptador se ejecutaron aparte con gpu activada.

Queda habilitado TX03. Falta exponer las operaciones al invitado y comprobar un fotograma y los accesos fuera de rango desde Wasm.
