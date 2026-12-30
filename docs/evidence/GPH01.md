# GPH01 · Aislamiento y cuotas de transferencias GPU

Revisión de 2026-12-30 sobre `5818e44`. La sesión conserva su presupuesto hasta retirar el trabajo. El host decide qué recursos puede usar la instancia y el proveedor gestiona la cola. Se mantienen los imports, el formato de lotes, el microkernel y la alternativa CPU. Los números M01–M11 de la propuesta se agrupan aquí para evitar confundirlos con IDs históricos.

## Bloques verificados

- **M01 y M07.** En `crates/wasos-gpu/src/{lib,bridge,process,process/bridge_impl}.rs`, índice por sesión y propietario, con límite de tickets según el máximo en vuelo (64 por sesión y 256 globales de serie). El render fuera de pantalla y DMA-BUF retira el registro del host junto con el del hijo. En ventana se retiran los implícitos al completar y los explícitos siguen consultables hasta consumo o retirada. En `tests/ticket_lifecycle.rs`, `ticket_lifecycle_repeated_presentation` verifica 32 presentaciones, píxeles y retirada. `ticket_lifecycle_quota_and_foreign_session_attack` comprueba saturación y titularidad.
- **M02.** En `crates/wasos-app/src/host/{abi,gpu,media/mod}.rs` y `wiring/{gpu,abi,abi/gpu_dispatch,abi/media_dispatch}.rs`, el host protege recursos activos y de cierre diferido. El puente IPC distingue los handles creados por la instancia de los planos prestados para muestreo. `gpu_authority_ipc_owned_texture`, `gpu_authority_ipc_plane_attack` y `gpu_authority_media_plane_attack` prueban la ruta permitida y el rechazo de uso directo, incluso sin confiar en el worker. Un shader autorizado a muestrear puede transformar los píxeles.
- **M03, M04, M08 y M09.** En `wasos-gpu/src/readback.rs`, puente y proceso, la cancelación invalida el ID y mantiene el staging pendiente en el hijo hasta finalización. Si falta confirmación IPC se retira el auxiliar. Se reutiliza un buffer de igual tamaño por sesión dentro del presupuesto, se descarta al cerrar y se copian de una vez las filas contiguas. `read_retirement_keeps_slots_and_bytes_until_completion`, `read_retirement_reuses_only_same_session_and_returns_new_bytes` y `read_retirement_compacts_only_valid_rows` comprueban contabilidad y contenido. En `tests/read_retirement.rs`, `read_retirement_cancel_requires_owner_and_ack` y `read_retirement_cancel_lost_ack_attack` verifican titularidad, caída real del auxiliar e invalidación de IDs antiguos.
- **M05 y M06.** En `wasos-gpu/src/{uploads,texture,bridge,lib}.rs`, las subidas a texturas y buffers comparten crédito por sesión y global según los límites de VRAM. El coste incluye alineación y un mínimo por operación. Se aprovechan envíos existentes y se vacían ráfagas sin dibujo. Al alcanzar la cuota se consulta el progreso sin esperar y se devuelve `QuotaExceeded` si falta crédito. `upload_credit_session_progress`, `upload_credit_overflow_attack` y `upload_credit_real_queue` comprueban independencia, aritmética y recuperación tras leer datos reales.
- **M10.** En ambos adaptadores de `wiring/gpu.rs`, hasta 512 intentos de transferencia o consulta por turno. Si el tiempo acumulado de esas llamadas alcanza la mitad del frame ABI por defecto (125 ms), se rechaza la siguiente. Cancelar y destruir siguen disponibles. `gpu_fair_turn_progress` y `gpu_fair_turn_split_attack` comprueban reinicio de presupuesto y límites acumulados. Es una política de admisión, sin garantías sobre el tiempo de una llamada individual.
- **M11.** En `wasos-gpu/src/process.rs`, muestra opcional por hilo en debug, con respuestas completas, errores, bytes de payload y latencia máxima. Excluye descriptores y memoria compartida. En `tests/reply_stats.rs`, `reply_stats_payload_and_latency` y `reply_stats_rejection_and_isolation_attack` distinguen 64 bytes leídos, rechazo local y respuesta de error de un byte.

