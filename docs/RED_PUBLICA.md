# Red pública multiorigen

[Checklist activo](../ROADMAP_CHECKLIST.md) · [Seguridad](../SECURITY.md#registro-por-componente) · [Arquitectura](../ARCHITECTURE.md) · [Checklist del laboratorio](LAB_RED.md)

Tras THR02, trabajar RED01 completo. RED02 y RED03 son opcionales e independientes entre sí. Cada bloque es un único ID de ejecución, evidencia y cierre. Las claves de las tablas identifican criterios y pruebas internas. Avanzar de corrido entre ellas, sin paradas, compilaciones, mediciones ni puertas por fila. Mantener el comportamiento vigente en distribución hasta verificar RED01.

| ID | Alcance | Filtro común de módulo | Casos esperados |
|---|---|---|---:|
| RED01 | NETOPEN01–08 | `red01::` | 16 |
| RED02 | NETSTAT01, NETUI01, NETBLOCK01, NETLIMIT01 | `red02::` | 8 |
| RED03 | STREAM01–05 | `red03::` | 10 |

## Contrato de navegación pública

Una aplicación con origen verificado y RED OK puede consultar varios orígenes HTTPS públicos y recibir sus respuestas mediante las operaciones ya autorizadas, sin confirmar cada dominio. Una petición a B desde A no convierte la pestaña en B. Conservar la confirmación de navegación del host, la identidad visible, la integridad de recursos, los límites y los errores de la ABI vigente. Un archivo local no adquiere autoridad por abrirse. LOCAL mantiene solo loopback y ESTANCO corta incluso DNS. Mantener la exclusión entre Internet y servidores locales.

El host decide por sesión, instancia, generación y modo. El proveedor valida y fija el destino efectivo. El guest no elige IP resuelta, interfaz ni credenciales del host. No otorgar acceso al estado de otras pestañas, a sus puentes locales ni a sus permisos. Un cambio de foco no transfiere autoridad. Mantener cuotas por operación, sesión y globales aunque se roten dominios.

**Riesgo residual.** Una app con Internet puede enviar a terceros datos que ya conoce, incluso en una URL. Revisar la combinación con archivos y portapapeles en la interfaz de permisos. Un servidor público puede correlacionar solicitudes o reenviarlas. El aislamiento local no impide que dos apps intercambien datos voluntariamente mediante un servidor externo. El panel solo describe conexiones observables por WasOS.

## Fichas obligatorias

Cada fila indica dos casos del módulo red01 en wasos-app. Comprobar la observación en el transporte y en la pestaña, además del resultado de la API.

| Criterio | Caso válido | Caso adversarial y criterio de rechazo |
|---|---|---|
| NETOPEN01 | `netopen01_baseline` repite una carga idéntica en la versión previa | `netopen01_noise` descarta comparaciones con muestras incompletas o dispersión superior a la tolerancia fijada |
| NETOPEN02 | `netopen02_public` acepta rutas públicas IPv4 e IPv6 | `netopen02_internal` cero conexiones a loopback, direcciones propias, LAN, enlace local, reservadas, IPv4 encapsulada, prefijos internos y rutas privadas de VPN, incluso con IPv6 global en la LAN. Si no se distingue el destino, denegar |
| NETOPEN03 | `netopen03_pinned` comprueba IP fijada y TLS del nombre original | `netopen03_rebind` rechaza DNS mixto, cambio de ruta hacia red interna y redirección privada sin contactar destino. Revalidar al reconectar y antes de reutilizar conexiones tras cambios de red. Mantener rechazados los saltos no soportados |
| NETOPEN04 | `netopen04_parallel` dos pestañas del mismo origen y luego de orígenes distintos reciben solo sus respuestas | `netopen04_foreign` impide leer, cancelar o reutilizar solicitudes, canales, buffers, credenciales y permisos ajenos, también al reciclar la pestaña |
| NETOPEN05 | `netopen05_revoke` otra sesión sigue recibiendo datos al cerrar la primera | `netopen05_late` al navegar, revocar, expirar, caer o retirar proveedor, liberar sockets y cuotas, impedir callbacks tardíos y reconexión. Cambiar a ESTANCO durante DNS y durante transferencia |
| NETOPEN06 | `netopen06_origins` A consulta B y C por HTTPS sin diálogos, conserva A y lee las respuestas permitidas | `netopen06_authority` B no recibe cookies, tokens ni autorización ambiental de A. Rechazar autoridad implícita de archivos locales y salidas públicas desde LOCAL o ESTANCO |
| NETOPEN07 | `netopen07_transports` comprobar fetch, WSS, recursos, descargas y MP4 por rangos contra dos orígenes controlados | `netopen07_bypass` repetir denegaciones internas por cada vía, incluida carga del escritorio. Sin transporte alternativo al retirar proveedor. Decodificador sin red. Conservar comprobaciones de integridad y HLS desactivado |
| NETOPEN08 | `netopen08_cost` comparar con NETOPEN01 y reproducir carga multiorigen real | `netopen08_pressure` saturar cuotas rotando orígenes, cerrar y reabrir. La vecina progresa, se recuperan descriptores y memoria sin crecimiento acumulativo |

Revisar contratos en `wasos-protocol/src/{net,https,ws}.rs`, proveedores Net/HTTPS, ensamblaje y autoridad en `wasos-app/src/{host,wiring,desktop}`. Partir de [RH04](evidence/RH04.md), [MEDURL01](evidence/MEDURL01.md) y [AIR02](evidence/AIR02.md). Verificar sus garantías antes de cambiar la restricción de origen. Actualizar pruebas, SDK y registro de Red y Media cuando cambie el comportamiento. Mantener las denegaciones de sesiones sin autoridad.

## Coste y criterio de retirada

Guardar una base al iniciar el bloque y comparar una vez al final. Reutilizar el binario previo verificado cuando coincidan revisión, perfil, features y equipo. Conservar ambos binarios para repetir solo la carga si hay ruido, sin recompilar. Fijar tolerancias antes de comparar según la variación de la base. Usar iguales bytes, solicitudes, concurrencia y estado de caché.

- RED01 mide latencia p99, caudal y progreso de otra pestaña con carga equivalente. Separar el coste adicional de DNS/TLS de varios orígenes. Verificar liberación de memoria y descriptores al cierre.
- RED02 compara CPU en reposo, RAM y caudal con panel cerrado y abierto en la misma ejecución.
- RED03 compara arranque, tiempo de frame p99 y memoria con el mismo MP4. Comprobar estabilidad del búfer en directo.

Ampliar el diagnóstico solo ante una regresión o una comparación inconcluyente. Sin muestras suficientes, dejar abierto. Si empeora una métrica fuera de tolerancia, aislar la causa y repetir. Retirar la parte opcional responsable y volver a medir. Si afecta a una defensa obligatoria, optimizarla y mantener bloqueada la entrega hasta cumplir ambos criterios. Nunca relajar el aislamiento para ganar velocidad.

## Fichas opcionales

Tras RED01. Evitar sondeos en reposo, registros por paquete y repintado continuo con el panel cerrado. Los extras de visualización, gráficas, vista global, filtros por dominio, límites de velocidad, subtítulos, selección de calidad y reconexión automática quedan diferidos hasta justificar su coste por separado.

| Criterio y dependencia adicional | Caso válido | Caso adversarial |
|---|---|---|
| NETSTAT01 | `netstat01_totals` origen, proveedor, solicitudes, conexiones, bytes por sentido y denegaciones por pestaña | `netstat01_bound` fijar máximos por sesión y global, agrupar excedente, cero persistencia o URL completa, borrar al cerrar o navegar |
| NETUI01 tras NETSTAT01 | `netui01_panel` lista nativa de orígenes, consumo y motivo de rechazo, limpieza manual | `netui01_private` guest sin acceso a datos ni eventos del panel, sin contenido, secretos o consultas |
| NETBLOCK01 tras NETUI01 | `netblock01_toggle` bloqueo voluntario por esquema, host y puerto normalizados, revocable en RAM | `netblock01_active` cortar conexiones y reintentos de ese origen en todas las vías de la pestaña. Limpiar estadísticas no levanta bloqueos. Otra pestaña sigue funcionando |
| NETLIMIT01 tras NETSTAT01 | `netlimit01_notice` aviso opcional al alcanzar umbral | `netlimit01_repeat` sin tormenta de avisos ni pausas del vídeo |
| STREAM01 | `stream01_remote` player abre MP4 de otro origen y permite saltos | `stream01_stop` revocar durante un salto cancela rangos y libera el decodificador |
| STREAM02 | `stream02_parse` analizar lista controlada sin E/S | `stream02_limits` rechazar ciclos y excesos de bytes, entradas o profundidad antes de reservar |
| STREAM03 tras STREAM02 | `stream03_segments` host autoriza cada segmento y variante | `stream03_private` rechazar referencia interna y tipos no admitidos, incluidas claves externas sin soporte |
| STREAM04 tras STREAM01 y STREAM03 | `stream04_vod` reproducir lista finita hasta el final | `stream04_corrupt` segmento inválido no afecta a la sesión vecina |
| STREAM05 tras STREAM04 | `stream05_live` renovar ventana con búfer circular | `stream05_cancel` lista detenida o revocada no genera reintentos ilimitados ni retiene recursos |

## Una validación por bloque

Agrupar los casos en un módulo del mismo binario de integración por bloque. Mantener destino, perfil, features y caché de Cargo. Regenerar y comprobar AI_CONTEXT al terminar los cambios que lo requieran. Ejecutar solo la línea del bloque activo, seguida de una única puerta sobre la misma revisión.

```sh
./dev --remote case wasos-app red01:: --test net --all-features
./dev --remote case wasos-app red02:: --test net --all-features
./dev --remote case wasos-app red03:: --test media --all-features -- --test-threads=1
```

Contrastar todos los nombres de la tabla con la salida. Un filtro con un único acierto puede ocultar casos ausentes. Si falta alguno, se ignora, falla o no se acredita el aislamiento, dejar abierto. Ejecutar `./dev --remote gate` una vez para el bloque completo. Repetir la validación afectada si cambia la revisión. Usar muestras controladas. Para proveedores opcionales verificar también `crates/wasos-app/tests/removal.rs` y arranque sin la feature. Escritorio y Nginx locales según el [manual](DESARROLLO.md). Probar conexiones reales en laboratorio autorizado y rutas internas en redes de prueba aisladas. Registrar entorno, límites, comandos, resultados, riesgos y relevo en `docs/evidence/ID.md` y enlazar desde la fila al verificarla.
