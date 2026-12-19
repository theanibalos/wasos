# LAB02 · Player Media en el escritorio

19 de diciembre de 2026 · Linux local, FFmpeg n9.1, Nginx en 127.0.0.1:8080, GPU renderizada fuera de pantalla en las pruebas y ventana SDL en la demostración. El equipo dispone de Radeon Vega y GeForce GTX 1650 Mobile. No se identificó qué adaptador usó la ventana.

## Resultado observado

Antes del cambio, GET de /player.wasm.wasman devolvía 404 y el caso con WASOS_LAB_PLAYER=player montaba cero recursos en vez de uno. Tras publicar, la prueba de índice desplaza la cuadrícula, pulsa Player Media, valida el destino y abre el módulo. En cada parte se comprueba cambio de píxeles, recuento de audio hasta el final y liberación de recursos. La comprobación de la tarjeta es automatizada. La observación física corresponde a la URL directa de la primera parte.

El usuario confirmó imagen fluida, poca definición y sonido perfecto. PipeWire mostró una salida estéreo a 48 kHz. La ventana se cerró por el límite programado de 14 s (salida 124 de timeout) después de la primera parte de 11 s. El cierre programado de la demostración no interviene en las aserciones de las pruebas.

El original local H.264 de 1280 × 720 a 24 fps con AAC permanece intacto. A petición del usuario se preparó una copia WASAV01 a 64 × 64 y 25 fps con PCM. Son 1 036 imágenes y 1 989 120 pares de muestras en cuatro partes manuales de 11, 11, 11 y 8,44 s. La división respeta el límite acumulado de 4 MiB por generación. No hay reproducción directa de MP4, salto automático entre partes ni medición de calidad HD. Repetir la comparación en [MED05A](../VIDEO_LOCAL.md).

## Cambios y límites de confianza

- `crates/wasos-blocks/examples/player.rs` prepara una muestra reproducible o un archivo local de confianza. FFmpeg se ejecuta fuera de WasOS sin aislamiento. El módulo nunca recibe la ruta. Los derivados de `target/player-media/` quedan fuera de Git y son legibles a través del servicio local.
- `infra/docker-compose.yml`, `infra/nginx.conf` e `infra/test_lab.py` montan los derivados en solo lectura y verifican nombres permitidos, HTTP 200 y rangos 206. Las solicitudes de MP4, otros manifiestos, sufijos imprevistos y archivos privados devuelven 404. Se mantuvo activo el laboratorio preexistente.
- `crates/wasos-app/tests/player.rs` incluye el caso válido y la retirada del paquete en un servidor efímero. Ante la ausencia del paquete aparece el cuadro de error, sin envío GPU ni audio escrito. Tras cerrar quedan cero recursos de bloques y bytes reservados. AV03 cubre pausa, reanudación, corrupción y separación entre pestañas.
- Guía y seguimiento en [Desarrollo](../DESARROLLO.md#vídeo-de-laboratorio-lab02), [Entregas](../ENTREGAS.md#lab02), [Vídeo local](../VIDEO_LOCAL.md), [Seguridad](../../SECURITY.md) y [checklist](../../ROADMAP_CHECKLIST.md).

## Reproducción local

La primera orden sustituye los derivados. Usar la alternativa sintética de la guía si falta el MP4. En ese caso solo existe player.

```sh
cargo run --locked -p wasos-blocks --example player -- "$HOME/Videos/hamster.mp4"
./dev lab
docker compose -f infra/docker-compose.yml exec -T nginx nginx -t
./dev build
./dev case wasos-app lab_player_visible --test player --all-features
./dev case wasos-app lab_player_missing_resource --test player --all-features
./dev case wasos-app progressive_av_ --test player --all-features
for name in player player2 player3 player4; do
    WASOS_LAB_PLAYER="$name" ./dev case wasos-app lab_player_visible --test player --all-features
done
timeout 14s ./dev run http://localhost:8080/player.wasm
pactl list short sink-inputs
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev check
./dev gate
```

La consulta de PipeWire se hizo en paralelo con la ventana. Pasaron los cuatro casos del laboratorio, la configuración de Nginx, la compilación, ambos casos LAB02, los dos casos AV03, las cuatro ejecuciones sobre Nginx, el mapa y check. Persisten cuatro avisos de obsolescencia de rustls en wasos-https.

Comprobación independiente de la muestra de cinco segundos, sin reemplazar el vídeo local. Los tres archivos resultaron idénticos entre ejecuciones.

```sh
example="$PWD/target/debug/examples/player"
demo=$(mktemp -d)
( cd "$demo"; "$example"; sha256sum target/player-media/* > reference; "$example"; sha256sum -c reference )
```

## Regresión y relevo

`./dev gate` local terminó con código 0 y 240 ejecuciones Rust aprobadas, incluidas las 18 comprobaciones de retirada, sin fallos ni casos ignorados. LAB02 cerrado. Siguiente ID habilitado en una sesión nueva, OR01.
