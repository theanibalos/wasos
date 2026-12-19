# Instrucciones para trabajar en WasOS

Primero leer el [mapa vivo de contexto](AI_CONTEXT.md), [visión](VISION.md), [principios](PRINCIPLES.md), [arquitectura](ARCHITECTURE.md), [amenazas](SECURITY.md) y [checklist](ROADMAP_CHECKLIST.md). Consultar [decisiones pendientes](OPEN_QUESTIONS.md) antes de resolver una cuestión aplazada. Tras cambiar crates, features, contratos en `wasos-protocol` o módulos en `wasos-app/src/{wiring,host}/`, ejecutar `python3 scripts/gen-ai-context.py` y comprobar fronteras/deriva con `python3 scripts/gen-ai-context.py --check`.

**Estado** · Fase 0 y M01–M20 cerrados (ver [ROADMAP_DONE.md](ROADMAP_DONE.md)). Trabajo activo en [ROADMAP_CHECKLIST.md](ROADMAP_CHECKLIST.md) (siguiente ID habilitado: `AU01`).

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
