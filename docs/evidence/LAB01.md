# LAB01 · Aplicaciones externas y laboratorio HTTP local

Linux x86_64, rustc 1.99.1, wasm32-unknown-unknown, Docker Compose 5.8.1, Alpine 3.24, Nginx 1.30.9 con módulo Brotli.

## Propiedad y alcance

Las diez aplicaciones, incluido el directorio, se construyen fuera del workspace con `examples/build.sh` desde `examples/*/main.rs`. El índice añade Cyberrun, Raymarch, audio y la demo progresiva. `www/` proporciona los binarios tanto a Nginx como a las pruebas de integración. El módulo de bloqueo `evil.wasm` se conserva. El pequeño módulo de lectura 4×4 `progressive_v0` sigue siendo una prueba sintética independiente.

Cambios en `crates/wasos-app/tests/{fixtures,abi.rs,browser.rs,display.rs,gpu.rs,streaming.rs,removal.rs}`, `examples/`, `www/`, `infra/{Dockerfile,docker-compose.yml,nginx.conf,test_lab.py}`, README y checklist. Sin cambios en el código de ejecución ni el contrato del host.

## Verificación

```sh
sh examples/build.sh
docker compose -f infra/docker-compose.yml config -q
docker compose -f infra/docker-compose.yml build
docker compose -f infra/docker-compose.yml run --rm --no-deps nginx nginx -t
docker compose -f infra/docker-compose.yml up -d
python3 infra/test_lab.py -v Lab.test_lab_apps Lab.test_lab_private_files Lab.test_lab_compression
cargo fmt --all -- --check
cargo check --workspace --locked
python3 scripts/gen-ai-context.py
python3 scripts/gen-ai-context.py --check
CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1 cargo test --locked -p wasos-app --all-features --test abi --test browser --test display --test gpu --test streaming --test audio --no-fail-fast
CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=3 ./scripts/test-cached.sh --workspace --locked --no-fail-fast
```

Antes del cambio faltaba el árbol de aplicaciones y Nginx respondía 200 al listado y a un archivo de texto temporal. Después, las tres pruebas HTTP pasan. La raíz, el archivo ajeno y un Wasm inexistente devuelven 404. Los once módulos coinciden con el disco, con tipo application/wasm y rango 206 para los cuatro primeros bytes. La prueba comprueba la descompresión y la exclusión de Brotli con q=0.

Suma de cuerpos HTTP de los once archivos en el servidor local con `Accept-Encoding` identity, br y gzip respectivamente, 304117, 35627 y 37271 bytes. WasOS solicita identity. La compresión beneficia a clientes que la negocian. Abrir la demo progresiva sin recurso montado no aporta los datos de las pruebas de streaming.

Formato, comprobación del workspace y mapa correctos. Las seis suites con todas las features pasan en serie (36 casos, 0 ignorados). El primer intento concurrente falló en display_feature al observar el binario sin proveedores. La primera regresión sin límites se interrumpió durante las compilaciones de retirada por presión de memoria.

La regresión con paralelismo limitado terminó con código 0, 207 casos aprobados, 0 fallidos y 0 ignorados. La suite de retirada completó los 17 casos en 484,44 s. Mapa comprobado de nuevo al terminar. Nginx permanece activo en 127.0.0.1:8080. Siguiente ID habilitado TX01.
