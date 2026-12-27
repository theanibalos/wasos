use crate::Host;
use std::path::Path;
use std::process::ExitCode;
use wasos_kernel::Kernel;
use wasos_protocol::{DuplicateProvider, Executor, Provider};

#[cfg(feature = "abi")]
mod abi;
#[cfg(feature = "audio")]
mod audio;
#[cfg(feature = "blocks")]
mod blocks;
#[cfg(feature = "cache")]
mod cache;
#[cfg(feature = "data-plane")]
mod data;
#[cfg(feature = "display")]
mod display;
#[cfg(feature = "fs")]
mod fs;
#[cfg(feature = "gpu")]
mod gpu;
#[cfg(feature = "https")]
mod https;
#[cfg(feature = "input")]
mod input;
#[cfg(feature = "media")]
mod media;
#[cfg(feature = "nav")]
mod nav;
#[cfg(feature = "net")]
mod net;
#[cfg(feature = "shell")]
mod shell;
#[cfg(feature = "storage")]
mod storage;
#[cfg(feature = "surface")]
mod surface;
#[cfg(any(feature = "worker-local", feature = "worker-process"))]
mod worker;

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi",
    feature = "https",
    feature = "nav",
    feature = "cache"
))]
#[path = "../desktop/mod.rs"]
mod desktop;

#[cfg(feature = "https")]
#[path = "../serve.rs"]
mod serve;

pub fn boot() -> Result<Host, DuplicateProvider> {
    let host = base()?;
    #[cfg(feature = "worker-process")]
    host.install_process()?;
    #[cfg(all(feature = "worker-local", not(feature = "worker-process")))]
    host.install_local()?;
    #[cfg(feature = "shell")]
    host.install_shell()?;
    #[cfg(feature = "data-plane")]
    host.install_data_plane()?;
    #[cfg(feature = "surface")]
    host.install_surface()?;
    #[cfg(feature = "input")]
    host.install_input()?;
    #[cfg(feature = "fs")]
    host.install_fs()?;
    #[cfg(feature = "net")]
    host.install_net()?;
    #[cfg(feature = "https")]
    host.install_https()?;
    #[cfg(feature = "nav")]
    host.install_nav()?;
    #[cfg(feature = "cache")]
    host.install_cache()?;
    #[cfg(feature = "blocks")]
    host.install_blocks()?;
    #[cfg(feature = "abi")]
    host.install_abi()?;
    #[cfg(feature = "display")]
    host.install_display()?;
    #[cfg(feature = "gpu")]
    host.install_gpu()?;
    #[cfg(feature = "audio")]
    host.install_audio()?;
    #[cfg(feature = "storage")]
    host.install_storage()?;
    #[cfg(feature = "media")]
    host.install_media()?;
    Ok(host)
}

