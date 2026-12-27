# Portabilidad de WasOS (Windows y Android)

> Documento de referencia y planificación técnica (fuera del checklist activo [ROADMAP_CHECKLIST.md](../ROADMAP_CHECKLIST.md)).
> Cuando se decida activar cualquiera de estos bloques, cada ID deberá volver a [ROADMAP_CHECKLIST.md](../ROADMAP_CHECKLIST.md) con su ficha, pruebas válida/adversarial, retirada cuando aplique y evidencia propia según [AGENTS.md](../AGENTS.md).

## 1. Principio rector

- **No relajar garantías en Linux `x86_64`:** prohibido reducir controles de seguridad, aislamiento, cuotas o rendimiento en Linux para encajar con Windows o Android.
- **Separación en tiempo de compilación:** el código dependiente del SO vive exclusivamente en módulos `src/sys/{mod,linux|unix,windows,android}.rs` detrás de contratos `pub(crate)` idénticos usando solo `#[cfg(...)]` (sin `dyn Trait` ni ramas runtime innecesarias).
- **Cero contaminación cruzada:** las dependencias específicas de plataforma se acotan con `[target.'cfg(...)'.dependencies]` en cada `Cargo.toml` y no añaden dependencias ni syscalls al binario de Linux.
- **Paridad obligatoria para terceros:** ningún soporte de plataforma se habilita para aplicaciones de terceros si falta u omite alguna frontera de aislamiento verificada en Linux.

---

## 2. Matriz de paridad de fronteras de ataque (`Linux ↔ Windows ↔ Android`)

| Frontera | Linux `x86_64` (referencia actual) | Windows | Android (`aarch64`) |
|---|---|---|---|
| **Aislamiento de procesos y red** | `fork`/`exec` + `clone3` (namespaces `user`/`net`/`mnt`/`pid`) + `pivot_root` solo lectura + `seccomp-bpf` (`parent + 1`) + `RLIMIT_*` | Job Objects + Restricted Token / AppContainer (sin red ni acceso FS ambiental) | `android:isolatedProcess="true"` (UID efímero, sin red ni disco, `seccomp` del sistema) + IPC vía Binder / `ParcelFileDescriptor` *(SELinux bloquea `CLONE_NEWUSER`/`pivot_root`/`execve` arbitrario sin root)* |
| **Memoria compartida** | `memfd_create` sellado (`F_SEAL_SHRINK\|GROW\|SEAL`) + doble slot con lectura volátil | `CreateFileMapping` / `MapViewOfFile` con tamaño fijado | `ASharedMemory` / `memfd` compartido por `ParcelFileDescriptor` |
| **Archivos y carpetas** | `openat` + `O_NOFOLLOW` + verificación `st_nlink == 1` y `(dev, ino)` | `CreateFileW` + rechazo de *reparse points*, enlaces duros y rutas/dispositivos reservados | *Storage Access Framework* (SAF, FDs `content://` sin rutas crudas) + `openat`/`O_NOFOLLOW` para almacenamiento interno privado |
| **GPU *zero-copy*** | `--gpu-child` (Vulkan) + `DMA-BUF` (`EGLImageKHR`) con guardia DRM (`GP05`) y fallback `memfd` | Handle compartido (DXGI/Vulkan) o fallback a memoria compartida | `AHardwareBuffer` (`VK_ANDROID_external_memory_android_hardware_buffer` ↔ EGL) o fallback a memoria compartida |
| **Vídeo / auxiliares** | `wasos-media-helper` aislado (FFmpeg con `seccomp-bpf`, sin red ni dispositivos) | Helper de vídeo Windows aislado (`wasos-media/helper/windows/`) | `MediaCodec` aislado (decodificación HW nativa) y/o FFmpeg ARM64 en proceso aislado |
| **Ciclo de vida y UI** | SDL3 escritorio, teclado/ratón, `Ctrl+E`/`Ctrl+B`, pestañas `[FONDO]` | SDL3 escritorio, integración Win32/IME y diálogos nativos | Capa Kotlin/Java (APK/AAB + `SDLActivity`), UX táctil/DPI/teclado virtual, `onPause`/`onStop` y *Foreground Service* explícito para `[FONDO]` |

---

## 3. Prerrequisito común (`src/sys/`)

Tanto Windows como Android comparten el mismo primer paso arquitectónico: desacoplar las llamadas del sistema operativo del código común de `wasos-worker`, `wasos-media`, `wasos-gpu`, `wasos-fs`, `wasos-storage`, `wasos-cache`, `wasos-blocks` y `wasos-display` mediante los IDs **`WIN01`** y **`WIN02`** (matriz de fronteras y división `src/sys/`).

---

## 4. Portabilidad Windows (`WIN01`–`WIN04`, antes `M48`)

