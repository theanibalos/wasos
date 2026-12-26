use crate::static_bao::StaticIndex;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use wasos_protocol::{
    Blake3Hash, BlockDiskCacheLimits, BlockDiskCacheStats, BlockError, VerifiedOrigin, sha256,
};

const MAGIC: &[u8; 8] = b"WASBC01\0";
const HEADER_LEN: usize = 92;

#[derive(Clone, Copy, Debug)]
struct DiskEntry {
    size_bytes: u64,
    access_seq: u64,
}

#[derive(Default)]
struct DiskCacheState {
    entries: BTreeMap<(String, String), DiskEntry>,
    origin_bytes: BTreeMap<String, u64>,
    origin_entries: BTreeMap<String, usize>,
    total_bytes: u64,
    next_seq: u64,
    next_tmp: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
    revalidation_failures: u64,
}

impl DiskCacheState {
    fn next_access(&mut self) -> u64 {
        self.next_seq = self.next_seq.saturating_add(1);
        self.next_seq
    }

    fn insert_or_replace(&mut self, origin_hex: String, file_name: String, size_bytes: u64) {
        let key = (origin_hex.clone(), file_name);
        let seq = self.next_access();
        if let Some(prev) = self.entries.insert(
            key,
            DiskEntry {
                size_bytes,
                access_seq: seq,
            },
        ) {
            if let Some(ob) = self.origin_bytes.get_mut(&origin_hex) {
                *ob = ob
                    .saturating_sub(prev.size_bytes)
                    .saturating_add(size_bytes);
            } else {
                self.origin_bytes.insert(origin_hex, size_bytes);
            }
            self.total_bytes = self
                .total_bytes
                .saturating_sub(prev.size_bytes)
                .saturating_add(size_bytes);
        } else {
            *self.origin_bytes.entry(origin_hex.clone()).or_insert(0) += size_bytes;
            *self.origin_entries.entry(origin_hex).or_insert(0) += 1;
            self.total_bytes = self.total_bytes.saturating_add(size_bytes);
        }
    }

    fn remove_record(&mut self, origin_hex: &str, file_name: &str) -> Option<DiskEntry> {
        let key = (origin_hex.to_owned(), file_name.to_owned());
        let removed = self.entries.remove(&key)?;
        if let Some(ob) = self.origin_bytes.get_mut(origin_hex) {
            *ob = ob.saturating_sub(removed.size_bytes);
            if *ob == 0 {
                self.origin_bytes.remove(origin_hex);
            }
        }
        if let Some(oe) = self.origin_entries.get_mut(origin_hex) {
            *oe = oe.saturating_sub(1);
            if *oe == 0 {
                self.origin_entries.remove(origin_hex);
            }
        }
        self.total_bytes = self.total_bytes.saturating_sub(removed.size_bytes);
        Some(removed)
    }

