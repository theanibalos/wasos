# Decisión humana de publicación (REL01)

Estado: PENDIENTE_FIRMA_HUMANA

> [!IMPORTANT]
> Pasar la puerta automatizada (`./dev --remote gate` y `scripts/check-release-gate.py`) **no sustituye** esta decisión humana ni autoriza por sí sola distribuir WasOS para aplicaciones de terceros sin resolver los bloqueos de distribución y ensayos físicos listados abajo.

## Condiciones abiertas antes de autorizar publicación externa

1. **Bloqueos físicos del checklist:**
   - `OS05`: validación física de hotplug/polling de mando SDL3 (`/dev/input/js*`).
   - `UX01`: ensayo extremo a extremo en un segundo equipo físico limpio.
2. **GPU de terceros:**
   - Matar `--gpu-child` (`GP02`–`GP03`) no acredita preempción del trabajo ya enviado al controlador/hardware GPU ni acota la memoria interna del driver. Mantener GPU deshabilitada por defecto para terceros hasta completar ensayos físicos por controlador.
3. **Distribución multimedia (`MPK01`):**
   - La compilación actual de FFmpeg en Debian 13 (`7.1.6`) es GPL de laboratorio y no redistribuible. Requiere compilación LGPL y manifiesto de licencias/fuentes antes de publicar binarios.
4. **Cadena de suministro (`DEP01` / `FZ01`):**
   - Sincronizar `scripts/deps-advisories.json` con feeds externos (RustSec y avisos de distribución Linux) en CI continuo.
   - Evaluar campañas prolongadas con sanitizers/cobertura (`cargo-fuzz` aislado) fuera del arnés determinista offline.

## Registro de aprobación humana

| Rol | Responsable | Fecha | Decisión | Notas |
|---|---|---|---|---|
| Seguridad | *(pendiente)* | *(pendiente)* | PENDIENTE | Revisar perfil `linux-x86_64-third-party-v1` y condiciones abiertas |
| Ingeniería | *(pendiente)* | *(pendiente)* | PENDIENTE | Verificar artefactos reproducibles, actualización y reversión |
| Legal / Licencias | *(pendiente)* | *(pendiente)* | PENDIENTE | Confirmar compilación redistribuible de dependencias nativas |
