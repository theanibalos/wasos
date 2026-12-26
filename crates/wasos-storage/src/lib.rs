//! Servicio opcional de almacenamiento clave-valor persistente aislado por `VerifiedOrigin`.

mod hash;
#[cfg(unix)]
mod unix_fs;

use hash::sha256_hex;
use std::collections::BTreeMap;
#[cfg(not(unix))]
use std::fs::{self, File, OpenOptions};
use std::io::Read;
#[cfg(not(unix))]
use std::io::Write;
#[cfg(unix)]
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use wasos_protocol::{
    Provider, STORAGE_KEY_MAX_BYTES, StorageBridge, StorageError, StorageKey, StorageLimits,
    StorageStats, VerifiedOrigin,
};

pub const STORAGE_PROVIDER_ID: u64 = 19;

const RECORD_MAGIC: &[u8; 4] = b"WST1";
const RECORD_HEADER_BYTES: usize = 4 + 2 + 4;
const RECORD_EXT: &str = ".wst";
const TEMP_EXT: &str = ".wst.tmp";

#[derive(Default)]
struct OriginMeta {
    keys: BTreeMap<String, u64>,
    bytes: u64,
}

/// Servicio de almacenamiento aislado por `VerifiedOrigin` con cuotas estrictas.
///
/// En modo por defecto opera en memoria (sin efectos en disco). Con [`StorageService::open_dir`]
/// persiste cada entrada en `<root>/<sha256(origin)>/<sha256(key)>.wst` con escritura atómica.
pub struct StorageService {
    limits: StorageLimits,
    root: Option<PathBuf>,
    #[cfg(unix)]
    root_fd: Option<OwnedFd>,
    origins: BTreeMap<String, OriginMeta>,
    mem_values: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    total_bytes: u64,
    total_keys: usize,
}

impl Default for StorageService {
    fn default() -> Self {
        Self::with_limits(StorageLimits::default()).expect("StorageLimits::default debe ser válido")
    }
}

impl Provider for StorageService {
    fn id(&self) -> u64 {
        STORAGE_PROVIDER_ID
    }
}

impl StorageService {
    pub fn with_limits(limits: StorageLimits) -> Result<Self, StorageError> {
        StorageLimits::new(
            limits.max_origins,
            limits.max_keys_per_origin,
            limits.max_value_bytes,
            limits.max_origin_bytes,
            limits.max_total_bytes,
        )?;
        Ok(Self {
            limits,
            root: None,
            #[cfg(unix)]
            root_fd: None,
            origins: BTreeMap::new(),
            mem_values: BTreeMap::new(),
            total_bytes: 0,
            total_keys: 0,
        })
    }

    pub fn open_dir(root: impl AsRef<Path>, limits: StorageLimits) -> Result<Self, StorageError> {
        let mut service = Self::with_limits(limits)?;
        let root_path = root.as_ref().to_path_buf();
        #[cfg(unix)]
        {
            let fd = unix_fs::open_root_dir(&root_path)?;
            service.root_fd = Some(fd);
        }
        #[cfg(not(unix))]
        {
            ensure_real_dir(&root_path, true)?;
        }
        service.root = Some(root_path);
        service.scan_disk()?;
        Ok(service)
    }

    pub fn limits(&self) -> StorageLimits {
        self.limits
    }

    pub fn stats(&self) -> StorageStats {
        StorageStats {
            active_origins: self.origins.len(),
            total_keys: self.total_keys,
            total_bytes: self.total_bytes,
            persistent: self.root.is_some(),
        }
    }

    /// Libera el estado en memoria sin borrar archivos persistidos en disco.
    pub fn clear_runtime(&mut self) {
        if self.root.is_none() {
            self.origins.clear();
            self.mem_values.clear();
            self.total_bytes = 0;
            self.total_keys = 0;
        }
    }