/// Arranque por defecto del escritorio: aísla cada instancia `wasos_v0` en un proceso hijo
/// (proveedor `20`) y reserva el proveedor local (`15`) a pruebas o diagnóstico explícito
/// mediante `WASOS_ABI_LOCAL=1`. No aplica fallback automático ante fallo del hijo.
pub fn boot_desktop() -> Result<Host, DuplicateProvider> {
    assemble_desktop(false, None).map_err(|_| DuplicateProvider(0))
}
pub fn boot_desktop_with_gpu_adapter(adapter: Option<&str>) -> Result<Host, &'static str> {
    assemble_desktop(false, adapter)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DesktopProfile {
    Laboratory,
    ThirdParty,
    CheckThirdParty,
}
pub fn boot_third_party() -> Result<Host, &'static str> {
    boot_third_party_with_gpu_adapter(None)
}
pub fn boot_third_party_with_gpu_adapter(adapter: Option<&str>) -> Result<Host, &'static str> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("plataforma incompatible");
    }
    if std::env::var_os("WASOS_ABI_LOCAL").is_some_and(|v| v == "1") {
        return Err("ABI local prohibida");
    }
    if std::env::var_os("WASOS_GPU_LOCAL").is_some_and(|v| v == "1") {
        return Err("GPU local prohibida");
    }
    let host = assemble_desktop(true, adapter)?;
    let mut ids = host.provider_ids();
    ids.sort_unstable();
    if ids != [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 19, 20, 21, 22] {
        host.shutdown();
        return Err("proveedores incompatibles");
    }
    Ok(host)
}
pub fn validate_gpu_adapter(_raw: &str) -> Result<Option<String>, String> {
    #[cfg(feature = "gpu")]
    return gpu::validate_gpu_adapter_spec(_raw);
    #[allow(unreachable_code)]
    Err("feature gpu ausente".to_owned())
}
pub fn run_list_gpus() -> ExitCode {
    #[cfg(feature = "gpu")]
    return gpu::run_list_gpus_stdout();
    #[allow(unreachable_code)]
    ExitCode::from(2)
}
pub fn verify_helper_compatibility(_a: &Path, _m: &Path) -> Result<(u16, u16), String> {
    #[cfg(all(feature = "abi", feature = "media"))]
    return Ok((
        abi::check_abi_child_binary(_a).map_err(|e| format!("wasos-abi-child: {e:?}"))?,
        media::check_media_helper_binary(_m)?,
    ));
    #[allow(unreachable_code)]
    Err("features abi/media ausentes".to_owned())
}

fn assemble_desktop(third_party: bool, gpu_adapter: Option<&str>) -> Result<Host, &'static str> {
    #[cfg(feature = "gpu")]
    gpu::validate_gpu_adapter_or_env(gpu_adapter)?;
    #[cfg(not(feature = "gpu"))]
    if gpu_adapter.is_some() {
        return Err("feature gpu ausente");
    }
    let host = if third_party {
        Host::default()
    } else {
        let host = base().map_err(|_| "proveedor duplicado")?;
        #[cfg(feature = "worker-process")]
        host.install_process().map_err(|_| "proveedor duplicado")?;
        #[cfg(all(feature = "worker-local", not(feature = "worker-process")))]
        host.install_local().map_err(|_| "proveedor duplicado")?;
        host
    };
    #[cfg(feature = "shell")]
    host.install_shell().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "data-plane")]
    host.install_data_plane()
        .map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "surface")]
    host.install_surface().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "input")]
    host.install_input().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "fs")]
    host.install_fs().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "net")]
    host.install_net().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "https")]
    host.install_https().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "nav")]
    host.install_nav().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "cache")]
    host.install_cache().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "blocks")]
    host.install_blocks().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "abi")]
    {
        if third_party {
            host.install_abi_process_third_party()?;
        } else if std::env::var_os("WASOS_ABI_LOCAL").is_some_and(|v| v == "1") {
            host.install_abi().map_err(|_| "proveedor duplicado")?;
        } else {
            host.install_abi_process()
                .map_err(|_| "proveedor duplicado")?;
        }
    }
    #[cfg(feature = "display")]
    host.install_display().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "gpu")]
    if !third_party && std::env::var_os("WASOS_GPU_LOCAL").is_some_and(|v| v == "1") {
        host.install_gpu().map_err(|_| "proveedor duplicado")?;
    } else {
        host.install_gpu_process_with_adapter(gpu_adapter)
            .map_err(|_| "gpu hijo incompatible")?;
    }
    #[cfg(feature = "audio")]
    host.install_audio().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "storage")]
    host.install_storage().map_err(|_| "proveedor duplicado")?;
    #[cfg(feature = "media")]
    {
        host.install_media().map_err(|_| "proveedor duplicado")?;
        host.set_async_media_open(true);
    }
    Ok(host)
}

pub fn boot_with_worker<W: Executor + Provider + Clone + 'static>(
    create: impl Fn() -> W + 'static,
) -> Result<Host, DuplicateProvider> {
    let host = base()?;
    host.install_worker(create)?;
    Ok(host)
}

