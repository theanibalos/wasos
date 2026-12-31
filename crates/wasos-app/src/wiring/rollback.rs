use crate::Host;

/// Guardia RAII para deshacer un arranque parcial en orden inverso de registro (`ADR-005`).
///
/// Si se descarta sin llamar a [`BootRollback::commit`], retira los proveedores registrados
/// en orden LIFO (invocando `Provider::stop`) y ejecuta `Host::shutdown()` para cerrar
/// sesiones, helpers y backends asociados de forma idempotente.
pub(crate) struct BootRollback<'a> {
    host: &'a Host,
    committed: bool,
    steps: Vec<u64>,
}

impl<'a> BootRollback<'a> {
    pub(crate) fn new(host: &'a Host) -> Self {
        Self {
            host,
            committed: false,
            steps: Vec::new(),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn record(&mut self, id: u64) {
        self.steps.push(id);
    }

    pub(crate) fn commit(mut self) {
        self.committed = true;
    }

    pub(crate) fn rollback_now(&mut self) {
        if self.committed {
            return;
        }
        self.committed = true;
        if let Ok(mut kernel) = self.host.kernel.try_borrow_mut() {
            while let Some(id) = self.steps.pop() {
                let _ = kernel.unregister(id);
            }
        }
        self.host.shutdown();
    }
}

impl Drop for BootRollback<'_> {
    fn drop(&mut self) {
        self.rollback_now();
    }
}

#[cfg(test)]
mod tests {
    use super::BootRollback;
    use crate::Host;
    use std::sync::{Arc, Mutex};
    use wasos_protocol::Provider;

    struct RecordingProvider {
        id: u64,
        stopped: Arc<Mutex<Vec<u64>>>,
    }

    impl Provider for RecordingProvider {
        fn id(&self) -> u64 {
            self.id
        }

        fn stop(&mut self) {
            self.stopped.lock().unwrap().push(self.id);
        }
    }

    #[test]
    fn rollback_unregisters_in_reverse_order_and_clears_host() {
        let host = Host::default();
        let stopped = Arc::new(Mutex::new(Vec::new()));
        {
            let mut rollback = BootRollback::new(&host);
            for id in [101, 102, 103] {
                host.kernel
                    .borrow_mut()
                    .register(RecordingProvider {
                        id,
                        stopped: Arc::clone(&stopped),
                    })
                    .unwrap();
                rollback.record(id);
            }
            let _session = host.open_session();
            assert_eq!(host.provider_ids(), vec![101, 102, 103]);
            // Se descarta sin commit: debe deshacer en orden inverso [103, 102, 101].
        }
        assert_eq!(*stopped.lock().unwrap(), vec![103, 102, 101]);
        assert!(host.provider_ids().is_empty());
        assert_eq!(host.active_sessions(), 0);
    }

    #[test]
    fn rollback_is_idempotent_and_shutdowns_unrecorded_providers() {
        let host = Host::default();
        let stopped = Arc::new(Mutex::new(Vec::new()));
        {
            let mut rollback = BootRollback::new(&host);
            host.kernel
                .borrow_mut()
                .register(RecordingProvider {
                    id: 201,
                    stopped: Arc::clone(&stopped),
                })
                .unwrap();
            rollback.record(201);
            host.kernel
                .borrow_mut()
                .register(RecordingProvider {
                    id: 202,
                    stopped: Arc::clone(&stopped),
                })
                .unwrap();
            rollback.rollback_now();
            rollback.rollback_now();
        }
        let log = stopped.lock().unwrap().clone();
        assert_eq!(log, vec![201, 202]);
        assert!(host.provider_ids().is_empty());
    }

    #[test]
    fn commit_keeps_providers_registered_until_host_shutdown() {
        let host = Host::default();
        let stopped = Arc::new(Mutex::new(Vec::new()));
        {
            let mut rollback = BootRollback::new(&host);
            host.kernel
                .borrow_mut()
                .register(RecordingProvider {
                    id: 301,
                    stopped: Arc::clone(&stopped),
                })
                .unwrap();
            rollback.record(301);
            rollback.commit();
        }
        assert!(stopped.lock().unwrap().is_empty());
        assert_eq!(host.provider_ids(), vec![301]);
        host.shutdown();
        assert_eq!(*stopped.lock().unwrap(), vec![301]);
        assert!(host.provider_ids().is_empty());
    }

    #[test]
    fn rollback_allows_clean_retry() {
        let host = Host::default();
        let stopped = Arc::new(Mutex::new(Vec::new()));
        {
            let mut rollback = BootRollback::new(&host);
            for id in [401, 402] {
                host.kernel
                    .borrow_mut()
                    .register(RecordingProvider {
                        id,
                        stopped: Arc::clone(&stopped),
                    })
                    .unwrap();
                rollback.record(id);
            }
            // Fallo simulado sin commit.
        }
        assert!(host.provider_ids().is_empty());
        assert_eq!(*stopped.lock().unwrap(), vec![402, 401]);

        let mut retry = BootRollback::new(&host);
        for id in [401, 402] {
            host.kernel
                .borrow_mut()
                .register(RecordingProvider {
                    id,
                    stopped: Arc::clone(&stopped),
                })
                .unwrap();
            retry.record(id);
        }
        retry.commit();
        assert_eq!(host.provider_ids(), vec![401, 402]);
    }
}
