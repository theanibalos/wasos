use super::super::{Host, InstanceNavBinding};
use super::{AbiBackend, AbiStats};
use wasos_protocol::{
    AbiError, AbiInstanceId, BlockError, DuplicateProvider, NavGeneration, Provider, SessionId,
    VerifiedOrigin,
};

impl Host {
    #[allow(dead_code)]
    pub(crate) fn install_abi_backend(
        &self,
        backend: Box<dyn AbiBackend>,
        provider: impl Provider + 'static,
    ) -> Result<(), DuplicateProvider> {
        if let Some((id, _)) = self.abi.borrow().as_ref() {
            return Err(DuplicateProvider(*id));
        }
        let id = provider.id();
        self.kernel.borrow_mut().register(provider)?;
        self.abi.replace(Some((id, backend)));
        Ok(())
    }

    pub fn abi_limits(&self) -> Result<wasos_protocol::AbiLimits, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(backend.limits())
    }

    pub fn session_abi_limits(
        &self,
        session: SessionId,
    ) -> Result<wasos_protocol::AbiLimits, AbiError> {
        let base = self.abi_limits()?;
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(AbiError::WrongOwner);
        }
        Ok(self
            .session_abi_limits
            .borrow()
            .get(&session.0)
            .copied()
            .unwrap_or(base))
    }

    /// Concede explícitamente el perfil pesado (`256 MiB`–`1 GiB` RAM, `32 MiB` `.wasm`)
    /// para una sesión viva bajo decisión del host/usuario.
    pub fn grant_session_heavy_profile(
        &self,
        session: SessionId,
        custom_memory_bytes: Option<usize>,
    ) -> Result<wasos_protocol::AbiLimits, AbiError> {
        if self.abi.borrow().is_none() {
            return Err(AbiError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(AbiError::WrongOwner);
        }
        let mut limits = wasos_protocol::AbiLimits::heavy_app_profile();
        if let Some(mem) = custom_memory_bytes {
            limits = limits.with_max_memory_bytes(mem)?;
        }
        limits = limits.validate()?;
        self.session_abi_limits
            .borrow_mut()
            .insert(session.0, limits);
        if self.has_gpu_backend() {
            let _ = self
                .grant_session_gpu_limits(session, wasos_protocol::GpuLimits::heavy_app_profile());
        }
        Ok(limits)
    }

    /// Activa o desactiva explícitamente `wasi-lite` (8 funciones sin autoridad ambiental)
    /// únicamente para la sesión indicada. Por defecto permanece en `false` y se revoca
    /// al cambiar de origen (`revoke_session_abi_profile`).
    pub fn set_session_wasi_lite(
        &self,
        session: SessionId,
        enabled: bool,
    ) -> Result<wasos_protocol::AbiLimits, AbiError> {
        if self.abi.borrow().is_none() {
            return Err(AbiError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(AbiError::WrongOwner);
        }
        let current = self.session_abi_limits(session)?;
        let updated = current.with_wasi_lite(enabled).validate()?;
        self.session_abi_limits
            .borrow_mut()
            .insert(session.0, updated);
        Ok(updated)
    }

    pub fn revoke_session_abi_profile(&self, session: SessionId) {
        self.session_abi_limits.borrow_mut().remove(&session.0);
        self.revoke_session_gpu_limits(session);
    }

    pub fn abi_stats(&self) -> Result<AbiStats, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(AbiStats {
            active_instances: backend.active_instances(),
        })
    }

    pub fn abi_session_instances(&self, session: SessionId) -> Result<usize, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(backend.session_instances(session))
    }

    pub fn abi_child_pid(
        &self,
        caller: SessionId,
        id: AbiInstanceId,
    ) -> Result<Option<u32>, AbiError> {
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        Ok(backend.child_pid(caller, id))
    }

    pub fn reclaim_abi_app_shared_slots(&self, caller: SessionId, id: AbiInstanceId) -> bool {
        let abi = self.abi.borrow();
        let Some((_, backend)) = abi.as_ref() else {
            return false;
        };
        backend.reclaim_shared_slots(caller, id)
    }

    pub(in crate::host) fn bind_instance_nav(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
    ) {
        self.nav_instances.borrow_mut().bindings.insert(
            (session.0, instance.0),
            InstanceNavBinding { origin, generation },
        );
    }

    pub(super) fn verified_nav_binding_for_instance(
        &self,
        session: SessionId,
        instance: AbiInstanceId,
    ) -> Result<Result<(VerifiedOrigin, NavGeneration), BlockError>, AbiError> {
        if self
            .nav_instances
            .borrow()
            .provisional_sessions
            .contains(&session.0)
        {
            return Err(AbiError::WrongOwner);
        }
        let bound = self
            .nav_instances
            .borrow()
            .bindings
            .get(&(session.0, instance.0))
            .cloned();
        if let Some(binding) = bound {
            self.verify_nav_binding(session, &binding.origin, binding.generation)
                .map_err(|_| AbiError::WrongOwner)?;
            Ok(Ok((binding.origin, binding.generation)))
        } else {
            Ok(self.current_nav_binding(session))
        }
    }

    pub fn remove_abi(&self) -> bool {
        self.turn_activation.borrow_mut().clear();
        let Some((id, mut backend)) = self.abi.take() else {
            return false;
        };
        self.nav_instances.borrow_mut().clear_all();
        self.ephemeral_storage.borrow_mut().clear();
        backend.clear_all();
        self.kernel.borrow_mut().unregister(id)
    }
}
