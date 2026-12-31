# AI_CONTEXT — Mapa vivo del microkernel WasOS

> Generado automáticamente por `scripts/gen-ai-context.py` (Python stdlib, retirable).
> Regenerar tras cambios estructurales: `python3 scripts/gen-ai-context.py` · Verificar deriva y fronteras: `python3 scripts/gen-ai-context.py --check`.

## Fronteras invariantes

- `wasos-protocol`: 0 dependencias externas o del workspace y 0 `unsafe`.
- `wasos-kernel`: solo depende de `wasos-protocol`.
- Servicios y fixtures: sin acoplamiento lateral entre sí; solo dependen de `wasos-protocol` (+ deps externas confinadas).
- `#[cfg(feature = ...)]` y `cfg!(feature = ...)` confinados exclusivamente a `crates/wasos-app/src/wiring/`.
- `Provider::id()` único por proveedor.

## Servicios y proveedores

| ID | Crate | Proveedor | Feature(s) | Contrato | Wiring | Host | Deps externas |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `1` | `wasos-alpha` | `Stub` | `alpha` | — | `crates/wasos-app/src/wiring/mod.rs` | — | — |
| `2` | `wasos-beta` | `Stub` | `beta` | — | `crates/wasos-app/src/wiring/mod.rs` | — | — |
| `3` | `wasos-worker` | `LocalWorker` | `worker-local` | `crates/wasos-protocol/src/worker.rs` | `crates/wasos-app/src/wiring/worker.rs` | `crates/wasos-app/src/host/worker.rs` | `libc`, `wasmparser`, `wasmtime` |
| `4` | `wasos-worker` | `ProcessWorker` | `worker-process` | `crates/wasos-protocol/src/worker.rs` | `crates/wasos-app/src/wiring/worker.rs` | `crates/wasos-app/src/host/worker.rs` | `libc`, `wasmparser`, `wasmtime` |
| `5` | `wasos-shell` | `Shell` | `shell` | `crates/wasos-protocol/src/shell.rs` | `crates/wasos-app/src/wiring/shell.rs` | `crates/wasos-app/src/host/shell.rs` | — |
| `6` | `wasos-data` | `DataPlane` | `data-plane` | `crates/wasos-protocol/src/data.rs` | `crates/wasos-app/src/wiring/data.rs` | `crates/wasos-app/src/host/data.rs` | — |
| `7` | `wasos-surface` | `SurfaceManager` | `surface` | `crates/wasos-protocol/src/surface.rs` | `crates/wasos-app/src/wiring/surface.rs` | `crates/wasos-app/src/host/surface.rs` | — |
| `8` | `wasos-input` | `InputRouter` | `input` | `crates/wasos-protocol/src/input.rs` | `crates/wasos-app/src/wiring/input.rs` | `crates/wasos-app/src/host/input.rs` | — |
| `9` | `wasos-fs` | `FileService` | `fs` | `crates/wasos-protocol/src/fs.rs` | `crates/wasos-app/src/wiring/fs.rs` | `crates/wasos-app/src/host/fs.rs` | `libc` |
| `10` | `wasos-net` | `NetService` | `net` | `crates/wasos-protocol/src/net.rs` | `crates/wasos-app/src/wiring/net.rs` | `crates/wasos-app/src/host/net.rs` | — |
| `11` | `wasos-https` | `HttpsService` | `https` | `crates/wasos-protocol/src/https.rs` | `crates/wasos-app/src/wiring/https.rs` | `crates/wasos-app/src/host/https.rs` | `rustls`, `rustls-pki-types` |
| `12` | `wasos-nav` | `NavManager` | `nav` | `crates/wasos-protocol/src/nav.rs` | `crates/wasos-app/src/wiring/nav.rs` | `crates/wasos-app/src/host/nav.rs` | — |
| `13` | `wasos-cache` | `ContentCache` | `cache` | `crates/wasos-protocol/src/cache.rs` | `crates/wasos-app/src/wiring/cache.rs` | `crates/wasos-app/src/host/cache.rs` | `blake3`, `libc` |
| `14` | `wasos-blocks` | `BlockReader` | `blocks` | `crates/wasos-protocol/src/blocks.rs` | `crates/wasos-app/src/wiring/blocks.rs` | `crates/wasos-app/src/host/blocks.rs` | `bao` |
| `15` | `wasos-worker` | `AbiManager` | `abi` | `crates/wasos-protocol/src/abi.rs` | `crates/wasos-app/src/wiring/abi.rs` | `crates/wasos-app/src/host/abi.rs` | `libc`, `wasmparser`, `wasmtime` |
| `16` | `wasos-display` | `DisplayProvider` | `display` | `crates/wasos-protocol/src/display.rs` | `crates/wasos-app/src/wiring/display.rs` | `crates/wasos-app/src/host/display.rs` | `ab_glyph_rasterizer`, `skrifa` |
| `17` | `wasos-gpu` | `GpuService` | `gpu` | `crates/wasos-protocol/src/gpu.rs` | `crates/wasos-app/src/wiring/gpu.rs` | `crates/wasos-app/src/host/gpu.rs` | `ash`, `libc`, `wgpu` |
| `18` | `wasos-audio` | `AudioService` | `audio` | `crates/wasos-protocol/src/audio.rs` | `crates/wasos-app/src/wiring/audio.rs` | `crates/wasos-app/src/host/audio.rs` | `cpal` |
| `19` | `wasos-storage` | `StorageService` | `storage` | `crates/wasos-protocol/src/storage.rs` | `crates/wasos-app/src/wiring/storage.rs` | `crates/wasos-app/src/host/storage.rs` | `libc` |
| `20` | `wasos-worker` | `ProcessAbiManager` | `worker-local`, `worker-process`, `abi` | `crates/wasos-protocol/src/worker.rs` | `crates/wasos-app/src/wiring/worker.rs` | `crates/wasos-app/src/host/worker.rs` | `libc`, `wasmparser`, `wasmtime` |
| `21` | `wasos-media` | `MediaService` | `media` | `crates/wasos-protocol/src/media.rs` | `crates/wasos-app/src/wiring/media.rs` | `crates/wasos-app/src/host/media/` | `libc` |
| `22` | `wasos-gpu` | `ProcessGpuService` | `gpu` | `crates/wasos-protocol/src/gpu.rs` | `crates/wasos-app/src/wiring/gpu.rs` | `crates/wasos-app/src/host/gpu.rs` | `ash`, `libc`, `wgpu` |