    fn touch_or_insert(&mut self, origin_hex: String, file_name: String, size_bytes: u64) {
        let key = (origin_hex.clone(), file_name.clone());
        if self.entries.contains_key(&key) {
            let seq = self.next_access();
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.access_seq = seq;
                if entry.size_bytes != size_bytes {
                    let prev = entry.size_bytes;
                    entry.size_bytes = size_bytes;
                    if let Some(ob) = self.origin_bytes.get_mut(&origin_hex) {
                        *ob = ob.saturating_sub(prev).saturating_add(size_bytes);
                    }
                    self.total_bytes = self
                        .total_bytes
                        .saturating_sub(prev)
                        .saturating_add(size_bytes);
                }
            }
        } else {
            self.insert_or_replace(origin_hex, file_name, size_bytes);
        }
    }

    fn oldest_in_origin(&self, origin_hex: &str) -> Option<(String, String)> {
        self.entries
            .iter()
            .filter(|((o, _), _)| o == origin_hex)
            .min_by_key(|(_, entry)| entry.access_seq)
            .map(|(k, _)| k.clone())
    }

    fn oldest_global(&self) -> Option<(String, String)> {
        self.entries
            .iter()
            .min_by_key(|(_, entry)| entry.access_seq)
            .map(|(k, _)| k.clone())
    }

    fn evict_key(&mut self, root: &Path, key: &(String, String)) {
        let file_path = root.join(&key.0).join(&key.1);
        let _ = remove_if_not_dir(&file_path);
        let origin_dir = root.join(&key.0);
        let _ = fs::remove_dir(&origin_dir);
        if self.remove_record(&key.0, &key.1).is_some() {
            self.evictions = self.evictions.saturating_add(1);
        }
    }

    fn enforce_origin_quota(
        &mut self,
        root: &Path,
        limits: BlockDiskCacheLimits,
        origin_hex: &str,
        replacing_bytes: u64,
        incoming_bytes: u64,
        already_exists: bool,
    ) {
        loop {
            let cur_entries = self.origin_entries.get(origin_hex).copied().unwrap_or(0);
            let cur_bytes = self.origin_bytes.get(origin_hex).copied().unwrap_or(0);
            let projected_entries = if already_exists {
                cur_entries
            } else {
                cur_entries.saturating_add(1)
            };
            let projected_bytes = cur_bytes
                .saturating_sub(replacing_bytes)
                .saturating_add(incoming_bytes);
            if projected_entries <= limits.max_entries_per_origin
                && projected_bytes <= limits.max_bytes_per_origin
            {
                break;
            }
            let Some(victim) = self.oldest_in_origin(origin_hex) else {
                break;
            };
            self.evict_key(root, &victim);
        }
    }

    fn enforce_global_quota(
        &mut self,
        root: &Path,
        limits: BlockDiskCacheLimits,
        replacing_bytes: u64,
        incoming_bytes: u64,
        already_exists: bool,
    ) {
        loop {
            let projected_entries = if already_exists {
                self.entries.len()
            } else {
                self.entries.len().saturating_add(1)
            };
            let projected_bytes = self
                .total_bytes
                .saturating_sub(replacing_bytes)
                .saturating_add(incoming_bytes);
            if projected_entries <= limits.max_total_entries
                && projected_bytes <= limits.max_total_bytes
            {
                break;
            }
            let Some(victim) = self.oldest_global() else {
                break;
            };
            self.evict_key(root, &victim);
        }
    }

    fn enforce_all_limits(&mut self, root: &Path, limits: BlockDiskCacheLimits) {
        let origins: Vec<String> = self.origin_entries.keys().cloned().collect();
        for origin_hex in origins {
            while self.origin_entries.get(&origin_hex).copied().unwrap_or(0)
                > limits.max_entries_per_origin
                || self.origin_bytes.get(&origin_hex).copied().unwrap_or(0)
                    > limits.max_bytes_per_origin
            {
                let Some(victim) = self.oldest_in_origin(&origin_hex) else {
                    break;
                };
                self.evict_key(root, &victim);
            }
        }
        while self.entries.len() > limits.max_total_entries
            || self.total_bytes > limits.max_total_bytes
        {
            let Some(victim) = self.oldest_global() else {
                break;
            };
            self.evict_key(root, &victim);
        }
    }
}

/// Caché en disco de bloques Bao verificados con cuotas por origen/globales,
/// escritura atómica y revalidación criptográfica obligatoria en cada lectura.
pub struct DiskBlockCache {
    root: PathBuf,
    limits: BlockDiskCacheLimits,
    state: Mutex<DiskCacheState>,
}

impl DiskBlockCache {
    pub fn open(root: &Path, limits: BlockDiskCacheLimits) -> Result<Self, BlockError> {
        let validated = BlockDiskCacheLimits::new(
            limits.max_entry_bytes,
            limits.max_bytes_per_origin,
            limits.max_total_bytes,
            limits.max_entries_per_origin,
            limits.max_total_entries,
        )?;
        let canonical_root = validate_root(root)?;
        let mut state = DiskCacheState::default();
        scan_and_clean_root(&canonical_root, validated, &mut state);
        state.enforce_all_limits(&canonical_root, validated);
        Ok(Self {
            root: canonical_root,
            limits: validated,
            state: Mutex::new(state),
        })
    }

    pub fn limits(&self) -> BlockDiskCacheLimits {
        self.limits
    }

    pub fn cache_path(
        &self,
        origin: &VerifiedOrigin,
        root: Blake3Hash,
        size: u64,
        block_idx: u64,
    ) -> PathBuf {
        let (origin_hex, file_name) = entry_components(origin, root, size, block_idx);
        self.root.join(origin_hex).join(file_name)
    }

