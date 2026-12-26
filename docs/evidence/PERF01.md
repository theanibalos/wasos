# PERF01 · Reposo del escritorio tras presentar una página estática

## Contrato y alcance

En el escritorio SDL, una pestaña sin instancia o con error puede esperar después de dibujar. El índice y el blog solicitan el mismo tratamiento con esta exportación opcional.

```rust
#[unsafe(no_mangle)]
pub extern "C" fn wasos_on_demand() {}
```

El primer frame se ejecuta normalmente. Los frames siguientes dependen de eventos de ventana o entrada. Cada aplicación sigue gestionando su dibujo y estado. Un cambio de destino reinicia la decisión. Los módulos anteriores conservan la ejecución periódica. El marcador no añade imports, llamadas, permisos ni campos al IPC.

- `crates/wasos-protocol/src/abi.rs` define la marca y el indicador del informe interno. Se actualizan los ejemplos en `crates/wasos-protocol/tests/abi.rs`.
- `crates/wasos-worker/src/{abi,abi_child}.rs` verifican la función de firma vacía sin ejecutarla. Solo se acepta si todos los imports son `surface_present`, `input_poll` o `nav_request`. Cualquier otra dependencia, incluido el reloj, mantiene el comportamiento periódico. El padre obtiene el indicador del módulo validado y lo liga a la instancia. Se mantienen los límites de memoria y fuel.
- `crates/wasos-app/src/desktop.rs` decide después de presentar. Evita esperar cuando hay selector nativo, audio pendiente, reproducción o envío GPU. `crates/wasos-display/src/sdl.rs` espera hasta 250 ms por llamada. Cada vencimiento normal vuelve a esperar sin ejecutar el módulo, copiar píxeles o presentar. Si SDL falla antes del plazo se reintenta por la ruta normal con pausa. El primer evento pasa al mismo traductor que el resto. Cierre, entrada, exposición y redimensionado interrumpen la espera.
- `examples/{index,blog}/main.rs` y `www/{index,blog}.wasm` habilitan el modo. Los cambios de OS02 ya presentes en el árbol se conservan. Se actualizan el mapa, el checklist, la ficha y el registro de riesgos.

## Verificación local

Linux con SDL3 y Nginx en el equipo del escritorio. Las pruebas de PERF01 requieren el mismo destino para el binario, el proveedor y la medición. La primera ejecución con el contrato nuevo y el índice anterior falló en `first.on_demand`. El primer ensayo con espera SDL sin recoger el evento obtuvo una cola sin Quit. Se corrigió entregando el evento recibido directamente al traductor.

```sh
./dev --local wasm
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --local case wasos-app desktop_idle_wakeup --lib --all-features
./dev --local case wasos-worker idle_marker_attack --lib
./dev --local case wasos-display idle_preserves_quit --lib
./dev --local case wasos-app idle_process_instance_scope --test abi_process --all-features
./dev --local case wasos-worker index_ --lib
./dev --local case wasos-app desktop_ --test display --all-features
./dev --local case wasos-app desktop_ --test gpu --all-features
./dev --local case wasos-app lab_player_ --test player --all-features
./dev --local case wasos-app desktop_audio_ --test audio --all-features
curl -fsS localhost:8080/index.wasm | cmp - www/index.wasm
curl -fsS localhost:8080/blog.wasm | cmp - www/blog.wasm
```

Pasaron los cuatro casos específicos y las 14 pruebas adicionales de índice, pantalla, GPU, reproducción y audio. El índice presentó primero a 800 × 540, omitió el dibujo sin cambios y procesó un Resize a 640 × 480. SDL recibió un cierre exactamente una vez tras un timeout en el controlador dummy. La prueba de proceso en `crates/wasos-app/tests/abi_process.rs` destruyó y sustituyó la instancia sin transmitir su marca ni dejar hijos.

La marca con cuerpo `unreachable` no se ejecutó. La firma incorrecta y la dependencia del reloj impidieron activar el reposo. El bucle infinito con marca válida terminó en `OutOfFuel`. El filtrado de eventos y la validación del propietario siguen siendo los de la ruta habitual.

## Medición de CPU

Compilación local de todas las features en una copia de trabajo aislada con los mismos crates. La copia de `scripts/build-workflow.sh` usa `cargo build --release --locked -p wasos-app --all-features` y recoge el ejecutable de release. El script del árbol principal conserva el perfil de desarrollo.

```sh
(cd target/idx-probe && ./dev --local build)
cp target/idx-probe/target/wasos-desktop target/perf01/wasos-desktop
python3 -u target/perf01/medir.py
```

En la misma máquina, cuatro ventanas sucesivas, tres segundos iniciales y cinco intervalos de dos segundos. Porcentajes del tiempo de CPU del proceso respecto a un núcleo. El binario anterior y el nuevo cargaron exactamente el mismo índice desde Nginx.

| Caso | Muestras (%) | Mediana (%) |
|---|---|---:|
| Índice anterior al cambio de host | 18,146 / 21,929 / 21,551 / 20,336 / 21,617 | 21,551 |
| Índice integrado | 0,864 / 0,890 / 0,854 / 0,863 / 0,865 | 0,864 |
| Blog integrado | 1,041 / 0,994 / 0,961 / 1,954 / 1,122 | 1,041 |
| Paddle continuo | 9,572 / 13,238 / 8,169 / 9,764 / 9,922 | 9,764 |

Es una medición corta con la regresión compilándose en paralelo. No estima energía ni establece una cuota universal. El modo bajo demanda se limita a contenido que no requiere temporizadores o trabajo asíncrono. No se habilita mediante la URL ni por inferencia de un frame sin cambios. Mantener los módulos de terceros fuera del laboratorio hasta completar el aislamiento previsto.

En la copia temporal, `(cd target/idx-probe && ./dev --local case wasos-worker perf01_demos --release --test perf01 -- --nocapture)` comprobó las tres demos a 800 × 540 y 1024 × 768. Se instanció cada una en AbiManager y se solicitaron dos frames sin entrada con dt de 16 ms. En ambas resoluciones, índice y blog devolvieron una presentación y después ninguna, con la marca habilitada. Paddle devolvió imágenes distintas consecutivas sin la marca. Las dos exportaciones añadieron 25 bytes por módulo.

## Regresión y relevo

`./dev --local gate` finalizó con código 0 en el equipo local fuera del sandbox adicional de Codex. Los resúmenes de Cargo sumaron 251 aprobaciones y cero ignoradas. Pasaron las 19 comprobaciones de retirada, incluidas ABI, worker y display (637,03 s para el bloque). Se verificaron también `git diff --check` y el mapa. El binario medido se copió por sustitución atómica a `target/wasos-desktop` para `./dev run`, conservando el anterior en `target/perf01/desktop-anterior`. La siguiente compilación normal vuelve a usar el perfil dev. Continúa OS02 con sus cambios previos, sin cerrar su validación física.
