# Manual de publicación y perfil admitido para terceros (REL01)

> [!NOTE]
> Este manual cubre la **publicación del binario del navegador WasOS (host/runtime)**. Si quieres **crear y publicar una aplicación `.wasm`** que corra dentro de WasOS, consulta [GUIA_APPS.md](GUIA_APPS.md) y [examples/README.md](../examples/README.md).

Este documento define el único perfil técnico admitido por la puerta automatizada de **WasOS** para ejecución de aplicaciones de terceros (`linux-x86_64-third-party-v1`), las mitigaciones verificadas, los recursos medidos y los procedimientos operativos de incidencias, actualización y reversión.

La aprobación histórica del perfil se registra por separado en [DECISION_PUBLICACION.md](DECISION_PUBLICACION.md). Pasar `gate` o `scripts/check-release-gate.py` **no autoriza** automáticamente una distribución pública.

### Flujo de candidata y aprobación por artefacto (SEC05/SEC06)

1. Crear la candidata en un commit limpio y tag exacto. El flujo `Release candidate` prepara en CI Debian 12 el tarball, AppImage, sumas y los registros `release-build.json`, `release-advisories.json`, `appimage-native-inventory.json` y `release-candidate.json`. En ejecución manual seleccionar el tag (o una ref en el mismo commit). El resultado queda como artefacto de Actions, no como release publicado.
2. Revisar la revisión Git, las evidencias del perfil, las versiones/paquetes fuente realmente usados y cobertura exacta de avisos (incluidas las bibliotecas transitivas). La política Debian 13 offline es una referencia; no sustituye este inventario ni garantiza componentes del sistema de destino. Consultar [SEC05](evidence/SEC05.md).
3. Solo si la candidata y sus controles pasan, el operador revisa ambos paquetes y ejecuta manualmente `Release publish (approved candidate only)` con el tag, ID de ejecución candidata y SHA-256 completo de `release-candidate.json` revisado. El flujo verifica huellas, revisión y antigüedad, registra `release-approval.json` y publica únicamente los artefactos revisados como prerelease, no como estable. Véase [SEC06](evidence/SEC06.md). No reutilizar la aprobación REL06 para otra candidata.

El nuevo flujo requiere una validación real en CI antes de la primera publicación. Estos registros dan trazabilidad, no sustituyen la firma offline del operador (REL07) ni la validación física del perfil.

La [candidata beta aprobada](evidence/REL06.md) incluye sumas SHA-256 sin firma. La verificación de firma Ed25519 está implementada en [REL07](evidence/REL07.md) y la actualización atómica sobre paquetes firmados con recuperación automática en [REL08](evidence/REL08.md).

### Firma e integridad del paquete (REL07)

`scripts/verify-release-package.py` y `scripts/install-release.py` verifican firmas Ed25519 raw (`64 B`) sobre `SHA256SUMS.txt` mediante `openssl pkeyutl -verify -rawin` antes de extraer el tarball o modificar `prefix/`. **Nunca** guardes la clave privada en git ni en secretos del builder de CI; mantenla cifrada fuera del equipo de desarrollo (p. ej. USB offline o token físico).

```sh
# 1. Crear el par una sola vez fuera del repo (cifrado con contraseña):
mkdir -p ~/.config/wasos-signing && chmod 700 ~/.config/wasos-signing
openssl genpkey -algorithm ED25519 -aes-256-cbc -out ~/.config/wasos-signing/release-priv.pem
chmod 600 ~/.config/wasos-signing/release-priv.pem
openssl pkey -in ~/.config/wasos-signing/release-priv.pem -pubout -out release-pub.pem

# 2. Firmar SHA256SUMS.txt tras revisar la candidata:
openssl pkeyutl -sign -inkey ~/.config/wasos-signing/release-priv.pem \
  -rawin -in dist/SHA256SUMS.txt -out dist/SHA256SUMS.txt.sig

# 3. Verificar e instalar (fail-closed: exige firma válida por defecto):
python3 scripts/verify-release-package.py dist/wasos-VERSION-linux-x86_64.tar.gz \
  --sums dist/SHA256SUMS.txt --sig dist/SHA256SUMS.txt.sig --pubkey release-pub.pem --require-signature
python3 scripts/install-release.py install dist/wasos-VERSION-linux-x86_64.tar.gz \
  --prefix /ruta/instalacion --pubkey release-pub.pem
```