    pub fn put_verified_block(
        &self,
        origin: &VerifiedOrigin,
        index: &StaticIndex,
        block_idx: u64,
        proof: &[u8],
    ) -> Result<usize, BlockError> {
        let _ = index.verify_block_bytes(block_idx, proof)?;
        self.store_preverified_block(origin, index.root(), index.size(), block_idx, proof)
    }

    pub(crate) fn store_preverified_block(
        &self,
        origin: &VerifiedOrigin,
        root: Blake3Hash,
        size: u64,
        block_idx: u64,
        proof: &[u8],
    ) -> Result<usize, BlockError> {
        let entry_bytes = HEADER_LEN
            .checked_add(proof.len())
            .ok_or(BlockError::QuotaExceeded)?;
        let entry_bytes_u64 = entry_bytes as u64;
        if entry_bytes > self.limits.max_entry_bytes
            || entry_bytes_u64 > self.limits.max_bytes_per_origin
            || entry_bytes_u64 > self.limits.max_total_bytes
        {
            return Err(BlockError::QuotaExceeded);
        }

        let origin_hash = origin_digest(origin);
        let origin_hex = hex32(&origin_hash);
        let file_name = entry_filename(origin, root, size, block_idx);
        let origin_dir = self.root.join(&origin_hex);
        let final_path = origin_dir.join(&file_name);

        let mut state = self.state.lock().map_err(|_| BlockError::Unavailable)?;
        let key = (origin_hex.clone(), file_name.clone());
        let (already_exists, replacing_bytes) = match state.entries.get(&key) {
            Some(existing) => (true, existing.size_bytes),
            None => (false, 0),
        };

        state.enforce_origin_quota(
            &self.root,
            self.limits,
            &origin_hex,
            replacing_bytes,
            entry_bytes_u64,
            already_exists,
        );
        // Re-evaluar si el propio elemento hubiera sido desalojado (no debería ocurrir si ya cabe).
        let (already_exists, replacing_bytes) = match state.entries.get(&key) {
            Some(existing) => (true, existing.size_bytes),
            None => (false, 0),
        };
        state.enforce_global_quota(
            &self.root,
            self.limits,
            replacing_bytes,
            entry_bytes_u64,
            already_exists,
        );

        let header = encode_header(&origin_hash, root, size, block_idx, proof.len())?;
        state.next_tmp = state.next_tmp.saturating_add(1);
        let tmp_name = format!(".tmp-{}-{}", std::process::id(), state.next_tmp);
        write_atomic(&origin_dir, &tmp_name, &final_path, &header, proof)?;
        state.insert_or_replace(origin_hex, file_name, entry_bytes_u64);
        Ok(entry_bytes)
    }