## Validación compartida

Se ejecutó cada filtro por separado con `./dev --remote case PAQUETE FILTRO OPCIONES` en Debian/Xeon. Todos los casos indicados pasaron sin ignorados.

| Paquete | Filtro | Opciones | Casos |
|---|---|---|---:|
| wasos-gpu | `upload_credit_` | `--lib` | 3 |
| wasos-gpu | `read_retirement_` | `--lib` | 3 |
| wasos-gpu | `read_retirement_` | `--test read_retirement` | 2 |
| wasos-gpu | `ticket_lifecycle` | `--test ticket_lifecycle` | 2 |
| wasos-gpu | `reply_stats_` | `--test reply_stats` | 2 |
| wasos-app | `gpu_authority_` | `--lib --all-features` | 3 |
| wasos-app | `gpu_fair_turn_` | `--lib --all-features` | 2 |
| wasos-app | `gq` | `--test gpu --all-features` | 26 |
| wasos-app | `cmp02` | `--test gpu --all-features` | 2 |
| wasos-app | `desktop_cpu_composition` | `--test gpu --all-features` | 1 |
| wasos-app | `gpu_feature` | `--test gpu --no-default-features` | 1 |
| wasos-app | `remove_gpu` | `--test removal --all-features` | 1 |

En el escritorio local, `./dev --local case wasos-app gq04_ --test gpu_window --all-features` aprobó `gq04_present_once` y `gq04_hidden_window_attack`. Los 26 casos de GPU remota más ambos de ventana cubren las regresiones de GQ01 a GQ13.

Se ejecutaron `python3 scripts/gen-ai-context.py` y `python3 scripts/gen-ai-context.py --check`. La puerta `./dev --remote gate` terminó con código 0, sin fallos ni casos ignorados. Los resúmenes suman 419 ejecuciones aprobadas incluyendo subprocesos y repeticiones. La puerta volvió a verificar `remove_gpu` tras integrar la recuperación de crédito en envíos normales. ALSA avisó de que el equipo remoto no disponía del dispositivo de audio predeterminado. No se acredita audio físico.

## Progreso con ventana

`WASOS_GW01_WINDOW=1 ./dev --local case wasos-app gw01_ --test gpu --all-features -- --nocapture --test-threads=1` aprobó `gw01_presented_baseline` y `gw01_saturation_attack`. Host de depuración, Aurora de 5610 bytes, 10 s de calentamiento y 60 s de medición por serie en el mismo escritorio. Los tiempos son intervalos entre frames.

| Serie | Frames | Frames/s | p50 ms | p95 ms | p99 ms | RSS inicial/final KiB |
|---|---:|---:|---:|---:|---:|---:|
| Aurora sola | 3073 | 51,22 | 16,76 | 33,54 | 34,01 | 315616 / 316004 |
| Otra sesión saturada | 3194 | 53,23 | 16,72 | 33,47 | 33,98 | 348080 / 348388 |

Pico contabilizado de VRAM de 921676 bytes en ambas series. Tras cerrar, trabajo en vuelo, envíos, compilaciones y VRAM contabilizada volvieron a cero. La segunda sesión no impidió el progreso de Aurora en esta muestra. Un par de series de la misma revisión no establece una diferencia causal ni descarta crecimiento de memoria a largo plazo.

## Límites y relevo

No se ha medido una mejora porcentual ni el consumo privado del controlador. La retirada puede demorar la reutilización del crédito y exigir reintento. GP09 y GQ14 necesitan la matriz física con Intel. Quedan fuera de este bloque la agrupación de IPC, la memoria compartida adicional y la caché de pipelines hasta disponer de medidas que las justifiquen. Separar auxiliares por dominio requiere una decisión de arquitectura.
