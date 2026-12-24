# GPU04 — Mezcla alfa, `SetScissorRect` y `LineList`

## Propiedad comprobada
`wasos-gpu` y el contrato `wasos_v0` admiten de forma opcional:
- **Mezcla alfa (`alpha_blend`, flag `4`)** mediante `wgpu::BlendState::ALPHA_BLENDING`.
- **Topología de líneas (`line_list`, flag `8`)** mediante `wgpu::PrimitiveTopology::LineList` (desactivando `cull_back` cuando `line_list` está activo).
- **Recorte por rectángulo (`GpuCommand::SetScissorRect`, tag `8`)** con validación de dimensiones no nulas, no desbordamiento y cota `GPU_MAX_TEXTURE_DIMENSION`, además de protección en `encode_session_pass` para omitir draws cuando el rectángulo queda fuera del target actual.
- **Rechazo estricto de flags desconocidos** en `gpu_pipeline_desc` (`(flags & !0b1111) != 0`).

## Archivos tocados
- `crates/wasos-protocol/src/gpu.rs` y `crates/wasos-protocol/tests/gpu.rs`
- `crates/wasos-worker/src/abi.rs`
- `crates/wasos-gpu/src/lib.rs`, `crates/wasos-gpu/src/present.rs`, `crates/wasos-gpu/src/texture_tests.rs` y `crates/wasos-gpu/tests/gpu_service.rs`
- `crates/wasos-app/src/host/media.rs`, `crates/wasos-app/src/wiring/gpu.rs` y `crates/wasos-app/tests/gpu.rs`
- `AI_CONTEXT.md` (regenerado) y `ROADMAP_CHECKLIST.md`

## Entorno y destino
- Destino: `--local` (Linux).

## Comandos exactos y resultados
- `cargo test --locked -p wasos-protocol --test gpu` → **4 passed, 0 failed**.
- `cargo test --locked -p wasos-gpu` → **4 passed, 0 failed** (2 unit + 2 `gpu_service`).
- `./dev --local case wasos-app gpu --test gpu --all-features` → **9 passed, 0 failed** (`gpu_blend_scissor_lines`, `gpu_scissor_bounds_attack`, y regresión `gpu_*` / `video_texture::*`).
- `./dev --local case wasos-app remove_gpu --test removal --all-features` → **1 passed, 0 failed** (`72.71s`).
- `cargo fmt && python3 scripts/gen-ai-context.py && python3 scripts/gen-ai-context.py --check && ./dev --local check` → **exit 0**.
- `CARGO_BUILD_JOBS=2 cargo build --locked --release -p wasos-app --all-features` + copia atómica a `target/wasos-desktop` → **exit 0**.

## Ataque simulado y observación de contención
- `gpu_scissor_bounds_attack` simuló desde una sesión hostil:
  - Flag de pipeline desconocido (`16`) y negativo (`-1`) → ambos rechazados con `-1`.
  - `SetScissorRect` con ancho `0`, desbordamiento `u32` (`0xFFFF_FFF0 + 32`) y exceso sobre `GPU_MAX_TEXTURE_DIMENSION` (`4090 + 32 > 4096`) → todos rechazados con `-3` (`MalformedCommandStream`).
  - `SetScissorRect` válido en protocolo pero fuera del target `32×32` (`100, 100, 32, 32`) → no provoca pánico en `wgpu`, omite el `draw` y conserva el clear azul.
- En paralelo, una segunda sesión renderizó un quad verde sin verse afectada; al cerrar ambas sesiones, `total_vram_bytes == 0`.

## Limitaciones, bloqueos y próximo ID habilitado
- Sin bloqueos para `GPU04`. Solo permanecen los 4 warnings preexistentes de `rustls::crypto::ring::default_provider` en `wasos-https` (cubiertos en `TLS01`).
- GPU continúa en el host hasta `M33` (`GP01`–`GP03`).
- Próximo ID relacionado para apps tipo SolidCraft: **`ABI04`** (perfiles de cuotas configurables) o **`MED08`** (vídeo 4K).
