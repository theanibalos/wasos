//! Validación y límites del worker local.
mod adapter;
pub use adapter::LocalWorker;
mod store;
use store::limited_store;
mod execution;
pub use execution::Worker;
mod sandbox;
pub use sandbox::{
    ABI_CPU_LIMIT_SECS, AS_LIMIT_BYTES, CPU_LIMIT_SECS, SandboxConfig, apply_sandbox,
    apply_sandbox_with_config, apply_sandbox_with_config_and_hook, apply_sandbox_with_cpu,
    install_allow_all_seccomp_for_test, validate_status_no_capabilities,
};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use sandbox::{NamespacedChild, spawn_isolated_process};
mod child;
pub use child::{ChildRunner, ProcessWorker, run_child_stdio};
mod profile;
pub use profile::ValidatedModule;
mod abi;
pub use abi::{
    ABI_PROVIDER_ID, AbiManager, ValidatedAbiModule, aot_engine_fingerprint, diagnose_abi_module,
};
pub(crate) use abi::{EpochTicker, GuestThreadPool};
mod abi_child;
pub mod abi_ipc;
pub mod abi_shm;
pub use abi_child::{
    ABI_PROCESS_PROVIDER_ID, FrameTransportMode, FrameTransportStats, ProcessAbiManager,
    check_abi_child_protocol_version, parse_abi_child_args, precompile_aot_in_child_cancellable,
    run_abi_child_from_args, run_abi_child_shm_stdio, run_abi_child_shm_stdio_with_threads,
    run_abi_child_stdio, run_abi_child_stdio_with_threads,
};
pub use abi_ipc::{MAX_ABI_AOT_IPC_BYTES, MAX_ABI_IPC_BYTES};
use std::io::{self, Read};

pub(crate) const MAX_BYTES: usize = 1024 * 1024;

/// Lee hasta un byte extra para distinguir el límite exacto de una entrada truncada.
pub fn read_module(source: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "módulo mayor de 1 MiB",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Partial<'a>(&'a [u8]);

    impl Read for Partial<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let len = buf.len().min(257);
            self.0.read(&mut buf[..len])
        }
    }

    #[test]
    fn bounded_input() {
        let data: Vec<u8> = (0..=255).cycle().take(1 << 20).collect();
        for len in [0, 1, 258, data.len() - 1, data.len()] {
            let expected = &data[..len];
            assert_eq!(read_module(Partial(expected)).unwrap(), expected);
        }
    }

    #[test]
    fn oversized_input() {
        let mut source = io::repeat(42).take(u64::MAX);
        let err = read_module(&mut source).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(u64::MAX - source.limit(), (1 << 20) + 1);
    }
}
