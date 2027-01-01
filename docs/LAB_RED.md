# Validación conjunta de RED01–03

[Checklist activo](../ROADMAP_CHECKLIST.md) · [Criterios y casos obligatorios](RED_PUBLICA.md)

Trabajar en tres bloques grandes sobre una misma revisión. Reutilizar binarios y cachés. Una línea base antes de los cambios y una comparación al final. Las casillas describen trabajo pendiente. El laboratorio no activa funciones en distribución.

## Relevo · 2027-01-01

- Base Git `9fce64e` con cambios locales. Debian/Xeon, binarios de pruebas existentes. Luna confirmó RED01 16/16, RED02 8/8 y RED03 10/10 en tandas. La primera invocación recompiló wasos-app. Las demás reutilizaron binarios. Son casos controlados. No sustituyen la campaña pública ni la puerta final.
- Bloque 1 en curso. Directorio temporal local `/tmp/wasos-red-lab-1000`. Antes de reanudar, verificar muestras, acceso y recursos existentes. No tocar el Worker principal `wasos-app`. No activar en distribución.
- Al inicio no se había desplegado nada. Registrar aquí cualquier recurso remoto antes de crearlo y comprobar su retirada al terminar.

### Resultados preliminares · 11:24 UTC

- Debian, copias temporales en `/tmp/wasos-red-base.GDUVLgym` con SHA256SUMS comprobado. Perfil debug, all-features, net-ec597bdab5c70651 (24 casos de red) y media-9cb531353652d9cc (10 de streaming). Carga inicial 0,07 / 1,06 / 5,06. Quedan 2,8 GiB en disco. Son binarios posteriores a la implementación, no una referencia anterior a RED01. Retirar al terminar la comparación.
- Catálogo público con curl HTTP/1.1 identity, 200 directo, application/wasm, longitud 104336. SHA256 idéntico local y Debian `ce94fd546e4d21ada91e1814e64cdc6288f07bdacbbf8f5b1e9027ee777c1496`. En freedoom1.wad.bao los rangos 0–127 y 12000000–12000127 dieron 206 y coincidieron con el archivo local. Desde 99999999 devolvió 416. Esta comprobación cubre el catálogo, no el reproductor.
- En el directorio temporal local, `bash samples.sh` generó vídeo sintético sin audio de 32 s. MP4 2431154 bytes, HLS con 16 fragmentos de hasta 160313 bytes, inicio 846 y lista 568. FFmpeg decodificó los 960 fotogramas con sumas idénticas. Pendientes audio, cliente WasOS y red pública del laboratorio.

### Worker temporal · ensayo local

- En `/tmp/wasos-red-lab-1000` se conservan worker.mjs, wrangler.json, assets, samples.sh, check.py y echo.cjs. Para repetir, desde allí iniciar `XDG_CONFIG_HOME=$PWD/config npx --offline wrangler dev --local --ip 127.0.0.1 --port 18763 --inspector-port 18764` y ejecutar `python3 check.py && node echo.cjs`. El script de eco usa ws de la caché npm local. Se detuvo el servidor tras verificarlo.
- Primer fallo reproducido, 416 en rango válido por longitud ausente en ASSETS. Corregido en el Worker temporal con byteLength del MP4 sintético. Pasaron tres rangos y tres rechazos, tres orígenes simulados con Host, aislamiento de rutas, rechazo de query, eco WS, variante HLS cruzada, igualdad de recursos VOD, entrega de muestra corrupta y avance frente a ventana estancada. No acredita TLS, WSS ni decodificación por WasOS.
- Sin recursos publicados. Próximo paso, preparar WASM de prueba, límites de tiempo y solicitudes, comprobar permisos DNS y vincular sólo nombres libres. El Worker actual no tiene rutas públicas. No desplegar la configuración de producción.

### Recursos temporales registrados y retirados

- Worker temporal: `wasos-red-temp-9fce64e` (versiones `6f2766cd-ce30-4595-b489-f06b3b9c4aad` y `7e7703fa-267b-43e4-bfd8-4d1dc32baa78`; `workers_dev: false`, `preview_urls: false`, `observability.enabled: false`).
- Dominios personalizados temporales: `lab.wasos.app`, `api.wasos.app`, `cdn.wasos.app`, `ws.wasos.app`, `video.wasos.app`, `stats.wasos.app`.
- Worker de producción `wasos-app` (`wasos.app`) intacto antes, durante y después (`200`, `index.wasm` `104336` B, SHA256 `ce94fd546e4d21ada91e1814e64cdc6288f07bdacbbf8f5b1e9027ee777c1496`).
- Muestras con audio AAC 64k mono 48 kHz + vídeo 480×270@30fps 500k (32 s): `video.mp4` 2 311 741 B, `init.mp4` 1 373 B, `vod.m3u8` 568 B, 16 segmentos `.m4s` (máx. 151 172 B), 960 fotogramas idénticos vía `framemd5`.
- `red-lab.wasm` (`16 864` B, `#![no_std]`, `wasos_v1` `wasos_init(i32, i32)` / `wasos_frame(i32)`).
- **Retirada verificada:** `npx wrangler delete --name wasos-red-temp-9fce64e --force` correcto. Los 6 subdominios dejaron de servir el Worker (`530`/`522`). Eliminados `/tmp/wasos-red-lab-1000`, `crates/wasos-app/examples/red_lab_runner.rs` (local y Debian) y `/tmp/wasos-red-base.GDUVLgym` (Debian).