## Dependencias funcionales

Relación explícita de contratos ofrecidos, obligatorios, opcionales y comportamiento en ausencia del proveedor opcional.

| Operación | Dominio | Ofrece | Obligatorios | Opcionales | Sin proveedor opcional |
| --- | --- | --- | --- | --- | --- |
| `media.local` | `media` | `media.decode.local`, `media.playback.local` | `fs` | `audio`, `gpu` | sin https sigue reproduciendo archivos autorizados; sin audio/gpu degrada salida según contrato |
| `media.remote` | `media` | `media.stream.remote` | `media` | `https`, `audio`, `gpu` | sin https deniega fuentes remotas; las fuentes locales siguen operando |
| `media.images` | `media` | `media.image.decode` | `media` | `gpu` | sin gpu mantiene decodificación acotada y omite presentación acelerada |
| `browser.manifest` | `browser` | `browser.manifest.read` | `manifest` | `https` | usa un lector mínimo autorizado sin acoplarse a https |
| `https.client` | `https` | `https`, `https.fetch` | `net` | `ws` | sin ws opera solo solicitudes HTTP/TLS; sin net falla el arranque de red |
| `audio.output` | `audio` | `audio`, `audio.playback` | — | — | sin proveedor audio omite salida sonora sin bloquear la decodificación |
| `gpu.render` | `gpu` | `gpu`, `gpu.surface` | — | `display` | sin display opera en modo headless sin ventana física |
| `worker.exec` | `worker` | `worker`, `abi.host` | `abi` | `fs`, `net`, `https`, `media`, `gpu`, `audio` | los proveedores opcionales ausentes devuelven ausencia o denegación explícita al guest |

