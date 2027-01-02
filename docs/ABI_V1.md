# Especificación de `wasos_v1`

Contrato implementado de `wasos_v1`: 20 imports estándar y 2 opcionales de hilos. Sustituye a la ABI histórica `wasos_v0` (83 imports estándar + 2 de hilos). La migración del código no implica aprobación de la versión estable (`REL10`); los tags hasta `v0.2.12-beta` usan v0.

- **Fuente única de verdad:** [crates/wasos-abi](../crates/wasos-abi/src/lib.rs) (`#![no_std]`, `#![forbid(unsafe_code)]`, 0 dependencias).
- **Sin compatibilidad heredada:** el host vigente rechaza `wasos_v0`; recompila aplicaciones y actualiza host y auxiliares juntos.
- **Microkernel síncrono:** `wasos-kernel` sigue siendo síncrono y la composición de proveedores sigue siendo estática en `wiring/`.

## Superficie `wasos_v1` (20 imports estándar + 2 hilos)

| Grupo | Imports | Notas |
|---|---:|---|
| **Cola asíncrona única** | 3 | `io_submit(sq_ptr, count)`, `io_poll(cq_ptr, max)`, `io_cancel(req_id)` |
| **Handles uniformes** | 1 | `handle_close(handle: i64)` (sustituye 8 cierres distintos) |
| **Núcleo síncrono rápido** | 8 | `surface_present`, `input_poll`, `input_capture`, `gamepad_state`, `time_now_ms`, `random_get`, `log`, `nav_request` |
| **GPU** | 5 | `gpu_caps`, `gpu_create`, `gpu_write`, `gpu_copy`, `gpu_submit` |
| **Audio RT** | 2 | `audio_write_pcm`, `audio_clock_ms` (`IoOp::AudioOpen` vía `io_submit`) |
| **Media (ruta caliente)** | 1 | `media_ctrl` (`Info`, `SetPaused`, `SetVolume`, `VideoPlanes`, `PollFrame`, `ReleaseFrame`) |
| **Hilos opcionales** | 2 | `thread_spawn`, `thread_join` (solo bajo perfil con hilos) |

## Contratos binarios

- **`Handle(i64)`:** opaco, `0` es nulo/inválido; solo los valores estrictamente positivos son handles válidos emitidos por el host.
- **`AbiStatus` (`i32`):** `0 = Ok`, negativos `-1..=-14` (`InvalidArg`, `PermissionDenied`, `NotFound`, `QuotaExceeded`, `Busy`, `Canceled`, `Timeout`, `Unavailable`, `Unsupported`, `MemoryFault`, `IoError`, `Closed`, `StaleGeneration`, `ProtocolError`).
- **`SqEntry` (64 B, little-endian):** `req_id: u64`, `op: u16`, `flags: u16`, `reserved: u32`, `handle: i64`, `offset: i64`, `arg0: u64`, `arg1: u64`, `ptr: u32`, `len: u32`, `out_ptr: u32`, `out_cap: u32`.
- **`CqEntry` (32 B, little-endian):** `req_id: u64`, `status: i32`, `flags: u32`, `value: i64`, `aux: u64`.
- **Cuotas:** `MAX_IO_IN_FLIGHT = 64` operaciones en vuelo por sesión, `MAX_IO_BATCH = 32` entradas por llamada a `io_submit`.

## Operaciones asíncronas (`IoOp`)

| Rango | Dominio | Opcodes |
|---|---|---|
| `1–6` | Archivos | `FsPickFile`, `FsPickDir`, `FsRead`, `FsWrite`, `FsDirList`, `FsDirOpenFile` |
| `10–11` | Recursos (`.wasman`) | `ResourceInfo`, `ResourceRead` |
| `20–23` | Red (HTTPS / WS) | `Fetch`, `WsOpen`, `WsSend`, `WsRecv` |
| `30` | Audio | `AudioOpen` |
| `40–43` | Media | `MediaOpenFile`, `MediaOpenUrl`, `MediaDecodeImage`, `MediaSeek` |
| `50–53` | GPU | `GpuReadBuffer`, `GpuReadTexture`, `GpuUploadFromFile`, `GpuWaitTicket` |
| `60–62` | Almacenamiento KV | `StorageGet`, `StorageSet`, `StorageDelete` |
| `70–71` | Portapapeles | `ClipboardRead`, `ClipboardWrite` |
| `80–83` | Servidor local | `LocalListen`, `LocalAccept`, `LocalRecv`, `LocalSend` |

## Uso de la cola y buffers

El host despacha `io_submit(sq_ptr, count)` y devuelve la cantidad de entradas aceptadas o un estado negativo. El éxito del envío no garantiza el éxito de una operación: recoge la CQ con `io_poll(cq_ptr, max_count)`, que devuelve el número de resultados escritos (cero si ninguno está listo) o un estado negativo. Asigna un `req_id` distinto a cada operación, inicializa los campos no usados a cero, procesa resultados por identificador y comprueba `status` antes de `value` y `aux`. Una petición puede completar inmediatamente o en un frame posterior. `io_cancel(req_id)` cancela por identificador; `handle_close(handle)` revoca el recurso.

