# Especificación de `wasos_v1`

Diseño de la nueva ABI `wasos_v1` para sustituir a `wasos_v0` (83 imports estándar + 2 opcionales de hilos) antes de la versión estable (`REL10`).

- **Fuente única de verdad:** [crates/wasos-abi](../crates/wasos-abi/src/lib.rs) (`#![no_std]`, `#![forbid(unsafe_code)]`, 0 dependencias).
- **Sin compatibilidad heredada:** una vez migrados el host, `wasos-sdk`, `wgpu-wasos` y las apps/fixtures, se retira `wasos_v0` por completo.
- **Microkernel síncrono:** `wasos-kernel` sigue siendo síncrono y la composición de proveedores sigue siendo estática en `wiring/`.

## Superficie `wasos_v1` (20 imports estándar + 2 hilos)

| Grupo | Imports | Notas |
|---|---:|---|
| **Cola asíncrona única** | 3 | `io_submit(sq_ptr, count)`, `io_poll(cq_ptr, max)`, `io_cancel(req_id)` |
| **Handles uniformes** | 1 | `handle_close(handle: i64)` (sustituye 8 cierres distintos) |
| **Núcleo síncrono rápido** | 8 | `surface_present`, `input_poll`, `input_capture`, `gamepad_state`, `time_now_ms`, `random_get`, `log`, `nav_request` |
| **GPU** | 5 | `gpu_caps`, `gpu_create`, `gpu_write`, `gpu_copy`, `gpu_submit` |
| **Audio RT** | 2 | `audio_write_pcm`, `audio_clock_ms` (`audio_open` vía `io_submit`) |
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

## Invariantes de seguridad (anti-TOCTOU y aislamiento)

1. El host **nunca** opera sobre punteros vivos del guest: hace una copia *snapshot* acotada de cada `SqEntry` antes de validar.
2. `reserved != 0`, opcodes desconocidos o `count` fuera de `1..=MAX_IO_BATCH` se rechazan sin efectos parciales.
3. Permisos, cuotas, `EgressMode` y `NavGeneration` se validan **síncronamente** al drenar la SQ; cualquier resultado tardío tras navegación o cierre se descarta con `StaleGeneration` o `Canceled`.
4. Ningún handle nativo sale del host.

## Checklist de migración (4 fases)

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
- [ ] **ABI1-09 · Retirar `wasos_v0` (cero legacy)**. Eliminar el validador y dispatch antiguo de `wasos_v0`.
- [ ] **ABI1-10 · Verificación completa**. Ejecutar `./dev --remote gate`, `test-ai-context.py`, `test-docs.py` y actualizar `AI_CONTEXT.md` y `SECURITY.md`.