## Binarios auxiliares

Fuente única: `scripts/release-profile.json` (`binaries.required` / `binaries.helpers`).

| Binario | Origen / Build | Resolución en host |
| --- | --- | --- |
| `wasos-abi-child` | `crates/wasos-worker (bin)` | `crates/wasos-app/src/wiring/abi.rs` |
| `wasos-gpu-child` | `crates/wasos-gpu (bin)` | `crates/wasos-app/src/wiring/gpu.rs` |
| `wasos-media-helper` | `scripts/build-media-helper.sh` | `crates/wasos-app/src/host/media/fixture.rs` |

## Pruebas por dominio

Puntos de entrada por nombre de dominio o prefijo `dominio_` y suites del proveedor. Para casos transversales consultar la ficha del ID.

| Dominio | Pruebas |
| --- | --- |
| `abi` | `crates/wasos-app/tests/abi.rs`, `crates/wasos-app/tests/abi_cleanup_rh16.rs`, `crates/wasos-app/tests/abi_process.rs`, `crates/wasos-app/tests/abi_process/`, `crates/wasos-protocol/tests/abi.rs`, `crates/wasos-worker/src/abi/tests.rs`, `crates/wasos-worker/src/abi/v1/tests.rs`, `crates/wasos-worker/tests/` |
| `audio` | `crates/wasos-app/tests/audio.rs`, `crates/wasos-audio/tests/`, `crates/wasos-protocol/tests/audio.rs` |
| `blocks` | `crates/wasos-app/tests/blocks.rs`, `crates/wasos-blocks/tests/`, `crates/wasos-protocol/tests/blocks.rs` |
| `cache` | `crates/wasos-app/tests/cache.rs`, `crates/wasos-cache/tests/`, `crates/wasos-protocol/tests/cache.rs` |
| `data` | `crates/wasos-app/tests/data.rs`, `crates/wasos-data/tests/`, `crates/wasos-protocol/tests/data.rs` |
| `display` | `crates/wasos-app/tests/display.rs`, `crates/wasos-display/tests/`, `crates/wasos-protocol/tests/display.rs` |
| `fs` | `crates/wasos-app/tests/fs.rs`, `crates/wasos-app/tests/fs_abi.rs`, `crates/wasos-fs/tests/`, `crates/wasos-protocol/tests/fs.rs` |
| `gpu` | `crates/wasos-app/tests/gpu.rs`, `crates/wasos-app/tests/gpu/`, `crates/wasos-app/tests/gpu_turn_rh15.rs`, `crates/wasos-app/tests/gpu_window.rs`, `crates/wasos-app/tests/gpu_window/`, `crates/wasos-gpu/tests/`, `crates/wasos-protocol/tests/gpu.rs` |
| `https` | `crates/wasos-app/tests/https.rs`, `crates/wasos-https/tests/`, `crates/wasos-protocol/tests/https.rs` |
| `input` | `crates/wasos-app/tests/input.rs`, `crates/wasos-app/tests/input_ime_clipboard.rs`, `crates/wasos-input/tests/`, `crates/wasos-protocol/tests/input.rs` |
| `kernel` | `crates/wasos-kernel/tests/` |
| `manifest` | `crates/wasos-app/tests/manifest.rs` |
| `media` | `crates/wasos-app/tests/media.rs`, `crates/wasos-app/tests/media/`, `crates/wasos-app/tests/media_images_rh11.rs`, `crates/wasos-app/tests/media_ops_rh26.rs`, `crates/wasos-app/tests/media_rh13_rh14.rs`, `crates/wasos-protocol/tests/media.rs` |
| `nav` | `crates/wasos-app/tests/nav.rs`, `crates/wasos-nav/tests/`, `crates/wasos-protocol/tests/nav.rs` |
| `net` | `crates/wasos-app/tests/net.rs`, `crates/wasos-net/tests/`, `crates/wasos-protocol/tests/net.rs` |
| `shell` | `crates/wasos-app/tests/shell.rs`, `crates/wasos-protocol/tests/shell.rs`, `crates/wasos-shell/tests/` |
| `storage` | `crates/wasos-app/tests/storage.rs`, `crates/wasos-protocol/tests/storage.rs`, `crates/wasos-storage/tests/` |
| `surface` | `crates/wasos-app/tests/surface.rs`, `crates/wasos-protocol/tests/surface.rs`, `crates/wasos-surface/tests/` |
| `worker` | `crates/wasos-app/tests/worker.rs`, `crates/wasos-protocol/tests/worker_reply.rs`, `crates/wasos-worker/tests/` |
| `ws` | `crates/wasos-app/tests/ws.rs`, `crates/wasos-protocol/tests/ws.rs` |

