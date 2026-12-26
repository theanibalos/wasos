# Principios de WasOS

1. **Una URL o un archivo bastan para empezar.** Mantener viable el .wasm autocontenido. Las extensiones son optativas.
2. **La aplicación controla su superficie.** Elige motor gráfico, tipografía, disposición e interacción. El navegador carece de HTML, CSS, JS y DOM como requisitos de ejecución.
3. **La identidad visible es fiable.** El host conserva la autoridad sobre el origen real, los permisos y los indicadores de seguridad. La API de rutas sigue abierta.
4. **La autoridad se concede por operación y recurso.** Empezar sin permisos. Toda concesión tiene titular, límites y mecanismo de revocación.
5. **Cerrar termina la sesión.** Invalidar accesos, cancelar trabajo pendiente y liberar recursos. La persistencia requiere una política explícita.
6. **El núcleo mantiene mecanismos comunes.** Las reglas específicas de URL, archivos, renderizado o ejecución Wasm pertenecen a sus adaptadores y servicios.
7. **Cada pieza se puede sustituir.** Un solo punto de composición, contratos versionados y pruebas con dobles. Eliminar un proveedor opcional deja utilizable el resto.
8. **La seguridad se prueba en cada cambio.** Cada tarea incluye un caso válido y otro hostil. Un fallo de aislamiento bloquea el avance.
9. **La evolución es incremental.** Un ID, una propiedad observable y un relevo. El diseño de piezas futuras se concreta cuando llega su turno.
10. **Preferir estándares abiertos.** Justificar cualquier requisito nuevo por una necesidad demostrada. Ningún lenguaje de aplicación ni infraestructura central son obligatorios.
