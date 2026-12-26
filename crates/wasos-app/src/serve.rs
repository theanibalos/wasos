pub(super) fn run_serve_dir(dir: &std::path::Path, port: u16) -> std::process::ExitCode {
    let mut server = match wasos_https::local_server::LocalDirTlsServer::start(
        dir.to_path_buf(),
        "wasos.local",
        &["apps.wasos.local"],
        port,
        true,
    ) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error iniciando servidor HTTPS: {err}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let bound_port = server.addr().port();
    println!(
        "WasOS HTTPS local sirviendo {}",
        server.root_dir().display()
    );
    println!("Escuchando TLS en 127.0.0.1:{bound_port}");
    println!(
        "CA de desarrollo: {}",
        server.root_dir().join(".wasos-ca.der").display()
    );
    println!("URLs de ejemplo:");
    println!("  https://wasos.local:{bound_port}/blog.wasm");
    println!("  https://wasos.local:{bound_port}/canvas.wasm");
    println!("  https://wasos.local:{bound_port}/paddle.wasm");
    println!("Abre con:");
    println!("  ./target/debug/wasos-app --desktop https://wasos.local:{bound_port}/blog.wasm");
    server.wait_until_stopped();
    std::process::ExitCode::SUCCESS
}