## Núcleo (`wasos-kernel`)

- `crates/wasos-kernel/src/lib.rs` — tipos: `ProviderPort`, `Kernel`, `Port`; métodos: `provider_count`, `provider_ids`, `register`, `provider_port`, `unregister`, `grant`, `open_session`, `open_session_with_clock`, `id`, `revoke`
- `crates/wasos-kernel/src/queue.rs` — tipos: `Limits`, `Pending`, `ReplySlot`; métodos: `sender`, `dispatch`, `route`, `complete`, `with_limits`, `close_session`, `try_send`, `pop_pending`

## Contratos por dominio (`crates/wasos-protocol/src/`)

- `abi.rs`: `AbiInstanceId`, `AbiEventKind`, `AbiEvent`, `AbiError`, `AbiNavRequest`, `NavDecision`, `AbiLimits`, `MultiTabMemoryBudget` (+5)
- `audio.rs`: `AudioStreamId`, `AudioSampleFormat`, `AudioFormat`, `AudioLimits`, `AudioError`, `AudioStats`, `AudioBridge`
- `blocks.rs`: `BlockError`, `Blake3Hash`, `ResourceId`, `ReadRequestId`, `ReadPoll`, `AsyncBlockLimits`, `BlockDiskCacheLimits`, `BlockDiskCacheStats` (+10)
- `cache.rs`: `ContentHash`, `StagingId`, `CacheError`, `CacheLimits`
- `data.rs`: `BufferHandle`, `LeaseId`, `BufferRights`, `BufferError`, `BufferRange`, `DataPlaneLimits`
- `display.rs`: `DisplayError`, `DisplayConfig`, `DisplayEvent`, `ChromeTabBarItem`, `ChromeBarState`, `LoadSource`, `LoadError`, `LoadedWasmApp`
- `fs.rs`: `FileHandle`, `DirHandle`, `FilePickKind`, `FilePickRequestId`, `FilePickRequest`, `FilePickPoll`, `DirPickPoll`, `DirEntryKind` (+5)
- `gpu.rs`: `GpuSharedSurfaceDesc`, `GpuHandle`, `GpuTextureFormat`, `GpuTextureDesc`, `GpuTextureCopy`, `GpuError`, `GpuFileUploadError`, `NativeWindowHandle` (+19)
- `https.rs`: `HttpsError`, `HttpsLimits`, `DownloadResult`
- `input.rs`: `GamepadEvent`, `ImeEvent`, `KeyAction`, `PointerAction`, `InputEvent`, `FocusTarget`, `InputError`, `InputLimits` (+3)
- `kernel.rs`: `FrameError`, `Frame`, `SessionId`, `Scope`, `Token`, `SendError`, `RequestId`, `Provider` (+1)
- `manifest.rs`: `ManifestError`, `ManifestResource`, `ResourceManifest`
- `media.rs`: `MediaAbiInfo`, `MediaAbiFrameMeta`, `MediaAbiVideoPlanes`, `MediaAbiBridge`, `MediaPacketHeader`, `MediaPacketMeta`, `MediaDecodedMeta`, `MediaBufferLease` (+28)
- `nav.rs`: `NavMode`, `NavGeneration`, `NavError`, `AppRoute`, `HistoryEntry`, `NavLimits`
- `net.rs`: `EgressMode`, `NetError`, `NetUrl`, `NetMethod`, `RequestKind`, `NetRequest`, `NetResponse`, `NetLimits` (+24)
- `shell.rs`: `TabId`, `ShellError`, `BackgroundTabPolicy`, `BackgroundTabScheduler`, `Rect`, `VerifiedOrigin`
- `storage.rs`: `StorageError`, `StorageLimits`, `StorageStats`, `StorageKey`, `StorageBridge`, `StorageAbiBridge`
- `surface.rs`: `SurfaceId`, `ColorRgba`, `DrawCommand`, `SurfaceError`, `SurfaceLimits`
- `worker.rs`: `WorkerError`, `Executor`, `WorkerReply`
- `ws.rs`: `WsChannelId`, `WsMessageKind`, `WsMessage`, `WsError`, `WsLimits`, `WsStats`, `WsPoll`, `WsUrl` (+4)