Si falta la clave pública (`MISSING_SIGNING_KEY`), falta la firma (`MISSING_SIGNATURE`), tiene tamaño distinto de 64 B (`INVALID_SIGNATURE_SIZE`), proviene de una clave ajena o cambia 1 byte de `SHA256SUMS.txt` (`INVALID_SIGNATURE`) o del tarball (`TARBALL_SUM_MISMATCH`), la verificación y la instalación se bloquean sin modificar la versión activa.

Además, el verificador y el instalador aplican staging anti-TOCTOU en una sola pasada sobre copia privada, validan `version` y el confinamiento de symlinks `current`/`previous` dentro de `prefix/versions`, rechazan archivos extra no declarados (`UNEXPECTED_FILE`), verifican `files` en disco (`run-wasos.sh`, `LICENSE`, reportando `FILE_TAMPERED`), serializan operaciones con `.install.lock` (`INSTALL_LOCKED`) y bloquean downgrades SemVer (`DOWNGRADE_BLOCKED`) salvo que se pase `--allow-downgrade`.

## 1. Plataforma y versiones

- **Plataforma admitida:** Linux `x86_64` (kernel mínimo `5.15`, probado en Debian 13 `x86_64`). Fuera de Linux `x86_64` el sandbox devuelve `Unsupported` sin degradación automática.
- **Toolchain Rust:** `1.99.1`, edición `2024`, compilación `--locked`.
- **Crates críticos (`Cargo.lock`):**
  - `wasmtime 51.0.2`
  - `cranelift-codegen 0.138.2`
  - `rustls 0.23.49`
  - `aws-lc-rs 1.20.0`
  - `wgpu 31.0.1`
  - `cpal 0.18.2`
  - `libc 0.2.191`
- **Dependencias nativas:** `SDL3` (`wasos-display`, enlace dinámico FFI), `ALSA` (`wasos-audio`), `Vulkan` (aislado exclusivamente en `--gpu-child`, proveedor `22`, habilitado en `--third-party` con `GP04`/`GP05`), `libavformat`/`libavcodec`/`libavutil`/`libswresample` (exclusivamente en el auxiliar `wasos-media-helper`; compatibilidad resuelta bajo licencia `GPL-3.0-or-later` de WasOS mediante enlace dinámico a FFmpeg del sistema), `libc` del sistema.

## 2. Mitigaciones JIT, kernel y canal lateral

- **Sin WASI ambiental por defecto (`WASI01`):** lista blanca estricta de imports `wasos_v1` (`20` estándar + `2` opcionales de hilos en `crates/wasos-worker/src/abi/v1/mod.rs`; [especificación](ABI_V1.md)). El shim `wasi-lite` (`wasi_snapshot_preview1`, 8 funciones sin disco ni red) está desactivado por defecto (`AbiLimits::wasi_lite == false`) y solo se habilita por pestaña desde el host (`Ctrl+Shift+U`).
- **Aislamiento de proceso por pestaña/origen (`M31`):** proveedor `wasos-abi-process (20)` por defecto en escritorio (`UI02`), sin fallback local al motor en proceso.
- **Confinamiento Linux (`M32`, `GP08`):**
  - `wasos-abi-child`: `seccomp-bpf` estricto con incremento exacto `parent + 1` (`LX00`), lista blanca de descriptores (`0,1,2` + `memfd` sellados `3,4` + `memfd` AOT `5` en `AOT02`), capacidades en cero, `PR_SET_NO_NEW_PRIVS`, `PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0` (`LX01`), namespaces `user`/`net`/`mnt`/`pid` vía `clone3` + `pivot_root` en `tmpfs` solo lectura sin degradación (`LX02`), y presupuestos agregados (`LX03`).
  - `--gpu-child` (`GP08`): fail-closed en Linux `x86_64` exigiendo `PR_SET_PDEATHSIG(SIGKILL)`, `RLIMIT_CORE=0`, `PR_SET_DUMPABLE=0`, `PR_SET_NO_NEW_PRIVS=1`, `unshare(CLONE_NEWUSER | CLONE_NEWNET | CLONE_NEWNS)` con `/dev/shm` `tmpfs` privado (`64 MiB`, `nosuid,nodev,noexec`), lista blanca Landlock (solo libs/ICDs, `/sys`, `/proc/self`, `/dev/dri` + `/dev/nvidia*` y `/dev/shm` privado), y `seccomp-bpf` en modo **allowlist** (`TSYNC`, bloqueo de ABI x32 `>= 0x4000_0000`, `EPERM` por defecto fuera de la lista legítima y solo sockets `AF_UNIX`/`AF_NETLINK`). Si cualquiera falla en Linux `x86_64`, el auxiliar sale con fallo antes de leer IPC o inicializar Vulkan.
