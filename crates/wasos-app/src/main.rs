use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        if arg == "--worker-child" && args.next().is_none() {
            return wasos_app::run_child();
        }
        if arg == "--gpu-child" && args.next().is_none() {
            return wasos_app::run_gpu_child();
        }
        if arg == "--abi-child" {
            let next = args.next();
            if next.is_none() {
                return wasos_app::run_abi_child();
            }
            if next.as_deref() == Some(std::ffi::OsStr::new("--shm-slots")) && args.next().is_none()
            {
                return wasos_app::run_abi_child_shm();
            }
            return ExitCode::FAILURE;
        }
        if arg == "--desktop" {
            let mut path: Option<PathBuf> = None;
            let mut fixture: Option<PathBuf> = None;
            let mut storage_dir: Option<PathBuf> = None;
            let mut valid = true;
            let mut third_party = false;
            let mut check = false;
            while let Some(next) = args.next() {
                if next == "--third-party" {
                    valid &= !third_party;
                    third_party = true;
                } else if next == "--check-profile" {
                    valid &= !check;
                    check = true;
                } else if next == "--media-fixture" {
                    let Some(mp4) = args.next() else {
                        valid = false;
                        break;
                    };
                    if fixture.is_some() || mp4.as_encoded_bytes().starts_with(b"--") {
                        valid = false;
                        break;
                    }
                    fixture = Some(PathBuf::from(mp4));
                } else if next == "--storage-dir" {
                    let Some(dir) = args.next() else {
                        valid = false;
                        break;
                    };
                    if storage_dir.is_some() || dir.as_encoded_bytes().starts_with(b"--") {
                        valid = false;
                        break;
                    }
                    storage_dir = Some(PathBuf::from(dir));
                } else if path.is_none() && !next.as_encoded_bytes().starts_with(b"--") {
                    path = Some(PathBuf::from(next));
                } else {
                    valid = false;
                    break;
                }
            }
            if valid && (!check || third_party) {
                use wasos_app::DesktopProfile;
                let profile = if check {
                    DesktopProfile::CheckThirdParty
                } else if third_party {
                    DesktopProfile::ThirdParty
                } else {
                    DesktopProfile::Laboratory
                };
                return wasos_app::run_desktop_profile(
                    path.as_deref(),
                    fixture.as_deref(),
                    storage_dir.as_deref(),
                    profile,
                );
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
                            "uso: wasos-app [--worker-child | --abi-child | --desktop [--third-party [--check-profile]] [url|app.wasm] [--media-fixture <archivo.mp4>] | --serve <dir> [--port 8443]]"
                        );
                        return ExitCode::from(2);
                    }
                    parsed
                }
                Some(_) => {
                    eprintln!(
                        "uso: wasos-app [--worker-child | --abi-child | --desktop [--third-party [--check-profile]] [url|app.wasm] [--media-fixture <archivo.mp4>] | --serve <dir> [--port 8443]]"
                    );
                    return ExitCode::from(2);
                }
            };
            return wasos_app::run_serve(&dir, port);
        }
        eprintln!(
            "uso: wasos-app [--worker-child | --abi-child | --desktop [--third-party [--check-profile]] [url|app.wasm] [--media-fixture <archivo.mp4>] | --serve <dir> [--port 8443]]"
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
