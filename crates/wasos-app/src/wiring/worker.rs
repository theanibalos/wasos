use crate::Host;
use wasos_protocol::DuplicateProvider;

impl Host {
    #[cfg(feature = "worker-local")]
    pub fn install_local(&self) -> Result<(), DuplicateProvider> {
        self.install_worker(wasos_worker::LocalWorker::default)
    }

    #[cfg(feature = "worker-process")]
    pub fn install_process(&self) -> Result<(), DuplicateProvider> {
        let bin = child_binary();
        self.install_worker(move || {
            wasos_worker::ProcessWorker::new(wasos_worker::ChildRunner::new(
                bin.clone(),
                ["--worker-child"],
            ))
        })
    }
}

#[cfg(feature = "worker-process")]
fn child_binary() -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("ejecutable actual");
    if let Some(parent) = exe.parent()
        && parent.file_name().is_some_and(|name| name == "deps")
        && let Some(profile_dir) = parent.parent()
    {
        let candidate = profile_dir.join(format!("wasos-app{}", std::env::consts::EXE_SUFFIX));
        if candidate.is_file() {
            return candidate;
        }
    }
    exe
}

pub(super) fn run_child_stdio() -> std::process::ExitCode {
    wasos_worker::run_child_stdio()
}
