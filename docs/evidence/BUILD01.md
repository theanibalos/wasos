# BUILD01 · Tamaño y concurrencia de compilación

Linux x86_64, Ryzen 7 4800H, 30 GiB de RAM utilizable, rustc 1.99.1. El perfil dev del Cargo.toml raíz omite información de depuración y test hereda ese ajuste. Release conserva su configuración. En .cargo/config.toml se limitan los trabajos por Cargo a cuatro y los hilos por ejecutable de pruebas a dos por defecto. Los subprocesos de retirada heredan CARGO_BUILD_JOBS. README documenta cómo reactivar los símbolos y cambiar estos límites.

## Comprobaciones

```sh
python3 scripts/check-build-profiles.py -v BuildProfiles.test_compact_profiles BuildProfiles.test_overflow_rejected
cargo fmt --all -- --check
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
cargo build --locked -p wasos-app --all-features
cp target/debug/wasos-app target/wasos-desktop
./target/wasos-desktop
cargo test --locked -p wasos-app --all-features --test browser
cargo check --workspace --locked
CARGO_BUILD_JOBS=3 RUST_TEST_THREADS=3 ./scripts/test-cached.sh --workspace --locked --no-fail-fast
python3 scripts/gen-ai-context.py --check
```

El paquete temporal de scripts/check-build-profiles.py mostró inicialmente debuginfo 2 en ambos perfiles. Tras el cambio, ambos pasan sin información de depuración y conservan aserciones y control de desbordamientos. La suma de uno a 255 como u8 provoca el pánico esperado en ambos ejecutables. No se modificaron pruebas del navegador ni de retirada.

Con las mismas features, la suite browser pasó de 345794192 bytes (browser-0fe619725bbcea1d) a 88002232 bytes (browser-fcdfdd27c38056a5), un 74,5 % menos. Sus siete pruebas pasaron. Esta comparación corresponde a un ejecutable concreto. Los artefactos anteriores siguen en disco. La copia local de escritorio pesa 87586664 bytes y arrancó en modo diagnóstico con 17 proveedores. Los símbolos completos para depuración requieren volver a compilarlos bajo demanda.

## Ejecución en Proxmox

La regresión local mostró un fallo en remove_blocks y se interrumpió con el apagado del portátil antes de obtener el diagnóstico. El usuario pidió trasladar la compilación a Proxmox. La verificación posterior se ejecuta en Debian 13.8 sobre la VM 270 con 24 vCPU, 64 GiB de RAM, 80 GiB de disco persistente y tmpfs de 28 GiB para TMPDIR. No se repitió la carga fuerte en el portátil.

En infra/builder se creó un estado independiente con Terraform 1.15.9, bpg/proxmox 0.109.0 y Ansible. El plan inicial creó tres recursos sin borrar ni modificar recursos existentes. Se reutilizó inicialmente la configuración TLS del ejemplo. La configuración final verifica la API con la CA del nodo obtenida por SSH. El plan final no propone cambios. Token e identidad SSH de compilación quedan en archivos privados excluidos de Git. La clave personal de administración permanece en ~/.ssh.

```sh
cd infra/builder
terraform init -plugin-dir=/home/anibalos/Documents/infra/proxmox/llamacpp2/.terraform/providers
bash plan.sh
terraform apply -no-color builder.plan
bash inventory.sh
terraform fmt -check
bash plan.sh
cd ../..
./scripts/remote-build.sh build
./target/wasos-desktop
./scripts/remote-build.sh browser
./scripts/remote-build.sh check
./scripts/remote-build.sh test
```

El proveedor se copió al proyecto después de la inicialización para eliminar el enlace al ejemplo. Ansible completó nueve tareas sin errores. El espejo remoto contiene fuentes y módulos publicados, sin infra, .git ni el target local. La compilación de escritorio con Rust 1.99.1 tardó 46,91 s según Cargo. El binario de 87570224 bytes llegó con el mismo SHA256 y arrancó en modo diagnóstico con 17 proveedores. No se comprobó la interacción gráfica manual. Pasaron los siete casos browser, el formato, cargo check, las dos pruebas de perfiles y la comprobación de AI_CONTEXT. El comando test utiliza cargo fetch --locked y CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 ./scripts/test-cached.sh --workspace --locked --no-fail-fast.

La regresión remota terminó con 207 casos aprobados, 0 fallidos y 0 ignorados. Los 17 casos de retirada, incluido remove_blocks, pasaron en 313,57 s. La causa del fallo local previo queda sin determinar.

## Flujo de desarrollo

A petición del usuario, dev selecciona local de forma predeterminada y --remote de forma explícita. Los dos destinos comparten scripts/build-workflow.sh. scripts/remote-build.sh sincroniza y transporta los resultados. AGENTS.md, README, docs/DESARROLLO.md y el checklist recogen la selección. Los siguientes comandos verificaron la interfaz final tras la regresión.

```sh
python3 scripts/test-dev.py -v
./dev status
./dev --remote status
./dev --remote build
./target/wasos-desktop
./dev --remote check
./dev --remote case wasos-app hyperlink_silent_redirect_attack --test browser --all-features
./dev --remote browser
sha256sum www/*.wasm > /tmp/wasos-before.sha
./dev --remote wasm
sha256sum -c /tmp/wasos-before.sha
./dev lab
```

Pasaron los tres controles de selección con dobles de comandos (local predeterminado, fallo SSH sin ejecución local y filtro vacío rechazado), el caso de navegación adversarial y los siete casos del navegador. Los once archivos publicados conservaron sus hashes tras reconstruir las diez aplicaciones y mantener evil.wasm. Pasaron los tres casos HTTP. Se verificó la puerta por sus componentes. No se repitió la regresión pesada en el portátil. Siguiente ID TX01.
