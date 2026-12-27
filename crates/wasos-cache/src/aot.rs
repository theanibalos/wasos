//! Caché en disco de artefactos AOT compilados por Cranelift (`.cwasm`) autenticados con
//! BLAKE3 en modo keyed-MAC (clave de 256 bits fuera del directorio de caché cuando se usa
//! `open_with_key_path`, o efímera por instancia en `open`).
//!
//! Formato de envoltorio (`HEADER_LEN = 108` bytes):
//! - `[0..8]`    `MAGIC = b"WASAO02\0"`
//! - `[8..40]`   `wasm_blake3: [u8; 32]`
//! - `[40..72]`  `engine_fingerprint: [u8; 32]`
//! - `[72..76]`  `artifact_len: u32` (little-endian)
//! - `[76..108]` `artifact_mac: [u8; 32]` (`blake3::keyed_hash(key, header[0..76] || artifact)`)
//! - `[108..]`   `artifact_bytes: [u8; artifact_len]`

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use wasos_protocol::{AotCacheLimits, AotCacheStats, CacheError};

pub const AOT_HEADER_MAGIC: &[u8; 8] = b"WASAO02\0";
pub const AOT_HEADER_LEN: usize = 108;
const AOT_KEY_LEN: usize = 32;
const STALE_UNKNOWN_TMP_SECS: u64 = 60;

#[derive(Clone, Copy, Debug)]
struct DiskEntry {
    size_bytes: u64,
    access_seq: u64,
    artifact_mac: [u8; 32],
}

/// Caché en disco acotada con desalojo LRU y verificación fail-closed (MAC con clave + fingerprint).
pub struct AotDiskCache {
    root: PathBuf,
    mac_key: [u8; AOT_KEY_LEN],
    limits: AotCacheLimits,
    entries: BTreeMap<String, DiskEntry>,
    total_bytes: u64,
    next_seq: u64,
    next_tmp: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
    rejections: u64,
}

impl AotDiskCache {
    /// Abre la caché con una clave MAC efímera en memoria (los artefactos previos en disco
    /// no firmados con esta clave se descartan *fail-closed*).
    pub fn open(root: &Path, limits: AotCacheLimits) -> Result<Self, CacheError> {
        let mut mac_key = [0u8; AOT_KEY_LEN];
        fill_random(&mut mac_key)?;
        Self::open_with_key(root, mac_key, limits)
    }

    /// Abre la caché autenticando los envoltorios con una clave persistente almacenada
    /// estrictamente **fuera** de `root` (p. ej. `$XDG_STATE_HOME/wasos/aot.key`, modo `0600`).
    pub fn open_with_key_path(
        root: &Path,
        key_path: &Path,
        limits: AotCacheLimits,
    ) -> Result<Self, CacheError> {
        let limits = AotCacheLimits::new(
            limits.max_entries,
            limits.max_entry_bytes,
            limits.max_total_bytes,
        )?;
        validate_or_create_root(root)?;
        ensure_key_outside_root(root, key_path)?;
        let mac_key = load_or_create_key(key_path)?;
        Self::open_with_validated(root, mac_key, limits)
    }

    fn open_with_key(
        root: &Path,
        mac_key: [u8; AOT_KEY_LEN],
        limits: AotCacheLimits,
    ) -> Result<Self, CacheError> {
        let limits = AotCacheLimits::new(
            limits.max_entries,
            limits.max_entry_bytes,
            limits.max_total_bytes,
        )?;
        validate_or_create_root(root)?;
        Self::open_with_validated(root, mac_key, limits)
    }

