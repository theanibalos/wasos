# Arquitectura · Microkernel atómico de WasOS

WasOS separa autoridad, enrutamiento, composición y proveedores de dominio en crates independientes. El núcleo (`wasos-kernel`) permanece síncrono para decisiones de autoridad, cuotas y revocación inmediata; las implementaciones concretas se ensamblan de forma estática por *features* únicamente en `crates/wasos-app/src/wiring/`.

## Estructura actual

```text
Cargo.toml                         workspace virtual
Cargo.lock
crates/
  wasos-protocol/src/              contratos, IDs, errores tipados y codec binario
  wasos-kernel/src/                sesiones, capacidades, cuotas y router síncrono
  wasos-app/src/
    main.rs                        entrada y código de salida
    desktop/                       interfaz confiable, pestañas, navegación y caché AOT
    host/                          autoridad, ciclo de vida y políticas por dominio
      shutdown.rs                  cierre uniforme (ARCH007) y retirada de recursos
      diagnostics.rs               salud reactiva y contadores bajo demanda (ADR-005)
      gpu_turn.rs                  control compartido de presupuesto por turno GPU
      abi_cleanup.rs               limpieza confiable de recursos de subprocesos ABI
      media/                       puente, fuentes opacas y reproducción acotada
      ...                          fs, net, https, audio, blocks, cache, storage, worker, ...
    wiring/                        único punto de composición por features Cargo
      mod.rs, shared.rs, cli.rs    registro explícito, rollback de arranque (ADR-005)
      abi/                         despacho ABI por dominio (fs, gpu, media, net)
      ...                          adaptadores estáticos de cada proveedor
  wasos-app/tests/                 integración, aislamiento y retirada (removal.rs)
crates/wasos-<proveedor>/          proveedores independientes (sin acoplamiento lateral)
```

## Fronteras

| Componente | Responsabilidad | Desconoce |
|---|---|---|
| `wasos-protocol` | IDs, errores tipados, mensajes y traits mínimos de frontera | Implementaciones, sockets, hilos y dispositivos |
| `wasos-kernel` | Identidad, ciclo de vida, comprobación de permisos, contabilidad y enrutamiento síncrono | URL, GPU, formatos de archivo, Wasmtime |
| `wasos-app` (`host/` + `desktop/`) | Política del host, revocación, cancelación, cierre uniforme y diagnóstico | Internals nativos de cada proveedor |
| `wasos-app` (`wiring/`) | Selección por *features*, adaptación de tipos y arranque con rollback inverso | Decisiones de autoridad o lógica de dominio |
| Proveedor | Validar y ejecutar operaciones de su dominio con lectores/handles opacos | Implementaciones y tipos de otros proveedores |

El contrato interno del host y la ABI pública `wasos_v0` evolucionan por separado. Las invariantes estáticas se verifican en CI mediante `python3 scripts/gen-ai-context.py --check` (`WAS-ARCH001`–`WAS-ARCH005`):

- `WAS-ARCH001`: sin acoplamiento lateral entre crates proveedores.
- `WAS-ARCH002`: sin `std::net`, DNS ni sockets directos en `host/media` y `host/https`.
- `WAS-ARCH003`: sin `cfg(feature)` ni `cfg!(feature)` fuera de `wiring/`.
- `WAS-ARCH004`: sin `thread::spawn`/`thread::Builder` ni shaders WGSL en `host/media` y `wiring/audio.rs`.
- `WAS-ARCH005`: sin referencias a crates proveedores dentro de `wasos-protocol`.

## Camino de una operación

1. El host abre una sesión y obtiene un puerto ligado a su identidad y generación. El router deriva el emisor del puerto; ninguna identidad enviada por el guest tiene autoridad.
2. Una decisión confiable concede una operación sobre un recurso y proveedor concretos. El titular recibe un handle opaco; poseer un número no autoriza su uso.
3. El kernel verifica vigencia, titular, operación, destino, generación del proveedor y cuota. Si la cola está llena responde `Full` sin bloquear; un destino ausente devuelve `Unavailable`.
4. Antes de entregar se revalidan permisos. Las respuestas llevan correlación y se aceptan una sola vez desde el proveedor y generación esperados.
5. Al revocar, invalidar primero y cancelar después. Los proveedores con efectos diferidos deben revalidar autorización al confirmar. Una revocación no deshace acciones ya consumadas.
6. Cerrar sigue un orden uniforme (`ARCH007`): activa → cerrando → cerrada, denegando nuevas entradas, cancelando trabajo en vuelo, liberando colas/cuotas/handles en `Host::shutdown` y `Provider::stop` de forma idempotente. Si falla una fase de arranque, se deshacen las adquisiciones previas en orden inverso (`ADR-005`).

## Control y datos

El bus de control transporta tramas acotadas (versión, tipo y longitud con enteros de ancho fijo y orden little-endian), rechazando longitudes incompatibles antes de reservar memoria. Los bloques grandes, texturas, vídeo y audio viajan por planos de datos separados (`memfd` sellado, lectores opacos `(offset, len) -> bytes` con cuotas y vida acotada de préstamos). Nunca se envían punteros nativos por el bus.

## Composición y retirada

Los proveedores son dependencias opcionales por *feature* en `wasos-app`. Arrancar sin proveedores opcionales debe funcionar y registrar un ID duplicado falla de forma explícita. Se distinguen y prueban por separado: desactivar una *feature*, retirar una instancia en ejecución (`crates/wasos-app/tests/removal.rs`) y eliminar el crate de una copia de trabajo.

Consultar el inventario vivo en [AI_CONTEXT.md](AI_CONTEXT.md), las garantías por componente en [SECURITY.md](SECURITY.md) y el orden de trabajo en [ROADMAP_CHECKLIST.md](ROADMAP_CHECKLIST.md).
