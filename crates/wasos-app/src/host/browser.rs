#[path = "browser_ops.rs"]
pub(crate) mod ops;

use super::Host;
use super::blocks::{BoundBlockReader, ManifestResourceReader};
use std::net::SocketAddr;
use std::sync::Arc;
use wasos_protocol::{
    AbiInstanceId, AbiNavRequest, AppRoute, BlockError, ContentHash, HttpsError, LoadError,
    LoadSource, LoadedWasmApp, MAX_MANIFEST_BYTES, ManifestError, ManifestResource, NavDecision,
    NavError, NavGeneration, NavMode, NetUrl, ResourceId, SessionId, VerifiedOrigin, sha256,
};

struct HttpsManifestReader<'a> {
    host: &'a Host,
    session: SessionId,
    addr: SocketAddr,
    origin: VerifiedOrigin,
}

impl HttpsManifestReader<'_> {
    fn resolve_url(&self, path: &str) -> Result<NetUrl, BlockError> {
        NetUrl::parse_https_or_loopback_http(&format!("{}{path}", self.origin.as_str()))
            .map_err(|_| BlockError::InvalidRange)
    }
}

impl ManifestResourceReader for HttpsManifestReader<'_> {
    fn read_index(&mut self, index_path: &str) -> Result<Vec<u8>, BlockError> {
        let url = self.resolve_url(index_path)?;
        self.host
            .https_download_block_bytes(self.session, self.addr, &url)
    }

    fn open_bound_reader(
        &mut self,
        resource_path: &str,
        pack_size: u64,
    ) -> Result<BoundBlockReader, BlockError> {
        let url = self.resolve_url(resource_path)?;
        if self.host.network_blocked(self.session, &url) {
            return Err(BlockError::WrongOwner);
        }
        let transport = {
            let https = self.host.https.borrow();
            let (_, backend) = https.as_ref().ok_or(BlockError::Unavailable)?;
            backend.range_transport(self.addr, url.clone(), pack_size)?
        };
        Ok(Arc::new(move |range, cancel| {
            transport
                .fetch_range_cancellable(&url, range, cancel)
                .map(|resp| resp.body)
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedLocalApp {
    pub origin: VerifiedOrigin,
    pub hash: ContentHash,
    pub instance: AbiInstanceId,
    pub bytes_len: usize,
}

struct ProvisionalLoadGuard<'a> {
    host: &'a Host,
    session: SessionId,
}

impl<'a> ProvisionalLoadGuard<'a> {
    fn acquire(host: &'a Host, session: SessionId) -> Result<Self, LoadError> {
        let inserted = host
            .nav_instances
            .borrow_mut()
            .provisional_sessions
            .insert(session.0);
        if !inserted {
            return Err(LoadError::Nav(NavError::StaleGeneration));
        }
        Ok(Self { host, session })
    }
}

impl Drop for ProvisionalLoadGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.host.nav_instances.try_borrow_mut() {
            state.provisional_sessions.remove(&self.session.0);
        }
    }
}

/// Amplía temporalmente la cuota GPU de la sesión durante el solapamiento de una
/// navegación provisional para que el documento saliente no ahogue el `wasos_init`
/// del entrante. Nunca supera `max_total_vram_bytes` y restaura los límites base
/// al salir (tanto en commit como en rollback).
struct ProvisionalGpuGuard<'a> {
    host: &'a Host,
    session: SessionId,
    restore: Option<wasos_protocol::GpuLimits>,
}

