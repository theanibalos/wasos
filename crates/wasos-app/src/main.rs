use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--worker-child" && args.next().is_none() {
            return wasos_app::run_child();
        }
        if arg == "--abi-child" && args.next().is_none() {
            return wasos_app::run_abi_child();
        }
        if arg == "--desktop" {
            let path = args.next().map(PathBuf::from);
            if args.next().is_none() {
                return wasos_app::run_desktop(path.as_deref());
            }
        }
        if arg == "--serve"
            && let Some(dir) = args.next().map(PathBuf::from)
        {
            let port = match args.next() {
                None => 8443,
                Some(flag) if flag == "--port" => {
                    let Some(raw_port) = args.next() else {
                        eprintln!("falta número de puerto tras --port");
                        return ExitCode::from(2);
                    };
                    let Ok(parsed) = raw_port.to_string_lossy().parse::<u16>() else {
                        eprintln!("puerto inválido");
                        return ExitCode::from(2);
                    };
                    if args.next().is_some() {
                        eprintln!(
                            "uso: wasos-app [--worker-child | --abi-child | --desktop [url|app.wasm] | --serve <dir> [--port 8443]]"
                        );
                        return ExitCode::from(2);
                    }
                    parsed
                }
                Some(_) => {
                    eprintln!(
                        "uso: wasos-app [--worker-child | --abi-child | --desktop [url|app.wasm] | --serve <dir> [--port 8443]]"
                    );
                    return ExitCode::from(2);
                }
            };
            return wasos_app::run_serve(&dir, port);
        }
        eprintln!(
            "uso: wasos-app [--worker-child | --abi-child | --desktop [url|app.wasm] | --serve <dir> [--port 8443]]"
        );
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
