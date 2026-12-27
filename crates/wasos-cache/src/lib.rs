//! Caché en memoria direccionada por contenido SHA-256 con publicación atómica y aislamiento por origen,
//! más caché opcional en disco de artefactos AOT verificados con BLAKE3 (`AOT01`).

pub mod aot;
pub use aot::AotDiskCache;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use wasos_protocol::{
    AotCacheLimits, AotCacheStats, CacheError, CacheLimits, ContentHash, Provider, SessionId,
    StagingId, VerifiedOrigin, sha256,
};

pub const CACHE_PROVIDER_ID: u64 = 13;

struct StagedWrite {
    owner: SessionId,
    origin: String,
    expected_len: usize,
    expected_hash: ContentHash,
    buf: Vec<u8>,
}

/// Caché acotada por origen con preparación atómica y revalidación SHA-256.
pub struct ContentCache {
    limits: CacheLimits,
    next_stage: u64,
    total_bytes: usize,
    entries: BTreeMap<(String, ContentHash), Vec<u8>>,
    order: VecDeque<(String, ContentHash)>,
    staging: BTreeMap<StagingId, StagedWrite>,
    cross_origin_grants: BTreeMap<(String, ContentHash), String>,
    aot: Option<AotDiskCache>,
}

impl Default for ContentCache {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for ContentCache {
    fn id(&self) -> u64 {
        CACHE_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl ContentCache {
    pub fn new() -> Self {
        Self {
            limits: CacheLimits::default(),
            next_stage: 1,
            total_bytes: 0,
            entries: BTreeMap::new(),
            order: VecDeque::new(),
            staging: BTreeMap::new(),
            cross_origin_grants: BTreeMap::new(),
            aot: None,
        }
    }

    pub fn with_limits(limits: CacheLimits) -> Result<Self, CacheError> {
        let validated = CacheLimits::new(
            limits.max_entries,
            limits.max_entry_bytes,
            limits.max_total_bytes,
        )?;
        Ok(Self {
            limits: validated,
            next_stage: 1,
            total_bytes: 0,
            entries: BTreeMap::new(),
            order: VecDeque::new(),
            staging: BTreeMap::new(),
            cross_origin_grants: BTreeMap::new(),
            aot: None,
        })
    }

    pub fn enable_aot_disk_cache(
        &mut self,
        root: &Path,
        limits: AotCacheLimits,
    ) -> Result<(), CacheError> {
        let disk = AotDiskCache::open(root, limits)?;
        self.aot = Some(disk);
        Ok(())
    }

    pub fn enable_aot_disk_cache_with_key(
        &mut self,
        root: &Path,
        key_path: &Path,
        limits: AotCacheLimits,
    ) -> Result<(), CacheError> {
        let disk = AotDiskCache::open_with_key_path(root, key_path, limits)?;
        self.aot = Some(disk);
        Ok(())
    }

    pub fn aot_enabled(&self) -> bool {
        self.aot.is_some()
    }

    pub fn aot_get(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> Option<Vec<u8>> {
        self.aot.as_mut()?.get(wasm, engine_fingerprint)
    }

    pub fn aot_put(
        &mut self,
        wasm: &[u8],
        engine_fingerprint: [u8; 32],
        artifact: &[u8],
    ) -> Result<Option<PathBuf>, CacheError> {
        let Some(disk) = self.aot.as_mut() else {
            return Ok(None);
        };
        disk.put(wasm, engine_fingerprint, artifact).map(Some)
    }

    pub fn aot_invalidate(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> bool {
        self.aot
            .as_mut()
            .is_some_and(|disk| disk.invalidate(wasm, engine_fingerprint))
    }

    pub fn aot_stats(&self) -> Option<AotCacheStats> {
        self.aot.as_ref().map(AotDiskCache::stats)
    }

    pub fn aot_artifact_path(&self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> Option<PathBuf> {
        self.aot
            .as_ref()
            .map(|disk| disk.artifact_path(wasm, engine_fingerprint))
    }

    pub fn aot_clear_all(&mut self) -> bool {
        let Some(disk) = self.aot.as_mut() else {
            return false;
        };
        disk.clear_all();
        true
    }

    pub fn disable_aot_disk_cache(&mut self) {
        self.aot = None;
    }

    pub fn limits(&self) -> CacheLimits {
        self.limits
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn staged_count(&self) -> usize {
        self.staging.len()
    }

    pub fn begin_stage(
        &mut self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_len: usize,
        expected_hash: ContentHash,
    ) -> Result<StagingId, CacheError> {
        let origin_key = origin.as_str().to_owned();
        if expected_len > self.limits.max_entry_bytes {
            return Err(CacheError::QuotaExceeded);
        }
        if !self
            .entries
            .contains_key(&(origin_key.clone(), expected_hash))
        {
            if self.entries.len() >= self.limits.max_entries {
                return Err(CacheError::QuotaExceeded);
            }
            if self.total_bytes.saturating_add(expected_len) > self.limits.max_total_bytes {
                return Err(CacheError::QuotaExceeded);
            }
        }
        let id = StagingId(self.next_stage);
        self.next_stage += 1;
        self.staging.insert(
            id,
            StagedWrite {
                owner: session,
                origin: origin_key,
                expected_len,
                expected_hash,
                buf: Vec::new(),
            },
        );
        Ok(id)
    }

    pub fn write_stage(
        &mut self,
        session: SessionId,
        id: StagingId,
        chunk: &[u8],
    ) -> Result<(), CacheError> {
        let Some(staged) = self.staging.get_mut(&id) else {
            return Err(CacheError::NotFound);
        };
        if staged.owner != session {
            return Err(CacheError::NotFound);
        }
        if staged.buf.len().saturating_add(chunk.len()) > staged.expected_len {
            return Err(CacheError::QuotaExceeded);
        }
        staged.buf.extend_from_slice(chunk);
        Ok(())
    }

    pub fn commit_stage(
        &mut self,
        session: SessionId,
        id: StagingId,
    ) -> Result<ContentHash, CacheError> {
        let Some(staged) = self.staging.get(&id) else {
            return Err(CacheError::NotFound);
        };
        if staged.owner != session {
            return Err(CacheError::NotFound);
        }
        let staged = self.staging.remove(&id).expect("entrada staging presente");
        if staged.buf.len() != staged.expected_len {
            return Err(CacheError::PartialWrite);
        }
        if sha256(&staged.buf) != staged.expected_hash {
            return Err(CacheError::IntegrityMismatch);
        }

        let key = (staged.origin, staged.expected_hash);
        if let Some(existing) = self.entries.get(&key) {
            if existing == &staged.buf {
                return Ok(staged.expected_hash);
            }
        } else {
            if self.entries.len() >= self.limits.max_entries {
                return Err(CacheError::QuotaExceeded);
            }
            if self.total_bytes.saturating_add(staged.buf.len()) > self.limits.max_total_bytes {
                return Err(CacheError::QuotaExceeded);
            }
            self.total_bytes += staged.buf.len();
            self.order.push_back(key.clone());
            self.entries.insert(key, staged.buf);
        }
        Ok(staged.expected_hash)
    }

    pub fn put_verified(
        &mut self,
        session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError> {
        let id = self.begin_stage(session, origin, data.len(), expected_hash)?;
        self.write_stage(session, id, &data)?;
        self.commit_stage(session, id)
    }

    /// Inserta contenido ya verificado expulsando las entradas más antiguas si
    /// la caché está saturada. Mantiene el rechazo estricto por integridad y
    /// tamaño máximo por archivo sin expulsar entradas ante datos corruptos.
    pub fn put_verified_evicting(
        &mut self,
        _session: SessionId,
        origin: &VerifiedOrigin,
        expected_hash: ContentHash,
        data: Vec<u8>,
    ) -> Result<ContentHash, CacheError> {
        if data.len() > self.limits.max_entry_bytes {
            return Err(CacheError::QuotaExceeded);
        }
        if sha256(&data) != expected_hash {
            return Err(CacheError::IntegrityMismatch);
        }

        let key = (origin.as_str().to_owned(), expected_hash);
        if let Some(existing) = self.entries.get(&key) {
            if existing == &data {
                if let Some(pos) = self.order.iter().position(|k| k == &key) {
                    self.order.remove(pos);
                }
                self.order.push_back(key);
                return Ok(expected_hash);
            }
            return Err(CacheError::IntegrityMismatch);
        }

        while self.entries.len() >= self.limits.max_entries
            || self.total_bytes.saturating_add(data.len()) > self.limits.max_total_bytes
        {
            if !self.evict_oldest() {
                return Err(CacheError::QuotaExceeded);
            }
        }

        self.total_bytes += data.len();
        self.order.push_back(key.clone());
        self.entries.insert(key, data);
        Ok(expected_hash)
    }

    fn evict_oldest(&mut self) -> bool {
        while let Some(oldest) = self.order.pop_front() {
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.len());
                self.cross_origin_grants
                    .retain(|(_, h), src| !(h == &oldest.1 && src.as_str() == oldest.0.as_str()));
                return true;
            }
        }
        false
    }

    pub fn get(
        &self,
        caller_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<Vec<u8>, CacheError> {
        let caller_key = caller_origin.as_str().to_owned();
        if let Some(bytes) = self.entries.get(&(caller_key.clone(), hash)) {
            if sha256(bytes) != hash {
                return Err(CacheError::IntegrityMismatch);
            }
            return Ok(bytes.clone());
        }
        if let Some(source_origin) = self.cross_origin_grants.get(&(caller_key, hash))
            && let Some(bytes) = self.entries.get(&(source_origin.clone(), hash))
        {
            if sha256(bytes) != hash {
                return Err(CacheError::IntegrityMismatch);
            }
            return Ok(bytes.clone());
        }
        if self
            .entries
            .keys()
            .any(|(_, entry_hash)| *entry_hash == hash)
        {
            return Err(CacheError::CrossOriginDenied);
        }
        Err(CacheError::NotFound)
    }

    pub fn grant_cross_origin(
        &mut self,
        from_origin: &VerifiedOrigin,
        to_origin: &VerifiedOrigin,
        hash: ContentHash,
    ) -> Result<(), CacheError> {
        let source_key = (from_origin.as_str().to_owned(), hash);
        let Some(bytes) = self.entries.get(&source_key) else {
            return Err(CacheError::NotFound);
        };
        if sha256(bytes) != hash {
            return Err(CacheError::IntegrityMismatch);
        }
        self.cross_origin_grants.insert(
            (to_origin.as_str().to_owned(), hash),
            from_origin.as_str().to_owned(),
        );
        Ok(())
    }

    pub fn revoke_cross_origin(&mut self, to_origin: &VerifiedOrigin, hash: ContentHash) -> bool {
        self.cross_origin_grants
            .remove(&(to_origin.as_str().to_owned(), hash))
            .is_some()
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.staging.retain(|_, staged| staged.owner != session);
    }

    pub fn clear_all(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.staging.clear();
        self.cross_origin_grants.clear();
        self.total_bytes = 0;
    }

    pub fn corrupt_for_test(&mut self, origin: &VerifiedOrigin, hash: ContentHash) -> bool {
        let key = (origin.as_str().to_owned(), hash);
        let Some(bytes) = self.entries.get_mut(&key) else {
            return false;
        };
        if let Some(first) = bytes.first_mut() {
            *first ^= 0xFF;
        } else {
            bytes.push(0xFF);
        }
        true
    }
}