    /// Borra explícitamente todos los orígenes almacenados (en memoria y en disco).
    pub fn wipe_all(&mut self) -> Result<(), StorageError> {
        #[cfg(unix)]
        if let Some(root_fd) = &self.root_fd {
            for name in unix_fs::read_dir_names(root_fd)? {
                let Some(st) = unix_fs::fstatat_nofollow(root_fd, &name)? else {
                    continue;
                };
                let ftype = st.st_mode & libc::S_IFMT;
                if ftype == libc::S_IFLNK {
                    return Err(StorageError::SymlinkDenied);
                }
                if ftype == libc::S_IFDIR {
                    unix_fs::remove_origin_dir_checked(root_fd, &name)?;
                } else if ftype == libc::S_IFREG {
                    if st.st_nlink > 1 {
                        return Err(StorageError::SymlinkDenied);
                    }
                    unix_fs::unlink_file_at(root_fd, &name)?;
                } else {
                    return Err(StorageError::CorruptedState);
                }
            }
        }
        #[cfg(not(unix))]
        if let Some(root) = &self.root {
            ensure_real_dir(root, false)?;
            for entry in fs::read_dir(root).map_err(|_| StorageError::IoError)? {
                let entry = entry.map_err(|_| StorageError::IoError)?;
                let path = entry.path();
                let meta = fs::symlink_metadata(&path).map_err(|_| StorageError::IoError)?;
                if meta.file_type().is_symlink() {
                    return Err(StorageError::SymlinkDenied);
                }
                if meta.is_dir() {
                    remove_dir_checked(&path)?;
                } else {
                    fs::remove_file(&path).map_err(|_| StorageError::IoError)?;
                }
            }
        }
        self.origins.clear();
        self.mem_values.clear();
        self.total_bytes = 0;
        self.total_keys = 0;
        Ok(())
    }

