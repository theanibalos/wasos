# Lista de pruebas físicas de M28

Ejecutar después de compilar el escritorio local con:

```sh
./dev build
```

> Nota: `www/texto.wasm` y `www/index.wasm` ya fueron compilados por `./dev --remote wasm`.

## 1. KV02 · Almacenamiento privado optativo y orígenes `local:` efímeros

1. **Modo memoria por defecto** (sin `--storage-dir`):
   ```sh
   ./target/wasos-desktop --desktop www/texto.wasm
   ```
   - Pulsa `T` para alternar el tema (debe cambiar entre oscuro y claro).
   - Cierra y vuelve a abrir: debe regresar al tema oscuro (memoria efímera).
2. **Almacenamiento persistente optativo** (`--storage-dir`):
   ```sh
   mkdir -p /tmp/wasos-m28-store
   ./target/wasos-desktop --desktop www/texto.wasm --storage-dir /tmp/wasos-m28-store
   ```
   - Verifica que en la barra superior aparece `LOCAL·EFIMERO <hash>` (los orígenes `local:<nombre>` no persisten en disco por nombre de archivo).
   - Pulsa `T`, cierra y verifica que `/tmp/wasos-m28-store` sigue vacío.
3. **Persistencia con origen autorizado (`http://localhost:8080`)**:
   ```sh
   ./dev lab
   ./target/wasos-desktop --desktop http://localhost:8080/texto.wasm --storage-dir /tmp/wasos-m28-store
   ```
   - Pulsa `T` (cambia a tema claro).
   - Cierra y vuelve a abrir el mismo comando: debe iniciar directamente en **tema claro**.

## 2. OS03 · Portapapeles SDL3

1. Abre un editor del sistema (o terminal) y copia un texto UTF-8, por ejemplo: `Hola WasOS · café 日本語`.
2. Con `texto.wasm` abierto en el escritorio:
   - Pulsa `V` para pegar y verifica que el contenido aparece en el lienzo.
   - Pulsa `C` para copiar de vuelta al portapapeles del SO y pégalo en el editor del sistema.
3. Cierra WasOS y vuelve a pegar en el editor del sistema: **el texto del portapapeles global NO debe borrarse al cerrar WasOS**.

## 3. OS04 · IME (composición, cursor, confirmación y cancelación)

1. Con un método de entrada con composición (ej. `IBus`, `fcitx5` o teclado muerto para `á`/`ñ`/`日本語`):
   - Pulsa `L` para editar la barra de direcciones y escribe una palabra con acento o carácter multibyte; confirma que se inserta una sola vez.
   - Inicia composición en una pestaña activa y cambia a otra pestaña (`Ctrl+T` o clic) o a la barra (`L`): confirma que **no llega texto residual** a la otra pestaña ni a la barra.
2. Anotar escritorio (Wayland/X11) y método de entrada usado si se registra en evidencia.

## 4. APP01 · Demo mínima `texto.wasm`

1. Desde el índice (`http://localhost:8080/index.wasm`), abre la tarjeta **Editor Texto**.
2. Crea un archivo de prueba:
   ```sh
   echo "Original de prueba M28" > /tmp/nota-m28.txt
   ```
3. En `texto.wasm`:
   - Pulsa `O` para abrir `/tmp/nota-m28.txt` con el diálogo nativo (permiso de solo lectura). La franja superior pasa a verde.
   - Pulsa `E` para añadir `" [edit]"` a la copia en memoria (franja amarilla).
   - Pulsa `S` para intentar guardar sobre el permiso de solo lectura (franja roja = denegado).
   - Comprueba en terminal que el archivo original sigue intacto:
     ```sh
     cat /tmp/nota-m28.txt
     ```
     Debe seguir mostrando `Original de prueba M28`.
   - Pulsa `C` para copiar, `T` para alternar/guardar tema (franja morada).
4. Si levantaste `./dev lab`, ciérralo al terminar con `./dev down`.
