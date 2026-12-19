# Revisión local de M25 y M26

19 de diciembre de 2026 · Revisión del árbol de trabajo sobre `ce13b4d`, incluidos IS03 y la tarjeta de player todavía sin confirmar en Git. También se revisó AV03 por su relación con el vídeo. No se atribuye autoría a partir del historial.

**Dictamen** · Conservar los cierres por sus propiedades originales. Los contratos, las cuotas y las pruebas de retirada justifican reutilizar las piezas. La cobertura llega sobre todo al servicio o al host de prueba. El [checklist](../ROADMAP_CHECKLIST.md) separa ahora el primer MP4 visible, la experiencia del usuario y el endurecimiento posterior.

## Hallazgos por prioridad

| Prioridad | Observación y efecto | Seguimiento |
|---|---|---|
| Alta | [browser.rs](../crates/wasos-app/src/host/browser.rs) 92–101 y [desktop.rs](../crates/wasos-app/src/desktop.rs) 90–103 crean la nueva instancia antes de confirmar la navegación. [host/abi.rs](../crates/wasos-app/src/host/abi.rs) 124 toma el vínculo vigente. Es un riesgo de permisos heredados durante init que requiere reproducción. No se demostró acceso indebido en esta revisión. | OR01, antes de añadir vídeo. |
| Alta | [desktop.rs](../crates/wasos-app/src/desktop.rs) 674–686 devuelve fallo del ejecutable completo al fallar un frame. IS01 comprueba recuperación del gestor y pestañas vecinas en el host de pruebas. El bucle SDL todavía sale. | UI00, antes de probar recuperación de la app multimedia. |
| Alta antes de activar hijos por defecto | [abi_child.rs](../crates/wasos-worker/src/abi_child.rs) 520–535 escribe la petición completa antes de iniciar la espera con plazo. El cierre también escribe. La prueba de caída de IS01 no cubre un lector bloqueado. | IPC02. Incluir escritura en el plazo del auxiliar de MED02 desde el principio. |
| Media | [Índice](../examples/index/main.rs) ofrece player. [Nginx](../infra/nginx.conf) solo sirve archivos Wasm y www carece del manifiesto y del vídeo. [Player](../examples/player/main.rs) 386–411 presenta un color sólido si falta el recurso. [AV03](../crates/wasos-app/tests/player.rs) fabrica un servidor y datos propios y comprueba precisamente esa salida alternativa. | MED05A para la muestra local y LAB02 para el índice. |
| Media | [desktop.rs](../crates/wasos-app/src/desktop.rs) 354–410 y 618–650 conserva una sola solicitud de cierre por lote. Dos cierres distintos en el mismo lote pueden perder el primero. [TB01](../crates/wasos-app/tests/display.rs) 285–400 opera sobre Host, sin ejecutar esa cola SDL. | TB02. |
| Media | [desktop.rs](../crates/wasos-app/src/desktop.rs) 657–659 solo consulta al planificador para la activa con `true`. La pausa funciona al omitir las otras. [IS02](../crates/wasos-app/tests/input.rs) 277–401 comprueba throttle en un planificador separado e inyecta eventos de mando. No prueba throttle en la ventana ni hardware. | BG01 y OS05. |
| Media | [IS03](../crates/wasos-protocol/src/media.rs) 248–268 devuelve metadatos de un paquete. [StubMediaBridge](../crates/wasos-protocol/tests/media.rs) fabrica la salida. Es una base válida para límites y tipos. Faltan buffers, formato de audio y la posibilidad de recibir cero o varios frames por paquete y de vaciar el decodificador al terminar. | MED01 y MED02–05A. |
| Portabilidad de pruebas | [abi_process.rs](../crates/wasos-app/tests/abi_process.rs) 259 y [process.rs](../crates/wasos-app/tests/process.rs) 195 suponen un único filtro seccomp. En esta sesión el entorno ya tenía uno y el hijo mostró dos. Solo se reprodujo en abi_process. | LX00. Exigir el incremento exacto sobre los filtros heredados y conservar las comprobaciones de aislamiento. |

## Piezas que reutilizar

- ST01 verifica persistencia y cuotas por origen. Faltan imports y configuración persistente del escritorio (KV01–02).
- ST02 y ST03 validan permisos, gestos y foco. El selector usa elecciones en cola y el portapapeles guarda texto en el proceso. Las conexiones al SO siguen en OS01–04. El servicio de archivos lee el archivo completo bajo un límite predeterminado de 1 MiB. FSR01 debe leer rangos sin aumentar ese límite por operación.
- IS01 aporta procesos separados y recuperación probada desde Host. El adaptador de proceso omite los puentes opcionales. Mantener el modo actual de laboratorio hasta BR01–08 y UI01–02.
- AV03 verifica colores, reloj PCM, pausa y limpieza en GPU fuera de pantalla. Conservarlo como regresión independiente de MP4.

## Reproducción de la revisión

Destino local, 25 casos distintos con resultado satisfactorio al menos una vez. No sumar los filtros repetidos ni los subprocesos supervisados. No se ejecutó la puerta acumulativa, no se verificó hardware interactivo ni se cerró un ID. Persisten los cuatro avisos de rustls en wasos-https.

```sh
./dev case wasos-protocol media_ --test media
./dev case wasos-protocol background_ --test input
./dev case wasos-protocol malformed_background_ --test input
./dev case wasos-app desktop_tab_ --test display --all-features
./dev case wasos-app background_ --test input --all-features
./dev case wasos-app abi_process_ --test abi_process --all-features
./dev case wasos-app wasm_fs_ --test fs_abi --all-features
./dev case wasos-app wasm_ --test input_ime_clipboard --all-features
./dev case wasos-app storage_ --test storage --all-features
./dev case wasos-display display_tab_controls --test display
./dev case wasos-storage storage_ --test storage
./dev case wasos-protocol protocol_ --test structure
./dev case wasos-app progressive_av_ --test player --all-features
python3 scripts/gen-ai-context.py --check
```

Dentro del sandbox de Codex, el filtro abi_process_ dio un aprobado y un fallo en `abi_process_interactive_and_isolation` al comparar 2 con 1. Se repitieron ambos casos en este mismo equipo fuera del sandbox de Codex, conservando el confinamiento propio de WasOS. Pasaron 2/2 en cada configuración.

```sh
./dev case wasos-app abi_process_ --test abi_process --features abi,shell,surface,input
./dev case wasos-app abi_process_ --test abi_process --all-features
```