    fn scan_disk(&mut self) -> Result<(), StorageError> {
        #[cfg(unix)]
        {
            let Some(root_fd) = &self.root_fd else {
                return Ok(());
            };
            for origin_hash in unix_fs::read_dir_names(root_fd)? {
                let Some(st) = unix_fs::fstatat_nofollow(root_fd, &origin_hash)? else {
                    continue;
                };
                let ftype = st.st_mode & libc::S_IFMT;
                if ftype == libc::S_IFLNK {
                    return Err(StorageError::SymlinkDenied);
                }
                if ftype != libc::S_IFDIR {
                    return Err(StorageError::CorruptedState);
                }
                if !is_sha256_hex(&origin_hash) {
                    return Err(StorageError::CorruptedState);
                }
                let Some(origin_fd) = unix_fs::open_origin_dir(root_fd, &origin_hash, false)?
                else {
                    continue;
                };

                let mut origin_meta = OriginMeta::default();
                for fname in unix_fs::read_dir_names(&origin_fd)? {
                    let Some(fst) = unix_fs::fstatat_nofollow(&origin_fd, &fname)? else {
                        continue;
                    };
                    let ent_type = fst.st_mode & libc::S_IFMT;
                    if ent_type == libc::S_IFLNK {
                        return Err(StorageError::SymlinkDenied);
                    }
                    if ent_type != libc::S_IFREG {
                        return Err(StorageError::CorruptedState);
                    }
                    if fst.st_nlink > 1 {
                        return Err(StorageError::SymlinkDenied);
                    }
                    if fname.ends_with(TEMP_EXT) {
                        let _ = unix_fs::unlink_file_at(&origin_fd, &fname);
                        continue;
                    }
                    let stem = fname
                        .strip_suffix(RECORD_EXT)
                        .filter(|s| is_sha256_hex(s))
                        .ok_or(StorageError::CorruptedState)?;

                    let (mut file, file_len) = unix_fs::open_regular_nofollow(&origin_fd, &fname)?;
                    let (key, val_len) =
                        read_record_header_from_file(&mut file, file_len, self.limits)?;
                    if sha256_hex(key.as_bytes()) != stem {
                        return Err(StorageError::CorruptedState);
                    }
                    if origin_meta.keys.contains_key(&key) {
                        return Err(StorageError::CorruptedState);
                    }
                    let next_keys = origin_meta
                        .keys
                        .len()
                        .checked_add(1)
                        .ok_or(StorageError::KeyLimitReached)?;
                    if next_keys > self.limits.max_keys_per_origin {
                        return Err(StorageError::KeyLimitReached);
                    }
                    let next_origin_bytes = origin_meta
                        .bytes
                        .checked_add(val_len)
                        .ok_or(StorageError::QuotaExceeded)?;
                    if next_origin_bytes > self.limits.max_origin_bytes {
                        return Err(StorageError::QuotaExceeded);
                    }
                    let next_total_bytes = self
                        .total_bytes
                        .checked_add(val_len)
                        .ok_or(StorageError::QuotaExceeded)?;
                    if next_total_bytes > self.limits.max_total_bytes {
                        return Err(StorageError::QuotaExceeded);
                    }
                    origin_meta.keys.insert(key, val_len);
                    origin_meta.bytes = next_origin_bytes;
                    self.total_bytes = next_total_bytes;
                    self.total_keys = self
                        .total_keys
                        .checked_add(1)
                        .ok_or(StorageError::QuotaExceeded)?;
                }

                drop(origin_fd);
                if !origin_meta.keys.is_empty() {
                    if self.origins.len() >= self.limits.max_origins {
                        return Err(StorageError::OriginLimitReached);
                    }
                    self.origins.insert(origin_hash, origin_meta);
                } else {
                    let _ = unix_fs::unlink_dir_at(root_fd, &origin_hash);
                }
            }
            return Ok(());
        }

        #[cfg(not(unix))]
        {
            let Some(root) = self.root.clone() else {
                return Ok(());
            };
            ensure_real_dir(&root, false)?;

            for origin_entry in fs::read_dir(&root).map_err(|_| StorageError::IoError)? {
                let origin_entry = origin_entry.map_err(|_| StorageError::IoError)?;
                let origin_path = origin_entry.path();
                let meta = fs::symlink_metadata(&origin_path).map_err(|_| StorageError::IoError)?;
                if meta.file_type().is_symlink() {
                    return Err(StorageError::SymlinkDenied);
                }
                if !meta.is_dir() {
                    return Err(StorageError::CorruptedState);
                }
                let origin_name = origin_entry.file_name();
                let origin_hash = origin_name
                    .to_str()
                    .filter(|s| is_sha256_hex(s))
                    .ok_or(StorageError::CorruptedState)?
                    .to_owned();

                let mut origin_meta = OriginMeta::default();
                for file_entry in fs::read_dir(&origin_path).map_err(|_| StorageError::IoError)? {
                    let file_entry = file_entry.map_err(|_| StorageError::IoError)?;
                    let file_path = file_entry.path();
                    let fmeta =
                        fs::symlink_metadata(&file_path).map_err(|_| StorageError::IoError)?;
                    if fmeta.file_type().is_symlink() {
                        return Err(StorageError::SymlinkDenied);
                    }
                    if !fmeta.is_file() {
                        return Err(StorageError::CorruptedState);
                    }
                    let fname = file_entry
                        .file_name()
                        .into_string()
                        .map_err(|_| StorageError::CorruptedState)?;
                    if fname.ends_with(TEMP_EXT) {
                        let _ = fs::remove_file(&file_path);
                        continue;
                    }
                    let stem = fname
                        .strip_suffix(RECORD_EXT)
                        .filter(|s| is_sha256_hex(s))
                        .ok_or(StorageError::CorruptedState)?;

                    let mut file = File::open(&file_path).map_err(|_| StorageError::IoError)?;
                    let (key, val_len) =
                        read_record_header_from_file(&mut file, fmeta.len(), self.limits)?;
                    if sha256_hex(key.as_bytes()) != stem {
                        return Err(StorageError::CorruptedState);
                    }
                    if origin_meta.keys.contains_key(&key) {
                        return Err(StorageError::CorruptedState);
                    }
                    let next_keys = origin_meta
                        .keys
                        .len()
                        .checked_add(1)
                        .ok_or(StorageError::KeyLimitReached)?;
                    if next_keys > self.limits.max_keys_per_origin {
                        return Err(StorageError::KeyLimitReached);
                    }
                    let next_origin_bytes = origin_meta
                        .bytes
                        .checked_add(val_len)
                        .ok_or(StorageError::QuotaExceeded)?;
                    if next_origin_bytes > self.limits.max_origin_bytes {
                        return Err(StorageError::QuotaExceeded);
                    }
                    let next_total_bytes = self
                        .total_bytes
                        .checked_add(val_len)
                        .ok_or(StorageError::QuotaExceeded)?;
                    if next_total_bytes > self.limits.max_total_bytes {
                        return Err(StorageError::QuotaExceeded);
                    }
                    origin_meta.keys.insert(key, val_len);
                    origin_meta.bytes = next_origin_bytes;
                    self.total_bytes = next_total_bytes;
                    self.total_keys = self
                        .total_keys
                        .checked_add(1)
                        .ok_or(StorageError::QuotaExceeded)?;
                }

                if !origin_meta.keys.is_empty() {
                    if self.origins.len() >= self.limits.max_origins {
                        return Err(StorageError::OriginLimitReached);
                    }
                    self.origins.insert(origin_hash, origin_meta);
                } else {
                    let _ = fs::remove_dir(&origin_path);
                }
            }
            Ok(())
        }
    }