    fn open_with_validated(
        root: &Path,
        mac_key: [u8; AOT_KEY_LEN],
        limits: AotCacheLimits,
    ) -> Result<Self, CacheError> {
        let mut cache = Self {
            root: root.to_path_buf(),
            mac_key,
            limits,
            entries: BTreeMap::new(),
            total_bytes: 0,
            next_seq: 0,
            next_tmp: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
            rejections: 0,
        };
        cache.scan_root();
        cache.enforce_limits(false, 0);
        Ok(cache)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn limits(&self) -> AotCacheLimits {
        self.limits
    }

    pub fn stats(&self) -> AotCacheStats {
        AotCacheStats {
            entries: self.entries.len(),
            total_bytes: self.total_bytes,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
            rejections: self.rejections,
        }
    }

    pub fn artifact_path(&self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> PathBuf {
        let wasm_hash = *blake3::hash(wasm).as_bytes();
        self.root
            .join(entry_filename(wasm_hash, engine_fingerprint))
    }

    pub fn get(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> Option<Vec<u8>> {
        let wasm_hash = *blake3::hash(wasm).as_bytes();
        let file_name = entry_filename(wasm_hash, engine_fingerprint);
        let path = self.root.join(&file_name);

        let raw = match read_regular_nofollow(
            &path,
            AOT_HEADER_LEN.saturating_add(self.limits.max_entry_bytes),
        ) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                self.entries.remove(&file_name);
                self.recompute_total_bytes();
                self.misses = self.misses.saturating_add(1);
                return None;
            }
            Err(()) => {
                let _ = remove_if_not_dir(&path);
                self.remove_entry(&file_name);
                self.rejections = self.rejections.saturating_add(1);
                return None;
            }
        };

        let Some((header_wasm, header_fp, body, body_mac)) = parse_envelope(&raw, &self.mac_key)
        else {
            let _ = remove_if_not_dir(&path);
            self.remove_entry(&file_name);
            self.rejections = self.rejections.saturating_add(1);
            return None;
        };

        if header_wasm != wasm_hash
            || header_fp != engine_fingerprint
            || entry_filename(header_wasm, header_fp) != file_name
        {
            let _ = remove_if_not_dir(&path);
            self.remove_entry(&file_name);
            self.rejections = self.rejections.saturating_add(1);
            return None;
        }

        if let Some(known) = self.entries.get(&file_name)
            && !ct_eq_32(&known.artifact_mac, &body_mac)
        {
            let _ = remove_if_not_dir(&path);
            self.remove_entry(&file_name);
            self.rejections = self.rejections.saturating_add(1);
            return None;
        }

        let seq = self.next_access();
        let size_bytes = raw.len() as u64;
        if let Some(entry) = self.entries.get_mut(&file_name) {
            entry.access_seq = seq;
            if entry.size_bytes != size_bytes {
                entry.size_bytes = size_bytes;
                self.recompute_total_bytes();
            }
        } else {
            self.entries.insert(
                file_name,
                DiskEntry {
                    size_bytes,
                    access_seq: seq,
                    artifact_mac: body_mac,
                },
            );
            self.recompute_total_bytes();
        }
        self.hits = self.hits.saturating_add(1);
        Some(body.to_vec())
    }

    pub fn put(
        &mut self,
        wasm: &[u8],
        engine_fingerprint: [u8; 32],
        artifact: &[u8],
    ) -> Result<PathBuf, CacheError> {
        if artifact.is_empty() || artifact.len() > self.limits.max_entry_bytes {
            return Err(CacheError::QuotaExceeded);
        }
        let entry_bytes = AOT_HEADER_LEN
            .checked_add(artifact.len())
            .ok_or(CacheError::QuotaExceeded)?;
        if entry_bytes > self.limits.max_total_bytes {
            return Err(CacheError::QuotaExceeded);
        }
        let wasm_hash = *blake3::hash(wasm).as_bytes();
        let artifact_len = u32::try_from(artifact.len()).map_err(|_| CacheError::QuotaExceeded)?;
        let artifact_mac = compute_envelope_mac(
            &self.mac_key,
            &wasm_hash,
            &engine_fingerprint,
            artifact_len,
            artifact,
        );
        let file_name = entry_filename(wasm_hash, engine_fingerprint);
        let final_path = self.root.join(&file_name);

        let entry_bytes_u64 = entry_bytes as u64;
        let replacing_prev = self.entries.remove(&file_name);
        if let Some(prev) = replacing_prev {
            self.total_bytes = self.total_bytes.saturating_sub(prev.size_bytes);
        }
        self.enforce_limits(true, entry_bytes_u64);

        let envelope = build_envelope(wasm_hash, engine_fingerprint, artifact, artifact_mac)?;
        let tmp_path = self.next_tmp_path();
        write_atomic_nofollow(&tmp_path, &final_path, &envelope)
            .map_err(|_| CacheError::Unavailable)?;

        let seq = self.next_access();
        self.entries.insert(
            file_name,
            DiskEntry {
                size_bytes: entry_bytes_u64,
                access_seq: seq,
                artifact_mac,
            },
        );
        self.recompute_total_bytes();
        Ok(final_path)
    }

    pub fn invalidate(&mut self, wasm: &[u8], engine_fingerprint: [u8; 32]) -> bool {
        let wasm_hash = *blake3::hash(wasm).as_bytes();
        let file_name = entry_filename(wasm_hash, engine_fingerprint);
        let path = self.root.join(&file_name);
        let removed_file = remove_if_not_dir(&path);
        let removed_entry = self.remove_entry(&file_name).is_some();
        self.rejections = self.rejections.saturating_add(1);
        removed_file || removed_entry
    }

    pub fn clear_all(&mut self) {
        let keys: Vec<String> = self.entries.keys().cloned().collect();
        for key in keys {
            let _ = remove_if_not_dir(&self.root.join(&key));
        }
        // Limpiar también artefactos huérfanos `.tmp-*` y `*.cwasm` fuera del índice en memoria,
        // respetando temporales `.tmp-<pid_vivo>-*` de otras instancias activas, sin seguir
        // enlaces simbólicos ni tocar archivos ajenos.
        let my_pid = std::process::id();
        if let Ok(read_dir) = fs::read_dir(&self.root) {
            for item in read_dir.flatten() {
                let file_name = item.file_name().to_string_lossy().into_owned();
                if file_name.starts_with(".tmp-") {
                    if let Some(pid) = parse_tmp_pid(&file_name)
                        && pid != my_pid
                        && is_pid_alive(pid)
                    {
                        continue;
                    }
                    let _ = remove_if_not_dir(&item.path());
                } else if file_name.ends_with(".cwasm") {
                    let _ = remove_if_not_dir(&item.path());
                }
            }
        }
        self.entries.clear();
        self.total_bytes = 0;
    }

    fn next_access(&mut self) -> u64 {
        self.next_seq = self.next_seq.saturating_add(1);
        self.next_seq
    }

    fn next_tmp_path(&mut self) -> PathBuf {
        self.next_tmp = self.next_tmp.saturating_add(1);
        self.root
            .join(format!(".tmp-{}-{}", std::process::id(), self.next_tmp))
    }

    fn remove_entry(&mut self, file_name: &str) -> Option<DiskEntry> {
        let removed = self.entries.remove(file_name)?;
        self.total_bytes = self.total_bytes.saturating_sub(removed.size_bytes);
        Some(removed)
    }

    fn recompute_total_bytes(&mut self) {
        self.total_bytes = self.entries.values().map(|e| e.size_bytes).sum();
    }

    fn enforce_limits(&mut self, reserving_one: bool, incoming_bytes: u64) {
        let max_entries = if reserving_one {
            self.limits.max_entries.saturating_sub(1)
        } else {
            self.limits.max_entries
        };
        let max_total = (self.limits.max_total_bytes as u64).saturating_sub(incoming_bytes);

        while self.entries.len() > max_entries || self.total_bytes > max_total {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.access_seq)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            let _ = remove_if_not_dir(&self.root.join(&oldest));
            if self.remove_entry(&oldest).is_some() {
                self.evictions = self.evictions.saturating_add(1);
            }
        }
    }

