# Checklist activo de WasOS

**Fase 0 (`K01`–`K13`) y M01–M20 (`W01`–`X05`) completados** · Histórico completo de los 118 IDs cerrados en [ROADMAP_DONE.md](ROADMAP_DONE.md).

**Siguiente ID habilitado** · **`ST01`** (M25, pendiente de concretar ficha detallada antes de implementar).

## BUILD02 · Paralelismo del compilador remoto

- [x] **BUILD02** Medir la compilación limpia y la retirada en la VM. Ajustar solo los límites remotos con mejora observada, sin alterar el destino local, el contrato de las pruebas ni la caché persistente. Alcance en scripts/remote-build.sh, scripts/test-dev.py, manual y evidencia. Válida `test_remote_build_jobs` comprueba la orden de compilación. Adversarial `test_remote_nested_limit` evita multiplicar el máximo de trabajos en las compilaciones anidadas. Puerta acumulativa en Debian. [Evidencia](docs/evidence/BUILD02.md).

## BUILD01 · Compilación acotada y ejecución remota

- [x] **BUILD01** Reducir los símbolos de desarrollo y pruebas y limitar la concurrencia predeterminada de Cargo. Tras la interrupción térmica, ejecutar la regresión en una VM Debian aislada y recuperar el binario. Alcance en Cargo.toml, .cargo/config.toml, infra/builder, dev, scripts, manual, AGENTS.md, README y evidencia. Conservar release, aserciones, comprobaciones de desbordamiento y todas las pruebas de retirada. Válida `test_compact_profiles` verifica la configuración efectiva en desarrollo y pruebas. Adversarial `test_overflow_rejected` exige detectar el desbordamiento en ambos perfiles. Comparar browser con todas las features y pasar la puerta acumulativa. [Evidencia](docs/evidence/BUILD01.md).

## LAB01 · Laboratorio local de aplicaciones externas

- [x] **LAB01** Separar las demos en `examples/`, compartir los binarios de `www/` con A/tests y servirlos desde `infra/` por loopback. Mantener sin cambios el contrato wasos_v0 y los límites del host. Nginx en solo lectura, retirada con Compose down. Válida `test_lab_apps` comprueba catálogo, contenido y rangos. Negociación `test_lab_compression` compara los bytes tras descomprimir. Adversarial `test_lab_private_files` rechaza archivos ajenos y listados. Puerta acumulativa, pruebas afectadas y [evidencia](docs/evidence/LAB01.md).

## Puerta de cada ID

Orden estricto de arriba abajo. Un ID queda habilitado cuando el anterior tiene evidencia y está verde. Cada fila exige ambas pruebas y la regresión acumulada. Alcance P = `crates/wasos-protocol`, K = `crates/wasos-kernel`, W = `crates/wasos-worker`, Q = `crates/wasos-gpu`, A = `crates/wasos-app`, F = `fixtures`. Las pruebas de integración residen en `A/tests`. Los controles de arquitectura pueden emplear `cargo metadata` y fixtures sintéticos.

Usar `./dev gate` por defecto o `./dev --remote gate` para el destino remoto solicitado. Los dos ejecutan la siguiente puerta con la suite de navegación adicional. Usar `case` para los casos individuales según el [manual](docs/DESARROLLO.md).

