# RED01 · Internet público multiorigen en laboratorio

En curso. [Criterios](../RED_PUBLICA.md). No activar en distribución hasta verificar la matriz completa.

## Alcance

- El host puede llamar a `enable_public_network` en la generación actual de una sesión HTTPS en RED OK. Ningún import nuevo. Sin activación automática en el escritorio. La concesión amplia se invalida al navegar, cerrar o cambiar el modo. Una revocación explícita de destino en este perfil pasa la sesión a ESTANCO y cancela el resto de la actividad. No hay lista de bloqueos en esta fase.
- `wasos-app/src/host/{net,blocks,https,media/bridge,media/streaming}.rs`, `wiring/net.rs`, `desktop/loader.rs`, `wasos-net/src/lib.rs`, `wasos-protocol/src/net.rs`. El escritorio revisa la respuesta DNS completa. Fetch y WSS conservan la propiedad de cada operación y las cuotas. El perfil público valida directamente el destino sin crear permisos temporales.
- `wasos-https/src/{route,lib,ws,ranges}.rs`, manifiesto y lockfile. Linux consulta RTM_GETROUTE con FIB_MATCH antes del TCP público y al recuperar conexiones por rangos. Solo acepta ruta por defecto unicast en tabla principal, vía gateway con dispositivo en sysfs. Otras configuraciones, incluidas VPN, interfaces sin dispositivo y plataformas sin esta comprobación, pueden perder acceso. El control de ruta se aplica también a conexiones públicas sin el perfil experimental. La consulta y el connect no son atómicos. Los servidores TLS de prueba usan loopback por separado.
- `wasos-app/tests/net.rs` y `net/red01.rs`, registro de seguridad y `sdk/FUNCIONES.md`. El SDK no concede permisos.

## Pruebas y coste

Debian/Xeon, Rust 1.99.1, perfil test. Antes del cambio se ejecutó el filtro con solo la línea base. Al final se usó `./dev --remote case wasos-app red01:: --test net --all-features -- --nocapture --test-threads=1`. Pasaron 16 casos. También pasó `./dev --remote case wasos-https route::` (analizador de respuestas sintéticas) y la comprobación de AI_CONTEXT.

- NETOPEN01 y 08. Una ronda de calentamiento y cinco de 500 pares. Misma carga con resolución y transporte simulados. Dispersión máxima admitida de 35 % de la mediana. Medianas previas de 236 µs p99 por par, 233 µs p99 de la vecina y 17 483 solicitudes/s. Con activación, 222 µs, 216 µs y 17 488 solicitudes/s. Sin inferir aceleración ni coste de TLS o del control de rutas. La saturación por dominios recuperó las cuotas durante tres ciclos.
- NETOPEN02 y 03. Direcciones especiales, DNS mixto, dirección fijada y dos descargas TLS con nombres distintos sobre servidores de prueba locales. El analizador rechaza prefijos más específicos y tabla alternativa.
- NETOPEN04 a 06. Dos sesiones del mismo origen y de orígenes distintos, lectura y cancelación ajenas, cambio de generación, ESTANCO, archivo local, cierre y continuidad de la vecina. La identidad de la pestaña se conserva.
- NETOPEN07. Fetch y WSS simulados a dos nombres. Denegaciones en Fetch, WSS, descarga, MP4 y HLS, retirada de Net.

## Segunda tanda · 2027-01-01

- En `wasos-net/src/{lib,async_fetch,ws}.rs`, el perfil público resuelve nombres en el trabajador existente. Los literales conservan el rechazo inmediato. Un DNS mixto devuelve error al consultar la operación. Las plazas DNS por sesión y ejecutor siguen ocupadas hasta que vuelve el resolutor, incluso al retirar el identificador. No se interrumpe getaddrinfo en curso. NETOPEN05 retiene ambos DNS, cambia a ESTANCO y comprueba cero llamadas a los transportes tras liberarlos. NETOPEN04 cierra y reabre una pestaña del mismo origen con una petición previa pendiente.
- En Debian, `./dev --remote case wasos-https route::` y `sh scripts/red01-routes.sh RUTA_BINARIO_UNITARIO` con el binario de ese filtro. Siete ejecuciones de kernel_routes. Consulta de ambas familias con la salida real del builder, sin TCP. En un espacio de red aislado se añaden y retiran prefijos LAN globales y direcciones propias. Se comprueba el rechazo de la interfaz virtual y de una segunda tabla con gateway. Antes, IPv4 devolvió Some(3) en vez de None al usar la tabla 100. Se añadió RTM_F_LOOKUP_TABLE a FIB_MATCH y pasó el mismo caso. Se admite identificador de salto IPv6 en anuncios de router solo con interfaz y gateway explícitos. Las interfaces dummy no acreditan un túnel VPN real.

- Pasaron los 16 casos con el mismo comando del primer filtro RED01. En la misma ejecución las medianas sin activar fueron 239 µs, 230 µs y 18 097 solicitudes/s. Con el perfil público fueron 255 µs, 254 µs y 14 739 solicitudes/s. Dispersión inferior al 35 % en las seis series. Caudal un 18,6 % inferior al control contemporáneo y un 15,7 % inferior a la base previa. La tolerancia de dispersión no establece un presupuesto de regresión. Pendiente aislar el coste.
- En el mismo binario de net, `WASOS_RED01_RESOURCES=1 BINARIO --exact red01::netopen08_pressure --nocapture` pasó en proceso aislado. 24 ciclos de saturación, revocación y reapertura de red con transporte simulado. Cuatro descriptores al finalizar cada ciclo. RSS máximo de los ciclos 9–16 de 19 460 KiB y de los ciclos 17–24 de 19 464 KiB, dentro del margen de 1 MiB. No mide sockets de tráfico real.