### Resultados de campaña real en Debian/Xeon (2027-01-01)

- `red01-routes.sh` (`unshare -Urn` sobre `wasos_https-1c0d0144586700aa`): 7/7 `route::linux::kernel_routes` OK.
- `loader_red_lab_wasm`: **PASS** (215 ms, fetch 175 ms, 16 864 B, `presented=true`).
- `red01_multiorigin_https_wss`: **PASS** (561 ms: `api=118ms`, `cdn=124ms`, `stats=124ms`, `wss=193ms`).
- `red01_negative_modes`: **PASS** (`LOCAL=denied`, `ESTANCO=denied`).
- `red01_multitab_isolation`: **PASS** (125 ms, lectura/cancelación ajenas mismo origen y origen distinto denegadas).
- `red01_revoke_midflight`: **PASS** (125 ms, `inflight=0`, vecina continúa).
- `red02_panel_block_unblock`: **PASS** (259 ms, `pre_origins=5`, bloqueo conservado tras limpiar, desbloqueo restaura acceso).
- `red01_rotation_leak_check`: **PASS** (1 413 ms, 12 ciclos, `rss_delta_kib=4`, `fd_delta=0`, `inflight=0`).
- `red03_remote_mp4_seek_revoke`: **PASS** (905 ms, `first_frame_ms=574` — 477 ms en segunda pasada — `frame_p99_us=75408`, 480×270 + AAC, `vid_bytes=388800`, `aud_bytes=196608`, `pos_ms=10000`, `active_after_revoke=0`).
- `red03_hls_vod_cross_origin`: descargó `cdn.wasos.app/master.m3u8` (76 B) → `video.wasos.app/vod.m3u8` (568 B) + `init.mp4` (1 373 B) + `part0.m4s` (130 054 B) = 131 995 B y decodificó 4 fotogramas (777 600 B) + 262 144 B AAC en el auxiliar real. En el runner headless, `media_playback_info(vod_s, 1)` usó slot fijo `1` en lugar del identificador global asignado, y sin dispositivo de audio drenando PCM el reloj se mantiene en `0`.
- `final_fds=6` tras `shutdown()` frente a `fds=4` al inicio (+2 descriptores tras reproducciones con auxiliar multimedia; pendiente revisar cierre del auxiliar).
- Base preservada en Debian (`net-ec597bdab5c70651`, `media-9cb531353652d9cc`): `netopen01_baseline` medianas `236 µs` p99 / `235 µs` vecina / `16 859 req/s`; `netopen08_cost` medianas `234 µs` / `232 µs` / `16 605 req/s` (−1,5 %); `stream01_remote` loopback `first_frame_ms=161 ms`.
- Pendientes físicos/manuales antes de activar por defecto: inspección visual del panel en escritorio SDL local y prueba con VPN real.

## 1. Preparar infraestructura, muestras y automatización

- [ ] Conservar el binario previo verificado y registrar revisión, equipo, perfil, features, estado de caché, carga y muestras. Fijar tolerancias según la dispersión de la base. Si falta una referencia comparable, obtenerla antes de cambiar el código.
- [ ] En `../wasos-web`, preparar un Worker independiente con configuración y directorio de recursos propios. Confirmar disponibilidad de subdominios, cuotas y acceso de despliegue. Mantener intactos el Worker principal, el catálogo y sus cabeceras.
- [ ] Configurar los orígenes propuestos bajo `wasos.app`. Usar `lab` para el WASM, `api` y `cdn` para respuestas distinguibles, `ws` para eco WSS, `video` para medios y `stats` para probar bloqueos. Usar datos sintéticos, sin secretos ni identificadores persistentes. Limitar solicitudes y duración. No aceptar destinos arbitrarios.
- [ ] Preparar un MP4 de prueba menor de 25 MiB, con saltos que requieran nuevos rangos. Comprobar respuestas 206, Content-Range, longitud y rechazo 416 fuera de rango.
- [ ] Preparar HLS finito y una ventana móvil simulada con secuencias crecientes. Respetar 32 KiB por lista e inicialización, 32 entradas y 256 KiB por segmento. Incluir variante en otro origen, fragmentos .m4s, ventana estancada y segmento corrupto.
- [ ] Preparar una app WASM y un ejecutor repetible en Debian/Xeon. Registrar por caso resultado, duración y contadores agregados. Distinguir fallos, omisiones y pruebas manuales pendientes.
- [ ] Desplegar únicamente el laboratorio en los dominios autorizados. Verificar TLS, WASM con 200 directo y longitud explícita, HTTPS, WSS y rangos desde WasOS. Confirmar que el catálogo original sigue funcionando.