    fn origin_id(origin: &VerifiedOrigin) -> String {
        sha256_hex(origin.as_str().as_bytes())
    }

    #[cfg(not(unix))]
    fn record_path(&self, origin_id: &str, key_hash: &str) -> Option<PathBuf> {
        self.root
            .as_ref()
            .map(|r| r.join(origin_id).join(format!("{key_hash}{RECORD_EXT}")))
    }

    #[cfg(not(unix))]
    fn temp_path(&self, origin_id: &str, key_hash: &str) -> Option<PathBuf> {
        self.root
            .as_ref()
            .map(|r| r.join(origin_id).join(format!("{key_hash}{TEMP_EXT}")))
    }
}

impl StorageBridge for StorageService {
    fn get(&self, origin: &VerifiedOrigin, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let key = StorageKey::new(key)?;
        let origin_id = Self::origin_id(origin);
        let Some(meta) = self.origins.get(&origin_id) else {
            return Ok(None);
        };
        if !meta.keys.contains_key(key.as_str()) {
            return Ok(None);
        }

        if self.root.is_some() {
            let key_hash = sha256_hex(key.as_str().as_bytes());
            #[cfg(unix)]
            let (stored_key, value) = {
                let root_fd = self.root_fd.as_ref().ok_or(StorageError::IoError)?;
                let origin_fd = unix_fs::open_origin_dir(root_fd, &origin_id, false)?
                    .ok_or(StorageError::CorruptedState)?;
                let dst_name = format!("{key_hash}{RECORD_EXT}");
                let (mut file, file_len) = unix_fs::open_regular_nofollow(&origin_fd, &dst_name)?;
                read_record_full_from_file(&mut file, file_len, self.limits)?
            };
            #[cfg(not(unix))]
            let (stored_key, value) = {
                let path = self.record_path(&origin_id, &key_hash).unwrap();
                read_record_full(&path, self.limits)?
            };
            if stored_key != key.as_str() {
                return Err(StorageError::CorruptedState);
            }
            Ok(Some(value))
        } else {
            Ok(self
                .mem_values
                .get(&origin_id)
                .and_then(|map| map.get(key.as_str()))
                .cloned())
        }
    }

    fn set(
        &mut self,
        origin: &VerifiedOrigin,
        key: &str,
        value: &[u8],
    ) -> Result<(), StorageError> {
        let key = StorageKey::new(key)?;
        if value.len() > self.limits.max_value_bytes {
            return Err(StorageError::ValueTooLarge);
        }
        let new_len = value.len() as u64;
        let origin_id = Self::origin_id(origin);

        let origin_exists = self.origins.contains_key(&origin_id);
        if !origin_exists && self.origins.len() >= self.limits.max_origins {
            return Err(StorageError::OriginLimitReached);
        }

        let (old_len, cur_keys, cur_origin_bytes) = match self.origins.get(&origin_id) {
            Some(meta) => (
                meta.keys.get(key.as_str()).copied(),
                meta.keys.len(),
                meta.bytes,
            ),
            None => (None, 0, 0),
        };

        if old_len.is_none() && cur_keys >= self.limits.max_keys_per_origin {
            return Err(StorageError::KeyLimitReached);
        }

        let prev = old_len.unwrap_or(0);
        let next_origin_bytes = cur_origin_bytes
            .checked_sub(prev)
            .and_then(|b| b.checked_add(new_len))
            .ok_or(StorageError::QuotaExceeded)?;
        if next_origin_bytes > self.limits.max_origin_bytes {
            return Err(StorageError::QuotaExceeded);
        }

        let next_total_bytes = self
            .total_bytes
            .checked_sub(prev)
            .and_then(|b| b.checked_add(new_len))
            .ok_or(StorageError::QuotaExceeded)?;
        if next_total_bytes > self.limits.max_total_bytes {
            return Err(StorageError::QuotaExceeded);
        }

        #[cfg(unix)]
        if let Some(root_fd) = &self.root_fd {
            let origin_fd = unix_fs::open_origin_dir(root_fd, &origin_id, true)?
                .ok_or(StorageError::IoError)?;
            let key_hash = sha256_hex(key.as_str().as_bytes());
            let dst_name = format!("{key_hash}{RECORD_EXT}");
            let tmp_name = format!("{key_hash}{TEMP_EXT}");
            unix_fs::write_record_atomic_at(
                &origin_fd,
                &tmp_name,
                &dst_name,
                RECORD_MAGIC,
                key.as_str(),
                value,
            )?;
        } else {
            self.mem_values
                .entry(origin_id.clone())
                .or_default()
                .insert(key.as_str().to_owned(), value.to_vec());
        }
        #[cfg(not(unix))]
        if let Some(root) = &self.root {
            ensure_real_dir(root, false)?;
            let origin_dir = root.join(&origin_id);
            ensure_real_dir(&origin_dir, true)?;
            let key_hash = sha256_hex(key.as_str().as_bytes());
            let dst = self.record_path(&origin_id, &key_hash).unwrap();
            let tmp = self.temp_path(&origin_id, &key_hash).unwrap();
            reject_if_symlink(&dst)?;
            reject_if_symlink(&tmp)?;
            if tmp.exists() {
                fs::remove_file(&tmp).map_err(|_| StorageError::IoError)?;
            }
            write_record_atomic(&tmp, &dst, key.as_str(), value)?;
        } else {
            self.mem_values
                .entry(origin_id.clone())
                .or_default()
                .insert(key.as_str().to_owned(), value.to_vec());
        }

        let meta = self.origins.entry(origin_id).or_default();
        if old_len.is_none() {
            self.total_keys += 1;
        }
        meta.keys.insert(key.as_str().to_owned(), new_len);
        meta.bytes = next_origin_bytes;
        self.total_bytes = next_total_bytes;
        Ok(())
    }

