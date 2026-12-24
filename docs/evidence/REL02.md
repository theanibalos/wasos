# REL02 · Arranque del escritorio para terceros

## Propiedad y alcance

Corrección de [M34 · REL01](M34.md). El requisito de verificar el arranque exacto ya existía. La prueba anterior retiraba la ABI y la GPU después de arrancar e instalaba el proveedor 20 a mano. REL02 conserva el perfil de publicación existente y sus cuotas. Los perfiles de recursos de [ABI04](ABI04.md) siguen siendo independientes.

En Linux x86_64, el operador selecciona `--desktop --third-party`. El escritorio ensambla el host sin fixtures, workers genéricos, ABI local ni GPU. Comprueba los 15 identificadores efectivos antes de abrir SDL, leer almacenamiento o cargar contenido. Ante discrepancia cierra el host y rechaza el arranque. `--check-profile` usa esa misma ruta y termina antes de abrir dispositivos. El perfil se controla desde el host y el guest conserva las cuotas y la revocación existentes.

Archivos de ejecución en `crates/wasos-app/src/{main.rs,lib.rs,wiring/mod.rs,desktop/mod.rs}`. Pruebas en `crates/wasos-app/tests/{release.rs,removal.rs}`. Perfil y puerta en `scripts/{release-profile.json,build-workflow.sh}`. Documentación en `AI_CONTEXT.md`, `ROADMAP_CHECKLIST.md`, `SECURITY.md`, `docs/{ENTREGAS,PUBLICACION,evidence/REL02}.md`.

## Ejecución

Debian x86_64 en el Xeon remoto. El mapa se genera en el árbol de trabajo. Cada orden de compilación o prueba se ejecuta con el mismo destino.

```sh
./dev --remote case wasos-app release_desktop_ --test release --all-features
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
./dev --remote case wasos-app release_desktop_profile --test release --all-features
./dev --remote case wasos-app release_desktop_override_rejected --test release --all-features
./dev --remote case wasos-app release_supported_profile --test release --all-features
./dev --remote case wasos-app release_missing_control_rejected --test release --all-features
./dev --remote case wasos-app release_without_abi_is_rejected --test removal --no-default-features
./dev --remote case wasos-app remove_abi --test removal --all-features
./dev --remote case wasos-app remove_display --test removal --all-features
./dev --remote case wasos-app remove_gpu --test removal --all-features
./dev --remote gate
```

Antes de implementar, el primer comando falló en los dos casos nuevos. El binario solo mostraba el uso genérico. Después, el caso válido compara la salida del ejecutable con `providers.desktop_ids` y exige ABI 20 sin proveedores 1, 2, 3, 15, 17 ni 22. REL01 ejecuta un frame del módulo mínimo con el mismo constructor sin modificar el registro de proveedores.

El caso adversarial intenta forzar `WASOS_ABI_LOCAL=1` al arrancar la ventana y pasar una muestra multimedia de laboratorio al diagnóstico. Exige código 2, motivo específico y salida estándar vacía. También exige rechazo si una opción sin valor pudiera consumir `--third-party` como ruta. La compilación mínima debe rechazar el perfil incompleto.

## Límites

El lanzamiento ordinario de laboratorio conserva su comportamiento. El diagnóstico no abre una ventana física. Siguen pendientes los ensayos físicos, la integración gráfica GP04, las fuentes de avisos DEP02, las pruebas del SDK y la aprobación humana. Mantener el uso de muestras controladas.

## Resultado y relevo

El 24 de diciembre de 2026 pasaron los cuatro casos de publicación, el caso mínimo sin ABI y las tres retiradas individuales. La puerta acumulativa terminó con código 0, 269 pruebas de Rust aprobadas, 0 fallidas, 0 ignoradas y 13 pruebas de Python aprobadas. La puerta incluye ahora la suite de publicación con todas las features. Se repitió el filtro adversarial tras añadir los dos casos de argumento sin valor.

```sh
./dev --remote case wasos-app release_desktop_override_rejected --test release --all-features
./dev --remote build
# En Debian desde ~/wasos/src
./target/wasos-desktop --desktop --third-party --check-profile
sha256sum target/wasos-desktop
# En la raíz local tras la transferencia
sha256sum target/wasos-desktop
```

El ejecutable de desarrollo devolvió `[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 19, 20, 21]`. Ambas copias dieron SHA-256 `6d0d52875f83b88a61427d32da053f2254bf6aafbb67a8c48da6f2a2971529f9`. Sigue pendiente la aprobación de distribución. Próximo ID habilitado, GP04.