## Pendiente

Validar tráfico IPv4 e IPv6 con dos servidores controlados, VPN efectiva, redirecciones y cambios de ruta durante conexiones. Faltan caída y expiración, recursos y MP4 multiorigen reales, comprobación del escritorio y coste con DNS/TLS. Los 16 casos no certifican por sí solos estos criterios. Mantener el ID abierto.

## Regresión · 2027-01-01

La puerta inicial detectó COVERAGE_MISMATCH al añadir la dependencia directa de libc al cliente HTTPS. `python3 scripts/sync-deps-advisories.py --live-osv` actualizó la cobertura sin cambios de versiones, con 261 registros Rust y 11 nativos, cero avisos. Pasó `python3 scripts/check-release-gate.py --quiet`. Después hubo Timeout en la creación inicial de búfer GPU. Pasaron `./dev --remote case wasos-app child_gpu_foreign_handle_attack --test abi_process --all-features` y la repetición completa de `./dev --remote gate` sin cambios de plazos. Pasaron navegador (13), procesos (59), navegación (3), publicación (13), multimedia (32), workspace con 20 retiradas y SDK (9). Se trasladaron 2,5 GiB de caché incremental antigua del builder a /mnt/wasos-tmp/red01-incremental.3FqA7Q para liberar espacio. Sin publicación.

## Resultado de la segunda tanda

Pasaron `python3 scripts/gen-ai-context.py`, su `--check` y `./dev --remote gate` tras corregir la tabla. Finalizada la puerta, se repitieron los casos exactos de coste y base en el mismo binario con orden público, control, control, público. Medianas de 16 098, 18 819, 18 420 y 16 960 solicitudes/s. La pérdida se reprodujo entre 7,9 % y 14,5 %. p99 del par de 239, 233, 226 y 233 µs. No atribuir el efecto a TLS ni extrapolar a streaming. Revisar la creación del permiso temporal, las reservas DNS y el trabajo que pasó al hilo de Fetch, manteniendo las garantías de cancelación. Sin activación ni cierre.

## Autorización directa y cancelación durante DNS

En `wasos-protocol/src/{net,ws}.rs` y `wasos-net/src/{lib,async_fetch,ws}.rs`, Fetch, WSS y recursos omiten el conjunto temporal de un destino. El DNS público diferido conserva el resolutor y la plaza de cuota sin copiar el origen. Rechaza respuestas vacías o con alguna dirección no pública antes de fijar el destino. La excepción de loopback sigue en la vía síncrona.

En Debian/Xeon pasaron la generación y comprobación de AI_CONTEXT y los 16 casos de `./dev --remote case wasos-app red01:: --test net --all-features -- --nocapture --test-threads=1`. En `netopen05_late` se retienen ambas resoluciones hasta pasar a ESTANCO, cerrar la pestaña o apagar el host. Al soltar DNS se rechazan los identificadores y se observan cero llamadas al transporte de prueba.

Medianas de cinco rondas simuladas del mismo binario. Control 17 539 solicitudes/s, p99 del par 232 µs y vecina 230 µs. Público 17 231 solicitudes/s, 237 µs y 234 µs. Diferencia de caudal −1,8 % con muestras solapadas. No demuestra equivalencia ni sustituye la línea base de la versión previa o el tráfico real.

Pasó la regresión completa con `./dev --remote gate` en Debian/Xeon. Continúan pendientes las verificaciones físicas, caída y expiración indicadas arriba.

## Campaña en laboratorio temporal Cloudflare · 2027-01-01

- Worker temporal `wasos-red-temp-9fce64e` desplegado en `lab/api/cdn/ws/video/stats.wasos.app`, verificado con `wasos_https` real + `add_https_system_roots()` desde Debian/Xeon y **eliminado** al finalizar (`530`/`522`). Producción `https://wasos.app/index.wasm` intacta (`HTTP/1.1 200`, `104336` B, SHA256 `ce94fd546e4d21ada91e1814e64cdc6288f07bdacbbf8f5b1e9027ee777c1496`).
- Resultados reales (`red_lab_runner`): loader `red-lab.wasm` (`16 864` B, fetch `175 ms`, `presented=true`), Fetch multiorigen (`api=118 ms`, `cdn=124 ms`, `stats=124 ms`) y WSS echo (`193 ms`), rechazo `LOCAL`/`ESTANCO`, aislamiento entre dos pestañas mismo origen y origen distinto, revocación en vuelo (`inflight=0`, vecina continúa), rotación de 12 ciclos (`rss_delta=+4 KiB`, `fd_delta=0`).
- `scripts/red01-routes.sh` (`unshare -Urn`) sobre `wasos_https-1c0d0144586700aa`: 7/7 `route::linux::kernel_routes` OK.
- Base preservada (`net-ec597bdab5c70651`): `netopen01_baseline` medianas `236 µs` p99 / `235 µs` vecina / `16 859 req/s`; `netopen08_cost` medianas `234 µs` / `232 µs` / `16 605 req/s` (−1,5 %).
- Nota: tras las reproducciones con auxiliar multimedia el runner cerró con `fds=6` frente a `4` iniciales (+2 FDs). Quedan pendientes VPN física real y comprobación visual en escritorio local.
