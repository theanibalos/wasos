# Evidencia de APP01 · Demo mínima de texto (`texto.wasm`)

## Propiedad comprobada

1. **Integración completa de M28 en `#![no_std]`:** `examples/texto/main.rs` (compilada a `www/texto.wasm` y enlazada como **Editor Texto** en `examples/index/main.rs`) combina `fs_pick_open`/`fs_pick_poll`/`fs_read`/`fs_write`/`fs_close`, `clipboard_read`/`clipboard_write`, `storage_get`/`storage_set`, `input_poll`, `surface_present` y `log` sin enviar el contenido privado del documento a logs.
2. **Flujo completo autorizado:** con un origen autorizado (`https://texto.example`), abre el archivo elegido en solo lectura, copia al portapapeles (`clipboard_write >= 0`), alterna y persiste el tema (`"theme"="light"`), y al reiniciar el host recupera la preferencia (`pref:light`).
3. **Contención de solo lectura y origen local:** con un archivo abierto en solo lectura y origen `local:texto.wasm`, editar en memoria (`E`) e intentar guardar (`S`) devuelve `write_denied`, el archivo original permanece intacto y no se persiste ninguna preferencia ni contenido en el directorio de almacenamiento.

## Archivos tocados

- `examples/texto/main.rs` (nuevo módulo mínimo de texto `#![no_std]`).
- `examples/index/main.rs` (tarjeta **Editor Texto** → `/texto.wasm`).
- `www/texto.wasm` y `www/index.wasm` (recompilados con `./dev --remote wasm`).
- `crates/wasos-app/tests/fs_abi.rs` (`local_text_workflow`, `local_text_denied_write`).

## Entorno y comandos

- **Destino:** `./dev --remote` (Debian 13 Xeon).
- `./dev --remote wasm` → exit `0`.
- `./dev --remote case wasos-app local_text_workflow --test fs_abi --all-features` → `ok` (`0.42s`).
- `./dev --remote case wasos-app local_text_denied_write --test fs_abi --all-features` → `ok` (`0.21s`).
- `./dev --remote case wasos-app remove_fs --test removal --all-features` → `ok` (`89.14s`).
- `./dev --remote case wasos-app remove_storage --test removal --all-features` → `ok` (`96.58s`).
- `./dev --remote case wasos-app remove_input --test removal --all-features` → `ok` (`89.37s`).
- `./dev --remote gate` (`target/m28-remote-gate.log`) → 141 bloques: 250 ok, 1 fallo (`wiring_modules_per_provider`, resuelto y re-verificado en `0.00s`).

## Ataque simulado y contención

- `local_text_denied_write` abre un archivo con `FileRights::Read` bajo origen `local:texto.wasm`, modifica la copia en memoria, intenta `fs_write` y cambia el tema con almacenamiento persistente activo. Verifica `write_denied`, archivo original sin modificar y `0` orígenes/entradas en disco.

## Limitaciones y relevo

- Pendiente prueba física interactiva desde el índice de laboratorio siguiendo [PRUEBA_FISICA_M28.md](../PRUEBA_FISICA_M28.md).
- **M28 completada.** Próxima fase: **M29 · Juegos y gráficos**. Siguiente ID habilitado: **TB02**.