    pub fn get_verified_block(
        &self,
        origin: &VerifiedOrigin,
        index: &StaticIndex,
        block_idx: u64,
    ) -> Result<Option<Vec<u8>>, BlockError> {
        let expected_proof_len = index.raw_proof_len(block_idx)?;
        let expected_total = HEADER_LEN
            .checked_add(expected_proof_len)
            .ok_or(BlockError::QuotaExceeded)?;
        let origin_hash = origin_digest(origin);
        let origin_hex = hex32(&origin_hash);
        let file_name = entry_filename(origin, index.root(), index.size(), block_idx);
        let origin_dir = self.root.join(&origin_hex);
        let file_path = origin_dir.join(&file_name);

        let mut state = self.state.lock().map_err(|_| BlockError::Unavailable)?;
        let max_read = expected_total.min(self.limits.max_entry_bytes);
        let raw = match read_regular_bounded(&origin_dir, &file_path, max_read) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                state.remove_record(&origin_hex, &file_name);
                state.misses = state.misses.saturating_add(1);
                return Ok(None);
            }
            Err(_) => {
                state.remove_record(&origin_hex, &file_name);
                let _ = fs::remove_dir(&origin_dir);
                state.revalidation_failures = state.revalidation_failures.saturating_add(1);
                return Err(BlockError::HashMismatch);
            }
        };

        let verified = (|| -> Result<Vec<u8>, BlockError> {
            if raw.len() != expected_total {
                return Err(BlockError::HashMismatch);
            }
            let hdr = decode_header(&raw[..HEADER_LEN])?;
            if hdr.origin_hash != origin_hash
                || hdr.root != index.root()
                || hdr.resource_size != index.size()
                || hdr.block_idx != block_idx
                || hdr.proof_len != expected_proof_len
            {
                return Err(BlockError::HashMismatch);
            }
            index.verify_block_bytes(block_idx, &raw[HEADER_LEN..])
        })();

        match verified {
            Ok(block_bytes) => {
                state.touch_or_insert(origin_hex, file_name, expected_total as u64);
                state.hits = state.hits.saturating_add(1);
                Ok(Some(block_bytes))
            }
            Err(_) => {
                let _ = remove_if_not_dir(&file_path);
                let _ = fs::remove_dir(&origin_dir);
                state.remove_record(&origin_hex, &file_name);
                state.revalidation_failures = state.revalidation_failures.saturating_add(1);
                Err(BlockError::HashMismatch)
            }
        }
    }

    pub fn clear_origin(&self, origin: &VerifiedOrigin) -> Result<usize, BlockError> {
        let origin_hex = hex32(&origin_digest(origin));
        let mut state = self.state.lock().map_err(|_| BlockError::Unavailable)?;
        let origin_dir = self.root.join(&origin_hex);
        let removed_fs = purge_origin_dir(&origin_dir);
        let keys: Vec<(String, String)> = state
            .entries
            .keys()
            .filter(|(o, _)| o == &origin_hex)
            .cloned()
            .collect();
        let removed_index = keys.len();
        for (o, f) in keys {
            state.remove_record(&o, &f);
        }
        Ok(removed_index.max(removed_fs))
    }

    pub fn clear_all(&self) -> Result<usize, BlockError> {
        let mut state = self.state.lock().map_err(|_| BlockError::Unavailable)?;
        let removed_index = state.entries.len();
        let mut removed_fs = 0usize;
        if let Ok(read_dir) = fs::read_dir(&self.root) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    if fs::remove_file(&path).is_ok() {
                        removed_fs += 1;
                    }
                } else {
                    removed_fs += purge_origin_dir(&path);
                }
            }
        }
        state.entries.clear();
        state.origin_bytes.clear();
        state.origin_entries.clear();
        state.total_bytes = 0;
        Ok(removed_index.max(removed_fs))
    }

    pub fn stats(&self) -> BlockDiskCacheStats {
        let Ok(state) = self.state.lock() else {
            return BlockDiskCacheStats::default();
        };
        BlockDiskCacheStats {
            entries: state.entries.len(),
            total_bytes: state.total_bytes,
            origins: state.origin_entries.len(),
            hits: state.hits,
            misses: state.misses,
            evictions: state.evictions,
            revalidation_failures: state.revalidation_failures,
        }
    }

    pub fn origin_bytes(&self, origin: &VerifiedOrigin) -> u64 {
        let origin_hex = hex32(&origin_digest(origin));
        self.state
            .lock()
            .ok()
            .and_then(|s| s.origin_bytes.get(&origin_hex).copied())
            .unwrap_or(0)
    }

    pub fn origin_entries(&self, origin: &VerifiedOrigin) -> usize {
        let origin_hex = hex32(&origin_digest(origin));
        self.state
            .lock()
            .ok()
            .and_then(|s| s.origin_entries.get(&origin_hex).copied())
            .unwrap_or(0)
    }
}

struct ParsedHeader {
    origin_hash: [u8; 32],
    root: Blake3Hash,
    resource_size: u64,
    block_idx: u64,
    proof_len: usize,
}

fn encode_header(
    origin_hash: &[u8; 32],
    root: Blake3Hash,
    resource_size: u64,
    block_idx: u64,
    proof_len: usize,
) -> Result<[u8; HEADER_LEN], BlockError> {
    let proof_len_u32 = u32::try_from(proof_len).map_err(|_| BlockError::QuotaExceeded)?;
    let mut hdr = [0u8; HEADER_LEN];
    hdr[0..8].copy_from_slice(MAGIC);
    hdr[8..40].copy_from_slice(origin_hash);
    hdr[40..72].copy_from_slice(&root.0);
    hdr[72..80].copy_from_slice(&resource_size.to_le_bytes());
    hdr[80..88].copy_from_slice(&block_idx.to_le_bytes());
    hdr[88..92].copy_from_slice(&proof_len_u32.to_le_bytes());
    Ok(hdr)
}

