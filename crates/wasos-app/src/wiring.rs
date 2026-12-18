use crate::Host;
use wasos_kernel::Kernel;
use wasos_protocol::{DuplicateProvider, Executor, Provider};

pub fn boot() -> Result<Host, DuplicateProvider> {
    let host = base()?;
    #[cfg(feature = "worker-local")]
    host.install_local()?;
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
    #[cfg(feature = "worker-local")]
    pub fn install_local(&self) -> Result<(), DuplicateProvider> {
        self.install_worker(wasos_worker::LocalWorker::default)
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
    #[cfg(feature = "worker-local")]
    return wasos_worker::run_child_stdio();
    #[allow(unreachable_code)]
    std::process::ExitCode::FAILURE
}
