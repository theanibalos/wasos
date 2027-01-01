# SEC03 · Cierre real de transporte al retirar autoridad

## Propiedad y alcance

Cancelar una operación, cerrar un canal, activar ESTANCO, cambiar de generación, cerrar pestaña, caída de la instancia o retirada de Net debe invalidar el identificador, interrumpir el transporte real e impedir nuevas operaciones sin autoridad. Se conserva la plaza física hasta finalizar (SEC02). El host no concede nuevos permisos ni transfiere sockets al guest.

## Cambio

`crates/wasos-protocol/src/{net,ws}.rs` y `crates/wasos-net/src/{async_fetch,ws}.rs`: cancelación compartida con interruptor del transporte. `crates/wasos-https/src/{lib,ws,connect_cancel}.rs`: cierre del socket mediante descriptor y `shutdown`; en Linux el `connect` no bloqueante registra el interruptor antes de comenzar la E/S y se ordena con la cancelación. Retira el interruptor en salidas y fallos; no hay sockets en el host ni en la ABI.

## Pruebas y observaciones

Base `41de5a9`, Linux físico local, Cargo 1.99.1. La auditoría previa observó que ESTANCO rechazaba nuevas solicitudes pero mantenía un socket físico en espera; no demostró exfiltración posterior. `crates/wasos-app/tests/security_network.rs` usa invitados Wasm aislados con PID real y servidores TCP/HTTP/WS sintéticos en loopback. `fetch_guest_cancel_and_airgap_close_real_socket`, `ws_guest_close_and_airgap_during_upgrade`, `ws_guest_close_after_upgrade`: ciclos con respuesta detenida o WebSocket pendiente y establecido; el servidor observa EOF/reset en un máximo de 500 ms tras cancelar o entrar en ESTANCO, y se comprueba que la siguiente solicitud/aceptación no ocurre bajo ESTANCO. `dynamic_guest_network_teardown_on_navigation`, `dynamic_guest_network_teardown_on_tab_close`, `dynamic_guest_network_teardown_on_child_crash`, `dynamic_guest_network_teardown_on_provider_withdrawal`: comprueban cierre físico para Fetch y WS en las cuatro vías, incluida caída real del hijo de prueba y retirada/reinstalación del proveedor.

- `./dev --local case wasos-app guest_cancel_and_airgap --test security_network --all-features -- --test-threads=1`: 1/1 pasó.
- `./dev --local case wasos-app ws_guest_close --test security_network --all-features -- --test-threads=1`: 2/2 pasaron.
- `./dev --local case wasos-app dynamic_guest_network_teardown --test security_network --all-features -- --test-threads=1`: 4/4 pasaron.
- Suite `cargo test --locked -p wasos-app --no-default-features --features abi,net,https,nav,shell,cache --test security_network -- --nocapture --test-threads=1`: 11/11 pasaron, incluida SEC02.
- `cargo test --locked --offline -p wasos-app --all-features --test security_network -- --nocapture --test-threads=1`: 11/11 pasaron en el perfil completo. Se añadió después el comando equivalente a `gate` y `fast-gate`; la regresión del flujo `python3 scripts/test-dev.py -v` pasó 9/9.

## Limitaciones

En Linux se interrumpe también la conexión TCP en curso. Fuera de Linux el `connect` bloqueante de loopback se cierra al devolver control y la ruta pública está deshabilitada por la guarda existente. La prueba física fue en HTTP/WS loopback, no en TLS público. DNS iniciado no es interrumpible por este mecanismo y queda acotado por SEC02. No acredita retirada de bytes ya enviados ni cambia los requisitos físicos pendientes de RED01. Pendiente puerta compartida de la rama.

## Primera puerta local · 2027-01-01

`./dev --local gate`: las 522 pruebas Rust registradas pasaron, sin fallos ni ignoradas en esa ejecución; incluidas 20 retiradas de proveedores. Los controles Python también pasaron. El proceso de gate devolvió exit 1 con `log: unbound variable` al terminar, después de editar su script durante la ejecución para incluir `security_network`. No se considera cierre formal; se repite el gate con el script definitivo, sin modificarlo durante la ejecución.

## Puerta local definitiva · 2027-01-01

`WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate`: **exit 0, 535 pruebas Rust aprobadas, cero fallos** (un caso manual: STAB01 de 24–72 h, fuera de la ejecución rápida). Se repitieron las 20 retiradas y las 11 regresiones de red. Controles de Python/arquitectura aprobados. Se comprobó que los 51 archivos revisados coincidían con sus huellas antes del cierre; no hubo modificaciones del código durante el gate. Cierre local del ID; se conservan las limitaciones indicadas anteriormente. No autoriza distribución.