Ejecutar en cada ID:

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo test --workspace --locked
python3 scripts/gen-ai-context.py --check
```

Ejecutar además cada caso por nombre con `cargo test --locked -p PAQUETE NOMBRE` y las features que correspondan. Confirmar que el caso aparece y pasa. Tras cambiar crates, features, contratos en `wasos-protocol` o módulos en `wasos-app/src/{wiring,host}/`, regenerar con `python3 scripts/gen-ai-context.py` antes de comprobar `--check`.

## M21 · Servicio de audio PCM acotado (`wasos-audio`)

**Objetivo** · Incorporar salida de audio PCM aislada por sesión con reloj monotónico de muestras reproducidas, control de silencio por pestaña/host y retirada física limpia de `wasos-audio` y sus dependencias del lockfile. Permite a las apps Wasm emitir sonido y música (y prepara el reloj de sincronización A/V para `M22`–`M23`). Depende de Fase 0 y M01–M20 verificados (`X05`).

**Contrato** · `AudioStreamId`, `AudioFormat`, `AudioLimits`, `AudioError`, `AudioStats` y `AudioBridge` en `crates/wasos-protocol/src/audio.rs`; `AudioService` (`AUDIO_PROVIDER_ID = 18`) en `crates/wasos-audio` con ring buffer PCM por sesión, reloj de reproducción y backend de salida inyectable para pruebas sin hardware; imports `wasos_v0::{audio_open, audio_write_pcm, audio_clock_ms, audio_close}` en `crates/wasos-worker/src/abi.rs`; feature opcional `audio` en `crates/wasos-app/src/{host/audio.rs, wiring/audio.rs}` y control de mute en `desktop.rs`.

**Autoridad y presupuesto** · Sin acceso directo a dispositivos de audio ni mezcla entre sesiones. Frecuencia, canales y buffers acotados por `AudioLimits` (máx. streams por sesión/globales, tamaño de ring buffer por sesión y bytes por escritura). El guest solo opera sobre `AudioStreamId` propios y nunca controla el mute global del host ni de otras pestañas.

**Cancelación y retirada** · Mutear o cerrar pestaña/sesión o ejecutar `Host::shutdown` detiene la salida, libera los ring buffers y deja los contadores de audio en `0`. Retirar `audio` en copia limpia borra `crates/wasos-audio` y `src/wiring/audio.rs`, limpia manifiestos y regenera `Cargo.lock` sin dependencias de audio.

**Alcance** · P, `crates/wasos-audio`, W, A, `www/audio.wasm`, `AI_CONTEXT.md` y sus pruebas por fila. K y `OPEN_QUESTIONS.md` intactos. Puerta acumulativa y evidencia en `docs/evidence/AUnn.md` por cambio.

- [x] **AU01 · P** Definir contrato de audio (`AudioStreamId`, `AudioFormat`, `AudioLimits`, `AudioError`, `AudioStats`, `AudioBridge`) en `crates/wasos-protocol/src/audio.rs` (0 deps, 0 `unsafe`) y re-exportarlo en `lib.rs`. Válida `audio_types` comprueba formatos, límites y conversiones válidas. Adversarial `malformed_audio_config` rechaza frecuencias, canales o tamaños fuera de cuota y desbordamientos. [evidencia](docs/evidence/AU01.md)
- [x] **AU02 · crates/wasos-audio, raíz** Crear `crates/wasos-audio` con `AudioService` (`AUDIO_PROVIDER_ID = 18`), ring buffer PCM por sesión, reloj monotónico de muestras reproducidas, mute por sesión, cuotas y salida inyectable para pruebas sin hardware. Válida `audio_pcm_stream_and_clock` verifica reproducción, avance de reloj y drenado. Adversarial `audio_quota_and_isolation_attack` bloquea exceso de buffer/streams, escrituras ajenas y fugas entre sesiones. [evidencia](docs/evidence/AU02.md)
- [x] **AU03 · W, A** Añadir imports `wasos_v0::{audio_open, audio_write_pcm, audio_clock_ms, audio_close}` en `crates/wasos-worker/src/abi.rs`, conectar `crates/wasos-app/src/{host/audio.rs, wiring/audio.rs}`, añadir `remove_audio` en `crates/wasos-app/tests/removal.rs` y actualizar `AI_CONTEXT.md`. Válida `audio_feature` y `audio_wasm_playback`. Adversarial `audio_wasm_sandbox_attack` rechaza punteros OOB, handles ajenos y firmas inválidas. Retirada `remove_audio`. [evidencia](docs/evidence/AU03.md)
- [x] **AU04 · A, www** Conectar control de mute y silencio automático al cerrar pestaña/apagar host en `desktop.rs` y compilar demo `#![no_std]` (`www/audio.wasm`). Válida `desktop_audio_tab_lifecycle`. Adversarial `desktop_audio_mute_and_close_attack` verifica que una pestaña muteada o cerrada no filtra muestras ni impide progreso de otra. Retirada `remove_audio`, `remove_display`. [evidencia](docs/evidence/AU04.md)
- [x] **AU05 · crates/wasos-audio, A** Añadir sink multiplataforma de salida física (`cpal` confinado en `crates/wasos-audio`) implementando `AudioOutputSink` con respaldo automático a `NullAudioSink` si no hay hardware, conectar `install_audio_system` en `desktop.rs` (y atajo de mute en la ventana) y comprobar en `remove_audio` que `cpal` desaparece de `Cargo.lock`. Válida `audio_system_sink_fallback_or_open` comprueba apertura o fallback limpio sin pánico. Adversarial `audio_system_sink_muted_and_drop_attack` verifica que mutear o cerrar libera el flujo sin filtrar muestras ni bloquear. Retirada `remove_audio`. [evidencia](docs/evidence/AU05.md)

