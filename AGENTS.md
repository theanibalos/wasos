# Trabajar en WasOS

## Contexto bajo demanda

`ROADMAP_DONE.md` es un archivo exclusivo para consulta humana. Los agentes nunca deben leerlo, buscar en él, indexarlo ni incluirlo en su contexto. Excluirlo también de búsquedas y diffs generales. Para verificar un prerrequisito, consultar directamente `docs/evidence/ID.md`.

1. Leer la primera fila abierta del [checklist](ROADMAP_CHECKLIST.md), su sección en [Entregas](docs/ENTREGAS.md) si existe. Marcarla en curso. Respetar dependencias y trabajo ajeno. Si se pide un ID posterior, señalar el prerrequisito pendiente.
2. En [AI_CONTEXT](AI_CONTEXT.md) consultar las fronteras y el dominio afectado. Localizar contrato, proveedor, ensamblaje y pruebas. Verificar los casos en el código. Para cambios de autoridad, entradas, recursos o aislamiento, leer también las garantías generales y la fila correspondiente de [Seguridad](SECURITY.md#registro-por-componente).
3. Consultar [arquitectura](ARCHITECTURE.md) al cruzar fronteras, [principios](PRINCIPLES.md) y [visión](VISION.md) para decisiones de producto y [cuestiones aplazadas](OPEN_QUESTIONS.md) antes de resolver una. No editar decisiones abiertas durante la implementación.
4. **Lectura acotada:** usar `python3 scripts/ctx.py` (`outline`, `slice`, `sec`, `doc`, `find`; excluye `ROADMAP_DONE.md`) o `rg -n` + rango `±40` líneas en archivos >500 líneas. En `SECURITY.md`, leer únicamente garantías generales y la fila exacta (`ctx.py sec`). Delegar rastreos amplios a un subagente de solo lectura y filtrar salidas largas de `case`/`gate` a errores y resumen.

## Una propiedad observable por ID

- Delimitar quién autoriza, datos, límites, cancelación y retirada. Las decisiones del host quedan fuera del proveedor y los detalles nativos fuera de la ABI del guest. Justificar cada abstracción nueva.
- Cambiar solo la implementación responsable y sus pruebas. Ampliar a contratos, ensamblaje, manifiestos y lockfile únicamente si la propiedad lo exige. Separar un prerrequisito de diseño en un ID previo con prueba propia. Para piezas nuevas usar la [plantilla](ROADMAP_CHECKLIST.md#plantilla-para-activar-una-pieza).
- Añadir junto al comportamiento un caso válido y otro adversarial con los nombres de la ficha. Comprobar el fallo previo cuando sea viable. Probar según corresponda límites, revocación, cancelación, liberación de recursos e integración real. Para proveedores opcionales verificar retirada en `crates/wasos-app/tests/removal.rs` y arranque sin la feature. Ningún doble sustituye una prueba física exigida.

## Verificación y cierre

- Seguir la sección pertinente del [manual](docs/DESARROLLO.md). Usar `./dev --remote` (Debian/Xeon) por defecto para build, wasm, check, browser, case, test y gate. Usar `./dev --local` si la tarea requiere el equipo local o se solicita. Mantener el destino salvo instrucción posterior. Comunicar bloqueos sin cambiar de máquina. Escritorio y Nginx son locales. No sincronizar secretos ni versionar archivos privados de infra/builder.
- Tras cambiar crates, features, contratos, wiring, host o rutas de pruebas, ejecutar `python3 scripts/gen-ai-context.py` y `python3 scripts/gen-ai-context.py --check`. Si se toca `sdk/wasos-sdk`, ejecutar `cargo fmt --manifest-path sdk/wasos-sdk/Cargo.toml` antes de `gate`. Ejecutar cada filtro con `case PAQUETE FILTRO [OPCIONES]`, confirmar nombres y ejecutar `gate`. Antes de release o con avisos de más de 14 días (`STALE_DB`), revisar RustSec y dependencias nativas y actualizar con `scripts/sync-deps-advisories.py` antes de validar `scripts/check-release-gate.py`.
- Registrar una sola vez en `docs/evidence/ID.md` propiedad, archivos, entorno, comandos, casos, ataque y observación, regresión, limitaciones y relevo. Enlazar desde la fila. Actualizar Seguridad cuando cambien controles, evidencia de seguridad, riesgos o restricciones.
- Dejar abierto ante fallo de aislamiento, prueba requerida vacía, ignorada, bloqueada, sin ejecutar o fuera de plazo. No rebajar aserciones. Solo tras verificar toda la puerta, añadir al final de `ROADMAP_DONE.md` la fila marcada [x] con su fase y enlace de evidencia mediante redirección `>>`. Tras confirmar la escritura, retirar la fila del checklist activo. Detenerse sin iniciar el siguiente ID.