    fn delete(&mut self, origin: &VerifiedOrigin, key: &str) -> Result<bool, StorageError> {
        let key = StorageKey::new(key)?;
        let origin_id = Self::origin_id(origin);
        let Some(meta) = self.origins.get(&origin_id) else {
            return Ok(false);
        };
        let Some(&old_len) = meta.keys.get(key.as_str()) else {
            return Ok(false);
        };

        #[cfg(unix)]
        if let Some(root_fd) = &self.root_fd {
            let origin_fd = unix_fs::open_origin_dir(root_fd, &origin_id, false)?
                .ok_or(StorageError::CorruptedState)?;
            let key_hash = sha256_hex(key.as_str().as_bytes());
            let dst_name = format!("{key_hash}{RECORD_EXT}");
            if unix_fs::check_target_safe_or_absent(&origin_fd, &dst_name)? {
                unix_fs::unlink_file_at(&origin_fd, &dst_name)?;
            }
        } else if let Some(map) = self.mem_values.get_mut(&origin_id) {
            map.remove(key.as_str());
        }
        #[cfg(not(unix))]
        if let Some(root) = &self.root {
            let origin_dir = root.join(&origin_id);
            ensure_real_dir(&origin_dir, false)?;
            let key_hash = sha256_hex(key.as_str().as_bytes());
            let path = self.record_path(&origin_id, &key_hash).unwrap();
            reject_if_symlink(&path)?;
            if path.exists() {
                fs::remove_file(&path).map_err(|_| StorageError::IoError)?;
            }
        } else if let Some(map) = self.mem_values.get_mut(&origin_id) {
            map.remove(key.as_str());
        }

        let meta = self.origins.get_mut(&origin_id).unwrap();
        meta.keys.remove(key.as_str());
        meta.bytes = meta.bytes.saturating_sub(old_len);
        self.total_bytes = self.total_bytes.saturating_sub(old_len);
        self.total_keys = self.total_keys.saturating_sub(1);

        if meta.keys.is_empty() {
            self.origins.remove(&origin_id);
            self.mem_values.remove(&origin_id);
            #[cfg(unix)]
            if let Some(root_fd) = &self.root_fd {
                let _ = unix_fs::unlink_dir_at(root_fd, &origin_id);
            }
            #[cfg(not(unix))]
            if let Some(root) = &self.root {
                let _ = fs::remove_dir(root.join(&origin_id));
            }
        }
        Ok(true)
    }

    fn list_keys(&self, origin: &VerifiedOrigin) -> Result<Vec<String>, StorageError> {
        let origin_id = Self::origin_id(origin);
        Ok(self
            .origins
            .get(&origin_id)
            .map(|m| m.keys.keys().cloned().collect())
            .unwrap_or_default())
    }

