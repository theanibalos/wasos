# MEDURL01 · Streaming con la autoridad de la pestaña

Revisión de los cambios pendientes de WasTube, 2026-12-31. Entorno Debian 13, Xeon, Rust 1.99.1. Solo muestras controladas.

## Propiedad

Una aplicación puede reproducir un MP4 por rangos del mismo origen verificado. El host rechaza la apertura sin navegación, con otro origen o en ESTANCO antes de resolver el nombre. LOCAL solo acepta HTTP de loopback del mismo origen. Una navegación, cambio de modo, cierre o retirada invalida la reproducción. El auxiliar recibe bytes y carece de acceso a la red.

La versión revisada creaba un cliente HTTPS ajeno al host. El cambio usa el proveedor instalado, valida todas las IP resueltas y fija el destino. Un hilo por fuente atiende sondeo, lecturas, decodificación y saltos. Solo puede adelantar un lote con crédito de las colas. La caché conserva hasta 32 bloques de 256 KiB. La reserva precede a la creación del hilo y comparte los límites de decodificadores con archivos e imágenes, dos por sesión y cuatro en total por defecto. Los límites de respuesta de Fetch y HTTPS siguen en 256 KiB y 1 MiB.

## Código y pruebas

- `crates/wasos-app/src/host/media/`, `host/{abi,net,nav,https}.rs`, `wiring/`, `wasos-https/src/ranges.rs`, `wasos-worker/src/abi*`, `wasos-protocol/src/media/abi.rs` y `sdk/wasos-sdk` cubren el contrato y el transporte.
- `wasos-media/src/` y `helper/wasos_media_helper.c` aíslan los códecs. Las imágenes se consultan en frames sucesivos. El auxiliar comprueba el tamaño antes de arrancar la descompresión JPEG y el transporte vuelve a validar la salida.
- `./dev --remote case wasos-app stream_ --lib --all-features` comprueba `stream_same_origin` y `stream_rejects_egress_and_cross_origin`.
- `./dev --remote case wasos-app stream_ --test media --all-features -- --test-threads=1` ejecuta `stream_airgap_before_dns_and_revocation`, `stream_images_pending_and_limits` y `stream_real_mp4_seek_and_revoke`. El servidor bloqueado observa el cierre de la conexión al activar ESTANCO. JPEG y WebP reales de 64×64 producen 16 384 bytes y fallan con un ancho máximo de 32. El MP4 sin audio mostró cuatro frames en cola y ninguno presentado antes de anclar el reloj al primer PTS. Tras corregirlo se presentan frames antes y después del salto y se libera la VRAM.
- `./dev --remote case wasos-app remove_media --test removal --all-features` retiró el proveedor físicamente. El filtro `hls` solo prueba el analizador de listas. HLS sigue desactivado.
- `./dev --remote case wasos-display ux12_ --test ux_suite` verifica la tarjeta y el foco. El panel de seguridad deja de aceptar clics ocultos. `scripts/wasos-init.py` conserva la copia anterior del SDK con `--force` y rechaza colisiones de licencias. Se verificaron ambos comportamientos en un directorio temporal de Debian.
- `python3 scripts/sync-deps-advisories.py --live-osv` incluyó libswscale, libjpeg y libwebp. La consulta del proyecto no devolvió avisos aplicables.
- En el proyecto hermano WasTube se ejecutaron `./build.sh`, `python3 -m unittest -q` y `wasos-desktop --check wastube.wasm --frames 5`. El host vinculó el módulo al origen de prueba del puente y lo ejecutó con el hijo ABI. Con el puente Python en loopback y una muestra H.264 de FFmpeg en caché se observaron una respuesta 200 de preparación, dos 206 y cuatro fotogramas presentados sin descartes. ESTANCO dejó cero reproducciones.

- El filtro `stream_workers` de `wasos-media --lib` comprobó saturación por sesión, límite global y reutilización al liberar la reserva. El filtro `gpu_menu_sdl_clicks` de `wasos-display --lib` verificó que el menú oculto no acepta clics y que SDL limita la textura a 368×92 en una ventana de 1920×1080.
- En Debian se construyó la imagen Docker del puente y pasaron los tres casos de `test_bridge.py` sin acceso a red externa. En una segunda prueba se simularon búsqueda y miniatura en loopback, con un resultado precargado y eventos de teclado y ratón en el WASM. El puente respondió a preparación y rangos reales. Se presentaron 30 frames sin descartes en cada muestra de FFmpeg (128×72, H.264/AAC, H.264 de 10 bits/AAC y WebM VP9/Opus) y se comprobó la copia de PCM con vaciado simulado del anillo.

## Límites y relevo

El cierre descarta resultados tardíos. Una resolución DNS del sistema o una conexión en curso puede terminar después de la revocación y conserva su cuota hasta salir. El puente externo tiene acceso propio a Internet y puede terminar una descarga ya iniciada. Quedan fuera de la prueba el servicio público, el contenedor en producción, la reproducción física y la evaluación audiovisual prolongada. La prueba de arranque de cinco frames no mide el rendimiento sostenido de vídeo.

## Cierre

Pasaron `python3 scripts/gen-ai-context.py --check`, `./dev --remote release` y la ejecución final de `./dev --remote gate` con salida 0. La puerta incluyó 13 casos de navegador, 57 de ABI en proceso hijo, 3 de navegación, 13 de publicación, 18 de multimedia, los 20 de retirada, la regresión del workspace y 8 del SDK. No hubo casos ignorados. La primera ejecución parcial se sustituyó al cambiar el renderizado y el crédito de vídeo. El WASM final de 42 981 bytes superó `--check` con la versión optimizada en Debian.
