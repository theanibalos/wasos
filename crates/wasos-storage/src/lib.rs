//! Servicio opcional de almacenamiento clave-valor persistente aislado por `VerifiedOrigin`.

mod hash;

use hash::sha256_hex;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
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
            origins: BTreeMap::new(),
            mem_values: BTreeMap::new(),
            total_bytes: 0,
            total_keys: 0,
        })
    }

    pub fn open_dir(root: impl AsRef<Path>, limits: StorageLimits) -> Result<Self, StorageError> {
        let mut service = Self::with_limits(limits)?;
        let root_path = root.as_ref().to_path_buf();
        ensure_real_dir(&root_path, true)?;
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
                let fmeta = fs::symlink_metadata(&file_path).map_err(|_| StorageError::IoError)?;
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

                let (key, val_len) = read_record_header(&file_path, fmeta.len(), self.limits)?;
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

    fn origin_id(origin: &VerifiedOrigin) -> String {
        sha256_hex(origin.as_str().as_bytes())
    }

    fn record_path(&self, origin_id: &str, key_hash: &str) -> Option<PathBuf> {
        self.root
            .as_ref()
            .map(|r| r.join(origin_id).join(format!("{key_hash}{RECORD_EXT}")))
    }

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
            let path = self.record_path(&origin_id, &key_hash).unwrap();
            let (stored_key, value) = read_record_full(&path, self.limits)?;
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

fn reject_if_symlink(path: &Path) -> Result<(), StorageError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(StorageError::SymlinkDenied),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(StorageError::IoError),
    }
}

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

fn read_record_header(
    path: &Path,
    file_len: u64,
    limits: StorageLimits,
) -> Result<(String, u64), StorageError> {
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
    Ok((valid_key.as_str().to_owned(), val_len as u64))
}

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
