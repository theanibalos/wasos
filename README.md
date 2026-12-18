# WasOS

Un navegador nativo para abrir aplicaciones WebAssembly desde una URL o un archivo local. La apuesta es que publicar software sea tan sencillo como compartir un enlace.

**Estado** · Fase 0 completada, K01–K13 verificados. El binario arranca sin proveedores por defecto. Las features alpha y beta activan los dobles de prueba. Aún no ejecuta Wasm.

```sh
cargo run --locked -p wasos-app
cargo test --workspace --locked
cargo test --locked -p wasos-app --test scenario
```

| Para entender… | Leer |
|---|---|
| Qué queremos facilitar y cómo medirlo | [Visión](VISION.md) |
| Qué decisiones conservar al cambiar piezas | [Principios](PRINCIPLES.md) |
| Qué pertenece al núcleo | [Arquitectura](ARCHITECTURE.md) |
| Qué ataques debe resistir cada frontera | [Modelo de amenazas](SECURITY.md) |
| Qué construir ahora y cómo demostrarlo | [Checklist](ROADMAP_CHECKLIST.md) |
| Cómo retomar el trabajo con otro agente | [Instrucciones](AGENTS.md) |
| Qué falta investigar antes de decidir | [Preguntas abiertas](OPEN_QUESTIONS.md) |

Para continuar con otro agente

> Lee AGENTS.md y toma solo el primer ID abierto de M01 en ROADMAP_CHECKLIST.md.