En las operaciones con transferencia hacia el guest, `out_ptr` es un desplazamiento en la memoria lineal y `out_cap` es la capacidad en bytes. El buffer debe estar reservado y no reutilizarse hasta recibir la finalización o cancelar la petición. El host conserva la autoridad y limita la transferencia a ese buffer; no entrega punteros nativos. Los campos `ptr` y `len` describen la entrada. Para el significado exacto de cada operación consulta el [dispatcher v1](../crates/wasos-worker/src/abi/v1/io_queue.rs), los [wrappers en Rust](../sdk/wasos-sdk/src/lib.rs) y las [firmas documentadas](GUIA_APPS.md#2-imports-permitidos-wasos_v1).

Por ejemplo, los descriptores de lectura `FsRead` usan `handle` (archivo autorizado), `offset`, `out_ptr` y `out_cap`; `FsWrite` usa `handle`, `ptr` y `len`. `ResourceRead` usa `handle`, `offset`, `arg0` (longitud), `out_ptr` y `out_cap`. `Fetch` usa `arg0` (método), `arg1` (opcional: `(body_ptr as u64) | ((body_len as u64) << 32)`), `ptr`/`len` (URL UTF-8) y `out_ptr`/`out_cap` (cuerpo crudo de respuesta; el estado HTTP vuelve en `CqEntry::aux`). `GpuReadBuffer` usa `handle`, `offset` y el buffer de salida; `GpuReadTexture` empaqueta `x/y` en `arg0` y `width/height` en `arg1` (dos u32 LE por palabra), más el buffer de salida.

La ABI directa tiene handles `i64`, el protocolo GPU se describe en [wasos_v1_gpu.json](abi/wasos_v1_gpu.json) y `media_ctrl` usa `MediaCtrlOp`. Los wrappers del SDK correlacionan `req_id` mediante un demultiplexor acotado (`MAX_IO_IN_FLIGHT = 64`) en `wasos_sdk::io::poll_for`; consulta la [referencia del SDK](../sdk/FUNCIONES.md#contrato-wasos_v1-del-sdk).

## Invariantes de seguridad (anti-TOCTOU y aislamiento)

1. El host copia los descriptores `SqEntry` a un *snapshot* acotado antes de validar y despachar. Las operaciones que entregan datos conservan los punteros y capacidades de salida y verifican las escrituras sobre la memoria lineal; la app debe mantener esos buffers válidos hasta completar o cancelar.
2. `reserved != 0`, opcodes desconocidos o `count` fuera de `1..=MAX_IO_BATCH` se rechazan sin efectos parciales.
3. Permisos, cuotas, `EgressMode` y `NavGeneration` se validan **síncronamente** al drenar la SQ; cualquier resultado tardío tras navegación o cierre se descarta con `StaleGeneration` o `Canceled`.
4. Ningún handle nativo sale del host.

## Checklist histórico de migración (4 fases)

Estas casillas recogen el cierre de la migración inicial; no sustituyen las pruebas funcionales de cada helper ni la aprobación de REL10. La [referencia del SDK](../sdk/FUNCIONES.md#contrato-wasos_v1-del-sdk) describe los wrappers v1 vigentes.

### Fase 1 · Contrato y especificación
- [x] **ABI1-01 · Crate `crates/wasos-abi` y `docs/ABI_V1.md`**. Contrato `#![no_std]` compartido (0 deps, 0 `unsafe`), `SqEntry`/`CqEntry`, `IoOp`, `Handle`, `AbiStatus`, validación de lote y pruebas válidas/adversariales.

### Fase 2 · Motor `io_*` y primitivos en `wasos-worker` / `wiring/abi/`
- [x] **ABI1-02 · Validador `wasos_v1` en `wasos-worker`**. Validar los 20 imports estándar (+ 2 hilos) y rechazar firmas inválidas o imports desconocidos.
- [x] **ABI1-03 · Motor de colas `io_submit` / `io_poll` / `io_cancel`**. Despacho síncrono por lote con copia *snapshot*, cuota `MAX_IO_IN_FLIGHT`, cancelación por `req_id` y descarte por `NavGeneration`.
- [x] **ABI1-04 · Tabla única de `Handle(i64)` y `handle_close`**. Unificar cierre/revocación de todos los dominios sin mezclar `i32`/`i64`.
- [x] **ABI1-05 · Primitivos `gpu_*` y `media_ctrl`**. Consolidar `gpu_create`, `gpu_write`, `gpu_copy`, `gpu_submit` y `media_ctrl`.

### Fase 3 · SDK, `wgpu-wasos` y apps/fixtures
- [x] **ABI1-06 · Migrar `sdk/wasos-sdk` sobre `wasos-abi`**. Reexportar y envolver `wasos_v1` sin duplicar layouts ni códigos de estado.
- [x] **ABI1-07 · Migrar `sdk/wgpu-wasos` y plantillas**. Actualizar el backend GPU y las plantillas del SDK a `wasos_v1`.
- [x] **ABI1-08 · Recompilar apps y fixtures**. Recompilar todos los módulos `.wasm` de prueba y validar paridad funcional.

### Fase 4 · Retirada de `wasos_v0` y puerta completa
- [x] **ABI1-09 · Retirar `wasos_v0` (cero legacy)**. Eliminar el validador y dispatch antiguo de `wasos_v0`.
- [x] **ABI1-10 · Verificación completa**. Ejecutar `./dev --remote gate`, `test-ai-context.py`, `test-docs.py` y actualizar `AI_CONTEXT.md` y `SECURITY.md`.
