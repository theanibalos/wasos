# La experiencia que queremos conseguir

Una persona crea una herramienta para explorar datos. La compila, sube un archivo a su servidor HTTPS y comparte el enlace. Otra persona abre ese enlace en WasOS, selecciona un archivo local, consulta un gráfico y cierra la pestaña. Puede volver al mismo enlace mañana sin instalar ni desinstalar esa aplicación.

La misma experiencia debe servir para leer un blog, abrir una herramienta de mantenimiento compartida por un compañero o entrar en un juego. El navegador se instala una vez. Cada aplicación puede durar una tarde o años.

## Espacio para inventar

Queremos que alguien pueda crear una aplicación que a quienes diseñamos WasOS nunca se nos habría ocurrido. El host ofrece capacidades generales, explica sus límites y protege al usuario. Cada autor decide cómo dibujar, organizar la interacción y combinar esas capacidades. Puede escribir su propio motor, adoptar uno de la comunidad o empezar con una plantilla.

Los ejemplos deben enseñar técnicas que se puedan separar y recombinar. Una lente de cristal puede servir para explorar un mapa, inspeccionar píxeles o inventar un instrumento visual. Ninguna de esas decisiones de interfaz forma parte del contrato de WasOS.

## Hipótesis de adopción

La ventaja que queremos comprobar es la facilidad de creación, publicación y uso. Mediremos los pasos manuales y el tiempo desde un proyecto vacío hasta que otra persona lo abra en una segunda máquina. Registraremos por separado la instalación inicial de WasOS, las dependencias, los errores de compatibilidad y las intervenciones que requiera un agente. Rendimiento y seguridad siguen siendo requisitos de ingeniería.

## Distribución

- **Caso mínimo** · Un .wasm autocontenido compatible, local o por HTTPS, sin registro, tienda, manifiesto obligatorio, formato propio ni servidor especializado.
- **Aplicación con datos** · Puede leer archivos elegidos por el usuario o consultar recursos autorizados. Abrir un archivo local nunca concede acceso al resto de su carpeta.
- **Gran volumen** · Los recursos se pueden separar y cargar por demanda. El manifiesto opcional puede describir bloques, integridad o contenido público. No exigirlo para el caso mínimo.
- **Herramientas** · El [SDK de Rust](sdk/README.md) ofrece piezas reutilizables. La [ABI pública](docs/GUIA_APPS.md) permite que otros lenguajes y motores se integren directamente.

## Casos que deben orientar el diseño

| Caso | Demostración futura |
|---|---|
| Blog | Compartir la URL de un artículo, abrirla directamente y volver al anterior. |
| Visualización masiva | Consultar una región y registrar qué bytes se transfirieron. Los datos no consultados quedan en el servidor. |
| Aplicación local compartida | Abrir el mismo binario en dos equipos sin servidor ni acceso implícito a la red. |
| Mantenimiento | Inspeccionar un archivo elegido y exportar un informe sin obtener autoridad general sobre la máquina. |
| Juego | Dibujar e interactuar con una superficie propia, liberar recursos al cerrar y conservar otra pestaña activa. |

El host está escrito en Rust nativo. Las aplicaciones eligen su lenguaje y sus bibliotecas siempre que produzcan Wasm compatible con las interfaces ofrecidas. Un módulo que importe funciones específicas de otro entorno necesitará adaptación. El navegador deberá explicar qué import falta y qué versión soporta.
