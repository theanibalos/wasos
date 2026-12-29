use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--gpu-child") if args.next().is_none() => wasos_gpu::run_gpu_child_stdio(),
        Some("--list-gpus") if args.next().is_none() => {
            match wasos_gpu::list_gpu_adapters_confined() {
                Ok(adapters) => {
                    if adapters.is_empty() {
                        println!("No se encontraron adaptadores GPU Vulkan.");
                        return ExitCode::SUCCESS;
                    }
                    for a in adapters {
                        println!(
                            "gpu index={} id={:04x}:{:04x} type={:?} backend={:?} name={:?} driver={:?}",
                            a.index, a.vendor, a.device, a.device_type, a.backend, a.name, a.driver
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("error listando adaptadores GPU: {err:?}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("uso: wasos-gpu-child <--gpu-child | --list-gpus>");
            ExitCode::from(2)
        }
    }
}