## M22 · Texturas 2D / YUV en `wasos-gpu` para video fluido

**Objetivo** · Añadir texturas 2D mutables y planos RGBA/YUV a `wasos-gpu` y `wasos_v0` para subir frames de video directo a la GPU (zero-readback) sin convertir YUV→RGBA en CPU. Depende de M18 (`Q04`) y M20 (`X05`).

**Contrato** · `GpuTextureFormat::{Rgba8Unorm, R8Unorm}`, `GpuTextureDesc` y comandos de textura en `crates/wasos-protocol/src/gpu.rs`; soporte de texturas mutables en `crates/wasos-gpu`; imports `wasos_v0::{gpu_create_texture, gpu_write_texture}` en `crates/wasos-worker/src/abi.rs` y actualización de `AI_CONTEXT.md`.

**Autoridad y presupuesto** · Cuotas de VRAM y dimensiones máximas contabilizadas junto al presupuesto actual de `wasos-gpu`; validación Naga de shaders y comprobación de ownership/OOB antes de escribir texturas.

**Cancelación y retirada** · Cerrar sesión o retirar `gpu` libera texturas y devuelve la VRAM contabilizada a `0`; `remove_gpu` sigue eliminando `wasos-gpu` y `wgpu` de `Cargo.lock`.

**Alcance** · P, Q, W, A, `AI_CONTEXT.md` y sus pruebas por fila. K y `OPEN_QUESTIONS.md` intactos. Puerta acumulativa y evidencia en `docs/evidence/TXnn.md` por cambio.

- [x] **TX01 · P** Extender `crates/wasos-protocol/src/gpu.rs` con `GpuTextureFormat::{Rgba8Unorm, R8Unorm}`, `GpuTextureDesc`, comandos de textura y límites VRAM/dimensiones. Válida `gpu_texture_types` comprueba roundtrip y cuotas. Adversarial `malformed_gpu_texture_commands` rechaza dimensiones nulas/excesivas, formatos inválidos y truncamientos. [Evidencia](docs/evidence/TX01.md).
- [x] **TX02 · Q** Implementar texturas 2D mutables y planos RGBA/YUV en `crates/wasos-gpu` contabilizadas en VRAM, zero-readback, validación Naga y limpieza por sesión. Válida `gpu_texture_quad_render`. Adversarial `gpu_texture_vram_and_owner_attack` bloquea exceso de VRAM, handles ajenos y subidas con stride/tamaño erróneo. [Evidencia](docs/evidence/TX02.md).
- [x] **TX02B · P, Q, A** Exponer creación, escritura y enlace de planos mediante `GpuBridge`. Prerrequisito de TX03 porque el trabajador solo recibe el puente y los métodos de TX02 son exclusivos del servicio concreto. Alcance en el contrato GPU, su implementación y el adaptador de la app. Válida `gpu_texture_bridge_planes` crea y enlaza planos a través del puente. Adversarial `gpu_texture_bridge_owner_attack` rechaza escrituras y mezclas de planos ajenos. Retirada `remove_gpu`. [Evidencia](docs/evidence/TX02B.md).
- [x] **TX03 · W, A** Exponer imports `wasos_v0::{gpu_create_texture, gpu_write_texture}` en `crates/wasos-worker/src/abi.rs`, probar shader WGSL YUV→RGB y actualizar `AI_CONTEXT.md`. Válida `gpu_wasm_video_texture_frame`. Adversarial `gpu_wasm_texture_oob_attack` rechaza punteros OOB, exceso de cuota y handles inválidos. Retirada `remove_gpu`. [Evidencia](docs/evidence/TX03.md).