## Ensamblaje y fachada `Host` (`crates/wasos-app/src/`)

- `crates/wasos-app/src/lib.rs`: fachada pública y re-exportaciones.
- `crates/wasos-app/src/wiring/`: `abi.rs`, `audio.rs`, `blocks.rs`, `cache.rs`, `cli.rs`, `data.rs`, `display.rs`, `fs.rs`, `gpu.rs`, `https.rs`, `input.rs`, `media.rs`, `mod.rs`, `nav.rs`, `net.rs`, `rollback.rs`, `shared.rs`, `shell.rs`, `storage.rs`, `surface.rs`, `worker.rs`
- `crates/wasos-app/src/desktop/`
- `crates/wasos-app/src/serve.rs`
- `crates/wasos-app/src/main.rs`
- `crates/wasos-app/src/host/`:
  - `abi.rs`: trait `AbiBackend`; pub fn —
  - `abi_cleanup.rs`: pub fn —
  - `audio.rs`: trait `AudioBackend`; pub fn `has_audio_backend`, `audio_stats`, `audio_drain_stream`, `audio_drain_all`, `set_audio_session_muted`, `toggle_audio_session_muted` (+6)
  - `blocks.rs`: trait `BlocksBackend`; pub fn `blocks_stats`, `blocks_session_bytes`, `read_block`, `set_blocks_async_limits`, `set_blocks_compression_limits`, `blocks_compression_limits` (+27)
  - `browser.rs`: pub fn `navigate_and_load_wasm`, `load_wasm_without_nav`, `load_local_wasm`, `manifest_url_for_app`, `auto_mount_manifest`, `mount_manifest_with_reader` (+3)
  - `browser_ops.rs`: pub fn `mount_manifest_op`
  - `cache.rs`: trait `CacheBackend`; pub fn `cache_stats`, `cache_begin_stage`, `cache_write_stage`, `cache_commit_stage`, `cache_put_verified`, `cache_put_verified_evicting` (+11)
  - `data.rs`: trait `DataBackend`; pub fn `data_plane_stats`, `session_buffer_bytes`, `allocate_buffer`, `write_buffer`, `read_buffer`, `seal_buffer` (+5)
  - `diagnostics.rs`: pub fn `record_provider_error`, `clear_provider_health`, `provider_diagnostics`, `provider_diagnostic`
  - `display.rs`: trait `DisplayBackend`; pub fn `display_stats`, `remove_display`
  - `fs.rs`: trait `FsBackend`; pub fn —
  - `gpu.rs`: trait `GpuBackend`; pub fn `has_gpu_backend`, `is_gpu_process`, `gpu_stats`, `gpu_budget_stats`, `gpu_child_pid`, `kill_gpu_child` (+24)
  - `gpu_turn.rs`: pub fn —
  - `https.rs`: trait `HttpsBackend`; pub fn `https_stats`, `add_https_trusted_ca`, `add_https_system_roots`, `https_download`, `remove_https`
  - `input.rs`: trait `InputBackend`; pub fn `input_stats`, `input_queued_for`, `focus_session`, `clear_input_focus`, `enter_host_dialog`, `leave_host_dialog` (+18)
  - `media/`: trait `MediaImageJob`, `MediaStreamHandle`, `MediaBackend`; pub fn `media_open_mp4_fixture`, `resolve_media_helper_path_with`, `set_async_media_open`, `has_media_backend`, `media_stats`, `configure_media_helper` (+40)
  - `mod.rs`: pub fn `provider_ids`, `active_sessions`, `open_session`, `shutdown`, `id`, `take_result`
  - `nav.rs`: trait `NavBackend`; pub fn `bind_manifest`, `nav_stats`, `host_navigate`, `app_route`, `nav_reload`, `nav_back` (+7)
  - `net.rs`: trait `NetBackend`; pub fn `net_stats`, `net_grant_count`, `set_session_egress_mode`, `cycle_session_egress_mode`, `set_session_airgap`, `toggle_session_airgap` (+27)
  - `shell.rs`: trait `ShellBackend`; pub fn `open_tab`, `open_tab_job`, `take_tab_result`, `activate_tab`, `close_tab`, `active_tab_id` (+5)
  - `shutdown.rs`: pub fn —
  - `storage.rs`: trait `StorageBackend`; pub fn `is_persistent_origin`, `has_storage_backend`, `storage_is_persistent`, `storage_clear_ephemeral_session`, `storage_stats`, `storage_get` (+7)
  - `surface.rs`: trait `SurfaceBackend`; pub fn `surface_stats`, `create_surface`, `create_tab_surface`, `surface_initialized`, `surface_frame_seq`, `present_surface` (+8)
  - `worker.rs`: pub fn `open`, `remove_worker`, `execute`, `run`

