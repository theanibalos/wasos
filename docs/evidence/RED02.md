# RED02 · Panel y control temporal

En curso por indicación del usuario, en paralelo a la validación física pendiente de RED01. Sólo en el perfil público de laboratorio. Sin cambios en la activación del escritorio distribuido.

## Propiedad y alcance

- `wasos-protocol/src/{net,display}.rs`, `wasos-net/src/{activity,lib,async_fetch,ws}.rs`. El host consulta una instantánea en RAM. Hasta 64 sesiones registradas, 64 orígenes por sesión y una fila agregada por sesión. Al superar el máximo de sesiones no se abre otro panel. La contabilidad de operaciones activas usa las cuotas de los ejecutores. Las claves contienen esquema, nombre normalizado y puerto explícito. No guardar consultas, contenido, cabeceras ni motivos de error remotos.
- `wasos-app/src/{host,wiring}/{net,blocks}.rs`, host HTTPS, browser, media y `wasos-blocks/src/async_reader.rs`. Bloquear un origen observado cancela identificadores de Fetch o WSS del titular, retira recursos HTTPS asociados y revoca lectores y reproducciones remotas coincidentes. El bloqueo se comprueba también en cada salto del proveedor Net. Borrar estadísticas conserva las reglas. Navegar o cerrar retira el registro. Sin nuevos imports del guest.
- `wasos-app/src/desktop/{network_menu,modals,mod}.rs`, `wasos-display/src/{overlay,sdl,sdl/events}.rs`. Seguridad → Red. Se muestran tres orígenes por página en una instantánea manual vinculada a sesión y generación. El aviso opcional de 1 GiB se dispara al cruzar el umbral y no actúa sobre el reproductor. El menú no añade temporizadores.
- La cifra representa bytes de aplicación. Se contabilizan cuerpos aceptados de Fetch, respuestas entregadas, mensajes WSS y descargas HTTPS del host. Los canales cuentan aperturas aceptadas, sin garantizar el handshake. En recursos y MP4 se registra la apertura, falta contar los bytes por rangos. No usar como contador de facturación.

## Verificación y relevo

Casos en `crates/wasos-app/tests/net/red02.rs` y `crates/wasos-display/tests/ux_suite.rs`. Usan los transportes de laboratorio de RED01. Queda verificar el escritorio físico, la exclusión de eventos con un guest en ejecución, el corte durante transferencias reales, las rutas de navegación del escritorio y la comparación conjunta de CPU en reposo, RAM y caudal con panel abierto y cerrado. Falta distinguir proveedores HTTPS en la vista, ampliar los motivos de rechazo y comprobar el máximo global. Sin cierre ni activación.

## Regresión en Debian/Xeon

Pasaron `python3 scripts/gen-ai-context.py` y su `--check`. Con `./dev --remote` se ejecutaron los siguientes filtros.

- `case wasos-app red02:: --test net --all-features -- --test-threads=1` pasó 8/8. NETSTAT01 totales y rotación de 68 destinos, NETUI01 limpieza y consulta privada sin secretos, NETBLOCK01 normalización y cancelación selectiva con progreso de otra pestaña, NETLIMIT01 cruce de umbral sin avisos repetidos. Verificados rechazos de nuevas aperturas MP4 y HTTPS en el origen bloqueado.
- `case wasos-display ux11_ --test ux_suite --all-features` pasó 2/2, incluidos botón Red y selección de fila.
- `case wasos-app red01:: --test net --all-features -- --nocapture --test-threads=1` pasó 16/16. En la primera tanda 18 260 frente a 16 113 solicitudes/s. Se omitieron consultas al registro durante sondeos pendientes y cargos de cuerpos vacíos. En la última tanda control 16 893 frente a público 16 486 solicitudes/s (−2,4 %), p99 del par 235 µs en ambos. El control también varió. Es carga simulada del mismo binario y no aísla el coste de la interfaz.
- El primer `gate` encontró el enlace del checklist antes de que se sincronizara la evidencia. Se añadió el documento y se relanzó toda la puerta.
- Pasó la repetición completa de `./dev --remote gate`, incluidos los enlaces de documentación, la retirada de proveedores y el SDK. El bloque sigue abierto para la validación conjunta.

## Campaña en laboratorio temporal Cloudflare · 2027-01-01

- En `red_lab_runner` contra los orígenes reales `*.wasos.app`, `network_panel` registró `api`, `cdn` y `stats` (`pre_origins=5`). Bloquear `https://stats.wasos.app:443` y limpiar estadísticas conservó el bloqueo (`BlockedDestination`), la vecina siguió respondiendo `200`, y desbloquear restauró `200 stats`. Sin avisos espurios.
- Durante la prueba HLS cruzada, `network_panel` contabilizó `https://cdn.wasos.app:443` (1 petición, 76 B) y `https://video.wasos.app:443` (3 peticiones, 131 995 B). Pendiente inspección visual del panel en escritorio SDL local.