- **Canal lateral y memoria:** reloj monótono grueso en milisegundos (`time_now_ms`), separación de procesos por origen, doble slot `memfd` sellado con `0 B` RGBA en el canal de control y lectura volátil defensiva (`FB02`–`FB03`).
- **Activación y UI confiable:** `TurnActivation` controlada exclusivamente por el padre (consumible una vez por frame y sesión, `IPC04`) y composición CPU del chrome confiable con rechazo estricto de rectángulos invasivos (`GP01`).
- **Auxiliar multimedia sin fallback `cwd`:** `wasos-media-helper` exige ruta absoluta explícita o el binario hermano inmediato de `current_exe()`. No se busca `target/wasos-media-helper` relativo al directorio de trabajo.

## 3. Proveedores habilitados y deshabilitados

### Arranque explícito de verificación (REL02)

Tras `./dev --remote build`, ejecutar desde la raíz con un módulo controlado.

```sh
./target/wasos-desktop --desktop --third-party --check-profile
./target/wasos-desktop --desktop --third-party www/index.wasm
```

La primera orden imprime los IDs registrados y termina antes de SDL, del almacenamiento y de la carga de contenido. La segunda usa el mismo arranque y continúa con GPU aislada en `--gpu-child` (proveedor `22`, `host_vulkan_initialized == false`). El perfil rechaza `WASOS_ABI_LOCAL=1`, `WASOS_GPU_LOCAL=1`, `--media-fixture`, una plataforma distinta de Linux x86_64 o cualquier diferencia en la lista de proveedores. El diagnóstico no prueba por sí solo el kernel, los controladores ni el inicio del hijo. La prueba `release_supported_profile` ejecuta un frame en el hijo. La puerta acumulativa ejecuta la suite `release` con todas las features y contrasta el diagnóstico del binario con `providers.desktop_ids`.

`./dev run` y `--desktop` sin `--third-party` conservan la configuración de laboratorio, que puede activar Vulkan en el host. Usar únicamente demos controladas. La aprobación humana de publicación está registrada en [DECISION_PUBLICACION.md](DECISION_PUBLICACION.md).


- **Habilitados en el perfil admitido:** `wasos-data (6)`, `wasos-abi-process (20)`, `wasos-display` (composición CPU SDL3), `wasos-net`/`wasos-https` (`rustls` + `aws-lc-rs`), `wasos-blocks`/`wasos-cache`, `wasos-nav`/`wasos-shell`, `wasos-input`/`wasos-surface`, `wasos-audio`, `wasos-fs`, `wasos-storage` (efímero por defecto), `wasos-media (21)` y `wasos-gpu-process (22)` (`--gpu-child` aislado con DMA-BUF zero-copy, guardia DRM `GP05`, fallback `memfd` sellado y *circuit breaker* por sesión).
- **Deshabilitados para apps de terceros:** `wasos-abi-local (15)` (solo diagnóstico/pruebas explícitas) y `wasos-gpu` en proceso (`17`).

## 4. Recursos medidos y cuotas por defecto

- Memoria lineal por instancia: `64 MiB` (`67_108_864` B) por defecto; `256 MiB` en perfil pesado (`heavy_app_profile`, máximo `1024 MiB` configurable).
- Presupuesto global multipestaña (`RT02`): `512 MiB` de RAM y `256 MiB` de VRAM con suspensión automática de pestañas inactivas y rechazo estricto al agotarse.
- Cuotas de CPU/tiempo (`RT01`): `max_init_ms = 1_000 ms`, `max_frame_ms = 250 ms` (perfil pesado: `5_000 ms` / `1_000 ms`); fuel por defecto `2_000_000` init / `20_000_000` frame (perfil pesado: `100_000_000` / `200_000_000`).
- Hilos invitados (`THR01`): `0` por defecto (memoria compartida rechazada), `4` en perfil pesado (máximo `8` configurable).
- Tamaño `.wasm`: `8 MiB` (`8_388_608` B) por defecto; `32 MiB` en perfil pesado.
- Límite agregado de superficies: `64 MiB` (`67_108_864` B).
- Cómputo GPU (`GP08`): `8` dispatches/frame · `256` workgroups/dim · `4_096` totales por defecto (perfil pesado: `64` / `1_024` / `65_536`).
- Caché AOT verificada (`AOT01` / `AOT02`): envoltorio `WASAO02\0` autenticado con BLAKE3 keyed-MAC (clave de 256 bits en `$XDG_STATE_HOME/wasos/aot.key`, modo `0600` fuera de `~/.cache`), artefacto máx. `128 MiB`, caché total `512 MiB` (`64` entradas máx.), entrega *zero-copy* por `memfd` sellado (`ABI_AOT_FD = 5`) en Linux `x86_64`; `MAX_ABI_AOT_IPC_BYTES = 164 MiB` solo para `OP_SPAWN`/`OP_REP_SPAWN_OK`/`OP_REP_PRECOMPILE_OK`.
- IPC v2: control `64 KiB`, datos grandes `66 MiB` (`MAX_ABI_IPC_BYTES`), `0 B` RGBA en canal de control usando `memfd` (`M32`); IPC GPU `65 MiB` (`GP06`).
- Auxiliar multimedia 4K: `RLIMIT_AS = 1024 MiB`, `RLIMIT_CPU = 14400 s` (`MED08`).
- Evidencias de referencia: [M32](evidence/M32.md) y [M33](evidence/M33.md).