fn decode_header(bytes: &[u8]) -> Result<ParsedHeader, BlockError> {
    if bytes.len() != HEADER_LEN || &bytes[0..8] != MAGIC {
        return Err(BlockError::HashMismatch);
    }
    let mut origin_hash = [0u8; 32];
    origin_hash.copy_from_slice(&bytes[8..40]);
    let mut root_raw = [0u8; 32];
    root_raw.copy_from_slice(&bytes[40..72]);
    let resource_size = u64::from_le_bytes(bytes[72..80].try_into().unwrap());
    let block_idx = u64::from_le_bytes(bytes[80..88].try_into().unwrap());
    let proof_len = u32::from_le_bytes(bytes[88..92].try_into().unwrap()) as usize;
    if resource_size == 0 || proof_len == 0 {
        return Err(BlockError::HashMismatch);
    }
    Ok(ParsedHeader {
        origin_hash,
        root: Blake3Hash(root_raw),
        resource_size,
        block_idx,
        proof_len,
    })
}

fn origin_digest(origin: &VerifiedOrigin) -> [u8; 32] {
    sha256(origin.as_str().as_bytes()).0
}

fn entry_filename(origin: &VerifiedOrigin, root: Blake3Hash, size: u64, block_idx: u64) -> String {
    let mut input = Vec::with_capacity(origin.as_str().len() + 1 + 32 + 8 + 8);
    input.extend_from_slice(origin.as_str().as_bytes());
    input.push(0);
    input.extend_from_slice(&root.0);
    input.extend_from_slice(&size.to_le_bytes());
    input.extend_from_slice(&block_idx.to_le_bytes());
    format!("{}.bao", hex32(&sha256(&input).0))
}

fn entry_components(
    origin: &VerifiedOrigin,
    root: Blake3Hash,
    size: u64,
    block_idx: u64,
) -> (String, String) {
    (
        hex32(&origin_digest(origin)),
        entry_filename(origin, root, size, block_idx),
    )
}

fn hex32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_valid_entry_name(name: &str) -> bool {
    name.strip_suffix(".bao").is_some_and(is_hex64)
}

fn validate_root(root: &Path) -> Result<PathBuf, BlockError> {
    let meta = fs::symlink_metadata(root).map_err(|_| BlockError::InvalidLimits)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(BlockError::InvalidLimits);
    }
    fs::canonicalize(root).map_err(|_| BlockError::InvalidLimits)
}

fn ensure_real_dir(path: &Path) -> Result<(), BlockError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(BlockError::HashMismatch);
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|_| BlockError::TransportFailed)
        }
        Err(_) => Err(BlockError::TransportFailed),
    }
}

fn remove_if_not_dir(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => fs::remove_file(path),
        _ => Ok(()),
    }
}

fn purge_origin_dir(origin_dir: &Path) -> usize {
    let Ok(meta) = fs::symlink_metadata(origin_dir) else {
        return 0;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        let _ = fs::remove_file(origin_dir);
        return 0;
    }
    let mut removed = 0usize;
    if let Ok(read_dir) = fs::read_dir(origin_dir) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            if let Ok(em) = fs::symlink_metadata(&path) {
                if em.file_type().is_symlink() || !em.is_dir() {
                    if fs::remove_file(&path).is_ok() {
                        removed += 1;
                    }
                }
            }
        }
    }
    let _ = fs::remove_dir(origin_dir);
    removed
}

