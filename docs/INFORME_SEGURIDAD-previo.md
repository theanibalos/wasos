# WasOS · Informe de verificación de controles de seguridad

**26 de diciembre de 2026 · Perfil `linux-x86_64-third-party-v1` · Revisión interna tras integrar el código de THR01**

**Resultado de la actualización.** THR01 consta cerrado en el [checklist](../ROADMAP_CHECKLIST.md#L78). En Debian/Xeon pasaron siete de los ocho casos seleccionados, incluidos los dos de THR01. El bloqueo de compilación anterior quedó resuelto para estos casos. Los hallazgos IS-01 e IS-02 siguen abiertos. La prueba de gestos se detuvo antes de comprobar la autorización.

**Recomendación de publicación.** Retener la distribución para terceros hasta disponer de una auditoría de dependencias con cobertura verificable y una prueba de integración que confirme el rechazo de cargas cuando se agota el presupuesto del escritorio.

| ID | Hecho comprobado | Evidencia | Alcance del impacto |
|---|---|---|---|
| IS-01 | La puerta técnica acepta una auditoría que procesó cero avisos. | Ejecución reproducida con los archivos del proyecto | Fiabilidad de la decisión de publicación |
| IS-02 | El escritorio descarta la denegación del planificador en dos rutas de carga. | Inspección directa del flujo de control | Aplicación del presupuesto de disponibilidad |

No se ha demostrado una dependencia vulnerable concreta, una caída por agotamiento de memoria, una fuga de datos ni un escape del aislamiento. Los dos hallazgos se refieren a controles que el proyecto utiliza para tomar decisiones de seguridad.

## IS-01 · La auditoría acepta una base sin cobertura acreditada

**Estado confirmado por ejecución. Prioridad alta antes de publicar.** Afecta a DEP01, DEP02 y REL01.

El [inventario de avisos](../scripts/deps-advisories.json) declara 750 registros Rust y 120 nativos. Contiene una lista de avisos vacía y dos campos SHA-256 formados por 64 ceros. Su antigüedad era de un día, dentro del plazo de 14 días. Se ejecutaron los dos controles con los archivos originales, sin sustituir el inventario ni la política.

| Medición | Resultado observado |
|---|---|
| Paquetes externos de Cargo inventariados | 252 |
| Avisos disponibles para comparar | 0 |
| Auditoría de dependencias | `OK`, salida 0, sin motivos de bloqueo |
| Puerta técnica de publicación | `PASS`, salida 0, `dependency_audit_status = OK` |

**Causa.** El [auditor, líneas 119–159](../scripts/audit-deps.py#L119), verifica fechas, nombres y contadores positivos. Copia las huellas declaradas al informe y admite cualquier lista, incluida una vacía. El [bucle de comparación](../scripts/audit-deps.py#L195) ejecuta cero iteraciones. La [puerta de publicación](../scripts/check-release-gate.py#L205) acepta el resultado y el [flujo de publicación](../.github/workflows/release.yml#L80) utiliza esa puerta.

**Alcance.** Un filtrado previo legítimo puede producir cero avisos aplicables. En esta ejecución no hay evidencia verificable que vincule ese conjunto vacío con una consulta completa de las fuentes para este inventario. El resultado acredita que el auditor terminó correctamente, sin permitir concluir que las versiones estén libres de avisos conocidos. No se publicó ningún artefacto durante la revisión.

**Reproducción desde la raíz**, con la fecha de evaluación fijada para separar el problema de la caducidad posterior.

```sh
python3 scripts/audit-deps.py --as-of 2026-12-26
python3 scripts/check-release-gate.py --as-of 2026-12-26
```

La [evidencia inicial](evidence/seguridad-2026-12-26.json) conserva las respuestas, códigos de salida y huellas SHA-256. Se omitió la ruta absoluta local de Cargo.lock.

**Criterio de cierre.** Exigir una fuente trazable y verificar la correspondencia entre los datos consultados y el inventario analizado. Si existe prefiltrado, registrar las versiones cubiertas y la identidad de las fuentes. Añadir una regresión que rechace la base observada, otra que acepte un resultado limpio con cobertura acreditada y otra que bloquee un aviso de prueba aplicable. Comprobar el resultado tanto en el auditor como en la puerta REL01.

## IS-02 · El escritorio continúa tras descartar la decisión de presupuesto

**Defecto de integración confirmado en código. Prioridad alta para RT02.** El efecto sobre el consumo físico queda sin medir.

El [contrato](../crates/wasos-protocol/src/abi.rs#L23) define presupuestos predeterminados de 512 MiB de RAM y 256 MiB de VRAM. El [planificador](../crates/wasos-protocol/src/abi.rs#L567) devuelve `Err(AbiError::InstanceLimitExceeded)` cuando las suspensiones permitidas no bastan. La [función del escritorio](../crates/wasos-app/src/desktop/mod.rs#L77) propaga ese error mediante `?`.

Los dos llamadores descartan el resultado con `let _ = enforce_tab_memory_budget(...)`.

| Ruta | Comportamiento observado en el código |
|---|---|
| [Reanudación de pestaña, líneas 557–591](../crates/wasos-app/src/desktop/mod.rs#L557) | Tras la comprobación, el escritorio continúa hacia la carga local o por URL sin examinar la denegación. |
| [Confirmación de perfil pesado, líneas 976–1013](../crates/wasos-app/src/desktop/mod.rs#L976) | El host concede primero el perfil. Tras consultar el presupuesto, el escritorio continúa hacia la carga sin condicionar esa operación al resultado. |

**Alcance.** En esas dos rutas, el error del planificador por sí solo no detiene la solicitud de carga. Otros límites pueden impedir que llegue a completarse. La contabilidad usa el máximo de memoria configurado por sesión y no mide la memoria física residente. Se mantienen independientes los límites por instancia y por proceso.

**Cobertura.** La [prueba del planificador](../crates/wasos-app/tests/abi.rs#L823) comprueba el rechazo cuando las pestañas protegidas ocupan el presupuesto. La [prueba con subprocesos](../crates/wasos-app/tests/abi_process.rs#L5264) invoca directamente al planificador para seleccionar una víctima. Ninguna de esas aserciones observa cómo responde el escritorio a la denegación.

**Criterio de cierre.** Hacer que ambas rutas detengan la carga ante una denegación y conserven el estado previo de permisos y contabilidad. Probar desde el escritorio que el cargador recibe cero llamadas ante el rechazo, que la pestaña activa y las fijadas permanecen intactas y que una solicitud válida se admite tras liberar presupuesto.

## Verificación de THR01 y regresiones

La [captura de esta revisión](evidence/seguridad-2026-12-26-thr01.json) incluye comandos exactos, resultados de los controles de publicación, extractos de las pruebas remotas y huellas SHA-256. Los recuentos se toman de cada proceso de pruebas principal para evitar contar dos veces los subprocesos supervisados.

| Grupo | Resultado | Qué se comprobó |
|---|---|---|
| [THR01 · Ejecución y cierre](../crates/wasos-app/tests/abi_process.rs#L5839) | 1 de 1 | Rechazo de memoria compartida con el perfil predeterminado, concesión del perfil pesado, resultado gráfico del trabajo paralelo y desaparición del proceso al cerrar. |
| [THR01 · Límites y recuperación](../crates/wasos-app/tests/abi_process.rs#L5936) | 1 de 1 | Con un máximo configurado de dos hilos invitados se comprobó la contención de solicitudes excesivas. Tras bucles, bloqueos y terminación forzada del hijo, la sesión vecina siguió procesando cuadros. |
| [RT02 · Memoria](../crates/wasos-app/tests/abi.rs#L766) | 1 de 1 | El planificador denegó la solicitud cuando las pestañas protegidas agotaban el presupuesto. El caso no ejecuta los dos llamadores de IS-02. |
| [Perfil de publicación](../crates/wasos-app/tests/release.rs#L75) | 4 de 4 | Arranque del perfil de terceros, rechazo de configuración local y comprobaciones de la puerta técnica. Se reprodujo IS-01 con 252 paquetes externos y cero avisos. |
| [Autorización de gestos](../crates/wasos-app/tests/abi_process.rs#L848) | 0 de 1 | `ExecutionFailed` al crear la instancia del doble de prueba. La propiedad de autorización quedó sin verificar. |

### Alcance de las garantías multihilo

El [contrato](../crates/wasos-protocol/src/abi.rs#L35) configura cero hilos invitados por defecto, cuatro en el perfil pesado y un máximo configurable de ocho. El [proceso hijo](../crates/wasos-worker/src/abi_child.rs#L940) prepara el grupo de hilos antes de que el [sandbox](../crates/wasos-worker/src/sandbox.rs#L441) fije `RLIMIT_NPROC` a cero e instale seccomp. El caso válido comprobó en Linux el incremento de filtros, las capacidades efectivas a cero, los límites de procesos y el recuento de hilos del hijo.

El caso invoca la concesión del perfil desde el host y consulta directamente al planificador de segundo plano. La interacción con el diálogo de consentimiento y la pausa efectiva desde la ventana SDL quedan fuera de esa prueba. Las comprobaciones de THR01 emplean el proveedor ABI en subproceso. El arranque del perfil de terceros se probó por separado.

### Prueba de gestos pendiente de reparación

El [doble de prueba](../crates/wasos-app/tests/abi_process.rs#L824) responde al arranque sin cuerpo. El [decodificador](../crates/wasos-worker/src/abi_child.rs#L541) espera como mínimo un indicador de un byte y una longitud de cuatro bytes. La prueba falla al arrancar, antes de las aserciones de gestos. Para recuperar esa cobertura hay que adaptar el doble al contrato IPC y repetir las aserciones originales. El fallo no demuestra que se puedan falsificar gestos.

## Alcance y trazabilidad

Base Git `e9e7714b98e34ed0c5f2a86c178038a10d2b866d`, con cambios sin confirmar. Se usó Debian/Xeon para los casos Rust y se ejecutaron localmente los controles administrativos de dependencias, publicación y fronteras arquitectónicas. El caso RT02 que antes se detuvo durante la compilación se ejecutó correctamente en esta revisión.

La [ficha de cierre de THR01](evidence/THR01.md) registra las retiradas de ABI y worker y la puerta acumulativa remota con salida 0 en 7 min 5 s. Se trata de resultados del cierre original. En esta revisión se repitieron los casos específicos indicados en la tabla, sin volver a ejecutar la puerta completa.

### Por qué la puerta pasó aunque falla la prueba de gestos

El [flujo de compilación](../scripts/build-workflow.sh#L55) activa `--all-features` para las suites de navegador y publicación. La [regresión del workspace](../scripts/build-workflow.sh#L27) se ejecuta sin esa opción. La suite [abi_process](../crates/wasos-app/tests/abi_process.rs#L1) requiere varias funciones opcionales y el caso de gestos requiere además `fs` y `nav`.

Se repitió el mismo filtro en Debian con las dos configuraciones. Con las opciones predeterminadas se ejecutaron **cero pruebas** y el lanzador rechazó la selección vacía. Con `--all-features` se ejecutó **una prueba** y falló durante el arranque. La consulta de cobertura con cero casos no se contabiliza como prueba aprobada ni como caso adicional. La puerta en verde y el fallo específico son compatibles. Tras reparar el doble, conviene incluir esta prueba explícitamente en la puerta con las funciones necesarias.