impl Host {
    pub fn configure_persistent_storage(&self, dir: &std::path::Path) -> Result<(), String> {
        #[cfg(feature = "storage")]
        return self
            .enable_persistent_storage(dir, wasos_protocol::StorageLimits::default())
            .map_err(|e| format!("error activando almacenamiento ({}): {e:?}", dir.display()));
        #[cfg(not(feature = "storage"))]
        {
            let _ = dir;
            Err("wasos-app: --storage-dir requiere la feature storage".to_owned())
        }
    }

    pub fn install_worker<W: Executor + Provider + Clone + 'static>(
        &self,
        create: impl Fn() -> W + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.worker.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let provider = create();
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.worker.replace(Some((
            id,
            Box::new(move || {
                let worker = create();
                (Box::new(worker.clone()), Box::new(worker))
            }),
        )));
        Ok(())
    }
}

fn base() -> Result<Host, DuplicateProvider> {
    let mut host = Host::default();
    register(host.kernel.get_mut())?;
    Ok(host)
}

fn register(_kernel: &mut Kernel) -> Result<(), DuplicateProvider> {
    #[cfg(feature = "alpha")]
    _kernel.register(wasos_alpha::Stub)?;
    #[cfg(feature = "beta")]
    _kernel.register(wasos_beta::Stub)?;
    Ok(())
}

pub fn run_child() -> std::process::ExitCode {
    #[cfg(any(feature = "worker-local", feature = "worker-process"))]
    return worker::run_child_stdio();
    #[allow(unreachable_code)]
    std::process::ExitCode::FAILURE
}

pub fn run_abi_child() -> std::process::ExitCode {
    #[cfg(feature = "abi")]
    return abi::run_abi_child_stdio();
    #[allow(unreachable_code)]
    std::process::ExitCode::FAILURE
}

pub fn run_abi_child_shm() -> std::process::ExitCode {
    #[cfg(feature = "abi")]
    return abi::run_abi_child_shm_stdio();
    #[allow(unreachable_code)]
    std::process::ExitCode::FAILURE
}

pub fn run_abi_child_from_args(_args: &[std::ffi::OsString]) -> std::process::ExitCode {
    #[cfg(feature = "abi")]
    return abi::run_abi_child_from_args(_args);
    #[allow(unreachable_code)]
    std::process::ExitCode::FAILURE
}

pub fn run_gpu_child() -> std::process::ExitCode {
    #[cfg(feature = "gpu")]
    return gpu::run_gpu_child_stdio();
    #[allow(unreachable_code)]
    std::process::ExitCode::FAILURE
}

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
pub fn run_desktop_profile_with_gpu_adapter(
    path: Option<&Path>,
    fixture_path: Option<&Path>,
    storage_dir: Option<&Path>,
    gpu_adapter: Option<&str>,
    profile: DesktopProfile,
) -> ExitCode {
    #[cfg(all(
        feature = "display",
        feature = "shell",
        feature = "surface",
        feature = "input",
        feature = "abi",
        feature = "https",
        feature = "nav",
        feature = "cache"
    ))]
    return desktop::run_desktop_window(path, fixture_path, storage_dir, gpu_adapter, profile);

    #[allow(unreachable_code)]
    {
        let _ = (path, fixture_path, storage_dir, gpu_adapter, profile);
        eprintln!(
            "wasos-app: compila con --all-features (o shell,surface,input,abi,https,nav,cache,display) para usar --desktop"
        );
        std::process::ExitCode::from(2)
    }
}

pub fn run_serve(dir: &std::path::Path, port: u16) -> std::process::ExitCode {
    #[cfg(feature = "https")]
    return serve::run_serve_dir(dir, port);

    #[allow(unreachable_code)]
    {
        let _ = (dir, port);
        eprintln!("wasos-app: compila con --all-features (o https) para usar --serve");
        std::process::ExitCode::from(2)
    }
}
