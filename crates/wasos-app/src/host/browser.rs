use super::Host;
use std::net::SocketAddr;
use wasos_protocol::{
    AbiInstanceId, AbiNavRequest, AppRoute, ContentHash, LoadError, LoadSource, LoadedWasmApp,
    NavDecision, NavMode, NetUrl, SessionId, VerifiedOrigin, sha256,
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
