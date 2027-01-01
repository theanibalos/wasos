# RED03 · Player y streaming

En curso. RED01 pendiente de validación física. Sólo laboratorio con la generación pública habilitada por el host.

En `crates/wasos-app/src/host/media/{hls,streaming,fixture,bridge,mod,playback}.rs`, el host procesa listas HTTPS y entrega al auxiliar únicamente bytes de MP4 independientes. Una variante seleccionada, dos niveles, 32 KiB por lista, 32 entradas, una descarga simultánea por reproducción y hasta 256 KiB por segmento según los límites de Fetch. Renovación por duración objetivo, con parada tras tres ventanas sin avance. Se admite EXT-X-MAP con inicialización MP4 de hasta 32 KiB y fragmentos .m4s. Sin claves, TS, rangos HLS ni salto entre segmentos. No garantiza continuidad de audio o vídeo entre auxiliares.

Pruebas en `crates/wasos-app/tests/media/{red03,stream}.rs`. Debian remoto, `python3 scripts/gen-ai-context.py` y `--check`, `./dev --remote case wasos-app red03:: --test media --all-features -- --nocapture --test-threads=1` y `./dev --remote gate`. Los 10 casos pasaron sin omisiones en 24,58 s. La segunda ejecución de la puerta completa terminó con código 0, incluidos los 42 casos de media, los 13 de release y la retirada de Media, Net y HTTPS.

- `stream01_remote`, `stream01_stop` combinan admisión pública del otro origen con reproducción, salto y revocación en HTTP de loopback. La respuesta tardía se retiene durante la apertura. Falta retener un rango durante el salto entre orígenes HTTPS reales.
- `stream02_parse`, `stream02_limits` comprueban referencias relativas, inicialización con EXT-X-MAP y fragmento .m4s reconstruido en memoria, ciclo, profundidad, bytes y exceso de entradas. El analizador recibe bytes y una validación de autoridad sin E/S. La prueba observa las solicitudes desde el transporte.
- `stream03_segments`, `stream03_private` comprueban la variante y los segmentos de distintos orígenes y rechazan destinos privados, claves y formatos no admitidos antes de pedir segmentos.
- `stream04_vod`, `stream04_corrupt` verifican dos segmentos hasta EOF con más de 60 fotogramas presentados y progreso de otra pestaña ante un MP4 inválido.
- `stream05_live`, `stream05_cancel` verifican la segunda ventana, parada tras tres renovaciones sin avance y el corte por bloqueo o ESTANCO. La cola circular contiene referencias, no segmentos precargados. Falta medir estabilidad prolongada.

En HLS se simulan DNS y transporte. Se usan el guest Wasm, el proveedor multimedia y el auxiliar reales. El límite de 32 KiB se aplica al entregar el cuerpo al analizador. La descarga está sujeta al límite de Fetch. Quedan pendientes HTTPS extremo a extremo, el escritorio, la comparación de p99 y memoria con la misma muestra y la validación física RED01. Mantener la distribución sin activar.

En el primer gate, `release_helpers_compatible` informó `wasos-abi-child: Unavailable`. Pasó en aislamiento con `./dev --remote case wasos-app release_helpers_compatible --test release --all-features` sin modificar el control. Causa sin determinar.

La muestra MP4 de 28 146 bytes en loopback entregó 28 147 bytes contando la sonda. Primer fotograma a 159 ms y recuperación a 137 ms. Como orientación, [RH02](RH02.md) registró 115 y 140 ms con el mismo tamaño y margen de 1,5× para el arranque. Es una muestra histórica, insuficiente para atribuir un cambio de rendimiento a RED03. No se conservó una base emparejada de RED02.

## Campaña en laboratorio temporal Cloudflare · 2027-01-01

- `red03_remote_mp4_seek_revoke` real contra `https://video.wasos.app/video.mp4` (`2 311 741` B, 480×270 H.264 + AAC 64k): **PASS** (`first_frame_ms=477–574 ms`, `frame_p99_us=75 408`, `vid_bytes=388 800`, `aud_bytes=196 608`, salto HTTP 206 a `pos_ms=10000`, `active_after_revoke=0`).
- HLS cruzado (`https://cdn.wasos.app/master.m3u8` → `https://video.wasos.app/vod.m3u8`): descargó `master.m3u8` (76 B), `vod.m3u8` (568 B), `init.mp4` (1 373 B) y `part0.m4s` (130 054 B) y decodificó 4 fotogramas (777 600 B) + 262 144 B AAC en el auxiliar real. En headless sin dispositivo de audio drenando PCM, el reloj permanece en `0`; el runner también consultó slot fijo `1` para los casos siguientes (`vod`, `corrupt`, `stale`, `live`), por lo que esos 4 cierres deben repetirse en escritorio/con reloj sintético antes de activar por defecto.
- Base preservada (`media-9cb531353652d9cc`): `stream01_remote` loopback `first_frame_ms=161 ms`, `frames_presented=3`, `bytes_served=28147`.
