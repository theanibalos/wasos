use super::{Active, Host};

impl Host {
    /// Cierra de forma idempotente todas las ventanas/pestañas, sesiones, tareas en vuelo,
    /// backends de recursos/ejecución y proveedores registrados (`ARCH007`).
    ///
    /// Orden uniforme:
    /// 1. Ventanas/shell y sesiones activas (cancelando tareas en vuelo primero).
    /// 2. Backends de recursos y ejecución (`blocks`, `abi`, `session_abi_limits`, `audio`,
    ///    `storage`, `ephemeral_storage`, `media_playbacks`, `media`, `gpu`, `display`,
    ///    `surface`, `input`, `turn_activation`, `nav_instances`, `fs_picker`, `fs`,
    ///    `egress_modes`, `pending_local_port_requests`, `net`, `https`, `nav`, `cache`,
    ///    `data_plane`).
    /// 3. Proveedores registrados en el kernel (`Provider::stop` mediante `unregister`).
    ///
    /// Usa `try_borrow_mut` para seguir siendo seguro durante `Drop`/unwind.
    pub(super) fn shutdown_uniform(&self) {
        // 1. Cerrar ventanas/shell y sesiones activas (cancelando tareas en vuelo primero).
        if let Ok(mut shell) = self.shell.try_borrow_mut()
            && let Some((_, backend)) = shell.as_mut()
        {
            let _ = backend.close_all();
        }
        let active_sessions: Vec<Active> = match self.sessions.try_borrow_mut() {
            Ok(mut sessions) => {
                let keys: Vec<u64> = sessions.keys().copied().collect();
                keys.into_iter()
                    .filter_map(|k| sessions.remove(&k))
                    .collect()
            }
            Err(_) => Vec::new(),
        };
        for active in active_sessions {
            self.close(active);
        }

        // 2. Limpiar backends de recursos y ejecución.
        if let Ok(mut blocks) = self.blocks.try_borrow_mut()
            && let Some((_, backend)) = blocks.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut abi) = self.abi.try_borrow_mut()
            && let Some((_, backend)) = abi.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut limits) = self.session_abi_limits.try_borrow_mut() {
            limits.clear();
        }
        if let Ok(mut audio) = self.audio.try_borrow_mut()
            && let Some((_, backend)) = audio.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut storage) = self.storage.try_borrow_mut()
            && let Some((_, backend)) = storage.as_mut()
        {
            backend.clear_runtime();
        }
        if let Ok(mut eph) = self.ephemeral_storage.try_borrow_mut() {
            eph.clear();
        }
        self.clear_media_playbacks();
        if let Ok(mut media) = self.media.try_borrow_mut()
            && let Some((_, backend)) = media.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut gpu) = self.gpu.try_borrow_mut()
            && let Some((_, backend)) = gpu.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut display) = self.display.try_borrow_mut()
            && let Some((_, backend)) = display.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut surface) = self.surface.try_borrow_mut()
            && let Some((_, backend)) = surface.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut input) = self.input.try_borrow_mut()
            && let Some((_, backend)) = input.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut activation) = self.turn_activation.try_borrow_mut() {
            activation.clear();
        }
        if let Ok(mut nav_instances) = self.nav_instances.try_borrow_mut() {
            nav_instances.clear_all();
        }
        if let Ok(mut fs_picker) = self.fs_picker.try_borrow_mut() {
            fs_picker.clear_all();
        }
        if let Ok(mut fs) = self.fs.try_borrow_mut()
            && let Some((_, backend)) = fs.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut egress) = self.egress_modes.try_borrow_mut() {
            egress.clear();
        }
        if let Ok(mut pending_ports) = self.pending_local_port_requests.try_borrow_mut() {
            pending_ports.clear();
        }
        if let Ok(mut net) = self.net.try_borrow_mut()
            && let Some((_, backend)) = net.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut https) = self.https.try_borrow_mut()
            && let Some((_, backend)) = https.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut nav) = self.nav.try_borrow_mut()
            && let Some((_, backend)) = nav.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut cache) = self.cache.try_borrow_mut()
            && let Some((_, backend)) = cache.as_mut()
        {
            backend.clear_all();
        }
        if let Ok(mut data_plane) = self.data_plane.try_borrow_mut()
            && let Some((_, backend)) = data_plane.as_mut()
        {
            backend.clear_all();
        }

        // 3. Detener y retirar de forma idempotente los proveedores registrados en el kernel.
        if let Ok(mut kernel) = self.kernel.try_borrow_mut() {
            let provider_ids: Vec<u64> = kernel.provider_ids().collect();
            for id in provider_ids {
                let _ = kernel.unregister(id);
            }
        }
    }
}
