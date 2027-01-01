# SEC04 · Identidad de archivo elegido para escritura/exportación

## Propiedad y alcance

Una concesión de escritura o exportación solo opera sobre el descriptor verificado del objeto elegido por el host. La apertura no crea ni trunca; en Unix se abre sin seguir enlaces finales y con `O_NONBLOCK`, se valida el archivo regular y su identidad `(dev, ino)`, y se rechazan enlaces múltiples. Antes de escribir se verifica la ruta y el descriptor; la escritura/truncado usa exclusivamente ese descriptor, sin una segunda apertura por nombre. Los derechos y cuotas siguen siendo independientes; una concesión revocada no permite operaciones.

## Cambio y pruebas

`crates/wasos-fs/src/lib.rs`: fija los descriptores de escritura/exportación al conceder, elimina la reapertura por ruta y revalida el descriptor. Usa la escritura ya confinada de `unix_dir.rs`. `crates/wasos-fs/tests/grants.rs`: `chosen_write_and_export_remain_bound_to_original_identity` verifica escritura válida, no truncado al conceder, reemplazo de la ruta y revocación; `chosen_write_rejects_multiply_linked_file` comprueba rechazo y conservación de los contenidos de archivos temporales.

Base `41de5a9`, Linux físico local, Cargo 1.99.1. La auditoría previa con archivos sintéticos demostró modificación del destino no elegido si otro proceso con permiso sobre el directorio cambiaba la ruta mientras se abría. No se demostró que un Wasm por sí solo pudiera cambiar ese directorio.

- `./dev --local case wasos-fs chosen_write --test grants -- --nocapture --test-threads=1`: 2/2 pasaron.
- `cargo test --offline --locked -p wasos-fs -- --test-threads=1`: 8 casos de integración pasaron (carpetas, concesiones y revocación).
- `cargo test --locked --offline -p wasos-app --all-features --test fs --test fs_abi -- --test-threads=1`: 15/15 casos pasaron, incluidos flujo del selector, sustitución y escritura de guest.

## Limitaciones

La verificación de identidad `(dev, ino)` y defensas de enlaces son Unix; fuera de Unix el descriptor permanece fijo pero la garantía de identidad/ruta mantiene la limitación documentada. No se prueba una escritura arbitraria por un guest aislado ni se recorre ningún archivo real del usuario. Pendiente puerta compartida de la rama y prueba física de diálogo.

## Primera puerta local · 2027-01-01

`./dev --local gate`: las 522 pruebas Rust registradas pasaron, sin fallos ni ignoradas en esa ejecución; incluidas 20 retiradas de proveedores. Los controles Python también pasaron. El proceso de gate devolvió exit 1 con `log: unbound variable` al terminar, después de editar su script durante la ejecución para incluir `security_network`. No se considera cierre formal; se repite el gate con el script definitivo, sin modificarlo durante la ejecución.

## Puerta local definitiva · 2027-01-01

`WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate`: **exit 0, 535 pruebas Rust aprobadas, cero fallos** (un caso manual: STAB01 de 24–72 h, fuera de la ejecución rápida). Se repitieron las 20 retiradas y las 11 regresiones de red. Controles de Python/arquitectura aprobados. Se comprobó que los 51 archivos revisados coincidían con sus huellas antes del cierre; no hubo modificaciones del código durante el gate. Cierre local del ID; se conservan las limitaciones indicadas anteriormente. No autoriza distribución.
