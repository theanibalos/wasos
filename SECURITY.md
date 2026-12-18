# Modelo de amenazas inicial

Proteger el host, la identidad visible, los datos de cada sesión y la capacidad de las demás sesiones para seguir funcionando. Considerar hostiles los binarios, los metadatos de publicación, las entradas del bus y las respuestas remotas. Un archivo local o generado por un agente tampoco recibe permisos implícitos.

## Qué podemos demostrar en Fase 0

| Amenaza | Defensa y evidencia |
|---|---|
| Trama corrupta o gigante | K02 rechaza antes de reservar según tamaños no confiables. |
| Suplantación y reutilización de IDs | K03–K05 ligan puertos y permisos a generaciones y alcances. |
| Saturación o monopolio | K06–K07 acotan colas, distribuyen turnos y preservan el cierre. |
| Revocación con trabajo pendiente | K08 descarta mensajes y respuestas que han perdido autoridad. |
| Cierre o sustitución con referencias vivas | K09–K11 invalidan referencias y comprueban contadores. |
| Dependencias ocultas y fallos de integración | K12–K13 quitan proveedores y repiten el ciclo bajo carga. |

En esta fase el código nativo comparte proceso y es confiable. Los dobles simulan entradas hostiles. Estas pruebas no demuestran contención de un fallo nativo ni autorizan abrir aplicaciones de terceros.

## Condiciones para ampliar la exposición

- **Ejecución** · Sin WASI ambiental. Limitar tamaño, compilación, memoria, tablas, CPU y llamadas al host. Probar interrupción de bucles y recuperación del supervisor. Ejecutar contenido no confiable solo tras verificar el aislamiento del proceso.
- **Datos locales** · Entregar un recurso elegido y derechos mínimos. Distinguir leer, escribir y exportar. Evaluar la combinación de archivos y red. No otorgar acceso al shell del sistema por ser una herramienta de mantenimiento.
- **Red** · Separar la navegación iniciada por el host del acceso de la app a la red. Validar destino, resolución y conexión, incluidas variantes IPv6, redirecciones y destinos locales. Probar mediante simuladores sin relajar controles de producción.
- **Integridad** · El hash de un bloque comprueba correspondencia con el valor esperado. La procedencia de ese valor requiere una decisión de confianza independiente. Un manifiesto nunca puede conceder autoridad.
- **Interfaz** · Reservar identidad, avisos y permisos al host. El contenido de la app no modifica la identidad verificada. Tratar textos de descubrimiento y accesibilidad como datos no confiables.
- **Recursos externos** · Las cuotas del motor Wasm no limitan automáticamente GPU, codecs o E/S. Cada proveedor deberá probar su propio agotamiento, cancelación y recuperación.
- **Cadena de desarrollo** · Separar compilar fuentes ajenas de ejecutar el .wasm resultante. El navegador inicial solo abre artefactos. No ejecutar scripts de construcción incluidos por terceros al navegar.

Antes de publicar una versión para usuarios habrá que definir las plataformas admitidas, la actualización de dependencias vulnerables, los límites reales y el procedimiento de respuesta a incidentes.
