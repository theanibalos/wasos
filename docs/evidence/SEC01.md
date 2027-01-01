# SEC01 · Aislamiento del almacenamiento local por documento

## Propiedad y alcance

El almacenamiento de `local:<nombre>` se conserva únicamente durante el documento identificado en el host por sesión, instancia ABI y generación de navegación. El nombre no acredita identidad entre carpetas ni entre documentos. Las operaciones de una instancia no entregan valores de otra, incluso en la misma pestaña. El almacén HTTPS conserva la semántica por origen verificado. La navegación provisional fallida no borra el documento vigente. Se mantiene la cuota agregada de la sesión y la retirada al cerrar instancia, navegar, cerrar sesión, retirar ABI/nav/storage o apagar el host.

## Cambio

- `crates/wasos-app/src/host/storage.rs`, `host/mod.rs`, `host/nav.rs`, `host/abi/{interactive,lifecycle,profile}.rs`: clave derivada del host; retirada tras navegar, destruir o retirar proveedor; sin cambios a la ABI ni al proveedor persistente.
- `crates/wasos-app/tests/abi_process/br09_storage.rs`: casos para instancia local y proveedor 20 con PID real.

## Pruebas y observaciones

Base `41de5a9`, Linux físico local, Cargo 1.99.1. Solo módulos WAT sintéticos y nombres de prueba. `child_storage_local_document_replacement_isolated` falló antes del cambio en ambos proveedores: la lectura del nuevo documento devolvió longitud `5` en lugar de `-3` (NotFound). Tras la corrección, pasó para el mismo nombre y nombre diferente. Además: `child_storage_local_document_roundtrip` verifica escritura, lectura y rollback; `child_storage_local_instances_are_independent` comprueba instancias concurrentes y retirada; `child_storage_https_same_origin_replacement_preserves_data` conserva datos del mismo origen HTTPS y deniega otro; se repitieron `child_storage_roundtrip` y `child_storage_origin_oob_attack`.

- `./dev --local case wasos-app br09_storage:: --test abi_process --no-default-features --features abi,storage,shell,nav,surface,input -- --nocapture --test-threads=1`: 5/5 pasaron inicialmente; el sexto caso de instancias independientes pasó en su ejecución separada (1/1).
- `./dev --local case wasos-app storage --test storage --no-default-features --features abi,storage,shell,nav,surface,input,https,cache,net -- --test-threads=1`: 7/7 pasaron, incluida persistencia HTTPS, colisión de nombres locales en pestañas separadas y retirada del almacenamiento.
- `./dev --local case wasos-app ephemeral_storage_keeps_aggregate_session_quota --lib --no-default-features --features storage -- --test-threads=1`: 1/1 pasó; agotar claves de una instancia no permite multiplicar el cupo desde otra de la misma sesión, y la retirada no borra el cupo independiente de otra sesión. La versión final de esta prueba unitaria usa un doble que rechaza todo acceso persistente para respetar la retirada de features; `./dev --local case wasos-app ephemeral_storage_keeps_aggregate_session_quota --lib --no-default-features -- --test-threads=1` también pasó (1/1). Los casos ABI reales anteriores no usan ese doble.
- `./dev --local case wasos-app br09_storage:: --test abi_process --all-features -- --nocapture --test-threads=1`: 6/6 pasaron en el perfil con todas las features.

## Limitaciones

No implica un fallo de aislamiento de orígenes HTTPS de la versión anterior; los módulos `local:` eran el alcance reproducido. Queda la puerta compartida de la rama y cualquier requisito físico del release. No autoriza publicar.

## Primera puerta local · 2027-01-01

`./dev --local gate`: las 522 pruebas Rust registradas pasaron, sin fallos ni ignoradas en esa ejecución; incluidas 20 retiradas de proveedores. Los controles Python también pasaron. El proceso de gate devolvió exit 1 con `log: unbound variable` al terminar, después de editar su script durante la ejecución para incluir `security_network`. No se considera cierre formal; se repite el gate con el script definitivo, sin modificarlo durante la ejecución.

## Puerta local definitiva · 2027-01-01

`WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate`: **exit 0, 535 pruebas Rust aprobadas, cero fallos** (un caso manual: STAB01 de 24–72 h, fuera de la ejecución rápida). Se repitieron las 20 retiradas y las 11 regresiones de red. Controles de Python/arquitectura aprobados. Se comprobó que los 51 archivos revisados coincidían con sus huellas antes del cierre; no hubo modificaciones del código durante el gate. Cierre local del ID; se conservan las limitaciones indicadas anteriormente. No autoriza distribución.