impl<'a> ProvisionalGpuGuard<'a> {
    fn acquire(host: &'a Host, session: SessionId, has_prev: bool) -> Self {
        if !has_prev {
            return Self {
                host,
                session,
                restore: None,
            };
        }
        let Ok(base) = host.gpu_session_limits(session) else {
            return Self {
                host,
                session,
                restore: None,
            };
        };
        let outgoing_vram = host.gpu_session_vram_bytes(session).unwrap_or(0);
        let temp = wasos_protocol::GpuLimits {
            max_session_vram_bytes: base
                .max_session_vram_bytes
                .saturating_add(outgoing_vram)
                .min(base.max_total_vram_bytes),
            max_buffers_per_session: base.max_buffers_per_session.saturating_mul(2),
            max_shaders_per_session: base.max_shaders_per_session.saturating_mul(2),
            max_pipelines_per_session: base.max_pipelines_per_session.saturating_mul(2),
            ..base
        };
        let restore = host
            .grant_session_gpu_limits(session, temp)
            .ok()
            .map(|_| base);
        Self {
            host,
            session,
            restore,
        }
    }
}

impl Drop for ProvisionalGpuGuard<'_> {
    fn drop(&mut self) {
        if let Some(base) = self.restore.take() {
            if base == wasos_protocol::GpuLimits::default() {
                self.host.revoke_session_gpu_limits(self.session);
            } else {
                let _ = self.host.grant_session_gpu_limits(self.session, base);
            }
        }
    }
}

