# La experiencia que queremos conseguir

Una persona crea una herramienta para explorar datos. La compila, sube un archivo a su servidor HTTPS y comparte el enlace. Otra persona abre ese enlace en WasOS, selecciona un archivo local, consulta un gráfico y cierra la pestaña. Puede volver al mismo enlace mañana sin instalar ni desinstalar esa aplicación.

La misma experiencia debe servir para leer un blog, abrir una herramienta de mantenimiento compartida por un compañero o entrar en un juego. El navegador se instala una vez. Cada aplicación puede durar una tarde o años.

## Hipótesis de adopción

La ventaja que queremos comprobar es la facilidad de creación, publicación y uso. Mediremos los pasos manuales y el tiempo desde un proyecto vacío hasta que otra persona lo abra en una segunda máquina. Registraremos por separado la instalación inicial de WasOS, las dependencias, los errores de compatibilidad y las intervenciones que requiera un agente. Rendimiento y seguridad siguen siendo requisitos de ingeniería.

## Distribución

- **Caso mínimo** · Un .wasm autocontenido compatible, local o por HTTPS, sin registro, tienda, manifiesto obligatorio, formato propio ni servidor especializado.
- **Aplicación con datos** · Puede leer archivos elegidos por el usuario o consultar recursos autorizados. Abrir un archivo local nunca concede acceso al resto de su carpeta.
- **Gran volumen** · Los recursos se pueden separar y cargar por demanda. El manifiesto opcional puede describir bloques, integridad o contenido público. No exigirlo para el caso mínimo.
- **Herramientas** · Un futuro kit puede ofrecer piezas reutilizables para humanos y agentes. Poder prescindir de él será una prueba de interoperabilidad.

## Casos que deben orientar el diseño

| Caso | Demostración futura |
|---|---|
| Blog | Compartir la URL de un artículo, abrirla directamente y volver al anterior. |
| Visualización masiva | Consultar una región y registrar qué bytes se transfirieron. Los datos no consultados quedan en el servidor. |
| Aplicación local compartida | Abrir el mismo binario en dos equipos sin servidor ni acceso implícito a la red. |
| Mantenimiento | Inspeccionar un archivo elegido y exportar un informe sin obtener autoridad general sobre la máquina. |
| Juego | Dibujar e interactuar con una superficie propia, liberar recursos al cerrar y conservar otra pestaña activa. |

El host será Rust nativo. Las aplicaciones eligen su lenguaje y sus bibliotecas siempre que produzcan Wasm compatible con las interfaces ofrecidas. Un módulo que importe funciones específicas de otro entorno necesitará adaptación. El navegador deberá explicar qué import falta y qué versión soporta.
