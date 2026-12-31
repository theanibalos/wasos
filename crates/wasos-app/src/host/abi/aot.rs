use super::super::Host;
use wasos_protocol::{AbiError, AbiInstanceId, SessionId};

impl Host {
    pub fn abi_aot_engine_fingerprint(
        &self,
        session: Option<SessionId>,
    ) -> Result<[u8; 32], AbiError> {
        let limits_override = match session {
            Some(s) => {
                if !self.sessions.borrow().contains_key(&s.0) {
                    return Err(AbiError::WrongOwner);
                }
                self.session_abi_limits.borrow().get(&s.0).copied()
            }
            None => None,
        };
        let abi = self.abi.borrow();
        let (_, backend) = abi.as_ref().ok_or(AbiError::Unavailable)?;
        backend.aot_engine_fingerprint(limits_override)
    }

    pub(super) fn lookup_aot_artifact(
        &self,
        bytes: &[u8],
        limits_override: Option<wasos_protocol::AbiLimits>,
    ) -> Option<([u8; 32], Option<Vec<u8>>)> {
        let aot_enabled = self
            .cache
            .borrow()
            .as_ref()
            .is_some_and(|(_, c)| c.aot_enabled());
        if !aot_enabled {
            return None;
        }
        let fp = self
            .abi
            .borrow()
            .as_ref()
            .and_then(|(_, b)| b.aot_engine_fingerprint(limits_override).ok())?;
        let pre = self
            .cache
            .borrow_mut()
            .as_mut()
            .and_then(|(_, c)| c.aot_get(bytes, fp));
        Some((fp, pre))
    }

    pub fn has_aot_artifact(
        &self,
        bytes: &[u8],
        limits_override: Option<wasos_protocol::AbiLimits>,
    ) -> bool {
        self.lookup_aot_artifact(bytes, limits_override)
            .is_some_and(|(_, pre)| pre.is_some())
    }

    pub fn store_aot_artifact(
        &self,
        bytes: &[u8],
        limits_override: Option<wasos_protocol::AbiLimits>,
        artifact: &[u8],
    ) -> Result<(), wasos_protocol::CacheError> {
        let fp = self
            .abi
            .borrow()
            .as_ref()
            .ok_or(wasos_protocol::CacheError::Unavailable)?
            .1
            .aot_engine_fingerprint(limits_override)
            .map_err(|_| wasos_protocol::CacheError::Unavailable)?;
        let mut cache = self.cache.borrow_mut();
        let (_, backend) = cache
            .as_mut()
            .ok_or(wasos_protocol::CacheError::Unavailable)?;
        backend.aot_put(bytes, fp, artifact).map(|_| ())
    }

    pub(super) fn finish_aot_spawn(
        &self,
        bytes: &[u8],
        aot_fp: Option<[u8; 32]>,
        had_precompiled: bool,
        res: Result<(AbiInstanceId, Option<Vec<u8>>, bool), AbiError>,
    ) -> Result<AbiInstanceId, AbiError> {
        let (id, captured_aot, aot_used) = res?;
        if let Some(fp) = aot_fp {
            if let Ok(mut cache) = self.cache.try_borrow_mut()
                && let Some((_, backend)) = cache.as_mut()
            {
                if had_precompiled && !aot_used {
                    backend.aot_invalidate(bytes, fp);
                }
                if let Some(artifact) = captured_aot {
                    let _ = backend.aot_put(bytes, fp, &artifact);
                }
            }
        }
        Ok(id)
    }
}