    fn scan_root(&mut self) {
        let Ok(read_dir) = fs::read_dir(&self.root) else {
            return;
        };
        let max_file_bytes = AOT_HEADER_LEN.saturating_add(self.limits.max_entry_bytes);
        for item in read_dir.flatten() {
            let path = item.path();
            let file_name = item.file_name().to_string_lossy().into_owned();
            if file_name.starts_with(".tmp-") {
                let should_remove = match parse_tmp_pid(&file_name) {
                    Some(pid) => !is_pid_alive(pid),
                    None => is_file_older_than(&path, STALE_UNKNOWN_TMP_SECS),
                };
                if should_remove {
                    let _ = remove_if_not_dir(&path);
                }
                continue;
            }
            if !file_name.ends_with(".cwasm") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                let _ = remove_if_not_dir(&path);
                self.rejections = self.rejections.saturating_add(1);
                continue;
            }
            let Ok(Some(raw)) = read_regular_nofollow(&path, max_file_bytes) else {
                let _ = remove_if_not_dir(&path);
                self.rejections = self.rejections.saturating_add(1);
                continue;
            };
            let Some((header_wasm, header_fp, _, body_mac)) = parse_envelope(&raw, &self.mac_key)
            else {
                let _ = remove_if_not_dir(&path);
                self.rejections = self.rejections.saturating_add(1);
                continue;
            };
            if entry_filename(header_wasm, header_fp) != file_name {
                let _ = remove_if_not_dir(&path);
                self.rejections = self.rejections.saturating_add(1);
                continue;
            }
            let seq = self.next_access();
            self.entries.insert(
                file_name,
                DiskEntry {
                    size_bytes: raw.len() as u64,
                    access_seq: seq,
                    artifact_mac: body_mac,
                },
            );
        }
        self.recompute_total_bytes();
    }
}

