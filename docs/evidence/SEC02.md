# SEC02 · Cuotas físicas de Fetch y WebSocket

## Propiedad y alcance

Una operación ocupa su plaza de Fetch o WS desde la admisión hasta que desaparecen el identificador lógico y el ejecutor que controla DNS/transporte. Cancelar o cerrar retira el identificador inmediatamente, pero no devuelve el cupo mientras el trabajo siga en curso. Los límites por sesión y globales se aplican también a trabajos retirados. Una plaza vuelve a estar disponible al terminar realmente el transporte. No cambia la ABI del guest; las estadísticas existentes describen identificadores lógicos, no plazas físicas.

## Cambio

`crates/wasos-net/src/{lib,async_fetch,ws}.rs` mantiene una reserva compartida entre ejecutor e identificador. `crates/wasos-protocol/src/{net,ws}.rs` añade una señal de cancelación que puede interrumpir transportes sin exponer sockets nativos al protocolo. El transporte efectivo y su retirada se verifican en [SEC03](SEC03.md).

## Pruebas y observaciones

Base `41de5a9`, Linux físico local, Cargo 1.99.1. La auditoría inicial vio seis sockets TCP físicos simultáneos con el límite de cuatro por sesión y cero rastreados tras cancelar, también desde el proveedor ABI 20. El entorno de prueba nuevo usa módulos WAT aislados (PID real) y servidores TCP sintéticos únicamente en loopback.

Casos `fetch_physical_quota_retained_until_transport_exits` y `ws_physical_quota_retained_until_transport_exits`: mantienen deliberadamente un socket por transporte sin cooperación. Con límite 1/sesión y 2/global, cancelar ambos identificadores conserva las dos plazas, se rechazan nuevas solicitudes y no se acepta otro socket; al terminar, se cierra físicamente y se recupera el cupo. `fetch_physical_quota_retained_during_cancelled_dns` y `ws_physical_quota_retained_during_cancelled_dns` retienen DNS sintético ya iniciado, comprueban los mismos dos límites incluso al entrar en ESTANCO, y verifican que la cancelación no permite iniciar ningún transporte cuando vuelve el resolutor.

`./dev --local case wasos-app physical_quota_retained --test security_network --all-features -- --test-threads=1`: 4/4 pasaron. Suite completa `cargo test --locked -p wasos-app --no-default-features --features abi,net,https,nav,shell,cache --test security_network -- --nocapture --test-threads=1`: 11/11 pasaron incluyendo SEC03. Integración previa Fetch, WS y Net: 12/12 pasaron. Otras 8 regresiones específicas (RED01, BR03, BR04 y arranque sin Net) pasaron.

## Limitaciones

El DNS del sistema iniciado puede continuar hasta que retorne; conserva la plaza y no inicia transporte si fue cancelado. No se afirma que la consulta ya emitida se retire de la red. Los casos de TCP real son controlados; queda ensayo público HTTPS/WSS extremo a extremo y puerta compartida de la rama. No activa red pública experimental.

## Primera puerta local · 2027-01-01

`./dev --local gate`: las 522 pruebas Rust registradas pasaron, sin fallos ni ignoradas en esa ejecución; incluidas 20 retiradas de proveedores. Los controles Python también pasaron. El proceso de gate devolvió exit 1 con `log: unbound variable` al terminar, después de editar su script durante la ejecución para incluir `security_network`. No se considera cierre formal; se repite el gate con el script definitivo, sin modificarlo durante la ejecución.

## Puerta local definitiva · 2027-01-01

`WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate`: **exit 0, 535 pruebas Rust aprobadas, cero fallos** (un caso manual: STAB01 de 24–72 h, fuera de la ejecución rápida). Se repitieron las 20 retiradas y las 11 regresiones de red. Controles de Python/arquitectura aprobados. Se comprobó que los 51 archivos revisados coincidían con sus huellas antes del cierre; no hubo modificaciones del código durante el gate. Cierre local del ID; se conservan las limitaciones indicadas anteriormente. No autoriza distribución.
