# La experiencia que queremos conseguir

Una persona —o un agente de IA— crea una herramienta, un servidor local o un juego (ligero o grande). Lo compila en un único archivo `.wasm`, lo sube a un servidor HTTPS o lo comparte directamente. Otra persona arrastra ese archivo o abre el enlace en WasOS y lo usa al instante, **sin instalar nada, sin dar acceso al resto del equipo y sin dejar que nada salga a internet si no lo autoriza**.

No buscamos sustituir a Chrome en la web clásica. Buscamos ser el entorno con **menor fricción para crear apps con IA**, **mejor rendimiento y menor consumo** que Chrome o Electron, y **control real de privacidad** para probar apps de toda la comunidad.

## Espacio para inventar

Queremos que alguien pueda crear desde una utilidad de 10 KB hasta un juego 3D grande o una herramienta con servidor local. El host ofrece capacidades generales, explica sus límites y protege al usuario. Cada autor decide cómo dibujar, organizar la interacción y combinar esas capacidades. Puede escribir su propio motor, adoptar uno de la comunidad o empezar con una plantilla.

Los ejemplos deben enseñar técnicas que se puedan separar y recombinar. Una lente de cristal puede servir para explorar un mapa, inspeccionar píxeles o inventar un instrumento visual. Ninguna de esas decisiones de interfaz forma parte del contrato de WasOS.

## Hipótesis de adopción y fricción con IA

La ventaja que queremos comprobar es la **mínima fricción para crear, probar y compartir apps —especialmente con IA—**, junto con la eficiencia en ejecución:

- Un solo archivo `.wasm` autocontenido, sin `node_modules`, bundlers ni manifiestos obligatorios para empezar.
- Un SDK pequeño y claro ([sdk/wasos-sdk](sdk/README.md), ~88 KB) con instrucciones directas para agentes ([sdk/AGENTS.md](sdk/AGENTS.md)) y diagnósticos claros cuando falta un import o se supera un límite.
- Medir los pasos manuales, errores, tiempo y tamaño desde una carpeta vacía hasta una app funcionando en otra máquina, comparado con un stack web moderno (Vite/WebGL) o Electron/Tauri.

## Distribución y privacidad

- **Caso mínimo** · Un `.wasm` autocontenido compatible, local o por HTTPS, sin registro, tienda, manifiesto obligatorio, formato propio ni servidor especializado.
- **Modo cerrado y servidores locales** · Una app o servidor local (`LOCAL` / `ESTANCO`, p. ej. `devserver.wasm`) puede trabajar en el equipo con la garantía de que **no filtra datos hacia internet** si el usuario no lo autoriza.
- **Aplicación con datos** · Puede leer archivos elegidos por el usuario o consultar recursos autorizados. Abrir un archivo local nunca concede acceso al resto de su carpeta.
- **Gran volumen y juegos grandes** · Los recursos pesados se separan y se cargan por demanda (*streaming* por rangos), con cuotas escalables aprobadas por el usuario. El manifiesto opcional puede describir bloques, integridad o contenido público; no se exige para el caso mínimo.
- **Herramientas** · El [SDK de Rust](sdk/README.md) ofrece piezas reutilizables. La [ABI pública](docs/GUIA_APPS.md) permite que otros lenguajes y motores se integren directamente.

## Casos que deben orientar el diseño

| Caso | Demostración |
|---|---|
| App hecha con IA | De carpeta vacía a `.wasm` compartido en un solo paso, con menor peso y RAM que una app web equivalente. |
| Servidor o herramienta local | Arrastrar `devserver.wasm` o una utilidad, usarla en `LOCAL`/`ESTANCO` y comprobar que nada sale afuera y que al cerrar se apaga. |
| Blog o lectura | Compartir la URL de un artículo, abrirla directamente y volver al anterior. |
| Visualización masiva | Consultar una región y registrar qué bytes se transfirieron. Los datos no consultados quedan en el servidor. |
| Mantenimiento | Inspeccionar un archivo elegido y exportar un informe sin obtener autoridad general sobre la máquina. |
| Juego (pequeño o grande) | Dibujar e interactuar con una superficie propia, escalar cuotas y *streaming* cuando haga falta, liberar recursos al cerrar y conservar otra pestaña activa. |

El host está escrito en Rust nativo. Las aplicaciones eligen su lenguaje y sus bibliotecas siempre que produzcan Wasm compatible con las interfaces ofrecidas. Un módulo que importe funciones específicas de otro entorno necesitará adaptación. El navegador deberá explicar qué import falta y qué versión soporta.