- [ ] **WIN01 · docs/SECURITY.md, docs/FRONTERAS_PLATAFORMA.md** Mapear las **fronteras de ataque** de cada crate con código dependiente del SO (`wasos-worker`, `wasos-media`, `wasos-gpu`, `wasos-fs`, `wasos-storage`, `wasos-cache`, `wasos-blocks`, `wasos-display`) y fijar la matriz de paridad Linux ↔ Windows ↔ Android (`seccomp-bpf`/namespaces ↔ Job Objects/Restricted Token/AppContainer, `memfd` sellado ↔ `CreateFileMapping`, `openat`/`O_NOFOLLOW`/`st_nlink` ↔ `CreateFileW`/reparse points/enlaces duros, `DMA-BUF` ↔ handle compartido o fallback). Prohibir cualquier reducción de garantías en Linux para encajar con otras plataformas. `win01_platform_boundary_matrix_complete` y `win01_no_weakened_linux_guarantee_audit`.
- [ ] **WIN02 · wasos-{worker,media,gpu,fs,storage,cache,blocks}/src/sys/, wasos-media/helper/linux/** Separar el código dependiente del SO en módulos `src/sys/{mod,linux|unix}.rs` (y `wasos-media/helper/linux/`) detrás de contratos `pub(crate)` idénticos usando solo `#[cfg(...)]` en tiempo de compilación (sin `dyn Trait` ni ramas runtime), dejando la lógica común libre de syscalls y manteniendo el rendimiento y la superficie de ataque intactos en Linux. `win02_linux_sys_split_parity_and_perf` y `win02_no_cross_os_symbols_in_linux_build_attack`.
- [ ] **WIN03 · wasos-{worker,media,gpu,fs,storage,cache,blocks}/src/sys/windows.rs, Cargo.toml, wasos-media/helper/windows/** Implementar los backends `windows.rs` (y helper de vídeo de Windows) con `[target.'cfg(windows)'.dependencies]` estrictamente acotado y compilación verificada para Windows, sin añadir dependencias ni syscalls al binario de Linux. `win03_windows_target_build_and_smoke` y `win03_windows_sandbox_and_fs_boundary_enforcement`.
- [ ] **WIN04 · A/tests/, crates/*/tests/ (Linux y Windows)** Verificar paridad funcional y de seguridad con **múltiples pruebas en ambas plataformas** (válidas y adversariales): aislamiento de procesos worker, bloqueo de red/Airgap, escape de rutas (symlinks, *reparse points*, *hardlinks*, archivos especiales), cuotas de RAM/VRAM/hilos, aislamiento entre pestañas, cierre/crash limpio y reproducción multimedia. Ningún ID de soporte Windows se considera cerrado si falla o se omite alguna frontera en cualquiera de los dos SO. `win04_dual_platform_security_suite_linux` y `win04_dual_platform_security_suite_windows`.

---

## 5. Portabilidad Android (`AND01`–`AND04`)

### Qué piezas ya encajan casi directo
- **Núcleo y red Rust:** `wasos-protocol`, `wasos-kernel`, `wasos-net`, `wasos-https` (`rustls` + `aws-lc-rs`), `wasos-cache`, `wasos-blocks`.
- **Almacenamiento interno y audio/GPU:** `wasos-storage` (Android usa kernel Linux: `openat`/`O_NOFOLLOW` aplican), `wasos-audio` (`cpal` con backend Oboe/AAudio) y `wasos-gpu` (`wgpu` sobre Vulkan/GLES).
- **Motor Wasm y ventana:** Wasmtime soporta `aarch64-linux-android` con Cranelift y AOT; SDL3 ofrece soporte oficial mediante `SDLActivity`.

### Checklist propuesto

- [ ] **AND01 · android/, Cargo.toml (prototipo de laboratorio)** Empaquetado mínimo APK/JNI con SDL3 (`SDLActivity`) y Wasmtime `aarch64-linux-android` para validar rendimiento, tacto y renderizado en móvil. **Solo demos controladas de laboratorio:** el perfil `--third-party` permanece bloqueado hasta completar `AND02`–`AND04`. `and01_apk_lab_boot_and_wasm_frame` y `and01_third_party_blocked_without_isolation_attack`.
- [ ] **AND02 · wasos-worker/src/sys/android.rs, android/ (servicio aislado)** Implementar aislamiento de pestañas mediante `android:isolatedProcess="true"` (UID efímero sin red ni disco, `seccomp` del sistema), transporte IPC por Binder/`ParcelFileDescriptor` y memoria compartida con `ASharedMemory`/`memfd`, sin relajar la tabla de syscalls ni el sandbox Linux `x86_64`. `and02_isolated_process_spawn_and_ipc` y `and02_isolated_process_no_net_no_fs_escape_attack`.
- [ ] **AND03 · wasos-{gpu,media,fs,display}/src/sys/android.rs, android/** Integrar GPU *zero-copy* (`AHardwareBuffer` o fallback a memoria compartida), vídeo aislado (`MediaCodec` HW y/o FFmpeg ARM64), selector de archivos/carpetas mediante *Storage Access Framework* (SAF devolviendo FDs `content://`), UX táctil/DPI/IME adaptada (sin depender de `Ctrl+E`/`Ctrl+B`) y ciclo de vida móvil (`onPause`/`onStop` y *Foreground Service* explícito para pestañas `[FONDO]`). `and03_ahb_saf_and_touch_ui_smoke` y `and03_saf_scope_and_lifecycle_revocation_attack`.
- [ ] **AND04 · A/tests/, android/ (matriz de seguridad Android)** Verificar paridad funcional y de seguridad en dispositivo/emulador Android (válidas y adversariales): aislamiento entre pestañas, bloqueo de red/`LOCAL`/`ESTANCO`, escape de FDs SAF, cuotas de RAM/VRAM/hilos, cierre limpio y recuperación ante caída de `isolatedProcess`. `and04_android_security_suite_roundtrip` y `and04_android_cross_tab_and_airgap_attack`.