## M23 · Manifiesto de recursos verificados y reproductor A/V progresivo

**Objetivo** · Permitir que una aplicación publicada declare opcionalmente sus assets verificados (video, audio, texturas, modelos) en un manifiesto sin privilegios para que el host los autorice y monte automáticamente al navegar, culminando con un reproductor A/V progresivo sincronizado. Depende de M19 (`T09`), M21 (`AU04`) y M22 (`TX03`).

**Contrato** · Formato de manifiesto opcional en `crates/wasos-protocol/src/manifest.rs` (metadatos sin permisos ni secretos + lista de recursos `(nombre, url, root_blake3, size, index_url)`); auto-montaje en `Host` y `desktop.rs`; reproductor demo `#![no_std]` (`www/player.wasm`) con streaming `WASBAO02`, video por textura GPU y audio sincronizado con el reloj de `wasos-audio`.

**Autoridad y presupuesto** · Un manifiesto nunca otorga permisos ni puede alterar `VerifiedOrigin`, saltarse cuotas ni apuntar fuera de las políticas de origen del host; tamaño de manifiesto y número máximo de entradas acotados. Las apps sin manifiesto siguen funcionando igual.

**Cancelación y retirada** · Cambiar `NavGeneration`, cerrar pestaña o ejecutar `Host::shutdown` invalida recursos montados y cancela descargas/audio/texturas en curso. La retirada física sigue pasando `remove_audio`, `remove_gpu`, `remove_blocks`, `remove_https` y `remove_nav`.

**Alcance** · P, A, `www/player.wasm`, `AI_CONTEXT.md` y sus pruebas por fila. K y `OPEN_QUESTIONS.md` intactos. Puerta acumulativa y evidencia en `docs/evidence/AVnn.md` por cambio.

- [x] **AV01 · P, A** Definir y parsear el formato de manifiesto verificable opcional en `crates/wasos-protocol/src/manifest.rs` (metadatos sin permisos ni secretos + lista `(nombre, url, root_blake3, size, index_url)`). Válida `manifest_parse_and_bind`. Adversarial `malformed_manifest_and_origin_spoof` rechaza manifiestos truncados, exceso de entradas, URLs prohibidas e intentos de suplantar origen. [Evidencia](docs/evidence/AV01.md).
- [x] **AV02 · A** Integrar auto-montaje de recursos verificados en `Host` y `desktop.rs` al navegar/cargar una app, invalidando al cambiar `NavGeneration` o cerrar pestaña (apps sin manifiesto siguen funcionando). Válida `host_manifest_progressive_mount`. Adversarial `host_manifest_tamper_and_stale_gen` rechaza índice/raíz alterados y uso tras navegación. Retirada `remove_blocks`, `remove_https`, `remove_nav`. [Evidencia](docs/evidence/AV02.md).
- [x] **AV03 · A, www** Compilar reproductor A/V `#![no_std]` (`www/player.wasm`) con streaming progresivo verificado (`WASBAO02`), video por textura GPU y audio sincronizado por reloj de `wasos-audio`, con pausa/cierre limpio bajo carga. Válida `progressive_av_sync_playback`. Adversarial `progressive_av_tamper_and_shutdown_attack`. Retirada `remove_audio`, `remove_gpu`, `remove_blocks`. [Evidencia](docs/evidence/AV03.md).

## M24 · Red dinámica acotada para apps Wasm (`wasos_v0`)

**Objetivo** · Permitir a las apps Wasm (`wasos_v0`) realizar peticiones HTTP/HTTPS dinámicas asíncronas y, al cerrar `NW03`, transporte bidireccional acotado para contenido en vivo, restringidos al mismo `VerifiedOrigin` o a destinos HTTPS aprobados explícitamente por el host, sin acceso directo a sockets ni a direcciones privadas. Depende de M09 (`N01`–`N04`), M10 (`V01`–`V04`), M15 (`A01`–`A04`) y M23 (`AV03`).

