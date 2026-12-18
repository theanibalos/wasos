use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--worker-child" && args.next().is_none() {
            return wasos_app::run_child();
        }
        eprintln!("uso: wasos-app [--worker-child]");
        return ExitCode::from(2);
    }

    match wasos_app::boot() {
        Ok(host) => {
            let ids = host.provider_ids();
            println!("WasOS: {} providers", ids.len());
            for id in ids {
                println!("provider {id}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error de arranque: {err:?}");
            ExitCode::FAILURE
        }
    }
}
