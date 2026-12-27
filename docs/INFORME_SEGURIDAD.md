# WasOS · Revisión interna de seguridad

**26 de diciembre de 2026 · Debian/Xeon · `linux-x86_64-third-party-v1` · Base `e9e7714` con cambios locales**

La segunda revisión cerró IS-01 e IS-02 para el entorno probado y recuperó la cobertura de gestos. Quedó pendiente reproducir de forma fiable la validación conjunta de navegación y publicación. La revisión no autoriza distribuir el producto. Consultar [riesgos y restricciones vigentes](../SECURITY.md#registro-por-componente).

## Controles verificados

| Control | Hallazgo inicial y resultado |
|---|---|
| IS-01 · Dependencias | Se aceptaba una base sin cobertura acreditada. REL01 ya rechazó la base incompleta y un aviso aplicable. Coincidieron la huella de Cargo.lock, 252 pares de Cargo y ocho entradas nativas. La comparación de fuente y versión nativas fue manual. No se autenticaron las respuestas originales ni se verificaron los equipos de usuarios. |
| IS-02 · Presupuesto | El escritorio descartaba dos denegaciones. Con 512 MiB contabilizados y sin víctimas elegibles, reanudar y pedir el perfil pesado provocaron cero llamadas al cargador y conservaron el estado. Con expulsión permitida hubo una llamada por ruta. Se midió admisión, sin medir RAM residente ni VRAM. |
| IPC04 · Gestos | El doble IPC fallaba al arrancar. Corregido el arranque, se rechazaron movimiento sin pulsación, reutilización y falta de foco. Una pulsación con foco permitió un uso. Parte del caso simula al padre. |
| Aislamiento y [THR01](evidence/THR01.md) | Al denegar el aislamiento Linux quedaron cero instancias. Se verificaron filtros seccomp, capacidades efectivas nulas, límites de hilos y progreso de otra sesión tras fallos. El diálogo y la pausa desde SDL quedaron fuera. |

## Incidencia pendiente de reproducibilidad

En la revisión, `release_desktop_profile` y `release_desktop_override_rejected` fallaron al combinar suites. Publicación por separado pasó 4/4. Falta aislar la compilación interna de navegación y comparar los ejecutables. La causa sigue sin confirmar.

```sh
./dev --remote case wasos-app _ --test nav --test release --all-features
./dev --remote case wasos-app _ --test release --all-features
```

La puerta pasó con publicación separada. Posteriormente [CTX01](evidence/CTX01.md) verificó 55/55 casos de proceso ABI con todas las features. Esa ejecución tampoco resuelve la incidencia conjunta.

## Evidencia

[Primera revisión](evidence/seguridad-2026-12-26.json) · [Multihilo](evidence/seguridad-2026-12-26-thr01.json) · [Segunda revisión](evidence/seguridad-2026-12-26-revision2.json) · [Ambos informes completos en ZIP](evidence/informes-seguridad-2026-12-26.zip)
