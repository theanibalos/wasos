use super::Host;
use std::net::SocketAddr;
use wasos_protocol::{
    AbiInstanceId, AbiNavRequest, AppRoute, BlockError, ContentHash, HttpsError, LoadError,
    LoadSource, LoadedWasmApp, MAX_MANIFEST_BYTES, ManifestError, NavDecision, NavGeneration,
    NavMode, NetUrl, ResourceId, SessionId, VerifiedOrigin, sha256,
};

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
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn load_wasm_inner(
        &self,
        session: SessionId,
        addr: SocketAddr,
        raw_url: &str,
        width: u32,
        height: u32,
        known_hash: Option<ContentHash>,
        prev_instance: Option<AbiInstanceId>,
        record_nav: bool,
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

        let url =
            NetUrl::parse_https_or_loopback_http(raw_url).map_err(|_| LoadError::InvalidUrl)?;
        let origin = Self::origin_for_url(&url)?;
        let route = AppRoute::parse(url.path_and_query()).map_err(LoadError::Nav)?;

        let (bytes, hash, source) = match known_hash {
            Some(expected_hash) => match self.cache_get(&origin, expected_hash) {
                Ok(cached) => (cached, expected_hash, LoadSource::CacheHit),
                Err(_) => self.download_and_cache(session, addr, &url, &origin)?,
            },
            None => self.download_and_cache(session, addr, &url, &origin)?,
        };

        let bytes_len = bytes.len();
        let instance = self
            .spawn_abi_app(session, &bytes, width, height)
            .map_err(LoadError::Abi)?;
        if record_nav && let Err(err) = self.host_navigate(session, origin.clone(), route) {
            let _ = self.destroy_abi_app(session, instance);
            return Err(LoadError::Nav(err));
        }
        if let Some(prev) = prev_instance {
            let _ = self.destroy_abi_app(session, prev);
        }

        Ok(LoadedWasmApp {
            origin,
            url,
            hash,
            source,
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

        let mut mounted = Vec::with_capacity(manifest.resources().len());
        for res in manifest.resources() {
            let result = (|| {
                self.verify_nav_binding(session, manifest.origin(), manifest.generation())?;
                let index = self
                    .https_download(session, addr, &res.index_url)
                    .map_err(|err| match err {
                        HttpsError::Unavailable => BlockError::Unavailable,
                        HttpsError::TooLarge => BlockError::QuotaExceeded,
                        HttpsError::HttpStatus(404) => BlockError::NotFound,
                        _ => BlockError::TransportFailed,
                    })?;
                self.verify_nav_binding(session, manifest.origin(), manifest.generation())?;
                self.register_verified_resource(
                    session,
                    manifest.origin(),
                    manifest.generation(),
                    res.url.clone(),
                    addr,
                    res.root_blake3,
                    res.size,
                    &index.body,
                )
            })();
            match result {
                Ok(id) => mounted.push(id),
                Err(err) => {
                    for id in mounted {
                        let _ = self.revoke_verified_resource(session, id);
                    }
                    return Err(err);
                }
            }
        }
        Ok(mounted)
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
        let hash = sha256(&dl.body);
        self.cache_put_verified(session, origin, hash, dl.body.clone())
            .map_err(LoadError::Cache)?;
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