**Contrato** · Tipos y políticas de fetch asíncrono (`FetchRequestId`, `FetchMethod`, `FetchHeader`, `FetchLimits`, `FetchRequest`, `FetchResponseMeta`, `FetchPoll`, `FetchStats`, `FetchError`, `FetchOriginPolicy`, `FetchBridge`) en `crates/wasos-protocol/src/net.rs` (0 deps, 0 `unsafe`) y re-exportados en `lib.rs` (sin alterar `NetUrl`, `NetRequest`, `NetResponse`, `NetMethod`, `NetLimits`); implementación asíncrona y cola acotada en `wasos-net`/`wasos-https` con imports `wasos_v0::{fetch_start, fetch_poll, fetch_cancel}` en `crates/wasos-worker/src/abi.rs` (`NW02`); contrato WebSocket RFC 6455 (`WsChannelId`, `WsMessageKind`, `WsMessage`, `WsLimits`, `WsPoll`, `WsStats`, `WsError`, `WsUrl`, `WsOriginPolicy`, `WsConnection`, `WsTransport`, `WsBridge`) en `crates/wasos-protocol/src/ws.rs` (0 deps, 0 `unsafe`, sin alterar `Net*` ni `Fetch*`), cliente RFC 6455 sobre TCP/TLS reutilizando `rustls` en `crates/wasos-https/src/ws.rs` (0 deps nuevas), ejecutor con colas RX/TX acotadas y backpressure en `crates/wasos-net/src/ws.rs`, e imports `wasos_v0::{ws_open, ws_send, ws_recv, ws_close}` en `crates/wasos-worker/src/abi.rs` y `Host` (`NW03`).

**Autoridad y presupuesto** · Por defecto sin red para apps locales (`local:...`) y solo mismo origen exacto (esquema + host + puerto) para apps web; cross-origin requiere concesión explícita del host solo por `https://` / `wss://` y validando `is_public_ip` (anti-SSRF). Cabeceras prohibidas bloqueadas (`Host`, `Content-Length`, `Transfer-Encoding`, `Connection`, `Cookie`, `Origin`, `Referer`, `Proxy-*`, `Sec-*`, `Upgrade`, etc.). Cuotas estrictas de URL, cabeceras, cuerpo petición/respuesta, concurrencia por sesión/global, timeout, tamaño de mensaje WS (máx. 256 KiB), canales por sesión/global y colas RX/TX acotadas (backpressure con `QueueFull` y pausa de lectura sin descartes silenciosos).

**Cancelación y retirada** · Cambiar `NavGeneration`, cerrar pestaña/sesión o ejecutar `Host::shutdown` cancela peticiones/canales en vuelo y deja contadores en `0`. Retirar `net`/`https` en copia limpia sigue pasando `remove_net` y `remove_https` sin dejar dependencias residuales en `Cargo.lock`.

**Alcance** · `NW01`: P (`crates/wasos-protocol/src/net.rs`, `tests/structure.rs`, `tests/fetch.rs`), `AI_CONTEXT.md` y evidencia. `NW02`: `crates/wasos-net`, `crates/wasos-https`, W, A y pruebas de integración/retirada. `NW03`: P (`crates/wasos-protocol/src/ws.rs`, `lib.rs`, `tests/structure.rs`, `tests/ws.rs`), `crates/wasos-net/src/ws.rs`, `crates/wasos-https/src/ws.rs`, W, A, `AI_CONTEXT.md` y pruebas de integración/retirada. K y `OPEN_QUESTIONS.md` intactos. Puerta acumulativa y evidencia en `docs/evidence/NWnn.md` por fila.

