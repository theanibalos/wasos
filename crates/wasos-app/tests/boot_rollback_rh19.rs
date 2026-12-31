use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wasos_protocol::{DuplicateProvider, Executor, Provider, WorkerError};

#[derive(Clone)]
struct ProbeWorker {
    id: u64,
    stops: Arc<AtomicUsize>,
}

impl Provider for ProbeWorker {
    fn id(&self) -> u64 {
        self.id
    }

    fn stop(&mut self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
}

impl Executor for ProbeWorker {
    fn execute(&self, _module: &[u8]) -> Result<i32, WorkerError> {
        Ok(0)
    }
}

#[test]
fn boot_retry_clean() {
    let baseline = wasos_app::boot().expect("arranque base válido");
    let expected_ids = baseline.provider_ids();
    baseline.shutdown();
    assert!(baseline.provider_ids().is_empty());

    // Provocar un fallo de arranque por adaptador GPU inválido antes de completar montaje.
    assert!(wasos_app::boot_desktop_with_gpu_adapter(Some("invalid-adapter-rh19")).is_err());

    // Si hay proveedores base registrados, forzar colisión de ID dentro de boot_with_worker.
    if let Some(&colliding_id) = expected_ids.first() {
        let stops = Arc::new(AtomicUsize::new(0));
        let stops_clone = Arc::clone(&stops);
        let err = wasos_app::boot_with_worker(move || ProbeWorker {
            id: colliding_id,
            stops: Arc::clone(&stops_clone),
        });
        assert!(matches!(err, Err(DuplicateProvider(id)) if id == colliding_id));
    }

    // Reintento limpio: debe arrancar con todos los proveedores esperados.
    let retry = wasos_app::boot().expect("reintento de arranque limpio");
    assert_eq!(retry.provider_ids(), expected_ids);
    retry.shutdown();
    assert!(retry.provider_ids().is_empty());
    assert_eq!(retry.active_sessions(), 0);
}

#[test]
fn boot_partial_failure() {
    // Host sano independiente que debe seguir operando con normalidad.
    let healthy = wasos_app::boot().expect("arranque sano");
    let healthy_ids = healthy.provider_ids();
    let healthy_session = healthy.open_session();
    if !healthy_ids.is_empty() {
        assert!(healthy_session.is_some());
    }
    drop(healthy_session);

    // Fallo de arranque de escritorio de terceros con parámetro inválido.
    assert!(wasos_app::boot_third_party_with_gpu_adapter(Some("invalid-adapter-rh19")).is_err());

    // Fallo parcial al instalar un segundo worker/proveedor sobre un host existente.
    let stops = Arc::new(AtomicUsize::new(0));
    let host = wasos_app::boot_with_worker({
        let stops = Arc::clone(&stops);
        move || ProbeWorker {
            id: 99,
            stops: Arc::clone(&stops),
        }
    })
    .expect("arranque con worker de prueba");
    assert!(host.provider_ids().contains(&99));

    let dup_stops = Arc::new(AtomicUsize::new(0));
    let dup = host.install_worker({
        let dup_stops = Arc::clone(&dup_stops);
        move || ProbeWorker {
            id: 100,
            stops: Arc::clone(&dup_stops),
        }
    });
    assert!(matches!(dup, Err(DuplicateProvider(99))));

    // Cierre limpio del host de prueba: cero proveedores y stop() invocado.
    host.shutdown();
    assert!(host.provider_ids().is_empty());
    assert_eq!(host.active_sessions(), 0);
    assert!(stops.load(Ordering::SeqCst) >= 1);

    // El host sano independiente permanece intacto y funcional.
    assert_eq!(healthy.provider_ids(), healthy_ids);
    assert_eq!(healthy.active_sessions(), 0);
    if !healthy_ids.is_empty() {
        let session = healthy.open_session();
        assert!(session.is_some());
        drop(session);
    }
    healthy.shutdown();
    assert!(healthy.provider_ids().is_empty());
}