## Contrato guest `wasos_v0` (`crates/wasos-worker/src/abi/`)

- Exports requeridos: `wasos_init` `(i32, i32) -> ()`
- Imports permitidos:
  - `thread_spawn` `(i32) -> i32`
  - `thread_join` `(i32) -> i32`
  - `surface_present` `(i32, i32, i32) -> i32`
  - `input_poll` `(i32) -> i32`
  - `input_capture` `(i32) -> i32`
  - `gamepad_state` `(i32, i32) -> i32`
  - `time_now_ms` `() -> i64`
  - `random_get` `(i32, i32) -> i32`
  - `log` `(i32, i32) -> i32`
  - `nav_request` `(i32, i32, i32) -> i32`
  - `gpu_create_buffer` `(i32, i32) -> i32`
  - `gpu_write_buffer` `(i32, i32, i32, i32) -> i32`
  - `gpu_read_buffer` `(i32, i32, i32, i32) -> i32`
  - `gpu_upload_from_file` `(i64, i64, i32, i32, i32) -> i32`
  - `gpu_create_texture` `(i32, i32, i32) -> i32`
  - `gpu_write_texture` `(i32, i32, i32, i32) -> i32`
  - `gpu_write_texture_region` `(i32, i32, i32, i32, i32, i32, i32, i32) -> i32`
  - `gpu_copy_buffer` `(i32, i32, i32, i32, i32) -> i32`
  - `gpu_copy_texture` `(i32, i32, i32, i32, i32, i32, i32, i32) -> i32`
  - `gpu_create_texture_pipeline` `(i32, i32, i32, i32, i32) -> i32`
  - `gpu_create_render_target` `(i32, i32, i32) -> i32`
  - `gpu_create_bind_group` `(i32, i32) -> i32`
  - `gpu_create_bind_group_pipeline` `(i32, i32, i32, i32, i32) -> i32`
  - `gpu_create_compute_pipeline` `(i32, i32, i32, i32, i32) -> i32`
  - `gpu_create_shader` `(i32, i32) -> i32`
  - `gpu_create_pipeline` `(i32, i32, i32) -> i32`
  - `gpu_submit` `(i32, i32) -> i32`
  - `gpu_caps` `(i32, i32) -> i32`
  - `gpu_submit_tracked` `(i32, i32) -> i64`
  - `gpu_poll_ticket` `(i64) -> i32`
  - `gpu_read_start` `(i32, i32, i32) -> i64`
  - `gpu_read_texture_start` `(i32, i32, i32, i32, i32) -> i64`
  - `gpu_read_poll` `(i64) -> i32`
  - `gpu_read_take` `(i64, i32, i32) -> i32`
  - `gpu_read_cancel` `(i64) -> i32`
  - `gpu_destroy` `(i32) -> i32`
  - `resource_info` `(i32, i32) -> i32`
  - `resource_read_start` `(i64, i64, i32) -> i64`
  - `resource_read_poll` `(i64, i32, i32) -> i32`
  - `resource_read_cancel` `(i64) -> i32`
  - `audio_open` `(i32, i32, i32, i32) -> i32`
  - `audio_write_pcm` `(i32, i32, i32) -> i32`
  - `audio_clock_ms` `(i32) -> i64`
  - `audio_close` `(i32) -> i32`
  - `fetch_start` `(i32, i32, i32, i32, i32) -> i64`
  - `fetch_poll` `(i64, i32, i32) -> i32`
  - `fetch_cancel` `(i64) -> i32`
  - `ws_open` `(i32, i32) -> i64`
  - `ws_send` `(i64, i32, i32, i32) -> i32`
  - `ws_recv` `(i64, i32, i32) -> i32`
  - `ws_close` `(i64) -> i32`
  - `fs_pick_open` `(i32) -> i64`
  - `fs_pick_poll` `() -> i64`
  - `fs_pick_cancel` `() -> i32`
  - `fs_read` `(i64, i64, i32, i32) -> i32`
  - `fs_write` `(i64, i32, i32) -> i32`
  - `fs_close` `(i64) -> i32`
  - `fs_dir_pick_open` `(i32) -> i64`
  - `fs_dir_pick_poll` `() -> i64`
  - `fs_dir_pick_cancel` `() -> i32`
  - `fs_dir_list` `(i64, i32, i32, i32, i32) -> i32`
  - `fs_dir_open_file` `(i64, i32, i32, i32) -> i64`
  - `fs_dir_close` `(i64) -> i32`
  - `clipboard_read` `(i32, i32) -> i32`
  - `clipboard_write` `(i32, i32) -> i32`
  - `media_open` `(i64) -> i64`
  - `media_open_url` `(i32, i32) -> i64`
  - `media_decode_image` `(i32, i32, i32, i32, i32, i32, i32) -> i32`
  - `media_info` `(i64, i32, i32) -> i32`
  - `media_set_paused` `(i64, i32) -> i32`
  - `media_set_volume` `(i64, i32) -> i32`
  - `media_video_planes` `(i64, i32, i32) -> i32`
  - `media_seek` `(i64, i64) -> i32`
  - `media_poll_frame` `(i64, i32, i32) -> i32`
  - `media_release_frame` `(i64, i64, i64) -> i32`
  - `media_close` `(i64) -> i32`
  - `storage_get` `(i32, i32, i32, i32) -> i32`
  - `storage_set` `(i32, i32, i32, i32) -> i32`
  - `storage_delete` `(i32, i32) -> i32`
  - `local_listen` `(i32, i32, i32) -> i64`
  - `local_accept` `(i64) -> i64`
  - `local_recv` `(i64, i32, i32) -> i32`
  - `local_send` `(i64, i32, i32) -> i32`
  - `local_close_conn` `(i64) -> i32`
  - `local_close_listener` `(i64) -> i32`