fn validate_or_create_root(root: &Path) -> Result<(), CacheError> {
    validate_or_create_private_dir(root)
}

fn validate_or_create_private_dir(dir: &Path) -> Result<(), CacheError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(CacheError::InvalidLimits);
            }
            ensure_dir_owner_and_mode(dir, &meta)?;
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|_| CacheError::Unavailable)?;
            let meta = fs::symlink_metadata(dir).map_err(|_| CacheError::Unavailable)?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(CacheError::InvalidLimits);
            }
            ensure_dir_owner_and_mode(dir, &meta)?;
            Ok(())
        }
        Err(_) => Err(CacheError::Unavailable),
    }
}

#[cfg(unix)]
fn ensure_dir_owner_and_mode(dir: &Path, meta: &fs::Metadata) -> Result<(), CacheError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let euid = unsafe { libc::geteuid() };
    if meta.uid() != euid {
        return Err(CacheError::InvalidLimits);
    }
    if (meta.mode() & 0o077) != 0 {
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_dir_owner_and_mode(_dir: &Path, _meta: &fs::Metadata) -> Result<(), CacheError> {
    Ok(())
}

fn ensure_key_outside_root(root: &Path, key_path: &Path) -> Result<(), CacheError> {
    let canon_root = fs::canonicalize(root).map_err(|_| CacheError::InvalidLimits)?;
    if let Ok(canon_key) = fs::canonicalize(key_path) {
        if canon_key.starts_with(&canon_root) {
            return Err(CacheError::InvalidLimits);
        }
        return Ok(());
    }
    if let Some(parent) = key_path.parent()
        && !parent.as_os_str().is_empty()
    {
        if let Ok(canon_parent) = fs::canonicalize(parent)
            && canon_parent.starts_with(&canon_root)
        {
            return Err(CacheError::InvalidLimits);
        }
    }
    if key_path.starts_with(root) {
        return Err(CacheError::InvalidLimits);
    }
    Ok(())
}

fn load_or_create_key(key_path: &Path) -> Result<[u8; AOT_KEY_LEN], CacheError> {
    let parent = key_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or(CacheError::InvalidLimits)?;
    validate_or_create_private_dir(parent)?;

    match fs::symlink_metadata(key_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                if !is_owned_by_current_user(&meta) {
                    return Err(CacheError::InvalidLimits);
                }
                let _ = remove_if_not_dir(key_path);
            } else if !is_owned_by_current_user(&meta) {
                return Err(CacheError::InvalidLimits);
            } else if let Ok(Some(bytes)) = read_key_file_strict(key_path) {
                return Ok(bytes);
            } else {
                // Clave corrupta o con permisos laxos propios: rotar fail-closed.
                let _ = remove_if_not_dir(key_path);
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(CacheError::Unavailable),
    }

    let mut key = [0u8; AOT_KEY_LEN];
    fill_random(&mut key)?;
    let tmp_path = parent.join(format!(".aot-key-tmp-{}", std::process::id()));
    let _ = remove_if_not_dir(&tmp_path);
    write_atomic_nofollow(&tmp_path, key_path, &key).map_err(|_| CacheError::Unavailable)?;
    Ok(key)
}

#[cfg(unix)]
fn is_owned_by_current_user(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.uid() == unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
fn is_owned_by_current_user(_meta: &fs::Metadata) -> bool {
    true
}

fn read_key_file_strict(path: &Path) -> Result<Option<[u8; AOT_KEY_LEN]>, ()> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let meta = file.metadata().map_err(|_| ())?;
    if !meta.is_file() || meta.len() != AOT_KEY_LEN as u64 {
        return Err(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1
            || meta.uid() != unsafe { libc::geteuid() }
            || (meta.mode() & 0o077) != 0
        {
            return Err(());
        }
    }
    let mut buf = [0u8; AOT_KEY_LEN];
    file.take(AOT_KEY_LEN as u64)
        .read_exact(&mut buf)
        .map_err(|_| ())?;
    Ok(Some(buf))
}

#[cfg(target_os = "linux")]
fn fill_random(out: &mut [u8]) -> Result<(), CacheError> {
    let mut filled = 0usize;
    while filled < out.len() {
        let rc =
            unsafe { libc::getrandom(out[filled..].as_mut_ptr().cast(), out.len() - filled, 0) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(CacheError::Unavailable);
        }
        filled += rc as usize;
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "linux")))]
fn fill_random(out: &mut [u8]) -> Result<(), CacheError> {
    for chunk in out.chunks_mut(256) {
        let rc = unsafe { libc::getentropy(chunk.as_mut_ptr().cast(), chunk.len()) };
        if rc != 0 {
            return Err(CacheError::Unavailable);
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn fill_random(_out: &mut [u8]) -> Result<(), CacheError> {
    Err(CacheError::Unavailable)
}

fn parse_tmp_pid(file_name: &str) -> Option<u32> {
    let rest = file_name.strip_prefix(".tmp-")?;
    let (pid_str, _seq) = rest.split_once('-')?;
    let pid: u32 = pid_str.parse().ok()?;
    (pid > 0).then_some(pid)
}

#[cfg(unix)]
fn is_pid_alive(pid: u32) -> bool {
    let Ok(pid_t) = libc::pid_t::try_from(pid) else {
        return false;
    };
    let rc = unsafe { libc::kill(pid_t, 0) };
    if rc == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(not(unix))]
fn is_pid_alive(_pid: u32) -> bool {
    false
}

fn is_file_older_than(path: &Path, secs: u64) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    std::time::SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age.as_secs() >= secs)
}

fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

fn compute_envelope_mac(
    key: &[u8; AOT_KEY_LEN],
    wasm_hash: &[u8; 32],
    engine_fingerprint: &[u8; 32],
    artifact_len: u32,
    artifact: &[u8],
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_keyed(key);
    hasher.update(AOT_HEADER_MAGIC);
    hasher.update(wasm_hash);
    hasher.update(engine_fingerprint);
    hasher.update(&artifact_len.to_le_bytes());
    hasher.update(artifact);
    *hasher.finalize().as_bytes()
}

fn entry_filename(wasm_hash: [u8; 32], engine_fingerprint: [u8; 32]) -> String {
    format!(
        "{}-{}.cwasm",
        hex(&wasm_hash),
        hex(&engine_fingerprint[..16])
    )
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

fn build_envelope(
    wasm_hash: [u8; 32],
    engine_fingerprint: [u8; 32],
    artifact: &[u8],
    artifact_mac: [u8; 32],
) -> Result<Vec<u8>, CacheError> {
    let artifact_len = u32::try_from(artifact.len()).map_err(|_| CacheError::QuotaExceeded)?;
    let mut out = Vec::with_capacity(AOT_HEADER_LEN + artifact.len());
    out.extend_from_slice(AOT_HEADER_MAGIC);
    out.extend_from_slice(&wasm_hash);
    out.extend_from_slice(&engine_fingerprint);
    out.extend_from_slice(&artifact_len.to_le_bytes());
    out.extend_from_slice(&artifact_mac);
    out.extend_from_slice(artifact);
    Ok(out)
}

fn parse_envelope<'a>(
    raw: &'a [u8],
    mac_key: &[u8; AOT_KEY_LEN],
) -> Option<([u8; 32], [u8; 32], &'a [u8], [u8; 32])> {
    if raw.len() < AOT_HEADER_LEN || &raw[0..8] != AOT_HEADER_MAGIC {
        return None;
    }
    let wasm_hash: [u8; 32] = raw[8..40].try_into().ok()?;
    let engine_fp: [u8; 32] = raw[40..72].try_into().ok()?;
    let artifact_len_u32 = u32::from_le_bytes(raw[72..76].try_into().ok()?);
    let artifact_len = artifact_len_u32 as usize;
    let expected_mac: [u8; 32] = raw[76..108].try_into().ok()?;
    let body = &raw[AOT_HEADER_LEN..];
    if artifact_len == 0 || body.len() != artifact_len {
        return None;
    }
    let actual_mac = compute_envelope_mac(mac_key, &wasm_hash, &engine_fp, artifact_len_u32, body);
    if !ct_eq_32(&actual_mac, &expected_mac) {
        return None;
    }
    Some((wasm_hash, engine_fp, body, actual_mac))
}

fn read_regular_nofollow(path: &Path, max_bytes: usize) -> Result<Option<Vec<u8>>, ()> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let meta = file.metadata().map_err(|_| ())?;
    if !meta.is_file() {
        return Err(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(());
        }
    }
    if meta.len() > max_bytes as u64 {
        return Err(());
    }
    let mut buf = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| ())?;
    if buf.len() > max_bytes {
        return Err(());
    }
    Ok(Some(buf))
}