    fn clear_origin(&mut self, origin: &VerifiedOrigin) -> Result<(), StorageError> {
        let origin_id = Self::origin_id(origin);
        #[cfg(unix)]
        if let Some(root_fd) = &self.root_fd {
            unix_fs::remove_origin_dir_checked(root_fd, &origin_id)?;
        }
        #[cfg(not(unix))]
        if let Some(root) = &self.root {
            let origin_dir = root.join(&origin_id);
            if let Ok(meta) = fs::symlink_metadata(&origin_dir) {
                if meta.file_type().is_symlink() {
                    return Err(StorageError::SymlinkDenied);
                }
                if meta.is_dir() {
                    remove_dir_checked(&origin_dir)?;
                } else {
                    return Err(StorageError::CorruptedState);
                }
            }
        }
        if let Some(meta) = self.origins.remove(&origin_id) {
            self.total_bytes = self.total_bytes.saturating_sub(meta.bytes);
            self.total_keys = self.total_keys.saturating_sub(meta.keys.len());
        }
        self.mem_values.remove(&origin_id);
        Ok(())
    }

    fn origin_bytes(&self, origin: &VerifiedOrigin) -> Result<u64, StorageError> {
        let origin_id = Self::origin_id(origin);
        Ok(self.origins.get(&origin_id).map_or(0, |m| m.bytes))
    }
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(not(unix))]
fn reject_if_symlink(path: &Path) -> Result<(), StorageError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(StorageError::SymlinkDenied),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(StorageError::IoError),
    }
}

#[cfg(not(unix))]
fn ensure_real_dir(path: &Path, create: bool) -> Result<(), StorageError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(StorageError::SymlinkDenied);
            }
            if !meta.is_dir() {
                return Err(StorageError::CorruptedState);
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && create => {
            fs::create_dir_all(path).map_err(|_| StorageError::IoError)
        }
        Err(_) => Err(StorageError::IoError),
    }
}

#[cfg(not(unix))]
fn remove_dir_checked(dir: &Path) -> Result<(), StorageError> {
    for entry in fs::read_dir(dir).map_err(|_| StorageError::IoError)? {
        let entry = entry.map_err(|_| StorageError::IoError)?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|_| StorageError::IoError)?;
        if meta.file_type().is_symlink() {
            return Err(StorageError::SymlinkDenied);
        }
        if meta.is_file() {
            fs::remove_file(&path).map_err(|_| StorageError::IoError)?;
        } else {
            return Err(StorageError::CorruptedState);
        }
    }
    fs::remove_dir(dir).map_err(|_| StorageError::IoError)
}

#[cfg(not(unix))]
fn write_record_atomic(
    tmp: &Path,
    dst: &Path,
    key: &str,
    value: &[u8],
) -> Result<(), StorageError> {
    let key_bytes = key.as_bytes();
    let key_len = u16::try_from(key_bytes.len()).map_err(|_| StorageError::InvalidKey)?;
    let val_len = u32::try_from(value.len()).map_err(|_| StorageError::ValueTooLarge)?;

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .map_err(|_| StorageError::IoError)?;

    let write_res = (|| -> std::io::Result<()> {
        file.write_all(RECORD_MAGIC)?;
        file.write_all(&key_len.to_le_bytes())?;
        file.write_all(&val_len.to_le_bytes())?;
        file.write_all(key_bytes)?;
        file.write_all(value)?;
        file.sync_all()
    })();

    drop(file);
    if write_res.is_err() {
        let _ = fs::remove_file(tmp);
        return Err(StorageError::IoError);
    }

    if fs::rename(tmp, dst).is_err() {
        let _ = fs::remove_file(tmp);
        return Err(StorageError::IoError);
    }
    Ok(())
}

fn parse_header(
    header: &[u8; RECORD_HEADER_BYTES],
    limits: StorageLimits,
) -> Result<(usize, usize), StorageError> {
    if &header[0..4] != RECORD_MAGIC {
        return Err(StorageError::CorruptedState);
    }
    let key_len = u16::from_le_bytes([header[4], header[5]]) as usize;
    let val_len = u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
    if key_len == 0 || key_len > STORAGE_KEY_MAX_BYTES {
        return Err(StorageError::CorruptedState);
    }
    if val_len > limits.max_value_bytes {
        return Err(StorageError::ValueTooLarge);
    }
    Ok((key_len, val_len))
}

