# CTX01 · Contexto y pruebas por dominio

## Propiedad y alcance

Una edición interna que solo añade líneas deja estable el mapa. Perder la entrada de una suite referenciada obliga a revisarlo. Los módulos de pruebas del proceso ABI se pueden editar por separado manteniendo el ejecutable, los filtros, las condiciones de compilación y los casos. Sin cambios en la autoridad del host, IPC, cuotas, ejecución del guest ni dependencias.

- `AGENTS.md`, `ROADMAP_CHECKLIST.md`, `ROADMAP_DONE.md`, `SECURITY.md`, `docs/{DESARROLLO,ENTREGAS}.md` y los dos informes de seguridad. Las lecturas se seleccionan por dominio, los cierres se archivan y los informes apuntan a los módulos. Se comprobó que las 28 filas cerradas del checklist previo se conservaron completas.
- `scripts/gen-ai-context.py`, `AI_CONTEXT.md` y `crates/wasos-app/tests/ai_context.rs`. El mapa lista puntos de entrada por dominio. Las suites con otros nombres o compartidas pueden requerir consultar la ficha o buscar el nombre de la prueba.
- `crates/wasos-app/tests/abi_process.rs`, `crates/wasos-app/tests/abi_process/*.rs` y `scripts/build-workflow.sh`. Se extrajeron 22 módulos manteniendo los filtros del ejecutable. La puerta ejecuta la suite completa con todas las features en serie para evitar interferencias entre pruebas de procesos.

## Reproducción

Debian/Xeon por SSH, Rust 1.99.1, base 7b2b83b con los cambios locales de BUILD03, ABI y red presentes al comenzar. Regeneración del mapa y comprobaciones de archivos en el árbol de trabajo local.

```sh
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --remote case wasos-app _ --test abi_process --all-features -- --test-threads=1
./dev --remote case wasos-app ai_context_up_to_date_and_boundaries --test ai_context
./dev --remote case wasos-app ai_context_detects_drift_and_coupling --test ai_context
./dev --remote gate
git diff --check
```

Antes y después de separar los módulos pasaron los mismos 55 nombres de ABI, 0 ignorados y 0 filtrados. Durante la extracción, `./dev --remote check` detectó formato pendiente y la compilación detectó tres rutas relativas rotas en dos módulos. Se corrigieron y se repitió la suite. La comparación de los módulos conservó cuerpo y atributos cfg al normalizar formato y rutas de los recursos.

Los dos filtros del mapa pasaron por separado, 1/1 cada uno. En una copia temporal se añadió un comentario al kernel y el mapa permaneció válido. Al ocultar `abi_process.rs`, la comprobación falló identificando la ruta perdida. También se conserva la detección de deriva, dependencias laterales y uso de features fuera del ensamblaje. Restaurada la copia, volvió a pasar.

## Puerta y relevo

La puerta remota terminó con código 0. Se sumaron 364 aprobaciones Rust y 21 Python, sin fallos ni ignoradas. Incluye 13 casos de navegación, 55 de proceso ABI, 4 de publicación y 20 de retirada (360,22 s). Los filtros individuales se solapan con la puerta. Pasaron `git diff --check` y la comprobación final del mapa.

La comprobación de rutas detecta deriva documental. El comportamiento de cada pieza sigue requiriendo pruebas específicas. PERF05 conserva su matriz física pendiente. No se inició otra tarea.
