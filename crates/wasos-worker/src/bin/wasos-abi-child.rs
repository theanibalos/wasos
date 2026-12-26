use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--abi-child")) {
        return ExitCode::FAILURE;
    }
    let rest: Vec<std::ffi::OsString> = args.collect();
    wasos_worker::run_abi_child_from_args(&rest)
}
