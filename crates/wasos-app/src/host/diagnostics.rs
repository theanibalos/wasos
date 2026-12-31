use super::Host;
use std::collections::BTreeSet;

/// Estado de salud observable de un proveedor sin exponer datos de sesión.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderHealth {
    NotInstalled,
    Registered,
    Ready,
    Unavailable,
}

/// Clasificación mínima de errores para salud reactiva (`ADR-005`).
/// Solo `InfrastructureUnavailable` degrada al proveedor a `Unavailable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorClass {
    InfrastructureUnavailable,
    SessionOrInput,
}

/// Instantánea mínima de diagnóstico por proveedor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderDiagnostic {
    pub id: u64,
    pub name: &'static str,
    pub health: ProviderHealth,
    pub active_resources: usize,
}

/// Registro ligero de proveedores degradados por fallos de infraestructura.
#[derive(Default)]
pub(in crate::host) struct HealthRegistry {
    degraded: BTreeSet<u64>,
}

impl HealthRegistry {
    pub(in crate::host) fn record(&mut self, provider_id: u64, class: ErrorClass) {
        if class == ErrorClass::InfrastructureUnavailable {
            self.degraded.insert(provider_id);
        }
    }

    pub(in crate::host) fn clear(&mut self, provider_id: u64) {
        self.degraded.remove(&provider_id);
    }

    pub(in crate::host) fn is_unavailable(&self, provider_id: u64) -> bool {
        self.degraded.contains(&provider_id)
    }
}

impl Host {
    /// Registra la clase de un error observado para un proveedor.
    /// Los errores `SessionOrInput` no alteran la salud del proveedor.
    pub fn record_provider_error(&self, provider_id: u64, class: ErrorClass) {
        self.provider_health.borrow_mut().record(provider_id, class);
    }

    /// Restaura la salud de un proveedor previamente marcado como `Unavailable`.
    pub fn clear_provider_health(&self, provider_id: u64) {
        self.provider_health.borrow_mut().clear(provider_id);
    }

    /// Devuelve el diagnóstico local de todos los proveedores registrados en el kernel.
    pub fn provider_diagnostics(&self) -> Vec<ProviderDiagnostic> {
        let ids = self.provider_ids();
        ids.into_iter()
            .map(|id| self.diagnostic_for_registered(id))
            .collect()
    }

    /// Devuelve el diagnóstico local de un proveedor concreto, o `NotInstalled`
    /// si no está registrado en el kernel.
    pub fn provider_diagnostic(&self, provider_id: u64) -> ProviderDiagnostic {
        if !self.provider_ids().contains(&provider_id) {
            return ProviderDiagnostic {
                id: provider_id,
                name: "unknown",
                health: ProviderHealth::NotInstalled,
                active_resources: 0,
            };
        }
        self.diagnostic_for_registered(provider_id)
    }

    fn diagnostic_for_registered(&self, id: u64) -> ProviderDiagnostic {
        let degraded = self.provider_health.borrow().is_unavailable(id);
        let (name, ready, active_resources) = match self.inspect_backend(id) {
            Some(info) => info,
            None => ("unknown", false, 0),
        };
        let health = if degraded {
            ProviderHealth::Unavailable
        } else if ready {
            ProviderHealth::Ready
        } else {
            ProviderHealth::Registered
        };
        ProviderDiagnostic {
            id,
            name,
            health,
            active_resources,
        }
    }

    fn inspect_backend(&self, id: u64) -> Option<(&'static str, bool, usize)> {
        if let Some((pid, _)) = self.worker.borrow().as_ref()
            && *pid == id
        {
            let active = self
                .sessions
                .borrow()
                .values()
                .filter(|s| s.control.is_some())
                .count();
            return Some(("worker", true, active));
        }
        if let Some((pid, backend)) = self.shell.borrow().as_ref()
            && *pid == id
        {
            return Some(("shell", true, usize::from(backend.active_id().is_some())));
        }
        if let Some((pid, backend)) = self.data_plane.borrow().as_ref()
            && *pid == id
        {
            let s = backend.stats();
            return Some((
                "data-plane",
                true,
                s.active_buffers.saturating_add(s.active_leases),
            ));
        }
        if let Some((pid, backend)) = self.surface.borrow().as_ref()
            && *pid == id
        {
            return Some(("surface", true, backend.stats().active_surfaces));
        }
        if let Some((pid, backend)) = self.input.borrow().as_ref()
            && *pid == id
        {
            return Some(("input", true, backend.total_queued()));
        }
        if let Some((pid, backend)) = self.fs.borrow().as_ref()
            && *pid == id
        {
            return Some((
                "fs",
                true,
                backend
                    .active_grants()
                    .saturating_add(backend.active_dir_grants()),
            ));
        }
        if let Some((pid, backend)) = self.net.borrow().as_ref()
            && *pid == id
        {
            return Some(("net", true, backend.total_grants()));
        }
        if let Some((pid, _)) = self.https.borrow().as_ref()
            && *pid == id
        {
            return Some(("https", true, 0));
        }
        if let Some((pid, backend)) = self.nav.borrow().as_ref()
            && *pid == id
        {
            return Some(("nav", true, backend.active_sessions()));
        }
        if let Some((pid, backend)) = self.cache.borrow().as_ref()
            && *pid == id
        {
            let s = backend.stats();
            return Some(("cache", true, s.entries.saturating_add(s.staged)));
        }
        if let Some((pid, backend)) = self.blocks.borrow().as_ref()
            && *pid == id
        {
            return Some(("blocks", true, backend.async_stats().active_resources));
        }
        if let Some((pid, backend)) = self.abi.borrow().as_ref()
            && *pid == id
        {
            return Some(("abi", true, backend.active_instances()));
        }
        if let Some((pid, backend)) = self.display.borrow().as_ref()
            && *pid == id
        {
            let active = backend.active();
            return Some(("display", active, usize::from(active)));
        }
        if let Some((pid, backend)) = self.gpu.borrow().as_ref()
            && *pid == id
        {
            let s = backend.stats();
            let active = s
                .active_buffers
                .saturating_add(s.active_shaders)
                .saturating_add(s.active_pipelines);
            return Some(("gpu", true, active));
        }
        if let Some((pid, backend)) = self.audio.borrow().as_ref()
            && *pid == id
        {
            return Some(("audio", true, backend.stats().active_streams));
        }
        if let Some((pid, backend)) = self.storage.borrow().as_ref()
            && *pid == id
        {
            return Some(("storage", true, backend.stats().total_keys));
        }
        if let Some((pid, backend)) = self.media.borrow().as_ref()
            && *pid == id
        {
            let s = backend.stats();
            let active = s.active_sessions.saturating_add(s.active_helpers);
            return Some(("media", s.helper_configured, active));
        }
        None
    }
}