## 5. Auditoría de dependencias y fuzzing

- **Auditoría (`DEP01`):** `scripts/audit-deps.py` con política `scripts/deps-audit-policy.json` (responsable `seguridad-wasos`, frecuencia semanal `0 6 * * 1` y en cada cambio de dependencias, fallo cerrado si la base supera 14 días o existen avisos/excepciones caducadas). Ver [DEP01](evidence/DEP01.md).
- **Fuzzing (`FZ01`, `GP08`):** arnés externo `scripts/run-fuzz.py` fuera de los binarios de producción, con corpus para los **10** objetivos (`ipc`, `abi`, `manifest`, `url`, `ws`, `mp4`, `h264`, `aac`, `gpu_cmd`, `wasi_lite`), ejecución corta en `check_workspace()` y campaña nocturna acotada en `.github/workflows/fuzz.yml`. Ver [FZ01](evidence/FZ01.md) y [GP08](evidence/GP08.md).

## 6. Rutas expuestas verificadas

| Ruta expuesta | Control | Evidencia |
|---|---|---|
| HTTPS / TLS / WS | `rustls` + `aws-lc-rs`, X.509/SNI, SSRF y fijación de IP | [TLS01](evidence/TLS01.md) |
| ABI IPC v2 (`20`) | Enmarcado 20 B, deadline absoluto `O_NONBLOCK` + `poll` | [IPC01](evidence/IPC01.md) |
| Puentes `BR01`–`BR09` | Paridad en proceso hijo, cuotas y limpieza ante caída | [M31](evidence/M31.md) |
| Framebuffer `memfd` | Doble slot sellado, `0 B` RGBA en control | [M32](evidence/M32.md) |
| Auxiliar `wasos-media-helper` (`21`) | Ruta absoluta o hermano inmediato de `current_exe()` | [M31](evidence/M31.md) / [M34](evidence/M34.md) |
| Auxiliar `--gpu-child` (`22`) | Sin Vulkan en host; fail-closed `CLONE_NEWUSER \| CLONE_NEWNET` + Landlock + `seccomp-bpf` (`GP08`), DMA-BUF zero-copy, guardia DRM (`GP05`), fallback `memfd` y *circuit breaker* | [M33](evidence/M33.md) / [GP05](evidence/GP05.md) / [GP08](evidence/GP08.md) |
| Chrome confiable SDL3 | Validación de límites de contenido y composición CPU | [M33](evidence/M33.md) |

## 7. Incidencias, actualización y reversión

- **Canal de incidencias:** `seguridad-wasos` mediante Security Advisories del repositorio público (triage privado en `24 h`, objetivo de parche crítico en `7` días).
- **Actualización:** distribuir artefactos versionados (`wasos-desktop`, `wasos-abi-child`, `wasos-gpu-child` y `wasos-media-helper` en el mismo directorio) acompañados de `SHA256SUMS.txt` y firma Ed25519 `SHA256SUMS.txt.sig`. Instalar mediante `scripts/install-release.py install <tarball> --prefix <dir> --pubkey release-pub.pem` (exige firma por defecto, verifica integridad en una sola pasada, usa bloqueo `.install.lock`, bloquea downgrades salvo `--allow-downgrade` y realiza sustitución atómica).
- **Reversión:** conservar la versión previa verificada. Ante regresión o aviso crítico, ejecutar `scripts/install-release.py rollback --prefix <dir>` (o `verify --auto-recover --prefix <dir>` ante corrupción o binarios mezclados), revocar la versión afectada en el manifiesto y cerrar sesiones activas antes de reiniciar.
