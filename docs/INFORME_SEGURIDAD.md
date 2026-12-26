# WasOS · Segunda auditoría interna de controles de seguridad

**26 de diciembre de 2026 · Perfil `linux-x86_64-third-party-v1` · Debian/Xeon**

**Dictamen.** Los dos hallazgos del [informe anterior](INFORME_SEGURIDAD-previo.md) cumplen sus criterios de cierre. También se recuperó la prueba de autorización de gestos. Esta revisión no confirmó otros fallos de seguridad en los controles examinados.

| Control | Resultado actual | Evidencia decisiva |
|---|---|---|
| IS-01 · Dependencias | Cerrado para el inventario revisado | El auditor y REL01 bloquean la base de prueba sin cobertura y el aviso aplicable. La base actual coincide con el inventario. |
| IS-02 · Presupuesto del escritorio | Cerrado en las dos rutas afectadas | Con 512 MiB contabilizados y sin víctimas elegibles, ambas solicitudes fallaron antes de invocar al cargador. El perfil de la sesión permaneció intacto. |
| IPC04 · Gestos | Cobertura recuperada | El doble de prueba arranca, las aserciones se ejecutan y la puerta acumulativa incluye el caso con todas las funciones. |

## IS-01 · Qué acredita el resultado limpio

El [auditor](../scripts/audit-deps.py#L149) valida los metadatos de las fuentes, la huella de `Cargo.lock` y la cobertura declarada. Con la fecha fijada al 26 de diciembre, la base tenía cero días de antigüedad. La auditoría devolvió `OK` con cero avisos tras el filtrado y la puerta técnica de publicación devolvió `PASS`.

Además de ejecutar el auditor, se compararon directamente los archivos de [política](../scripts/deps-audit-policy.json), [cobertura](../scripts/deps-advisories.json) y [bloqueo de versiones](../Cargo.lock). Coincidieron la huella SHA-256 del lockfile, los 252 pares de nombre y versión de Cargo y las ocho entradas nativas, incluidos paquete fuente y versión de destino. Estas últimas representan cinco pares distintos de fuente y versión de Debian porque cuatro bibliotecas proceden de FFmpeg.

Las [nueve pruebas del auditor](../scripts/test-deps-audit.py#L595) pasaron. La base de prueba con huellas nulas y sin cobertura produjo `UNVERIFIED_FEED` y `MISSING_COVERAGE`. REL01 bloqueó esa base y la que incluía un aviso aplicable. Aceptó una base limpia con cobertura. Otra prueba confirmó que el auditor detecta la deriva del lockfile.

**Límite de la garantía.** El [sincronizador](../scripts/sync-deps-advisories.py#L317) consulta versiones objetivo de Debian 13 y conserva únicamente identificadores nativos con prefijo `DSA-`. El [control automático nativo](../scripts/audit-deps.py#L210) coteja nombre o `pkg_config`. La comparación adicional de fuente y versión se hizo en esta revisión. No se repitió la descarga de OSV, no se autenticaron las respuestas originales y no se inventariaron las bibliotecas instaladas en equipos de usuarios. Conviene automatizar esa comparación adicional al cambiar las versiones objetivo.

## IS-02 · Denegación antes de cargar

Se siguieron las llamadas de [reanudación](../crates/wasos-app/src/desktop/mod.rs#L656) y [confirmación del perfil pesado](../crates/wasos-app/src/desktop/mod.rs#L1064). El bucle de eventos entrega la carga local o por URL como una función. Los dos [controles de admisión](../crates/wasos-app/src/desktop/mod.rs#L101) devuelven el error antes de llamar a esa función. La concesión del perfil pesado también ocurre después de la admisión.

La [prueba del escritorio](../crates/wasos-app/src/desktop/tests.rs#L407) observó `InstanceLimitExceeded`, cero llamadas al cargador, dos pestañas protegidas todavía activas en memoria y el mismo total de 512 MiB. La pestaña solicitante siguió suspendida tras la reanudación denegada y conservó los límites predeterminados tras la denegación del perfil pesado. Al permitir una expulsión, cada ruta válida invocó una vez al cargador. También pasó la [prueba del planificador RT02](../crates/wasos-app/tests/abi.rs#L766).

La prueba usa instancias reales y un contador en lugar del cargador final. Verifica contabilidad proyectada de RAM y decisiones de admisión. Quedan fuera la memoria física residente, una medición de VRAM y la interacción manual con SDL.

## IPC04 · Activación del usuario

El [doble IPC](../crates/wasos-app/tests/abi_process.rs#L824) ya responde a `OP_SPAWN` con el indicador y la longitud que espera el [decodificador](../crates/wasos-worker/src/abi_child.rs#L541). Se ejecutaron las [aserciones de autorización](../crates/wasos-app/tests/abi_process.rs#L868). Sin gesto o con solo movimiento del ratón se denegó la petición. Con foco y pulsación se admitió un único uso. Se denegaron la reutilización y el intento sin foco. Parte de la prueba reproduce la lógica del padre en el propio arnés y otra parte usa el host real.

El [flujo acumulativo](../scripts/build-workflow.sh#L55) ejecutó explícitamente `abi_child_forged_gesture_attack` con `--all-features`. El fallo anterior impedía evaluar esta propiedad y nunca acreditó una falsificación efectiva.

## Aislamiento y ejecución multihilo

La suite `abi_process` cubrió los 49 casos. Entre las comprobaciones observables se encuentran las siguientes.

- [Aislamiento Linux](../crates/wasos-app/tests/abi_process.rs#L4044). Los espacios de nombres de usuario, red, montaje y PID diferían entre padre e hijo. Al simular la denegación del aislamiento, el arranque devolvió `Unavailable` y quedaron cero instancias.
- [THR01](../crates/wasos-app/tests/abi_process.rs#L5839). Se comprobó el rechazo de memoria compartida por defecto, trabajo paralelo con perfil pesado, incremento del número de filtros seccomp, capacidades efectivas a cero y límites de procesos `(0, 0)`.
- [Recuperación](../crates/wasos-app/tests/abi_process.rs#L5936). Se probaron cuotas de hilos, bucles, bloqueos y terminación forzada del hijo mientras una sesión vecina seguía avanzando.
- También pasaron los casos de [derechos de archivo](../crates/wasos-app/tests/abi_process.rs#L2634), [aislamiento de almacenamiento](../crates/wasos-app/tests/abi_process.rs#L3047), [recursos gráficos ajenos](../crates/wasos-app/tests/abi_process.rs#L3270) y [caché AOT](../crates/wasos-app/tests/abi_process.rs#L5446).

## Ejecución y trazabilidad

La puerta acumulativa `./dev --remote gate` terminó con salida 0. Incluyó 13 casos de navegador, el caso explícito de gestos, cuatro de publicación, 20 de retirada de componentes y seis del SDK. También pasaron las comprobaciones locales de fronteras y de publicación.

La ampliación con `--all-features` cubrió **88 casos distintos**. Pasaron 9 de biblioteca, 11 de ABI, 49 de procesos ABI, 2 de red HTTP, 3 de archivos y 3 de navegación. La ejecución conjunta se interrumpió en publicación con 2 éxitos y 2 fallos. Se ejecutaron aparte almacenamiento (7/7) y publicación (4/4). Los casos repetidos y los procesos supervisados se cuentan una sola vez. Un filtro preliminar de escritorio dirigido a `--bins` seleccionó cero casos. Se corrigió a `--lib` y la prueba pasó.

### Incidencia reproducible en la ejecución conjunta

Los casos `release_desktop_profile` y `release_desktop_override_rejected` fallaron también al reducir la combinación a navegación y publicación. La primera prueba recibió el diagnóstico de que el ejecutable carecía de soporte de escritorio. La segunda no encontró el mensaje de rechazo esperado. Al repetir solo publicación pasaron las cuatro pruebas.

```sh
./dev --remote case wasos-app _ --test nav --test release --all-features
./dev --remote case wasos-app _ --test release --all-features
```

La [suite de navegación](../crates/wasos-app/tests/nav.rs#L4) ejecuta Cargo con combinaciones reducidas de funciones y la [suite de publicación](../crates/wasos-app/tests/release.rs#L339) usa el ejecutable proporcionado por Cargo. Se comprobó la diferencia entre las dos ejecuciones. No se midió la identidad del binario entre casos. La incidencia afecta a la reproducibilidad de la validación y no demuestra que se haya aceptado una configuración prohibida. Conviene aislar el directorio de compilación de las ejecuciones internas de navegación y repetir ambos comandos. La puerta acumulativa ya ejecuta publicación por separado.

### Evidencia y decisión

La [captura de la segunda revisión](evidence/seguridad-2026-12-26-revision2.json) conserva comandos, salidas resumidas, códigos de retorno, la comparación independiente de inventarios y huellas de los archivos revisados. La base Git es `e9e7714` con cambios locales. Los resultados corresponden al árbol de trabajo examinado.

Se retira la recomendación de retener la distribución por IS-01 e IS-02. El alcance se limita a los controles descritos y al entorno probado. Esta revisión no certifica el producto completo ni autoriza una publicación.