## 2. Ejecutar la campaña real

### RED01 · Red y aislamiento

- [ ] Desde una pestaña consultar varios orígenes HTTPS y WSS sin diálogos por dominio. Comprobar identidad, ausencia de credenciales heredadas, integridad de recursos, descargas y MP4. Repetir con LOCAL, ESTANCO y archivo local.
- [ ] Abrir dos pestañas del mismo origen y después de orígenes distintos. Verificar que ninguna puede leer, cancelar ni reutilizar recursos de la otra, incluso tras cerrar y reabrir.
- [ ] Revocar durante DNS, transferencia y reproducción. Cubrir navegación, expiración, caída, retirada del proveedor y apagado. Comprobar cero entregas tardías, liberación de cuotas y progreso de la vecina.
- [ ] En una red de prueba aislada con receptores propios, comprobar cero conexiones internas por cada vía, incluido el escritorio. Cubrir loopback, LAN, IP propia, enlace local, IPv4, IPv6 y VPN. Confirmar primero que los receptores observan el tráfico de control.
- [ ] En esa red verificar DNS mixto, redirección privada y cambio de ruta al reconectar o reutilizar una conexión. Verificar también una ruta pública válida. Varios subdominios de Cloudflare pueden compartir IP y no acreditan diversidad de rutas.
- [ ] Rotar orígenes hasta alcanzar las cuotas y repetir ciclos de cierre. Verificar que no crecen de forma sostenida memoria, sockets ni descriptores.

### RED02 · Panel local

- [ ] En el escritorio local contrastar el panel con los contadores de prueba, incluidos rangos, proveedor, bytes por sentido y motivos de rechazo. Verificar límites por pestaña y globales.
- [ ] Bloquear y desbloquear un origen durante Fetch, WSS y vídeo. Verificar corte sin reintentos, continuidad de la vecina y conservación de bloqueos al borrar estadísticas.
- [ ] Confirmar un único aviso de consumo sin pausar el vídeo. Verificar que el guest no accede al panel y que al navegar o cerrar no queda historial persistente.

### RED03 · Reproductor

- [ ] Reproducir el MP4 de otro origen, saltar y revocar con un rango pendiente. Verificar cierre del auxiliar y liberación de recursos.
- [ ] Reproducir HLS hasta el final. Comprobar cada variante, inicialización y segmento, sincronización audiovisual y continuidad. Rechazar ciclos, excesos, claves externas y referencias internas. Un segmento corrupto no debe interrumpir otra pestaña.
- [ ] Mantener el directo simulado durante la duración fijada en el bloque 1. Registrar ocupación del búfer, pausas, pérdidas y memoria. Verificar parada tras tres renovaciones sin avance y ausencia de actividad tras revocar.

## 3. Comparar, verificar y decidir

- [ ] Comparar en el mismo equipo latencia p99, caudal, DNS/TLS, CPU en reposo, RAM, VRAM, tiempo al primer fotograma y p99 de frame. Usar el mismo MP4 y comparar panel cerrado y abierto. Separar carga equivalente de carga multiorigen adicional.
- [ ] Investigar sólo regresiones o mediciones inconcluyentes. Retirar extras costosos si procede. Conservar las defensas obligatorias y dejar abierta cualquier prueba física pendiente.
- [ ] Agrupar los filtros de [validación](RED_PUBLICA.md#una-validación-por-bloque) en Debian con el mismo perfil. Contrastar los 16, 8 y 10 nombres esperados y ejecutar una sola puerta completa sobre la revisión final. Comprobar retirada de proveedores.
- [ ] Registrar resultados y limitaciones una sola vez en [RED01](evidence/RED01.md), [RED02](evidence/RED02.md) y [RED03](evidence/RED03.md), según corresponda. Actualizar Seguridad y SDK. Resolver primero RED01 y respetar el cierre individual del checklist.
- [ ] Retirar los recursos temporales y comprobar de nuevo el catálogo. Evaluar la activación por defecto de cada función sólo después de verificar sus requisitos y comprobar la reversión.
