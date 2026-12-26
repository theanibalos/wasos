# Primer vídeo local en WasOS

**Objetivo** · El usuario abre una app Wasm local y ve y oye un MP4 H.264 + AAC dentro de su superficie. La misma interfaz permite a un blog y a un juego presentar el vídeo con diseños distintos. El [checklist M27](../ROADMAP_CHECKLIST.md) mantiene el orden y las pruebas. Este documento describe una propuesta, sin cerrar IDs.

**Dos pruebas distintas** · [LAB02](ENTREGAS.md#lab02) muestra vídeo raw de 64 × 64 con sonido desde el laboratorio local. [MED05A](ENTREGAS.md#med05a) es la primera reproducción directa de un MP4 sin servidor. [MED06](ENTREGAS.md#med06) permite elegirlo en el escritorio.

## Decisión propuesta para MED00

Probar un único servicio opcional `wasos-media` (21) con un ejecutable auxiliar nativo por plataforma. Empezar en Linux con las bibliotecas de FFmpeg. [libavformat](https://ffmpeg.org/libavformat.html) separa las pistas y [libavcodec](https://ffmpeg.org/libavcodec.html) decodifica los paquetes. El auxiliar adapta el audio al formato PCM de WasOS. Reservar la CLI de FFmpeg para preparar y comprobar muestras. Evitar lanzar comandos por frame o aceptar argumentos del guest.

GStreamer permite combinar [qtdemux](https://gstreamer.freedesktop.org/documentation/isomp4/qtdemux.html) con decodificadores y [appsink](https://gstreamer.freedesktop.org/documentation/app/appsink.html). Reconsiderarlo si una plataforma aporta una cadena de reproducción o aceleración útil. Mantener un solo backend inicial reduce la matriz de pruebas. WasOS ya dispone de reloj de audio y de presentación de texturas.

[IS03](evidence/IS03.md) aplazó el proveedor hasta medir insuficiencia de CPU en Wasm. MED00 debe comparar un decodificador Wasm equivalente bajo las cuotas vigentes si está disponible. Si se cambia el criterio por la necesidad de compartir codecs y simplificar la publicación, registrar expresamente esa decisión y su coste de distribución antes de implementar MED02. La demo raw y la prueba local con FFmpeg no demuestran insuficiencia de CPU de Wasm.

## Instalación y portabilidad

- En desarrollo, construir el auxiliar con las bibliotecas compatibles del sistema. En distribución, proponer un paquete opcional gestionado por el instalador de WasOS, seleccionable junto al navegador y actualizable por plataforma. Revisar versiones, licencias y redistribución antes de publicarlo.
- La app se publica una vez con su contenido. Pregunta por soporte del perfil concreto y recibe un error identificable si falta el servicio, falla su versión o el archivo es incompatible. Un blog sin vídeo sigue funcionando. La instalación siempre queda bajo control del usuario.
- En MPK01, probar el mismo módulo con y sin auxiliar instalado sin recompilar la app. Comprobar además retirada física del proveedor y que el ejecutable principal no enlaza los codecs. Separar ausencia de proveedor, formato no soportado y fallo de decodificación.
- El contrato interno queda detrás de una biblioteca reutilizable de reproducción. Para incorporar motores existentes harán falta adaptadores. La aplicación decide dónde dibujar y cómo controlar el vídeo. El primer ejemplo usa player y el segundo una malla 3D. Aplazar el exportador de motores y el catálogo de plugins.

## Camino de los datos

1. El host autoriza un único recurso de lectura. Para MED05A el operador elige una muestra controlada al iniciar el laboratorio. MED06 incorpora selección interactiva. El módulo recibe una referencia opaca sin acceso a la carpeta.
2. El auxiliar pide rangos acotados, incluido el índice al final del archivo. Denegar accesos externos del contenedor. El padre comprueba sesión, generación, límites y cancelación. Separar mensajes de control y buffers de datos. Limitar cola y devolver cada buffer al terminar.
3. Wasm solicita reproducción, pausa, posición, búsqueda y cierre mediante la API común. El host entrega PCM a wasos-audio y planos YUV a wasos-gpu. La app recibe una referencia de textura utilizable por su material. Evitar que el vídeo completo o cada frame tenga que pasar por la memoria lineal de la app.
4. Sincronizar la imagen por marcas de presentación con el reloj de muestras reproducidas. Al buscar, descartar resultados anteriores y vaciar audio pendiente. Al cerrar o revocar, detener el auxiliar asociado, soltar referencias y recuperar cuotas. Ver [seguridad por componente](../SECURITY.md#registro-por-componente).

## Comprobación exploratoria en el equipo local

FFmpeg n9.1 decodificó la muestra sintética completa fuera de WasOS. GStreamer 1.28.9 detectó appsrc, appsink, avdec_h264 y avdec_aac. La consulta de qtdemux devolvió ausencia. No se instaló software. Para reproducir la comprobación en un directorio temporal nuevo con Bash:

```bash
work=$(mktemp -d) || exit 1
cd "$work" || exit 1
ffmpeg -v error -f lavfi -i testsrc2=size=1280x720:rate=30 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 3 -c:v libx264 -threads:v 2 -preset ultrafast -pix_fmt yuv420p -c:a aac -ac 2 muestra.mp4
ffprobe -v error -show_entries stream=codec_name,width,height,nb_frames,duration,sample_rate,channels -of compact muestra.mp4
ffmpeg -v error -xerror -threads 2 -i muestra.mp4 -map 0:v -pix_fmt yuv420p -f rawvideo video.yuv -map 0:a -c:a pcm_f32le -f f32le audio.pcm
wc -c video.yuv audio.pcm
gst-inspect-1.0 qtdemux
```

La salida observada fue de 124 416 000 bytes de vídeo (90 fotogramas) y 1 152 000 bytes de audio (144 000 muestras por canal). Los archivos sin comprimir sirven solo para el control externo.

## Qué medir antes de prometer rendimiento

MED05A verifica reproducción visible y audible. Como comparación visual opcional, volver a abrir el MP4 del hámster (1280 × 720, 24 fps, H.264 y AAC) directamente, sin conversión previa. Comparar el mismo instante con el reproductor nativo a igual tamaño y verificar detalle, proporción 16:9, fluidez y sincronía. En LAB02 el usuario observó movimiento fluido y buen sonido, pero poca definición a 64 × 64. La prueba automática usa la muestra sintética de 720p30 y nunca requiere el archivo personal.

Para MED06 proponer una segunda muestra de 60 s a 720p30, con destellos y tonos sincronizados. Fijar antes de medir el equipo de referencia y los umbrales propuestos de menos de 1 % de frames perdidos, cero cortes de audio y desfase absoluto p95 inferior a 50 ms. Medir inicio, CPU, memoria máxima, bytes copiados y recuperación al cerrar. Comparar con el mismo backend nativo usando igual archivo, salida, hardware y modo de decodificación. Repetir con un archivo grande para comprobar memoria acotada. Evaluar memoria compartida y aceleración por hardware según el cuello de botella observado.