## Dependencias externas confinadas

| Crate | Sección | Dependencia | Especificación |
| --- | --- | --- | --- |
| `wasos-app` | `dev-dependencies` | `serde_json` | `1` |
| `wasos-app` | `dev-dependencies` | `wat` | `1.264` |
| `wasos-audio` | `dependencies` | `cpal` | `0.18` |
| `wasos-blocks` | `dependencies` | `bao` | `0.13.1` |
| `wasos-cache` | `dependencies` | `blake3` | `1.8 (std)` |
| `wasos-cache` | `dependencies` | `libc` | `0.2` |
| `wasos-display` | `dependencies` | `ab_glyph_rasterizer` | `0.1.10` |
| `wasos-display` | `dependencies` | `skrifa` | `0.50.0` |
| `wasos-fs` | `dependencies` | `libc` | `0.2` |
| `wasos-gpu` | `dependencies` | `ash` | `0.38` |
| `wasos-gpu` | `dependencies` | `libc` | `0.2` |
| `wasos-gpu` | `dependencies` | `wgpu` | `31 (std,vulkan,wgsl)` |
| `wasos-https` | `dependencies` | `rustls` | `0.23 (aws_lc_rs,prefer-post-quantum,std,tls12)` |
| `wasos-https` | `dependencies` | `rustls-pki-types` | `1 (std)` |
| `wasos-media` | `dependencies` | `libc` | `0.2` |
| `wasos-storage` | `dependencies` | `libc` | `0.2` |
| `wasos-worker` | `dependencies` | `libc` | `0.2` |
| `wasos-worker` | `dependencies` | `wasmparser` | `0.264 (std,validate,simd)` |
| `wasos-worker` | `dependencies` | `wasmtime` | `51 (runtime,std,cranelift,threads)` |
| `wasos-worker` | `dev-dependencies` | `wat` | `1.264` |

