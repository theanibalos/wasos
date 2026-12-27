# Instrucciones para trabajar en WasOS

Primero leer el [mapa vivo de contexto](AI_CONTEXT.md), [visión](VISION.md), [principios](PRINCIPLES.md), [arquitectura](ARCHITECTURE.md), [amenazas](SECURITY.md) y [checklist](ROADMAP_CHECKLIST.md). Consultar [decisiones pendientes](OPEN_QUESTIONS.md) antes de resolver una cuestión aplazada. Tras cambiar crates, features, contratos en `wasos-protocol` o módulos en `wasos-app/src/{wiring,host}/`, ejecutar `python3 scripts/gen-ai-context.py` y comprobar fronteras/deriva con `python3 scripts/gen-ai-context.py --check`.

## Cómo mantener cada cambio fácil de continuar

- Ubicar en AI_CONTEXT.md el contrato, el proveedor y el punto de ensamblaje del ID. Usar la ruta mínima que permita probar el caso de uso. Mantener las decisiones del host fuera del proveedor y los detalles de bibliotecas nativas fuera de la ABI del guest. Justificar una abstracción nueva con una necesidad actual.
- Antes de implementar, identificar quién autoriza, qué datos cruzan la frontera, qué límites se aplican y cómo se cancela el trabajo. Mantener esas garantías en el prototipo. Para el endurecimiento aplazado, indicar qué pieza se podrá sustituir o aislar y qué prueba protegerá el comportamiento observable.
- Usar la ficha y la evidencia existentes para el relevo. Dejar las rutas y el caso de prueba que permiten continuar sin reconstruir el contexto de la conversación. Actualizar el [registro por componente](SECURITY.md#registro-por-componente) con el riesgo pendiente, el ID que lo cubre y el uso restringido mientras tanto.

## Destino de compilación y pruebas

Leer el [manual de desarrollo](docs/DESARROLLO.md). El ID activo se obtiene de ROADMAP_CHECKLIST.md.

1. Por defecto usar `./dev --remote` (Debian/Xeon) para compilar y probar, salvo que el encargo necesite explícitamente el equipo local (p. ej. escritorio SDL3, audio físico o petición expresa del usuario), en cuyo caso usar `./dev` o `./dev --local`. Una petición posterior de cambiar destino prevalece.
2. Mantener el destino elegido para `build`, `wasm`, `check`, `browser`, `case`, `test` y `gate`. Si falla, comunicar el bloqueo sin cambiar automáticamente de máquina. El escritorio y Nginx se ejecutan aquí. `./dev run` reutiliza la última compilación sin levantar Nginx.
3. Ejecutar `case PAQUETE FILTRO [OPCIONES]` para los casos del ID y `gate` para la puerta acumulativa. Registrar destino, comandos y resultados. No enviar secretos al espejo remoto ni incluir los archivos privados de infra/builder en Git.

## Un encargo por vez

1. Elegir el primer ID abierto de la fase activa. Respetar dependencias y trabajo ajeno. Si el usuario designa un ID posterior, informar del prerrequisito pendiente. No desarrollar piezas futuras en paralelo.
2. Anotar en la fila del ID que está en curso. Limitar cambios a las rutas de esa tarea, sus tests, los manifiestos imprescindibles, el lockfile y la evidencia. No editar las decisiones abiertas para resolverlas accidentalmente.
3. Añadir la prueba válida y la adversarial con los nombres indicados. Cuando sea viable, observar primero que la prueba detecta la ausencia de la propiedad. Implementar únicamente lo necesario para ese ID.
4. Si aparece una dependencia de diseño que exige otro cambio, documentar el motivo y dividirlo en un ID previo con prueba propia. Mantener el contrato de la pieza y evitar refactorizaciones incidentales.
5. Ejecutar la puerta acumulativa. Una prueba ignorada, vacía, bloqueada, sin ejecutar o que excede el plazo deja el ID abierto. No rebajar una aserción para conseguir verde.
6. Registrar el resultado en docs/evidence/ID.md y enlazarlo junto a la fila. Marcar [x] solo si se verifica toda la puerta. Terminar con un relevo sin iniciar el ID siguiente.

## Evidencia mínima por ID

- Propiedad comprobada, archivos tocados y entorno.
- Comandos exactos, casos ejecutados, resultados y regresión acumulada.
- Qué ataque se simuló y qué observación demuestra que se contuvo.
- Limitaciones, bloqueos y próximo ID habilitado.

Para una pieza posterior al núcleo, concretar primero su ficha usando la plantilla del checklist. Mantener los demás módulos en espera. No asumir que otra sesión recuerda conversaciones previas.

Antes de preparar un release o si `scripts/deps-advisories.json` supera 14 días (`STALE_DB`), revisar avisos (RustSec y dependencias nativas) y actualizarlo con `scripts/sync-deps-advisories.py` antes de validar `scripts/check-release-gate.py`.