fn read_regular_bounded(
    origin_dir: &Path,
    file_path: &Path,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, BlockError> {
    match fs::symlink_metadata(origin_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(BlockError::HashMismatch);
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(BlockError::HashMismatch),
    }

    let lmeta = match fs::symlink_metadata(file_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(BlockError::HashMismatch),
    };
    if lmeta.file_type().is_symlink() {
        let _ = fs::remove_file(file_path);
        return Err(BlockError::HashMismatch);
    }
    if !lmeta.is_file() {
        return Err(BlockError::HashMismatch);
    }

    let file = File::open(file_path).map_err(|_| BlockError::HashMismatch)?;
    let fmeta = file.metadata().map_err(|_| BlockError::HashMismatch)?;
    if !fmeta.is_file() {
        return Err(BlockError::HashMismatch);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fmeta.dev() != lmeta.dev() || fmeta.ino() != lmeta.ino() {
            return Err(BlockError::HashMismatch);
        }
    }

    let limit_plus_one = (max_bytes as u64).saturating_add(1);
    let mut buf = Vec::with_capacity(fmeta.len().min(max_bytes as u64) as usize);
    file.take(limit_plus_one)
        .read_to_end(&mut buf)
        .map_err(|_| BlockError::HashMismatch)?;
    if buf.len() > max_bytes {
        let _ = remove_if_not_dir(file_path);
        return Err(BlockError::HashMismatch);
    }
    Ok(Some(buf))
}

fn write_atomic(
    origin_dir: &Path,
    tmp_name: &str,
    final_path: &Path,
    header: &[u8; HEADER_LEN],
    proof: &[u8],
) -> Result<(), BlockError> {
    ensure_real_dir(origin_dir)?;
    if let Ok(meta) = fs::symlink_metadata(final_path)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        return Err(BlockError::HashMismatch);
    }

    let tmp_path = origin_dir.join(tmp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|_| BlockError::TransportFailed)?;
    let write_res = (|| -> std::io::Result<()> {
        file.write_all(header)?;
        file.write_all(proof)?;
        file.flush()?;
        Ok(())
    })();
    drop(file);
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err(BlockError::TransportFailed);
    }

    if let Ok(meta) = fs::symlink_metadata(final_path)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(BlockError::HashMismatch);
    }
    if fs::rename(&tmp_path, final_path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err(BlockError::TransportFailed);
    }
    Ok(())
}

fn scan_and_clean_root(root: &Path, limits: BlockDiskCacheLimits, state: &mut DiskCacheState) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut found: Vec<(String, String, u64)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(name_os) = entry.file_name().into_string() else {
            let _ = remove_if_not_dir(&path);
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            let _ = fs::remove_file(&path);
            continue;
        }
        if !meta.is_dir() {
            let _ = fs::remove_file(&path);
            continue;
        }
        if !is_hex64(&name_os) {
            continue;
        }

        let Ok(files) = fs::read_dir(&path) else {
            continue;
        };
        for fentry in files.flatten() {
            let fpath = fentry.path();
            let Ok(fname) = fentry.file_name().into_string() else {
                let _ = remove_if_not_dir(&fpath);
                continue;
            };
            let Ok(fmeta) = fs::symlink_metadata(&fpath) else {
                continue;
            };
            if fmeta.file_type().is_symlink() || !fmeta.is_file() {
                let _ = remove_if_not_dir(&fpath);
                continue;
            }
            if !is_valid_entry_name(&fname) {
                let _ = fs::remove_file(&fpath);
                continue;
            }
            let file_len = fmeta.len();
            if file_len < HEADER_LEN as u64 || file_len > limits.max_entry_bytes as u64 {
                let _ = fs::remove_file(&fpath);
                continue;
            }
            let Ok(mut f) = File::open(&fpath) else {
                let _ = fs::remove_file(&fpath);
                continue;
            };
            let mut hdr_bytes = [0u8; HEADER_LEN];
            if f.read_exact(&mut hdr_bytes).is_err() {
                let _ = fs::remove_file(&fpath);
                continue;
            }
            let Ok(hdr) = decode_header(&hdr_bytes) else {
                let _ = fs::remove_file(&fpath);
                continue;
            };
            let expected_len = (HEADER_LEN as u64).saturating_add(hdr.proof_len as u64);
            if hex32(&hdr.origin_hash) != name_os || file_len != expected_len {
                let _ = fs::remove_file(&fpath);
                continue;
            }
            found.push((name_os.clone(), fname, file_len));
        }
        let _ = fs::remove_dir(&path);
    }

    found.sort();
    for (origin_hex, fname, size_bytes) in found {
        state.insert_or_replace(origin_hex, fname, size_bytes);
    }
}