## Plantilla mínima para añadir un servicio nuevo

1. **Contrato**: añadir `crates/wasos-protocol/src/<svc>.rs` (0 deps, 0 `unsafe`) y re-exportarlo en `crates/wasos-protocol/src/lib.rs`.
2. **Crate proveedor**: crear `crates/wasos-<svc>/` dependiendo únicamente de `wasos-protocol` (+ deps externas confinadas), definir `<SVC>_PROVIDER_ID: u64` único e implementar `Provider`.
3. **Workspace**: añadir `"crates/wasos-<svc>"` en `Cargo.toml` y la dependencia/feature opcional en `crates/wasos-app/Cargo.toml`.
4. **Host**: añadir `crates/wasos-app/src/host/<svc>.rs` (trait `<Svc>Backend`, `*Stats`, métodos públicos y `remove_<svc>`) sin `#[cfg(feature)]`, y declararlo en `host/mod.rs` y `lib.rs`.
5. **Wiring**: crear `crates/wasos-app/src/wiring/<svc>.rs` y registrar `#[cfg(feature = "<svc>")] mod <svc>;` + `host.install_<svc>()?;` en `crates/wasos-app/src/wiring/mod.rs`.
6. **Pruebas y mapa**: añadir pruebas válida/adversarial y retirada física en `crates/wasos-app/tests/removal.rs`, regenerar con `python3 scripts/gen-ai-context.py` y validar con `python3 scripts/gen-ai-context.py --check`.
