# Evidencia PUB01 · Crear y publicar una app mínima

- **Estado:** Cerrado `[x]` (verificado en `./dev --remote`).
- **Propiedad comprobada:** Una app `#![no_std]` sin SDK ni manifiesto opcional (`.wasman`) se compila desde un directorio temporal usando `rustc` con los flags de `examples/build.sh`, se sirve por HTTPS local y responde a eventos de teclado en `wasos_v0`. Un módulo con import desconocido (`env::unknown_entry`) se rechaza antes de ejecutar `wasos_init` sin crear instancias ni confirmar navegación.
- **Archivos tocados:**
  - `docs/DESARROLLO.md` (sección «Crear y publicar una app mínima (PUB01)»)
  - `crates/wasos-app/tests/browser.rs` (`publish_minimal_wasm`, `publish_unknown_import`)
- **Entorno:** `./dev --remote` (Debian 13 Xeon).
- **Comandos ejecutados:**
  - `./dev --remote case wasos-app publish_ --test browser --all-features`
- **Resultados por caso:**
  - `publish_minimal_wasm` → `ok` (`0.21s`)
  - `publish_unknown_import` → `ok` (`0.21s`)
- **Ataque simulado y contención:** Módulo Wasm que importa `env::unknown_entry` y lo invoca en `wasos_init`; rechazado con `LoadError::Abi(AbiError::ForbiddenImport)`, `active_instances == 0` y `nav_current(sid).is_none()`.
- **Catálogo de laboratorio (`index.wasm`):** Verificado que los 11 ejemplos en `examples/*/main.rs` (`audio`, `blog`, `canvas`, `cursor`, `cyberrun`, `paddle`, `player`, `progressive`, `raymarch`, `scene3d`, `texto`) ya están enlazados en `examples/index/main.rs`.
- **Puerta acumulativa:** `./dev --remote gate` (registrado en `target/m30-remote-gate.log`).
- **Próximo ID habilitado:** `C06` (en curso en este mismo lote M30).
