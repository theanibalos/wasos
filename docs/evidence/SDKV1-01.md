# SDKV1-01 · Paridad del SDK y alta de aplicaciones `wasos_v1`

**Cerrado** (`2027-01-02`, rama `fix/security-audit`, commits `7785b89` y `11a6eb8`). No autoriza publicación (`REL10`).

## Propiedad y alcance

El SDK (`wasos-sdk`) y el generador independiente `scripts/wasos-init.py` deben permitir crear y compilar apps `wasos_v1` fuera del repositorio, registrar buffers de salida y cuerpo opcional en la SQ, correlacionar completaciones de la CQ por `req_id` sin descartar resultados ajenos, y mantener ejemplos y documentación alineados con `wasos_v1` (sin compatibilidad `wasos_v0`). Se conservan intactas las pruebas de seguridad que verifican el rechazo de `wasos_v0` y los controles de memoria/cuota del host.

## Cambios realizados

- `scripts/wasos-init.py`: vende también `crates/wasos-abi` junto a `wasos-sdk` (con reemplazo atómico y respaldo en `--force`, además de validaciones contra solapamiento/symlinks) y reescribe `path = "../../crates/wasos-abi"` a `path = "../wasos-abi"` en el `Cargo.toml` copiado.
- `crates/wasos-worker/src/abi/v1/io_queue.rs`: `IoOp::Fetch` lee un cuerpo opcional empaquetado en `SqEntry::arg1` (`body_ptr` en 32 bits bajos, `body_len` en 32 bits altos); `arg1 == 0` conserva cuerpo vacío. Rechaza `body_len > FETCH_MAX_BODY_BYTES` con `QuotaExceeded` y accesos fuera de memoria con `MemoryFault` vía `guest_read_vec`. Sin cambios en `SqEntry`, imports, permisos ni sandbox.
- `crates/wasos-app/tests/fetch.rs`: `fetch_driver_wasm` pasa el cuerpo de `POST /api/echo` en `arg1` y exige respuesta `echo:ping`.
- `sdk/wasos-sdk/src/lib.rs`:
  - Nuevo demultiplexor acotado `CqDemux` (`MAX_IO_IN_FLIGHT = 64`) e `io::poll_for(req_id)` usado por `io::poll`, `io::exec_sync`, `fs::*pick_*`, `net::fetch_poll`, `resources::read_poll` y `gpu::read_poll`; `io::cancel` descarta la completación retenida del `req_id`.
  - `net::fetch_start(method, url, body, out)` registra `out` y `body`; `net::fetch_poll(req_id)` devuelve `Result<Option<FetchResponse>, i32>` (`http_status`, `len`).
  - `resources::read_start(res_id, offset, out)` registra `out`; `resources::read_poll(req_id)` devuelve `Result<Option<usize>, i32>`.
  - `gpu::read_start(handle, offset, dst)` y `gpu::read_texture_start(handle, x, y, width, height, dst)` registran `dst` en la SQ; `gpu::read_poll(read_id)` devuelve `0` pendiente, bytes escritos (`> 0`) o error negativo. Retirado `gpu::read_take`.
  - Nuevo test unitario `io_demux_correlates_out_of_order_and_cancels`.
- `examples/devserver/main.rs`: actualizados los códigos de error de `wasos_v0` (`-5/-7/-12/-13`) a `AbiStatus` de `wasos_v1` (`-2/-13/-12/-2`).
- `examples/blog/main.rs`, `examples/index/main.rs`: textos actualizados a `wasos_v1` y retirada la tarjeta `SQLite` en `examples/index/main.rs` (`CARDS` de 16 a 15). Eliminado `www/sqlite.wasm` (`wasos_v0(8)`, sin código fuente en `examples/`). Recompilados los 15 módulos de `examples/*/main.rs` en `www/*.wasm` (`blog.wasm`, `devserver.wasm`, `index.wasm` actualizados).
- Documentación sincronizada con `wasos_v1`: `sdk/{FUNCIONES,GUIA,COMPATIBILITY,README,AGENTS}.md`, `docs/{ABI_V1,GUIA_APPS}.md`, `ROADMAP_CHECKLIST.md`.

