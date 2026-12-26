# Arquitectura · Primer corte del microkernel

El primer programa será un anfitrión de diagnóstico con dos sesiones simuladas. El núcleo debe permitir una operación autorizada, negar otra, retirar un servicio y cerrar una sesión bajo carga mientras la otra conserva su capacidad de progresar.

## Árbol previsto para la Fase 0

```text
Cargo.toml                         workspace virtual
Cargo.lock
crates/
  wasos-protocol/src/              contratos y codec binario
  wasos-kernel/src/                sesiones, capacidades, cuotas y router
  wasos-app/src/
    main.rs                        entrada y código de salida
    wiring.rs                      único punto de composición
  wasos-app/tests/                 escenarios de integración
fixtures/                          proveedores de ensayo opcionales desde K10
```

Crear rutas cuando el ID correspondiente las necesite. El protocolo no depende de crates propios. Kernel y proveedores solo importan protocol dentro de WasOS. La app reúne implementaciones en wiring.rs. Ningún otro archivo registra proveedores concretos. Los tests externos pueden lanzar el binario e inspeccionar su resultado.

## Fronteras

| Componente | Responsabilidad | Desconoce |
|---|---|---|
| protocol | IDs, errores tipados, mensajes y traits de frontera | Implementaciones y dispositivos |
| kernel | Identidad, ciclo de vida, comprobación de permisos, contabilidad y enrutamiento | URL, GPU, formatos de archivo, Wasmtime |
| app | Elegir e iniciar proveedores, política inicial del host y diagnóstico | Lógica de los servicios |
| proveedor | Validar y realizar las operaciones de su dominio | Implementaciones de otros proveedores |

El contrato interno del host y los imports del guest evolucionan por separado. Los traits Rust se usan dentro del proceso. Solo los mensajes serializados pasan por el bus. Al introducir un transporte, su trait también vivirá en protocol. No diseñar su API durante K01.

## Camino de una operación

1. El host abre una sesión y obtiene un puerto ligado a su identidad y generación. El router deriva el emisor del puerto. Una identidad enviada por la aplicación carece de autoridad.
2. Una decisión confiable concede una operación sobre un recurso y un proveedor concretos. El titular recibe una referencia opaca. Poseer un número de recurso no autoriza su uso.
3. El kernel verifica vigencia, titular, operación, destino, generación del proveedor y cuota. Si la cola está llena responde Full sin esperar. Un destino ausente devuelve Unavailable.
4. Antes de entregar se vuelven a verificar permisos. Las respuestas llevan correlación y se aceptan una vez, desde el proveedor esperado y para la misma generación.
5. Al revocar, invalidar primero y cancelar lo pendiente. Un proveedor con efectos diferidos debe comprobar autorización al confirmar el efecto. Una revocación no deshace acciones ya consumadas.
6. Cerrar pasa de activa a cerrando y finalmente cerrada. Denegar entradas nuevas desde el inicio del cierre. Liberar colas, referencias y cuotas. Repetir el cierre es seguro.

## Control y datos

Para los primeros tests se propone una trama máxima de 4096 bytes, cabecera incluida. Definir versión, tipo y longitud con enteros de ancho fijo y orden de bytes explícito. Rechazar longitudes incompatibles antes de reservar. Límites inyectables en tests para saturar colas pequeñas sin depender de tiempos de máquina.

El bus lleva órdenes y referencias. Los bloques, imágenes y audio usarán un plano de datos separado cuando se necesite. Antes de introducirlo habrá que especificar propietario, derechos, rango, cuotas, sellado, vida de préstamos y reutilización. No enviar punteros nativos por el bus.

## Composición y retirada

Usar dependencias opcionales por feature en la app y patrones de miembros Cargo donde existan plugins. Arrancar sin proveedores debe funcionar. Registrar un ID duplicado falla de manera explícita. Distinguir desactivar una feature, retirar una instancia en ejecución y borrar el crate de una copia de trabajo. Cada operación tiene su propia prueba.

## Después del núcleo

Incorporar por separado el adaptador Wasmtime, aislamiento del SO, shell, presentación, input, archivos y HTTPS. Un servicio de red seleccionará transportes por esquema y aplicará políticas de origen. El almacenamiento, streaming, audio y gráficos avanzados llegarán en incrementos posteriores. Consultar el [orden y sus pruebas](ROADMAP_CHECKLIST.md). El kernel nunca necesita importar estas implementaciones.
