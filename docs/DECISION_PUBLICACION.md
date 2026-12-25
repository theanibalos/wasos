# Decisión humana de publicación (REL01)

Estado: PENDIENTE_FIRMA_HUMANA

> [!IMPORTANT]
> Pasar la puerta automatizada (`./dev --remote gate` / `./dev --local gate` y `scripts/check-release-gate.py`) **no sustituye** esta decisión humana ni autoriza por sí sola distribuir WasOS sin completar los ensayos físicos y aprobaciones listados abajo.

## Licencia del proyecto

- Núcleo de WasOS (`wasos-*`): **`GPL-3.0-or-later`** (ver [LICENSE](../LICENSE)).
- SDK de aplicaciones Wasm (`sdk/wasos-sdk`, `sdk/template`): **`MIT OR Apache-2.0`**.
- Compatibilidad multimedia (`MPK01`): resuelta bajo `GPL-3.0-or-later` (enlace dinámico a FFmpeg del sistema o redistribución compatible con GPLv3).

## Condiciones abiertas antes de autorizar publicación externa

1. **Bloqueo físico del checklist:**
   - `UX01`: ensayo extremo a extremo en un segundo equipo físico limpio (`OS05` ya fue cerrado con `[x]`).
2. **GPU de terceros (`wasos-gpu-process`, proveedor 22):**
   - Habilitada en el perfil `linux-x86_64-third-party-v1` dentro del subproceso aislado `--gpu-child` con transporte DMA-BUF zero-copy, respaldo `memfd` sellado y *circuit breaker* por sesión (tras 2 fallos seguidos se detiene la pestaña sin fallback 3D a CPU y se avisa al usuario, manteniendo operativas las sesiones sanas).
   - Nota residual: matar `--gpu-child` no acredita preempción instantánea dentro del hardware GPU ni acota la memoria interna del controlador; ampliar ensayos físicos en Intel y NVIDIA cuando haya equipos disponibles.
3. **Cadena de suministro (`DEP01` / `DEP02` / `FZ01`):**
   - Sincronizar `scripts/deps-advisories.json` con feeds externos (RustSec y avisos de distribución Linux) en CI continuo.
   - Evaluar campañas prolongadas con sanitizers/cobertura (`cargo-fuzz` aislado) fuera del arnés determinista offline.

## Registro de aprobación humana

| Rol | Responsable | Fecha | Decisión | Notas |
|---|---|---|---|---|
| Seguridad | *(pendiente)* | *(pendiente)* | PENDIENTE | Revisar perfil `linux-x86_64-third-party-v1` y condiciones abiertas |
| Ingeniería | *(pendiente)* | *(pendiente)* | PENDIENTE | Verificar artefactos reproducibles, actualización y reversión |
| Legal / Licencias | *(pendiente)* | *(pendiente)* | PENDIENTE | Confirmar avisos de licencias de terceros y archivo `LICENSE` GPLv3 |
