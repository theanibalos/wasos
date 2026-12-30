use super::{DesktopProfile, run_desktop_profile_with_gpu_adapter};
use std::path::Path;
use std::process::ExitCode;

pub fn run_desktop(path: Option<&Path>) -> ExitCode {
    run_desktop_profile_with_gpu_adapter(path, None, None, None, DesktopProfile::Laboratory)
}
pub fn run_desktop_with_fixture(path: Option<&Path>, fixture: Option<&Path>) -> ExitCode {
    run_desktop_profile_with_gpu_adapter(path, fixture, None, None, DesktopProfile::Laboratory)
}
pub fn run_desktop_with_options(
    path: Option<&Path>,
    fixture: Option<&Path>,
    storage: Option<&Path>,
) -> ExitCode {
    run_desktop_profile_with_gpu_adapter(path, fixture, storage, None, DesktopProfile::Laboratory)
}
pub fn run_desktop_profile(
    path: Option<&Path>,
    fixture: Option<&Path>,
    storage: Option<&Path>,
    profile: DesktopProfile,
) -> ExitCode {
    run_desktop_profile_with_gpu_adapter(path, fixture, storage, None, profile)
}

/// Valida un `.wasm` contra `wasos_v0`, ejecuta `wasos_init` y `frames` frames en modo
/// headless, e imprime tiempos por frame, logs y estadísticas GPU.
pub fn run_check_wasm(path: &Path, frames: u32, compute_gpu: bool) -> ExitCode {
    #[cfg(all(
        feature = "abi",
        feature = "shell",
        feature = "surface",
        feature = "input"
    ))]
    {
        use std::time::Instant;
        use wasos_protocol::{AbiLimits, AppRoute, Rect, VerifiedOrigin};

        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(err) => {
                eprintln!("[check] error leyendo {}: {err}", path.display());
                return ExitCode::from(1);
            }
        };
        println!("[check] {} ({} bytes)", path.display(), bytes.len());
        let limits = AbiLimits::default();
        if let Err(why) = wasos_worker::diagnose_abi_module(&bytes, &limits) {
            eprintln!("[check] ABI INVALIDA: {why}");
            return ExitCode::from(1);
        }
        println!("[check] ABI OK (wasos_v0)");

        let host = match super::boot_desktop() {
            Ok(h) => h,
            Err(err) => {
                eprintln!("[check] error iniciando host headless: {err:?}");
                return ExitCode::from(1);
            }
        };
        let Ok(origin) = VerifiedOrigin::local("wasos-check") else {
            return ExitCode::from(1);
        };
        let Ok(tab) = host.open_tab(origin.clone()) else {
            eprintln!("[check] error abriendo pestaña headless");
            return ExitCode::from(1);
        };
        let Ok(session) = host.tab_session(tab) else {
            eprintln!("[check] error obteniendo sesión");
            return ExitCode::from(1);
        };
        if let Ok(route) = AppRoute::parse("/check.wasm") {
            let _ = host.host_navigate(session, origin, route);
        }
        if compute_gpu {
            if let Err(err) = host.enable_session_compute_gpu_profile(session) {
                eprintln!("[check] error activando perfil GPU Compute: {err:?}");
                return ExitCode::from(1);
            }
            println!("[check] perfil GPU Compute activo");
        }
        let Some(rect) = Rect::new(0, 56, 640, 400) else {
            return ExitCode::from(1);
        };
        if let Err(err) = host.create_tab_surface(tab, rect) {
            eprintln!("[check] error creando superficie 640x400: {err:?}");
            return ExitCode::from(1);
        }
        let _ = host.activate_tab(tab);
        let _ = host.focus_session(session);

        let t_init = Instant::now();
        let app = match host.spawn_abi_app(session, &bytes, 640, 400) {
            Ok(inst) => inst,
            Err(err) => {
                eprintln!(
                    "[check] ERROR EN INIT ({:.1} ms): {}",
                    t_init.elapsed().as_secs_f64() * 1000.0,
                    err.diagnostic_es(&limits)
                );
                return ExitCode::from(1);
            }
        };
        println!(
            "[check] init OK en {:.1} ms",
            t_init.elapsed().as_secs_f64() * 1000.0
        );

        let total = frames.max(1);
        for i in 0..total {
            let tf = Instant::now();
            match host.step_abi_app(session, app, i + 1, 16, Vec::new()) {
                Ok(rep) => {
                    let ms = tf.elapsed().as_secs_f64() * 1000.0;
                    println!(
                        "[check] frame {i}: OK ({ms:.2} ms, presented={})",
                        rep.presented.is_some()
                    );
                    for line in rep.logs {
                        println!("[log] {line}");
                    }
                }
                Err(err) => {
                    let ms = tf.elapsed().as_secs_f64() * 1000.0;
                    eprintln!(
                        "[check] frame {i}: ERROR ({ms:.2} ms): {}",
                        err.diagnostic_es(&limits)
                    );
                    return ExitCode::from(1);
                }
            }
        }
        if let Ok(stats) = host.gpu_stats() {
            println!(
                "[check] GPU: bufs={} shaders={} pipes={} vram={} MiB",
                stats.active_buffers,
                stats.active_shaders,
                stats.active_pipelines,
                stats.total_vram_bytes / (1024 * 1024)
            );
        }
        println!("[check] OK");
        return ExitCode::SUCCESS;
    }
    #[allow(unreachable_code)]
    {
        let _ = (path, frames, compute_gpu);
        eprintln!("wasos-app: compila con --all-features para usar --check");
        ExitCode::from(2)
    }
}
