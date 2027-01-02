# Revisión y checklist de refactorización del host

31 de diciembre de 2026 · [Piezas en espera](../../ROADMAP_CHECKLIST.md#piezas-en-espera) · [Fronteras](../../ARCHITECTURE.md#fronteras) · [Pruebas anteriores de streaming](../evidence/MEDURL01.md)

**Estado.** **27/27 pasos completados (`RH01`–`RH27`)** en las **3 olas** del modelo **MicroCoreOS Go v3** adaptado a Rust/WasOS, verificados con `./dev --remote gate` (y re-ejecución paralela de `media_images_rh11` tras corregir carrera en `OnceLock`). No se realizaron cambios en `wasos-kernel` ni en la ABI pública de entonces (`wasos_v0`); posteriormente migrada a [`wasos_v1`](../ABI_V1.md).

## Qué encontramos

El punto único de composición vive en `crates/wasos-app/src/wiring/`. La revisión detectó fugas de dominio entre `host/`, `wiring/` y los proveedores, además de archivos >1.000 líneas con acceso a `&Host`. Las olas 1 y 2 ya cerraron las fugas de red, DNS, sockets, hilos y shaders; la ola 3 completa el despiece incremental y el arranque/cierre resiliente.

| Área | Hallazgo inicial | Estado / destino |
|---|---|---|
| `host/media/streaming.rs`, `http_range.rs`, `fixture.rs` | DNS/IP, caché HTTP, lectura duplicada, pistas y bomba de hilos en el host | Resuelto (`RH02`–`RH08`): lector opaco ligado al recurso, IP fijada en Net/HTTPS, caché privada acotada, pistas e hilos movidos a Media (`WAS-ARCH002`/`004`). |
| `host/https.rs` (`DownloadCancel`) | El host clonaba y cerraba sockets TCP de descarga | Resuelto (`RH09`): socket y cancelación encapsulados en `wasos-https` (`WAS-ARCH002`). |
| `host/browser.rs`, `host/blocks.rs` | Montaje acoplado a `RangeTransport(url)` y estados HTTP | Resuelto (`RH10`): lector mínimo inyectado y rollback de montaje parcial. |
| `host/media/images.rs`, `playback.rs`, `wiring/audio.rs` | Hilos de imagen/PCM, ganancia y shader WGSL fuera de su proveedor | Resuelto (`RH11`–`RH14`): trabajo movido a Media, Audio y renderizador (`WAS-ARCH004`). |
| `wiring/gpu.rs`, `wiring/abi.rs`, `wiring/*.rs` | `GpuTurn`, limpieza ABI e identidad dual de adaptadores en `wiring/` | Resuelto (`RH15`–`RH18`, `RH20`): lógica confiable en `host/`, identidad única, cierre uniforme (`ARCH007`) y diagnóstico (`ADR-005`). |
| `scripts/gen-ai-context.py` | Omisión de `MediaService` (ID 21) y ausencia de linter de fronteras | Resuelto (`RH01`, `RH21`, `RH22`, `RH25`): inventario por perfil, vistas por dominio y reglas `WAS-ARCH001`–`005`. |
| Monolitos en `host/` y `wiring/` | Operaciones compuestas con `&Host` global (`playback.rs`, `fixture.rs`, `fs.rs`, `abi.rs`) | Pendiente (`RH19`, `RH26`, `RH27`): rollback de arranque (`ADR-005`) y despiece con traits mínimos. |

La omisión inicial del mapa afectaba solo al inventario; el proveedor siempre se instaló en ejecución.

## Frontera propuesta para streaming remoto (p. ej. apps externas como WasTube)

WasTube es una aplicación `.wasm` externa aparte de WasOS; no forma parte del repositorio ni del host. Sin embargo, la fuga arquitectónica está dentro del host de WasOS (`host/media/*`) y afecta a **cualquier** aplicación que reproduzca vídeo remoto. Cambiar la procedencia de los bytes debe poder hacerse sin editar el reproductor, y una sesión que solo recibe un archivo sigue sin tener permiso de red.

1. **Host confiable.** Vincula la petición a la sesión real, origen verificado, modo de salida, generación y presupuesto. Decide si procede, invalida primero y cancela después. La aplicación no elige su propia autoridad.
2. **Red y transporte.** Reciben una solicitud limitada por esa decisión. Comprueban el destino antes del DNS y todas las IP antes de conectar. El transporte queda ligado a la dirección aprobada y al recurso. El lector solo admite posición y longitud. No ofrece cambiar de URL, resolver otro nombre ni obtener un socket.
3. **Multimedia.** Recibe tamaño y lectura acotada. Ya existe esa forma de lectura en [transport.rs](../../crates/wasos-media/src/transport.rs) y en `open_decoder`. Reutilizarla antes de añadir otro contrato. El auxiliar aislado sigue recibiendo bytes. El host selecciona el ejecutable confiable.
4. **Ensamblaje.** Selecciona implementaciones opcionales, adapta tipos y conecta contratos. Sin dependencias directas entre crates proveedores. Si una interfaz debe cruzar crates, definir el mínimo en `wasos-protocol`. Mantener fuera del protocolo sockets, hilos e implementaciones.

[RangeTransport](../../crates/wasos-protocol/src/blocks.rs) aún acepta una URL en cada lectura. Encapsularlo detrás de la fuente ya ligada. [ResourceBridge](../../crates/wasos-protocol/src/abi.rs) expone recursos por sesión al guest. Los bloques verificados requieren índice y raíz de confianza. Una URL de vídeo ordinaria no trae esas pruebas. Mantener separadas ambas garantías y evitar que el streaming obligue a instalar Blocks o la caché persistente.

## Qué adoptar de MicroCoreOS (Go v3) y qué mantener de WasOS

A diferencia de la versión Python inicial, **MicroCoreOS Go v3** ya resuelve la arquitectura en un lenguaje compilado y estático, que encaja directamente con Rust y WasOS. De ese modelo adoptamos cuatro reglas:

1. **Tools totalmente desacopladas (`ADR-006` / `ARCH006`–`ARCH008`).** Ningún proveedor importa ni acepta tipos, interfaces o contratos de otro proveedor. Solo circulan datos planos o lectores mínimos opacos `(offset, len) -> bytes` cuyo ciclo de vida y cancelación controla el host.
2. **Linter de fronteras en CI (`mcoreos check`).** No dejar la verificación estática para el final: ampliar `scripts/gen-ai-context.py --check` desde la Ola 1 con reglas numeradas (`WAS-ARCH001`–`WAS-ARCH005`) y activar cada regla en el mismo ID que cierra la fuga correspondiente.
3. **Resiliencia y cierre uniforme (`ADR-005` + `ARCH007`).** Arranque parcial con rollback inverso, retirada garantizada de hilos/callbacks/handles en `Stop` y `Host::shutdown`, y separación estricta entre fallos de infraestructura (`Unavailable`) y errores de sesión o entrada inválida.
4. **Localidad de contexto y dependencias mínimas.** Romper el `&Host` dios en operaciones acotadas con traits mínimos (*consumer-driven*), probar en aislamiento con fakes y pruebas comunes de paridad (`RH24`), y generar contexto acotado por dominio (`RH22`) para reducir el radio de impacto al trabajar con IA.

**Las 2 piezas de WasOS que NO se cambian:**
1. **`wasos-kernel` sigue siendo síncrono** para autoridad, cuotas y revocación inmediata. No sustituir decisiones de seguridad por un EventBus asíncrono.
2. **Composición estática explícita en `wiring/`.** Mantener el registro explícito por features en Rust; sin descubrimiento dinámico de clases ni acceso global a un contenedor en runtime.

## Checklist renovado por olas

La numeración conserva los identificadores originales `RH01`–`RH25` y añade `RH26`–`RH27` para despiezar los monolitos de `wasos-app`. Cada fila comprueba una propiedad y conserva su pareja de casos (**válido** y **adversarial**). `RH23` es una evaluación opcional.

### Ola 1 · Escudo inmediato (frenar fugas desde el día 1)

- [x] **RH01 · Inventario completo** ([Evidencia](../evidence/RH01.md)). Sin dependencias. En el generador, resolver el ID 21 (`MediaService`) sin duplicar la constante. Fallar de forma explícita ante un ID desconocido o duplicado. `provider_alias_listed` y `provider_alias_collision_or_unknown` en pruebas Python del generador.
- [x] **RH21 · Inventario por perfil** ([Evidencia](../evidence/RH21.md)). Tras RH01. Contrastar el mapa generado con `provider_ids()` y el perfil de terceros de `--check-profile`. Mantener una lista esperada independiente. `profile_media_present` comprueba el 21 y la ausencia válida en una compilación sin Media. `profile_unexpected_provider` detecta altas u omisiones indebidas.
- [x] **RH25 · Linter de fronteras en CI** ([Evidencia](../evidence/RH25.md)). *Adelantado tras RH01 y RH21* (inspirado en `mcoreos check` y `test_domain_isolation_linter.py`). Ampliar `scripts/gen-ai-context.py --check` con reglas numeradas activables paso a paso:
  - `WAS-ARCH001`: sin acoplamiento lateral entre crates proveedores (inmediata).
  - `WAS-ARCH002`: sin `std::net`, DNS ni sockets directos en `host/media` y `host/https` (se activa al cerrar `RH04` y `RH09`).
  - `WAS-ARCH003`: sin `cfg(feature)` ni `cfg!(feature)` fuera de `wiring/` (inmediata).
  - `WAS-ARCH004`: sin `thread::spawn` ni shaders WGSL en `host/media` o `wiring/` (se activa al cerrar `RH07`, `RH12` y `RH14`).
  - `WAS-ARCH005`: sin tipos de otro proveedor en contratos de `wasos-protocol` (`ADR-006`).
  Casos: `boundary_authorized_reader` acepta la lectura por contrato; `boundary_media_dns` detecta DNS directo en multimedia y señala el archivo responsable. Distinguir las comprobaciones estáticas de las garantías de aislamiento en ejecución.
- [x] **RH17 · Identidad única del proveedor en todo `wiring/`** ([Evidencia](../evidence/RH17.md)). Tras RH01. El patrón de instanciar dos objetos distintos (`Adapter { inner: svc }` y `provider`) aparece en casi todos los `wiring/*.rs` (~16 archivos), no solo en `wiring/media.rs` y `wiring/https.rs`. Definir y aplicar una convención uniforme sobre qué representa `Provider` del kernel frente a `*Backend` del host en todo `wiring/`. `provider_live_state` observa el estado del servicio que trabaja. `provider_reinstall_stale` prueba que retirar detiene ese trabajo y reinstalar invalida referencias anteriores. Compartir estado solo si la evidencia lo exige.

### Ola 2 · Cerrar las fugas reales de seguridad (HTTP/DNS/sockets fuera de `host/media` y `host/https`)

- [x] **RH02 · Revocación observable y referencia base** ([Evidencia](../evidence/RH02.md)). Tras RH01. En `wasos-app/tests/media/stream.rs`, registrar peticiones y entregas de dos sesiones durante navegación, ESTANCO, cierre y retirada. `stream_neighbor_progress` mantiene el progreso de la sesión sana ante revocación individual. `stream_stale_reply_rejected` descarta la respuesta tardía y recupera la cuota al terminar el trabajo.
- [x] **RH03 · Lectura ligada a un recurso** ([Evidencia](../evidence/RH03.md)). Tras RH02. Adaptar el callback existente en la frontera de Media y unificar `MediaByteSource` / `read_fixture_range` de [fixture.rs](../../crates/wasos-app/src/host/media/fixture.rs) con la lectura de archivo de [wiring/media.rs](../../crates/wasos-app/src/wiring/media.rs) detrás de un lector mínimo opaco sin tipos de `net`/`https` (`ADR-006`). `source_same_bytes` compara lecturas y saltos de la misma muestra desde memoria y loopback. `source_out_of_bounds` rechaza desbordamientos y rangos fuera del archivo antes de reservar o emitir tráfico.
- [x] **RH24 · Pruebas comunes de sustitución** ([Evidencia](../evidence/RH24.md)). Tras RH03 (repetir tras RH08). Seguir el patrón de `tests/tools/db/test_db_parity.py`. En la suite multimedia ejecutar los mismos casos con memoria, archivo autorizado y servidor de loopback. `reader_parity_seek_eof` compara bytes, saltos y fin de archivo. `reader_parity_revoked` exige cero entregas después de retirar el permiso.
- [x] **RH04 · Destino único autorizado** ([Evidencia](../evidence/RH04.md)). Tras RH03. Sacar DNS y selección de IP de `host/media` hacia Net y HTTPS. Activar `WAS-ARCH002` sobre `host/media` y actualizar la fila correspondiente de [SECURITY.md](../../SECURITY.md). `source_pinned_destination` verifica que la conexión usa la IP aprobada. `source_mixed_ips_denied` rechaza el conjunto entero si una dirección incumple la política. ESTANCO debe producir cero consultas.
- [x] **RH05 · Caché privada acotada** ([Evidencia](../evidence/RH05.md)). Tras RH04. Extraer de `http_range.rs` el reemplazo de bloques al lector de rangos del transporte. `source_cache_reuses_block` verifica una sola descarga para dos lecturas del mismo bloque. `source_cache_eviction_isolated` comprueba el bloque 33, el límite de 32 × 256 KiB y ausencia de reutilización entre sesiones.
- [x] **RH06 · Formatos detrás de Media** ([Evidencia](../evidence/RH06.md)). Tras RH04. Mover selección de pistas y rechazo de listas al proveedor. Conservar el rechazo previo al tráfico de las rutas HLS hoy reconocidas mediante una comprobación previa del proveedor. `media_tracks_without_host_codec` reproduce audio y vídeo. `media_hls_no_request` rechaza una lista sin solicitarla ni seguir segmentos. No habilitar HLS.
- [x] **RH07 · Trabajo de reproducción acotado** ([Evidencia](../evidence/RH07.md)). Tras RH05 y RH06. Llevar a Media el hilo, los canales y el avance por crédito, retirando hilos y bombas de `host/media` (incluido `MediaFixturePump` en `fixture.rs`). El host conserva el identificador de cancelación. Activar `WAS-ARCH004` sobre `host/media`. `stream_credit_resume` reanuda tras consumir un lote. `stream_without_credit_bounded` impide acumular lotes con el consumidor parado y prueba cierre durante un salto.
- [x] **RH08 · Independencia del transporte** ([Evidencia](../evidence/RH08.md)). Tras RH07. En `wasos-app/tests/removal.rs` comprobar retirada y arranque sin HTTPS. `local_video_without_https` reproduce un archivo autorizado. `remote_video_after_https_removal` invalida la fuente remota sin afectar al archivo. Verificar también que la navegación funciona sin Media. Repetir `RH24`.
- [x] **RH09 · Cancelación sin sockets en el host** ([Evidencia](../evidence/RH09.md)). Tras RH02. Encapsular `DownloadCancel` en HTTPS. Activar `WAS-ARCH002` sobre `host/https` y actualizar la fila correspondiente de [SECURITY.md](../../SECURITY.md). `download_cancel_before_connect` cancela antes de abrir. `download_cancel_blocked_socket` interrumpe una lectura bloqueada sin aceptar una entrega tardía.
- [x] **RH10 · Montaje independiente de HTTP** ([Evidencia](../evidence/RH10.md)). Tras RH04 y RH09. Inyectar lectura autorizada de índices mediante un lector mínimo sin `RangeTransport(url)` ni tipos HTTP en Blocks (`ADR-006`) y traducir errores HTTP en el transporte. `manifest_reader_mount` verifica el índice y la raíz. `manifest_second_index_rollback` falla en el segundo índice y deja cero recursos montados.

**Primer punto de entrega.** Tras `RH08` (y reforzado con `RH09`–`RH10`), cambiar el transporte de la fuente de vídeo requiere únicamente otro adaptador y su ensamblaje. En producción, `host/media` ya no resuelve DNS, llama a HTTPS, administra bloques HTTP, duplica lectura de archivos ni selecciona códecs, y `WAS-ARCH002` impide regresiones desde CI.

### Ola 3 · Despiezar monolitos de `wasos-app` y resiliencia uniforme (incremental / bajo demanda)

- [x] **RH11 · Trabajos de imagen en Media** ([Evidencia](../evidence/RH11.md)). Tras RH02. Mover el hilo de `images.rs` conservando validación de entrada, salida y consulta posterior por la ABI. `image_pending_then_ready` devuelve la imagen solicitada. `image_replaced_session_discards_result` impide entregar píxeles a otra generación.
- [x] **RH12 · Vaciado PCM en Audio** ([Evidencia](../evidence/RH12.md)). Tras RH01. Mover inicio y parada de la tarea de audio y activar `WAS-ARCH004` sobre `wiring/audio.rs`. `audio_pump_shared` mantiene un hilo con dos flujos. `audio_pump_last_close` comprueba que no queda hilo tras cierre y retirada repetida.
- [x] **RH13 · Ganancia fuera del host** ([Evidencia](../evidence/RH13.md)). Tras RH07. Delegar el procesamiento PCM manteniendo la decisión de volumen y silencio en el host. `media_gain_reference` compara muestras con la referencia previa. `media_mute_neighbor_unchanged` comprueba silencio y aislamiento entre sesiones.
- [x] **RH14 · Previsualización fuera del host multimedia** ([Evidencia](../evidence/RH14.md)). Tras RH07. Encapsular el shader WGSL y la creación de la canalización en el renderizador y activar `WAS-ARCH004` sobre shaders en `host/media`. `preview_reference_frame` compara la imagen de referencia. `preview_revoked_planes` deniega planos ajenos o retirados y verifica liberación de VRAM.
- [x] **RH15 · Turno GPU confiable** ([Evidencia](../evidence/RH15.md)). Tras RH01. Aislar el control compartido de `GpuTurn` fuera de `wiring/gpu.rs` (1.412 líneas) y separarlo de la selección de adaptadores. `gpu_turn_backend_parity` compara ejecución local y en proceso. `gpu_turn_split_no_reset` verifica que dividir solicitudes no renueva el presupuesto.
- [x] **RH16 · Limpieza ABI confiable** ([Evidencia](../evidence/RH16.md)). Tras RH02. Separar `ProcessInstanceResources::cleanup` fuera de `wiring/abi.rs` (1.072 líneas) sin trasladar autoridad al hijo. `abi_cleanup_multiple_services` libera varios servicios al salir. `abi_cleanup_crash_twice` repite el cierre tras caída sin liberar recursos de otra sesión.
- [x] **RH18 · Cierre uniforme y retirada de recursos** ([Evidencia](../evidence/RH18.md)). Tras RH17. Definir quién cancela y quién libera cada recurso en `Host::shutdown`, retirada y `Provider::stop`, aplicando la regla `ARCH007`: ningún hilo, callback ni handle queda vivo tras el cierre o la retirada. `provider_close_releases` recupera los contadores iniciales. `provider_double_close` repite el cierre sin afectar a otra sesión.
- [x] **RH19 · Arranque parcial con rollback inverso** (`ADR-005`) ([Evidencia](../evidence/RH19.md)). Tras RH18. En el ensamblaje, deshacer las adquisiciones en orden inverso de dependencia si falla una fase. `boot_retry_clean` permite reintentar. `boot_partial_failure` fuerza un fallo tras iniciar un auxiliar y comprueba que no quedan procesos ni permisos y que se mantiene el aislamiento exigido.
- [x] **RH20 · Diagnóstico local y salud reactiva** (`ADR-005`) ([Evidencia](../evidence/RH20.md)). Tras RH17. Ampliar el diagnóstico del escritorio con estados de registro, disponibilidad y recursos activos usando contadores existentes bajo demanda. Separar fallos de infraestructura (`Unavailable`) de errores de sesión o entrada inválida. `diagnostics_live_backend` distingue servicio instalado de servicio preparado. `diagnostics_invalid_input` comprueba que una entrada rechazada no marca el proveedor como caído ni expone datos de sesión.
- [x] **RH22 · Dependencias funcionales y contexto por dominio** ([Evidencia](../evidence/RH22.md)). Tras RH21. Ampliar `scripts/gen-ai-context.py` con contratos ofrecidos, requisitos opcionales, comportamiento en ausencia del proveedor y vistas acotadas por dominio (al estilo de `domains/<dominio>/AI_CONTEXT.md` en Go v3). `map_local_media_without_https` refleja que un archivo local sigue funcionando. `map_missing_required_contract` señala una operación sin proveedor compatible.
- [x] **RH26 · Operaciones atómicas sin `&Host` global en `host/media` y `host/browser`** ([Evidencia](../evidence/RH26.md)). Tras RH08 y RH10. Extraer flujos compuestos hacia operaciones con traits mínimos (*consumer-driven*) y pruebas aisladas con fakes, reduciendo `playback.rs` (1.124 líneas) y `fixture.rs` (1.032 líneas) sin exponer los 18 backends. `media_op_minimal_deps` ejecuta la operación con fakes mínimos sin instanciar `Host`. `media_op_revoked_without_host_access` verifica denegación al revocar la concesión aunque la operación conserve el lector.
- [x] **RH27 · Despiece vertical de `host/fs.rs` y `host/abi.rs`** ([Evidencia](../evidence/RH27.md)). Tras RH16 y RH26. Dividir los monolitos >1.000 líneas (`host/fs.rs` 1.348 L, `host/abi.rs` 1.090 L) en módulos/operaciones acotadas por responsabilidad con contratos mínimos y pruebas por unidad. `host_slice_fs_abi_parity` verifica paridad de comportamiento tras la partición. `host_slice_cross_domain_denied` comprueba mediante `WAS-ARCH001`/`WAS-ARCH005` que ningún slice importa el backend de otro dominio.
- [x] **RH23 · Evaluación opcional de eventos tipados** ([Evidencia](../evidence/RH23.md)). Tras RH02. Identificar un aviso duplicado y comparar la llamada directa con una notificación en el bus actual. `notice_recipient_only` comprueba el destinatario. `notice_full_queue_revoke` demuestra que la revocación sigue siendo inmediata con la cola llena. Conservar llamadas directas para autoridad, cuotas y revocación si el cambio no reduce dependencias o empeora la latencia.

## Cómo verificar cada cambio

- En `RH02` registrar una referencia antes de mover código. Repetir tras `RH08` en el mismo Debian/Xeon con igual binario de prueba, muestra, perfil optimizado y carga. Medir apertura a primer fotograma, salto, cuadros descartados, CPU, RSS máxima, bytes solicitados, hilos y descriptores tras cierre. Separar caché fría y caliente. Fijar tolerancias antes de comparar. Registrar la variación entre repeticiones.
- En `RH03`–`RH08` conservar por defecto dos decodificadores por sesión y cuatro globales compartidos con imágenes y archivos. No ampliar Fetch ni HTTPS. Una resolución en curso puede terminar después de la revocación. Descartar sus resultados y mantener la reserva hasta que salga.
- En **`RH04` y `RH09`**, al mover validación DNS/IP y control de sockets, **actualizar la fila correspondiente de [SECURITY.md](../../SECURITY.md)** como condición de cierre (defensas contra SSRF/DNS rebinding y fugas de socket).
- Añadir junto a cada extracción su regla correspondiente en `scripts/gen-ai-context.py --check` (`RH25`) con un ejemplo que deba fallar. Verificar también que la implementación no se trasladó a `wiring/`. El mapa de dependencias por sí solo no detecta lógica de dominio.
- Ejecutar cada caso nuevo por su nombre en el paquete correspondiente. Para las integraciones usar `wasos-app` con `--all-features`. Para `RH01` y `RH25` usar pruebas Python con fixtures del generador. Confirmar al menos un caso ejecutado por filtro. Ejemplos de regresiones **existentes** en Debian/Xeon:

```sh
./dev --remote case wasos-app stream_ --lib --all-features
./dev --remote case wasos-app stream_ --test media --all-features -- --test-threads=1
./dev --remote case wasos-app remove_media --test removal --all-features
./dev --remote case wasos-app remove_https --test removal --all-features
./dev --remote case wasos-app host_manifest_ --test manifest --all-features
./dev --remote case wasos-app concurrent_audio_without_desktop --lib --all-features
./dev --remote case wasos-app gpu_fair_turn_ --lib --all-features
./dev --remote case wasos-app abi_process_crash_quota_and_recovery_attack --test abi_process --all-features
```

- Para cada proveedor afectado probar retirada en ejecución, arranque sin feature y eliminación física en una copia. Mantener las pruebas físicas exigidas. Ninguna simulación las sustituye.
- Regenerar el mapa con `python3 scripts/gen-ai-context.py`, verificar `python3 scripts/gen-ai-context.py --check` y ejecutar `./dev --remote gate`. Registrar el resultado por ID en `docs/evidence/` según [Desarrollo](../DESARROLLO.md). Dejar abierto si falta evidencia o falla aislamiento, cancelación, retirada o rendimiento acordado.
