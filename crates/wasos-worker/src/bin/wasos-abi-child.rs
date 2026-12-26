use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--abi-child")) {
        return ExitCode::FAILURE;
    }
    let next = args.next();
    if next.is_none() {
        return wasos_worker::run_abi_child_stdio();
    }
    if next.as_deref() == Some(std::ffi::OsStr::new("--shm-slots")) && args.next().is_none() {
        return wasos_worker::run_abi_child_shm_stdio();
    }
    ExitCode::FAILURE
}
