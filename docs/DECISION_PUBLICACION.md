# Decisión humana de publicación (REL01)

Estado: APROBADA

> [!IMPORTANT]
> El 27 de diciembre de 2026 se aprobó la candidata beta identificada en [REL06](evidence/REL06.md) para `linux-x86_64-third-party-v1`. El registro por rol del día 25 se conserva debajo. La decisión cubre ese paquete y sus riesgos documentados. El etiquetado y el despliegue requieren una decisión aparte. La puerta automatizada por sí sola no autoriza la distribución. Las nuevas candidatas requieren el registro de decisión vinculado a la huella exacta del manifiesto de candidata ([SEC06](evidence/SEC06.md)); esta nota conserva la decisión histórica y no autoriza ningún paquete nuevo.

## Licencia del proyecto

- Núcleo de WasOS (`wasos-*`): **`GPL-3.0-or-later`** (ver [LICENSE](../LICENSE)).
- SDK de aplicaciones Wasm (`sdk/wasos-sdk`, `sdk/template`): **`MIT OR Apache-2.0`**.
- Compatibilidad multimedia (`MPK01`): resuelta bajo `GPL-3.0-or-later` (enlace dinámico a FFmpeg del sistema o redistribución compatible con GPLv3).

## Alcance de la beta y trabajo pendiente para la estable

1. **Bloqueos físicos del checklist:**
   - Para la beta, `OS05` y `UX01` ya están cerrados con `[x]` (verificación física de `UX01` confirmada en un segundo equipo limpio con todas las apps de `examples/`).
2. **GPU de terceros (`wasos-gpu-process`, proveedor 22):**
   - Habilitada en el perfil `linux-x86_64-third-party-v1` dentro del subproceso aislado `--gpu-child` con transporte DMA-BUF zero-copy, respaldo `memfd` sellado y *circuit breaker* por sesión (tras 2 fallos seguidos se detiene la pestaña sin fallback 3D a CPU y se avisa al usuario, manteniendo operativas las sesiones sanas).
   - Verificada físicamente en equipo Linux de prueba sobre **AMD Radeon Vega** (`radeon_icd.json` + Mesa EGL: DMA-BUF *zero-copy* en verde) y **NVIDIA GeForce GTX 1650 (`620.85.02`)** (`nvidia_icd.json` + `10_nvidia.json`: `glGetError()` detecta el fallo silencioso de `glEGLImageTargetTexture2DOES` y cae limpiamente a `memfd`).
   - Nota residual: en equipos híbridos (EGL Mesa/AMD + Vulkan NVIDIA), `GP05` ya evita el `SIGABRT` verificando la identidad DRM (`vendor_id`, `device_id`) y cayendo limpiamente a `memfd`. Además, matar `--gpu-child` no acredita preempción instantánea dentro del hardware GPU ni acota la memoria interna del controlador; pendiente ensayo físico en Intel cuando haya equipo disponible.
3. **Cadena de suministro (`DEP01` / `DEP02` / `FZ01`):**
   - Sincronizar `scripts/deps-advisories.json` con feeds externos (RustSec y avisos de distribución Linux) en CI continuo.
   - Evaluar campañas prolongadas con sanitizers/cobertura (`cargo-fuzz` aislado) fuera del arnés determinista offline.

## Registro de aprobación humana

| Rol | Responsable | Fecha | Decisión | Notas |
|---|---|---|---|---|
| Seguridad | AnibalOS | 2026-12-25 | APROBADA | Perfil `linux-x86_64-third-party-v1` y límite del driver GPU Linux aceptados; pendiente ampliar pruebas Intel/NVIDIA cuando haya equipos |
| Ingeniería | AnibalOS | 2026-12-25 | APROBADA | Revisión de artefactos y `deps-advisories.json` al preparar cada release / al subir a remoto |
| Legal / Licencias | AnibalOS | 2026-12-25 | APROBADA | `GPL-3.0-or-later` para núcleo y FFmpeg dinámico; `MIT OR Apache-2.0` para `sdk/wasos-sdk` y `sdk/template` confirmados |