- [x] **NW01 · P** Definir contrato de peticiones HTTP/HTTPS asíncronas (`FetchRequestId`, `FetchMethod`, `FetchHeader`, `FetchLimits`, `FetchRequest`, `FetchResponseMeta`, `FetchPoll`, `FetchStats`, `FetchError`, `FetchOriginPolicy`, `FetchBridge`) en `crates/wasos-protocol/src/net.rs` (0 deps, 0 `unsafe`), preservando contratos existentes de `Net*`. Válida `fetch_contract_valid` comprueba límites, métodos, cabeceras seguras, resolución de mismo origen/grant explícito, codificación de metadatos y `FetchBridge`. Adversarial `malformed_fetch_and_origin_bypass` rechaza límites/métodos inválidos, cabeceras prohibidas/CRLF, cuerpo en `GET`/`HEAD`, exceso de tamaño/cuota, downgrade HTTPS→HTTP, origen local con red implícita, IP no públicas y metadatos truncados/corruptos. [Evidencia](docs/evidence/NW01.md).
- [x] **NW02 · crates/wasos-net, crates/wasos-https, W, A** Implementar ejecutor asíncrono acotado con cuotas de concurrencia/tamaño, fijación de IP y cancelación por `NavGeneration`, y exponer imports `wasos_v0::{fetch_start, fetch_poll, fetch_cancel}` en `crates/wasos-worker/src/abi.rs` y `Host`. Válida `wasm_fetch_same_origin_and_granted`. Adversarial `wasm_fetch_quota_ssrf_and_stale_gen_attack`. Retirada `remove_net`, `remove_https`. [Evidencia](docs/evidence/NW02.md).
- [x] **NW03 · P, crates/wasos-net, crates/wasos-https, W, A** Contrato y transporte bidireccional acotado WebSocket RFC 6455 (`ws://` loopback y `wss://` sobre `rustls`, 0 deps nuevas, 0 `unsafe` en P/net/https) con tamaño máximo de mensaje, cuota de canales por sesión/global, colas RX/TX acotadas con backpressure real (`QueueFull` / pausa de lectura), fijación de IP anti-SSRF, cancelación por `NavGeneration` e imports `wasos_v0::{ws_open, ws_send, ws_recv, ws_close}`. Válidas `ws_contract_valid` (en `wasos-protocol/tests/ws.rs`) y `wasm_ws_live_echo_and_granted` (en `wasos-app/tests/ws.rs`). Adversariales `malformed_ws_and_origin_bypass` (en `wasos-protocol/tests/ws.rs`), `ws_rfc6455_invalid_frames_rejected` (en `wasos-https/tests/ws.rs`) y `wasm_ws_quota_backpressure_ssrf_and_stale_gen_attack` (en `wasos-app/tests/ws.rs`). Retirada `remove_net`, `remove_https`, `remove_abi`. [Evidencia](docs/evidence/NW03.md).

## M25 · Almacenamiento persistente por origen (`wasos-storage`), archivos y portapapeles

*En espera de concretar ficha detallada usando la plantilla al cerrar M24.*

- [ ] **ST01** Servicio opcional `wasos-storage` con cuota en disco aislada por `VerifiedOrigin`.
- [ ] **ST02** Exponer diálogo de archivos elegido por usuario (`wasos-fs`) a `wasos_v0` bajo gesto explícito.
- [ ] **ST03** Entrada de texto Unicode/IME y portapapeles acotado tras activación explícita del usuario.

## M26 · Aislamiento por proceso para pestañas interactivas, periféricos y decodificación nativa opcional

*En espera de concretar ficha detallada usando la plantilla al cerrar M25.*

- [ ] **IS01** Ejecutar instancias ABI pesadas en proceso hijo aislado (`ProcessWorker`) con cuotas y recuperación ante crash.
- [ ] **IS02** Throttle/pausa de pestañas en segundo plano y soporte opcional de gamepad.
- [ ] **IS03** Evaluar servicio opcional `wasos-media` aislado en proceso hijo para decodificación nativa/hardware cuando Wasm no baste.

## Piezas en espera

Accesibilidad, metadatos públicos y selección de ABI tienen [preguntas de diseño](OPEN_QUESTIONS.md). Mantener las demás extensiones en espera hasta activar su hito con ficha concreta.

## Plantilla para activar una pieza

Registrar objetivo observable, dependencias ya verificadas, rutas permitidas, contrato mínimo, autoridad que recibe, presupuesto, cancelación, prueba válida, prueba adversarial, prueba de retirada y evidencia de cierre. Si se necesitan varias propiedades independientes, crear un ID para cada una antes de programar.