fn write_atomic_nofollow(tmp_path: &Path, final_path: &Path, bytes: &[u8]) -> Result<(), ()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file: File = opts.open(tmp_path).map_err(|_| ())?;
    if file.write_all(bytes).is_err() || file.flush().is_err() {
        let _ = fs::remove_file(tmp_path);
        return Err(());
    }
    drop(file);
    if fs::rename(tmp_path, final_path).is_err() {
        let _ = fs::remove_file(tmp_path);
        return Err(());
    }
    Ok(())
}

fn remove_if_not_dir(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
                false
            } else {
                fs::remove_file(path).is_ok()
            }
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "wasos-aot-cache-{tag}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn aot_disk_cache_hit_miss_and_lru_eviction() {
        let root = temp_dir("lru");
        let fp = [0x11u8; 32];
        let limits = AotCacheLimits::new(2, 256, AOT_HEADER_LEN * 2 + 128).unwrap();
        let mut cache = AotDiskCache::open(&root, limits).unwrap();

        assert!(cache.get(b"m1", fp).is_none());
        assert_eq!(cache.stats().misses, 1);

        cache.put(b"m1", fp, &[1u8; 32]).unwrap();
        cache.put(b"m2", fp, &[2u8; 32]).unwrap();
        // Touch m1 so m2 becomes oldest (LRU).
        assert_eq!(cache.get(b"m1", fp).unwrap(), vec![1u8; 32]);
        assert_eq!(cache.stats().hits, 1);

        // Insert m3: m2 must be evicted, m1 preserved.
        cache.put(b"m3", fp, &[3u8; 32]).unwrap();
        assert_eq!(cache.stats().evictions, 1);
        assert_eq!(cache.stats().entries, 2);
        assert!(cache.get(b"m2", fp).is_none());
        assert_eq!(cache.get(b"m1", fp).unwrap(), vec![1u8; 32]);
        assert_eq!(cache.get(b"m3", fp).unwrap(), vec![3u8; 32]);

        // Oversized entry rejected without evicting existing entries.
        assert_eq!(
            cache.put(b"big", fp, &[9u8; 300]),
            Err(CacheError::QuotaExceeded)
        );
        assert_eq!(cache.stats().entries, 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn aot_disk_cache_clear_all_and_symlink_safety() {
        let dir = temp_dir("clear");
        let ext_dir = temp_dir("clear-ext");
        let limits = AotCacheLimits::new(16, 1024 * 1024, 2 * 1024 * 1024).unwrap();
        let fp = [0x99u8; 32];

        let mut cache = AotDiskCache::open(&dir, limits).unwrap();
        let p1 = cache.put(b"m1", fp, b"artifact-one").unwrap();
        let _p2 = cache.put(b"m2", fp, b"artifact-two").unwrap();
        assert_eq!(cache.stats().entries, 2);

        // Archivo ajeno no debe borrarse al purgar la caché AOT.
        let keep_file = dir.join("notes.txt");
        fs::write(&keep_file, b"keep-me").unwrap();

        // Huérfanos fuera del índice en memoria (`.tmp-*` y `*.cwasm`) sí deben limpiarse.
        let orphan_tmp = dir.join(".tmp-orphan");
        let orphan_cwasm = dir.join("orphan.cwasm");
        fs::write(&orphan_tmp, b"stale-tmp").unwrap();
        fs::write(&orphan_cwasm, b"stale-cwasm").unwrap();

        // Symlink adversarial fuera del directorio no debe afectar el destino externo.
        let external_file = ext_dir.join("secret.txt");
        fs::write(&external_file, b"do-not-touch").unwrap();
        #[cfg(unix)]
        {
            let link_path = dir.join("evil.cwasm");
            let _ = std::os::unix::fs::symlink(&external_file, &link_path);
        }

        cache.clear_all();
        assert_eq!(cache.stats().entries, 0);
        assert_eq!(cache.stats().total_bytes, 0);
        assert!(!p1.exists());
        assert!(!orphan_tmp.exists());
        assert!(!orphan_cwasm.exists());
        assert!(cache.get(b"m1", fp).is_none());
        assert!(cache.get(b"m2", fp).is_none());
        assert_eq!(fs::read(&keep_file).unwrap(), b"keep-me");
        assert_eq!(fs::read(&external_file).unwrap(), b"do-not-touch");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&ext_dir);
    }

    #[test]
    fn aot_disk_cache_tamper_mismatch_and_symlink_attack() {
        let root = temp_dir("tamper");
        let fp1 = [0x22u8; 32];
        let fp2 = [0x33u8; 32];
        let mut cache = AotDiskCache::open(&root, AotCacheLimits::default()).unwrap();
        let path = cache.put(b"mod", fp1, b"compiled-artifact").unwrap();

        // Fingerprint mismatch does not hit fp1.
        assert!(cache.get(b"mod", fp2).is_none());

        // Flip a byte in the body on disk.
        let mut raw = fs::read(&path).unwrap();
        raw[AOT_HEADER_LEN] ^= 0xAA;
        fs::write(&path, &raw).unwrap();
        assert!(cache.get(b"mod", fp1).is_none());
        assert!(cache.stats().rejections >= 1);
        assert!(!path.exists());

        #[cfg(unix)]
        {
            let sentinel = root
                .parent()
                .unwrap()
                .join(format!("wasos-aot-sentinel-{}.txt", std::process::id()));
            fs::write(&sentinel, b"secret-sentinel").unwrap();
            let target_path = cache.artifact_path(b"mod", fp1);
            std::os::unix::fs::symlink(&sentinel, &target_path).unwrap();
            assert!(cache.get(b"mod", fp1).is_none());
            assert_eq!(fs::read(&sentinel).unwrap(), b"secret-sentinel");
            let _ = fs::remove_file(&sentinel);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn aot_disk_cache_reopen_rejects_swapped_artifact_attack() {
        let root = temp_dir("swap-root");
        let state = temp_dir("swap-state");
        let key_path = state.join("aot.key");
        let fp = [0x44u8; 32];
        let w1 = b"wasm-good-app";
        let w2 = b"wasm-other-app";

        let mut cache =
            AotDiskCache::open_with_key_path(&root, &key_path, AotCacheLimits::default()).unwrap();
        let p1 = cache.put(w1, fp, b"compiled-good-body").unwrap();
        let _p2 = cache.put(w2, fp, b"compiled-other-body").unwrap();
        assert_eq!(cache.get(w1, fp).unwrap(), b"compiled-good-body");
        drop(cache);

        // Ataque: reescribir el archivo de w1 con una cabecera autoconsistente (hash sin clave)
        // apuntando al cuerpo compilado de w2.
        let evil_body = b"compiled-other-body";
        let w1_hash = *blake3::hash(w1).as_bytes();
        let evil_hash = *blake3::hash(evil_body).as_bytes();
        let mut forged = Vec::with_capacity(AOT_HEADER_LEN + evil_body.len());
        forged.extend_from_slice(AOT_HEADER_MAGIC);
        forged.extend_from_slice(&w1_hash);
        forged.extend_from_slice(&fp);
        forged.extend_from_slice(&(evil_body.len() as u32).to_le_bytes());
        forged.extend_from_slice(&evil_hash);
        forged.extend_from_slice(evil_body);
        fs::write(&p1, &forged).unwrap();

        let mut reopened =
            AotDiskCache::open_with_key_path(&root, &key_path, AotCacheLimits::default()).unwrap();
        assert!(
            reopened.get(w1, fp).is_none(),
            "el artefacto sustituido sin MAC válido no debe aceptarse al reiniciar"
        );
        assert!(reopened.stats().rejections >= 1);
        assert!(!p1.exists());
        // El artefacto legítimo de w2 sí debe seguir disponible tras reiniciar.
        assert_eq!(reopened.get(w2, fp).unwrap(), b"compiled-other-body");

        // Rechazar si la clave está dentro del propio directorio de caché.
        let bad_key = root.join("aot.key");
        assert_eq!(
            AotDiskCache::open_with_key_path(&root, &bad_key, AotCacheLimits::default()).err(),
            Some(CacheError::InvalidLimits)
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn aot_disk_cache_scan_preserves_live_tmp_and_foreign_symlink() {
        let root = temp_dir("scan-root");
        let ext = temp_dir("scan-ext");
        let live_tmp = root.join(format!(".tmp-{}-999", std::process::id()));
        fs::write(&live_tmp, b"in-flight-write").unwrap();
        // PID sintético inexistente (muy alto) para simular temporal huérfano de proceso muerto.
        let dead_tmp = root.join(".tmp-4194300-1");
        fs::write(&dead_tmp, b"dead-process-tmp").unwrap();

        let ext_target = ext.join("target.txt");
        fs::write(&ext_target, b"keep-target").unwrap();
        #[cfg(unix)]
        let foreign_link = {
            let link = root.join("foreign.link");
            std::os::unix::fs::symlink(&ext_target, &link).unwrap();
            link
        };
        #[cfg(unix)]
        let cwasm_link = {
            let link = root.join("evil.cwasm");
            std::os::unix::fs::symlink(&ext_target, &link).unwrap();
            link
        };

        let _cache = AotDiskCache::open(&root, AotCacheLimits::default()).unwrap();
        assert!(
            live_tmp.exists(),
            "scan_root no debe borrar el temporal .tmp-<pid_vivo>-* de otro proceso activo"
        );
        assert!(
            !dead_tmp.exists(),
            "scan_root sí debe limpiar el temporal .tmp-<pid_muerto>-*"
        );
        #[cfg(unix)]
        {
            assert!(
                fs::symlink_metadata(&foreign_link).is_ok(),
                "scan_root no debe borrar symlinks con nombres ajenos a *.cwasm"
            );
            assert!(
                fs::symlink_metadata(&cwasm_link).is_err(),
                "scan_root sí debe rechazar/retirar symlinks *.cwasm"
            );
            assert_eq!(fs::read(&ext_target).unwrap(), b"keep-target");
        }

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&ext);
    }
}