impl Host {
    #[allow(clippy::too_many_arguments)]
    pub fn navigate_and_load_wasm(
        &self,
        session: SessionId,
        addr: SocketAddr,
        raw_url: &str,
        width: u32,
        height: u32,
        known_hash: Option<ContentHash>,
        prev_instance: Option<AbiInstanceId>,
    ) -> Result<LoadedWasmApp, LoadError> {
        self.load_wasm_inner(
            session,
            addr,
            raw_url,
            width,
            height,
            known_hash,
            prev_instance,
            true,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn load_wasm_without_nav(
        &self,
        session: SessionId,
        addr: SocketAddr,
        raw_url: &str,
        width: u32,
        height: u32,
        known_hash: Option<ContentHash>,
        prev_instance: Option<AbiInstanceId>,
    ) -> Result<LoadedWasmApp, LoadError> {
        self.load_wasm_inner(
            session,
            addr,
            raw_url,
            width,
            height,
            known_hash,
            prev_instance,
            false,
            None,
        )
    }

    #[allow(dead_code)]
    pub(crate) fn navigation_download(
        &self,
        session: SessionId,
        url: &NetUrl,
        known: Option<ContentHash>,
    ) -> Result<Option<(super::DownloadCancel, super::DownloadTask)>, LoadError> {
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(LoadError::Unavailable);
        }
        match self.session_egress_mode(session) {
            wasos_protocol::EgressMode::Airgap => return Err(LoadError::ForbiddenDestination),
            wasos_protocol::EgressMode::LoopbackOnly
                if !super::net::is_strict_loopback_net_url(url) || !url.is_plain_loopback() =>
            {
                return Err(LoadError::ForbiddenDestination);
            }
            _ => {}
        }
        let origin = Self::origin_for_url(url)?;
        AppRoute::parse(url.path_and_query()).map_err(LoadError::Nav)?;
        let https = self.https.borrow();
        let (_, backend) = https.as_ref().ok_or(LoadError::Unavailable)?;
        if known.is_some_and(|hash| self.cache_get(&origin, hash).is_ok()) {
            return Ok(None);
        }
        Ok(Some(backend.download_task()))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn load_wasm_inner(
        &self,
        session: SessionId,
        addr: SocketAddr,
        raw_url: &str,
        width: u32,
        height: u32,
        known_hash: Option<ContentHash>,
        prev_instance: Option<AbiInstanceId>,
        record_nav: bool,
        downloaded: Option<Result<wasos_protocol::DownloadResult, HttpsError>>,
    ) -> Result<LoadedWasmApp, LoadError> {
        if self.https.borrow().is_none()
            || self.nav.borrow().is_none()
            || self.cache.borrow().is_none()
            || self.abi.borrow().is_none()
        {
            return Err(LoadError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(LoadError::Unavailable);
        }
        let egress = self.session_egress_mode(session);
        if egress.is_airgap() {
            return Err(LoadError::ForbiddenDestination);
        }

        let url =
            NetUrl::parse_https_or_loopback_http(raw_url).map_err(|_| LoadError::InvalidUrl)?;
        if egress == wasos_protocol::EgressMode::LoopbackOnly
            && !(addr.ip().is_loopback() && super::net::is_strict_loopback_net_url(&url))
        {
            return Err(LoadError::ForbiddenDestination);
        }
        let origin = Self::origin_for_url(&url)?;
        let route = AppRoute::parse(url.path_and_query()).map_err(LoadError::Nav)?;

        let prev_origin = self.nav_current(session).ok().flatten().map(|e| e.origin);
        if prev_origin.as_ref().is_some_and(|po| po != &origin) {
            self.revoke_session_abi_profile(session);
        }

        if !record_nav {
            let cur = self
                .nav_current(session)
                .map_err(LoadError::Nav)?
                .ok_or(LoadError::Nav(NavError::StaleGeneration))?;
            if cur.origin != origin || cur.route != route {
                return Err(LoadError::Nav(NavError::StaleGeneration));
            }
        }

        let (bytes, hash, source) = if let Some(result) = downloaded {
            self.https
                .borrow_mut()
                .as_mut()
                .ok_or(LoadError::Unavailable)?
                .1
                .record_download(session, result.is_ok());
            self.cache_download(session, &origin, result.map_err(LoadError::Https)?)?
        } else {
            match known_hash {
                Some(expected_hash) => match self.cache_get(&origin, expected_hash) {
                    Ok(cached) => (cached, expected_hash, LoadSource::CacheHit),
                    Err(_) => self.download_and_cache(session, addr, &url, &origin)?,
                },
                None => self.download_and_cache(session, addr, &url, &origin)?,
            }
        };

        let bytes_len = bytes.len();
        let _provisional = ProvisionalLoadGuard::acquire(self, session)?;
        let _provisional_gpu = ProvisionalGpuGuard::acquire(self, session, prev_instance.is_some());
        let instance = self
            .spawn_abi_app_provisional(session, &bytes, width, height)
            .map_err(LoadError::Abi)?;
        let entry = if record_nav {
            match self.host_navigate(session, origin.clone(), route) {
                Ok(entry) => entry,
                Err(err) => {
                    let _ = self.destroy_abi_app(session, instance);
                    return Err(LoadError::Nav(err));
                }
            }
        } else {
            match self.nav_current(session) {
                Ok(Some(entry)) if entry.origin == origin && entry.route == route => entry,
                Ok(_) => {
                    let _ = self.destroy_abi_app(session, instance);
                    return Err(LoadError::Nav(NavError::StaleGeneration));
                }
                Err(err) => {
                    let _ = self.destroy_abi_app(session, instance);
                    return Err(LoadError::Nav(err));
                }
            }
        };
        self.bind_instance_nav(session, instance, entry.origin.clone(), entry.generation);
        if let Some(prev) = prev_instance
            && prev != instance
        {
            let _ = self.destroy_abi_app(session, prev);
        }

        Ok(LoadedWasmApp {
            origin: entry.origin,
            url,
            hash,
            source,
            instance,
            bytes_len,
        })
    }

    /// Carga un módulo local con `wasos_init` provisional (sin autoridad heredada),
    /// confirma la navegación a `origin` `/local.wasm`, vincula `(session, instance)`
    /// a `(origin, generation)` y destruye `prev_instance` solo tras confirmar.
    #[allow(clippy::too_many_arguments)]
    pub fn load_local_wasm(
        &self,
        session: SessionId,
        origin: VerifiedOrigin,
        bytes: &[u8],
        width: u32,
        height: u32,
        prev_instance: Option<AbiInstanceId>,
    ) -> Result<LoadedLocalApp, LoadError> {
        if self.abi.borrow().is_none() || self.nav.borrow().is_none() {
            return Err(LoadError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(LoadError::Unavailable);
        }
        let route = AppRoute::parse("/local.wasm").map_err(LoadError::Nav)?;
        let prev_origin = self.nav_current(session).ok().flatten().map(|e| e.origin);
        if prev_origin.as_ref().is_some_and(|po| po != &origin) {
            self.revoke_session_abi_profile(session);
        }
        let hash = sha256(bytes);
        let bytes_len = bytes.len();
        let _provisional = ProvisionalLoadGuard::acquire(self, session)?;
        let instance = self
            .spawn_abi_app_provisional(session, bytes, width, height)
            .map_err(LoadError::Abi)?;
        let entry = match self.host_navigate(session, origin, route) {
            Ok(entry) => entry,
            Err(err) => {
                let _ = self.destroy_abi_app(session, instance);
                return Err(LoadError::Nav(err));
            }
        };
        self.bind_instance_nav(session, instance, entry.origin.clone(), entry.generation);
        if let Some(prev) = prev_instance
            && prev != instance
        {
            let _ = self.destroy_abi_app(session, prev);
        }
        Ok(LoadedLocalApp {
            origin: entry.origin,
            hash,
            instance,
            bytes_len,
        })
    }

    /// Deriva la URL lateral opcional `<origen><ruta>.wasman` sin query ni fragmento.
    pub fn manifest_url_for_app(app_url: &NetUrl) -> Result<NetUrl, LoadError> {
        let origin = Self::origin_for_url(app_url)?;
        let path = app_url
            .path_and_query()
            .split(['?', '#'])
            .next()
            .unwrap_or("/");
        let raw = format!("{}{path}.wasman", origin.as_str());
        NetUrl::parse_https_or_loopback_http(&raw).map_err(|_| LoadError::InvalidUrl)
    }

    /// Descarga el manifiesto lateral opcional (`<ruta>.wasman`) de la app actual y
    /// monta sus recursos verificados de forma atómica para `(origin, generation)`.
    /// Si el servidor responde `404`, la app no declara manifiesto y devuelve `Ok(Vec::new())`.
    pub fn auto_mount_manifest(
        &self,
        session: SessionId,
        addr: SocketAddr,
        app_url: &NetUrl,
        generation: NavGeneration,
    ) -> Result<Vec<ResourceId>, BlockError> {
        if self.blocks.borrow().is_none()
            || self.https.borrow().is_none()
            || self.nav.borrow().is_none()
        {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        let egress = self.session_egress_mode(session);
        if egress.is_airgap()
            || (egress == wasos_protocol::EgressMode::LoopbackOnly
                && !(addr.ip().is_loopback() && super::net::is_strict_loopback_net_url(app_url)))
        {
            return Err(BlockError::Unavailable);
        }
        let expected_origin = Self::origin_for_url(app_url).map_err(|_| BlockError::WrongOwner)?;
        self.verify_nav_binding(session, &expected_origin, generation)?;
        let manifest_url =
            Self::manifest_url_for_app(app_url).map_err(|_| BlockError::InvalidRange)?;
        let body = match self.https_download(session, addr, &manifest_url) {
            Ok(dl) => dl.body,
            Err(HttpsError::HttpStatus(404)) => return Ok(Vec::new()),
            Err(HttpsError::Unavailable) => return Err(BlockError::Unavailable),
            Err(HttpsError::TooLarge) => return Err(BlockError::QuotaExceeded),
            Err(_) => return Err(BlockError::TransportFailed),
        };
        if body.len() > MAX_MANIFEST_BYTES {
            return Err(BlockError::QuotaExceeded);
        }
        self.mount_manifest_bytes(session, generation, addr, Some(&body))
    }

    /// Analiza y monta de forma atómica los recursos declarados en un manifiesto
    /// vinculado a la navegación vigente `(origin, generation)` usando un lector
    /// ligado a esa sesión sin requerir `HttpsBackend`. Si falta el manifiesto
    /// (`None`), devuelve `Ok(Vec::new())`. Si cualquier índice falla o la
    /// navegación cambia, revoca todos los recursos montados en esta llamada.
    pub fn mount_manifest_with_reader(
        &self,
        session: SessionId,
        generation: NavGeneration,
        bytes: Option<&[u8]>,
        reader: &mut dyn ManifestResourceReader,
    ) -> Result<Vec<ResourceId>, BlockError> {
        self.mount_manifest_with_reader_inner(session, generation, bytes, reader, false)
    }

    fn mount_manifest_with_reader_inner(
        &self,
        session: SessionId,
        generation: NavGeneration,
        bytes: Option<&[u8]>,
        reader: &mut dyn ManifestResourceReader,
        from_https: bool,
    ) -> Result<Vec<ResourceId>, BlockError> {
        let Some(bytes) = bytes else {
            return Ok(Vec::new());
        };
        if self.blocks.borrow().is_none() || self.nav.borrow().is_none() {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        let Some(manifest) = self
            .bind_manifest(session, generation, Some(bytes))
            .map_err(|err| match err {
                ManifestError::StaleNavigation => BlockError::StaleGeneration,
                ManifestError::WrongOrigin => BlockError::WrongOwner,
                ManifestError::LimitExceeded => BlockError::QuotaExceeded,
                ManifestError::InvalidFormat | ManifestError::InvalidUrl => {
                    BlockError::HashMismatch
                }
            })?
        else {
            return Ok(Vec::new());
        };

        struct HostManifestMountDeps<'a> {
            host: &'a Host,
            from_https: bool,
        }

        impl ops::ManifestMountDeps for HostManifestMountDeps<'_> {
            fn verify_nav_binding(
                &self,
                session: SessionId,
                origin: &VerifiedOrigin,
                generation: NavGeneration,
            ) -> Result<(), BlockError> {
                self.host.verify_nav_binding(session, origin, generation)
            }

            fn register_resource(
                &self,
                session: SessionId,
                origin: &VerifiedOrigin,
                generation: NavGeneration,
                resource: &ManifestResource,
                index_bytes: &[u8],
                reader: &mut dyn ManifestResourceReader,
            ) -> Result<ResourceId, BlockError> {
                self.host
                    .register_verified_resource_with_bound_reader_inner(
                        session,
                        origin,
                        generation,
                        resource.url.clone(),
                        resource.root_blake3,
                        resource.size,
                        index_bytes,
                        reader,
                        self.from_https,
                    )
            }

            fn revoke_resource(&self, session: SessionId, id: ResourceId) {
                let _ = self.host.revoke_verified_resource(session, id);
            }
        }

        let deps = HostManifestMountDeps {
            host: self,
            from_https,
        };
        ops::mount_manifest_op(session, &manifest, reader, &deps)
    }

    /// Analiza y monta de forma atómica los recursos declarados en un manifiesto
    /// vinculado a la navegación vigente `(origin, generation)`. Si falta el
    /// manifiesto (`None`), devuelve `Ok(Vec::new())`. Si cualquier índice falla
    /// al descargarse, no coincide con la raíz/URL/tamaño o la navegación cambia,
    /// revoca todos los recursos montados en esta llamada antes de devolver error.
    pub fn mount_manifest_bytes(
        &self,
        session: SessionId,
        generation: NavGeneration,
        addr: SocketAddr,
        bytes: Option<&[u8]>,
    ) -> Result<Vec<ResourceId>, BlockError> {
        let Some(bytes) = bytes else {
            return Ok(Vec::new());
        };
        if self.blocks.borrow().is_none()
            || self.https.borrow().is_none()
            || self.nav.borrow().is_none()
        {
            return Err(BlockError::Unavailable);
        }
        if !self.sessions.borrow().contains_key(&session.0) {
            return Err(BlockError::Unavailable);
        }
        let egress = self.session_egress_mode(session);
        if egress.is_airgap()
            || (egress == wasos_protocol::EgressMode::LoopbackOnly && !addr.ip().is_loopback())
        {
            return Err(BlockError::Unavailable);
        }
        let origin = self
            .nav_current(session)
            .map_err(|_| BlockError::Unavailable)?
            .filter(|entry| entry.generation == generation)
            .map(|entry| entry.origin)
            .ok_or(BlockError::StaleGeneration)?;
        let mut reader = HttpsManifestReader {
            host: self,
            session,
            addr,
            origin,
        };
        self.mount_manifest_with_reader_inner(session, generation, Some(bytes), &mut reader, true)
    }

    pub fn evaluate_nav_request_for_session(
        &self,
        session: SessionId,
        current_origin: &VerifiedOrigin,
        req: &AbiNavRequest,
    ) -> Result<NavDecision, LoadError> {
        let egress = self.session_egress_mode(session);
        if egress.is_airgap() {
            return Err(LoadError::ForbiddenDestination);
        }
        let decision = self.evaluate_nav_request(current_origin, req)?;
        if egress == wasos_protocol::EgressMode::LoopbackOnly {
            let target_url = match &decision {
                NavDecision::LoadSameOrigin { target_url, .. }
                | NavDecision::RequireHostConfirmation { target_url, .. } => target_url,
            };
            let allowed = NetUrl::parse_https_or_loopback_http(target_url)
                .ok()
                .is_some_and(|u| super::net::is_strict_loopback_net_url(&u));
            if !allowed {
                return Err(LoadError::ForbiddenDestination);
            }
        }
        Ok(decision)
    }

    pub fn evaluate_nav_request(
        &self,
        current_origin: &VerifiedOrigin,
        req: &AbiNavRequest,
    ) -> Result<NavDecision, LoadError> {
        match req {
            AbiNavRequest::SameOrigin { route, mode } => Ok(NavDecision::LoadSameOrigin {
                target_url: format!("{}{}", current_origin.as_str(), route.as_relative_url()),
                mode: *mode,
            }),
            AbiNavRequest::CrossOrigin { url } => {
                let target_origin = Self::origin_for_url(url)?;
                let target_url = format!("{}{}", target_origin.as_str(), url.path_and_query());
                if &target_origin == current_origin {
                    Ok(NavDecision::LoadSameOrigin {
                        target_url,
                        mode: NavMode::Push,
                    })
                } else {
                    Ok(NavDecision::RequireHostConfirmation {
                        target_url,
                        target_origin,
                    })
                }
            }
        }
    }

    fn download_and_cache(
        &self,
        session: SessionId,
        addr: SocketAddr,
        url: &NetUrl,
        origin: &VerifiedOrigin,
    ) -> Result<(Vec<u8>, ContentHash, LoadSource), LoadError> {
        let dl = self
            .https_download(session, addr, url)
            .map_err(LoadError::Https)?;
        self.cache_download(session, origin, dl)
    }

    fn cache_download(
        &self,
        session: SessionId,
        origin: &VerifiedOrigin,
        dl: wasos_protocol::DownloadResult,
    ) -> Result<(Vec<u8>, ContentHash, LoadSource), LoadError> {
        let hash = sha256(&dl.body);
        match self.cache_put_verified_evicting(session, origin, hash, dl.body.clone()) {
            Ok(_) | Err(wasos_protocol::CacheError::QuotaExceeded) => {}
            Err(err) => return Err(LoadError::Cache(err)),
        }
        Ok((dl.body, hash, LoadSource::Downloaded))
    }

    fn origin_for_url(url: &NetUrl) -> Result<VerifiedOrigin, LoadError> {
        if url.is_plain_loopback() {
            let port_opt = (url.port() != 80).then_some(url.port());
            VerifiedOrigin::http_loopback(url.host(), port_opt).map_err(|_| LoadError::InvalidUrl)
        } else {
            let port_opt = (url.port() != 443).then_some(url.port());
            VerifiedOrigin::https(url.host(), port_opt).map_err(|_| LoadError::InvalidUrl)
        }
    }
}
