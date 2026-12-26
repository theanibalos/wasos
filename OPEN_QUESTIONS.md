# Decisiones aplazadas

Estas preguntas orientan experimentos posteriores. Ninguna añade una dependencia al microkernel inicial.

## ¿Qué parte de la dirección puede controlar una aplicación?

El host determina el origen efectivo y presenta sus propios permisos e indicadores. Investigar cómo una aplicación puede solicitar una ruta, parámetros o fragmento y decidir entre añadir o reemplazar una entrada del historial. Considerar una dirección de publicación estable distinta de la URL física del binario.

**Experimento** · Compartir un artículo, abrirlo en frío en otro equipo, recargar, volver atrás y avanzar. Probar intento de simular otro origen, rutas ambiguas, historial inundado y una petición tardía de la pestaña anterior. No exponer métodos que permitan escribir la identidad confiable como texto libre.

**Decisión adoptada (M10)** · Una aplicación solo puede solicitar cambios en `path`, `query` y `fragment` dentro del mismo origen (`Push` o `Replace` sobre historial acotado). `VerifiedOrigin` permanece bajo control exclusivo del host y solo cambia mediante navegación explícita del host, avanzando la generación monotónica de navegación e invalidando solicitudes tardías de generaciones previas.

## ¿Cómo descubrir contenido sin ejecutar el binario?

Explorar un manifiesto público opcional con título, idioma, resumen, URL canónica y enlaces a recursos indexables por ruta. Para un blog, permitir una representación pública de cada artículo accesible sin ejecutar Wasm. Separar estos metadatos de permisos y de la tabla de bloques. Un buscador necesita entender el formato para aprovecharlo. Publicarlo por sí solo no garantiza indexación.

**Experimento** · Un lector independiente enumera dos artículos y recupera su texto sin ejecutar Wasm. Una app privada sin manifiesto sigue funcionando. Verificar que jamás se publican rutas locales, estados privados ni secretos del usuario.

## ¿Cómo ofrecer accesibilidad con dibujo libre?

Posponer la elección de tecnología y API. Estudiar foco, teclado, lectura, acciones, zoom y contenido dinámico con usuarios de tecnologías de asistencia. Evitar fijar un toolkit gráfico como requisito.

**Experimento** · Leer un artículo, activar un enlace y consultar una gráfica mediante teclado y lector de pantalla. Validar que el contenido no suplanta los controles del navegador. La primera demo gráfica no acredita accesibilidad.

## ¿Qué interfaz deben implementar los lenguajes?

Comparar módulos core y componentes, WIT y perfiles WASI cuando llegue el adaptador de ejecución. Definir qué acepta una URL directa y cómo se diagnostican imports incompatibles.

**Experimento** · Dos lenguajes producen aplicaciones compatibles con la misma operación observable. Al menos una debe funcionar sin SDK de WasOS. Un import desconocido debe fallar de forma comprensible y sin permisos adicionales.