## Verificación ejecutada

Entorno local Linux x86_64 (Debian remoto ocupado con la campaña de 24 h `STAB01`).

- `cargo fmt --manifest-path sdk/wasos-sdk/Cargo.toml` · OK.
- `cargo test --manifest-path sdk/Cargo.toml` · **10/10 OK**, 0 warnings (incluye `io_demux_correlates_out_of_order_and_cancels`).
- `cargo check --locked --manifest-path sdk/Cargo.toml --workspace --target wasm32-unknown-unknown` y `sdk/wgpu-wasos/Cargo.toml` · **OK**, 0 warnings.
- `python3 scripts/wasos-init.py "$TMP/my-app" --gpu && cargo build --manifest-path "$TMP/my-app/Cargo.toml" --target wasm32-unknown-unknown --release` · **OK** (`my_app.wasm`, `10 039 B`, `0.88 s`).
- `python3 scripts/test-docs.py` · **5/5 OK**; `python3 scripts/gen-ai-context.py --check` · **OK**.
- `./dev --local wasm` · **OK**; inspección binaria de secciones de import de `www/*.wasm`: **15/15 demos** solo importan `wasos_v1` (`evil.wasm` es fixture de ataque `wasi_snapshot_preview1(1)`). Eliminado `www/sqlite.wasm` (64 240 B, `wasos_v0(8)`, sin fuentes en `examples/`); `desktop/tests.rs` solo usa `/sqlite.wasm` como cadena de ruta sobre `www/index.wasm`.
- `./dev --remote case wasos-worker abi::v1 --lib` · **3/3 OK** (ejecutado antes de evitar saturar el remoto).
- `./dev --remote case wasos-app wasm_fetch_same_origin_and_granted --test fetch --all-features` y `wasm_fetch_quota_ssrf_and_stale_gen_attack` · **OK** (`echo:ping`).
- `./dev --local case wasos-app wasm_fetch --test fetch --all-features` · **2/2 OK**.
- `./dev --local case wasos-app release_ --test release --all-features` · **10/10 OK**. *(En `--remote gate` fallaron 4 tests de `release.rs` porque `rsync` excluye `.git`, exigido por `package-release.sh` tras `SEC06`.)*
- `./dev --local browser` · **13/13 OK** (con `www/blog.wasm` y `www/index.wasm` recompilados).
- `./dev --local case wasos-app ephemeral_dev_server --test net --all-features` · **2/2 OK** (con `www/devserver.wasm` recompilado).
- Suites locales con `WASOS_STAB_GPU_ADAPTER=id:1002:1636`: `security_network` **11/11 OK**, `nav` **3/3 OK**, `media` **42/42 OK**, `stability` **2/2 OK** (`stab01_headless_soak` ignorada como previsto).
- `WASOS_STAB_GPU_ADAPTER=id:1002:1636 ./dev --local gate` con FDs limpios (`close_fds=True`, sin FDs `4/7/32` heredados del runner): **exit 0, 536 pruebas Rust aprobadas, 0 fallos, 1 ignorada** (`stab01_headless_soak` manual de 24 h). Incluye `browser` **13/13**, `abi_process` **63/63** (incluida `m32_lx00::sandbox_filter_inheritance`), `security_network` **11/11**, `nav` **3/3**, `release` **13/13**, `media` **42/42**, `stability` **2/2**, `removal` **20/20**, `wasos-worker` **38/38**, `wasos-sdk` **10/10** y controles Python/docs/`AI_CONTEXT`.

## Cierre y relevo

Cerrado tras puerta local completa en verde (`536` aprobadas, `0` fallos). Como cobertura adicional opcional antes de publicar, puede añadirse una app `wasos-sdk` real que ejercite `net::fetch_start/poll`, `resources::read_start/poll` y `gpu::read_start/read_texture_start/read_poll` de forma concurrente contra el host (hoy cubiertos por `io_demux_correlates_out_of_order_and_cancels` y las pruebas directas `IoOp` del host). `www/sqlite.wasm` (`wasos_v0`, sin fuentes) fue eliminado y su tarjeta retirada de `examples/index/main.rs`.
