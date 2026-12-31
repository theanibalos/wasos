use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use wasos_protocol::Provider;

/// Implementación de `Provider` que comparte la misma instancia viva con el backend del host
/// en el hilo principal (`RH17`), de modo que `stop()` y la retirada detienen el servicio activo.
#[allow(dead_code)]
pub(crate) struct SharedProvider<T> {
    id: u64,
    inner: Rc<RefCell<T>>,
}

#[allow(dead_code)]
impl<T: Provider> SharedProvider<T> {
    pub(crate) fn new(svc: T) -> (Rc<RefCell<T>>, Self) {
        let id = svc.id();
        let inner = Rc::new(RefCell::new(svc));
        (inner.clone(), Self { id, inner })
    }
}

impl<T: Provider> Provider for SharedProvider<T> {
    fn id(&self) -> u64 {
        self.id
    }

    fn stop(&mut self) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.stop();
        }
    }
}

/// Variante concurrente de `SharedProvider<T>` para servicios compartidos con hilos
/// de trabajo (por ejemplo audio o media) (`RH17`).
#[allow(dead_code)]
pub(crate) struct ArcSharedProvider<T> {
    id: u64,
    inner: Arc<Mutex<T>>,
}

#[allow(dead_code)]
impl<T: Provider> ArcSharedProvider<T> {
    pub(crate) fn from_arc(id: u64, inner: Arc<Mutex<T>>) -> Self {
        Self { id, inner }
    }

    pub(crate) fn new(svc: T) -> (Arc<Mutex<T>>, Self) {
        let id = svc.id();
        let inner = Arc::new(Mutex::new(svc));
        (inner.clone(), Self { id, inner })
    }
}

impl<T: Provider> Provider for ArcSharedProvider<T> {
    fn id(&self) -> u64 {
        self.id
    }

    fn stop(&mut self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.stop();
        }
    }
}