fn read_record_header_from_file(
    file: &mut impl Read,
    file_len: u64,
    limits: StorageLimits,
) -> Result<(String, u64), StorageError> {
    if file_len < RECORD_HEADER_BYTES as u64 {
        return Err(StorageError::CorruptedState);
    }
    let mut header = [0u8; RECORD_HEADER_BYTES];
    file.read_exact(&mut header)
        .map_err(|_| StorageError::CorruptedState)?;
    let (key_len, val_len) = parse_header(&header, limits)?;
    let expected_len = (RECORD_HEADER_BYTES as u64)
        .checked_add(key_len as u64)
        .and_then(|n| n.checked_add(val_len as u64))
        .ok_or(StorageError::CorruptedState)?;
    if file_len != expected_len {
        return Err(StorageError::CorruptedState);
    }
    let mut key_buf = vec![0u8; key_len];
    file.read_exact(&mut key_buf)
        .map_err(|_| StorageError::CorruptedState)?;
    let key_str = std::str::from_utf8(&key_buf).map_err(|_| StorageError::CorruptedState)?;
    let valid_key = StorageKey::new(key_str).map_err(|_| StorageError::CorruptedState)?;
    Ok((valid_key.as_str().to_owned(), val_len as u64))
}

#[cfg(unix)]
fn read_record_full_from_file(
    file: &mut impl Read,
    file_len: u64,
    limits: StorageLimits,
) -> Result<(String, Vec<u8>), StorageError> {
    if file_len < RECORD_HEADER_BYTES as u64 {
        return Err(StorageError::CorruptedState);
    }
    let mut header = [0u8; RECORD_HEADER_BYTES];
    file.read_exact(&mut header)
        .map_err(|_| StorageError::CorruptedState)?;
    let (key_len, val_len) = parse_header(&header, limits)?;
    let expected_len = (RECORD_HEADER_BYTES as u64)
        .checked_add(key_len as u64)
        .and_then(|n| n.checked_add(val_len as u64))
        .ok_or(StorageError::CorruptedState)?;
    if file_len != expected_len {
        return Err(StorageError::CorruptedState);
    }
    let mut key_buf = vec![0u8; key_len];
    file.read_exact(&mut key_buf)
        .map_err(|_| StorageError::CorruptedState)?;
    let key_str = std::str::from_utf8(&key_buf).map_err(|_| StorageError::CorruptedState)?;
    let valid_key = StorageKey::new(key_str).map_err(|_| StorageError::CorruptedState)?;
    let mut value = vec![0u8; val_len];
    file.read_exact(&mut value)
        .map_err(|_| StorageError::CorruptedState)?;
    Ok((valid_key.as_str().to_owned(), value))
}

#[cfg(not(unix))]
fn read_record_full(path: &Path, limits: StorageLimits) -> Result<(String, Vec<u8>), StorageError> {
    let meta = fs::symlink_metadata(path).map_err(|_| StorageError::IoError)?;
    if meta.file_type().is_symlink() {
        return Err(StorageError::SymlinkDenied);
    }
    if !meta.is_file() {
        return Err(StorageError::CorruptedState);
    }
    let file_len = meta.len();
    if file_len < RECORD_HEADER_BYTES as u64 {
        return Err(StorageError::CorruptedState);
    }
    let mut file = File::open(path).map_err(|_| StorageError::IoError)?;
    let mut header = [0u8; RECORD_HEADER_BYTES];
    file.read_exact(&mut header)
        .map_err(|_| StorageError::CorruptedState)?;
    let (key_len, val_len) = parse_header(&header, limits)?;
    let expected_len = (RECORD_HEADER_BYTES as u64)
        .checked_add(key_len as u64)
        .and_then(|n| n.checked_add(val_len as u64))
        .ok_or(StorageError::CorruptedState)?;
    if file_len != expected_len {
        return Err(StorageError::CorruptedState);
    }
    let mut key_buf = vec![0u8; key_len];
    file.read_exact(&mut key_buf)
        .map_err(|_| StorageError::CorruptedState)?;
    let key_str = std::str::from_utf8(&key_buf).map_err(|_| StorageError::CorruptedState)?;
    let valid_key = StorageKey::new(key_str).map_err(|_| StorageError::CorruptedState)?;
    let mut value = vec![0u8; val_len];
    file.read_exact(&mut value)
        .map_err(|_| StorageError::CorruptedState)?;
    Ok((valid_key.as_str().to_owned(), value))
}
