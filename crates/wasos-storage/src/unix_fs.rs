//! Operaciones de sistema de archivos Unix endurecidas mediante `openat`,
//! `O_NOFOLLOW` a nivel de kernel y rechazo de *hardlinks* (`st_nlink > 1`).

use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use wasos_protocol::StorageError;

fn path_to_cstr(path: &Path) -> Result<CString, StorageError> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| StorageError::InvalidKey)
}

fn name_to_cstr(name: &str) -> Result<CString, StorageError> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(StorageError::InvalidKey);
    }
    CString::new(name.as_bytes()).map_err(|_| StorageError::InvalidKey)
}

fn map_open_errno(err: i32) -> StorageError {
    match err {
        libc::ELOOP => StorageError::SymlinkDenied,
        libc::ENOTDIR => StorageError::CorruptedState,
        _ => StorageError::IoError,
    }
}

fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Abre el directorio raíz de almacenamiento con `O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`.
/// Si no existe y no es un symlink, lo crea y vuelve a abrirlo de forma segura.
pub(crate) fn open_root_dir(path: &Path) -> Result<OwnedFd, StorageError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(StorageError::SymlinkDenied);
            }
            if !meta.is_dir() {
                return Err(StorageError::CorruptedState);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|_| StorageError::IoError)?;
        }
        Err(_) => return Err(StorageError::IoError),
    }

    let c_path = path_to_cstr(path)?;
    // SAFETY: `c_path` es una cadena C válida terminada en NUL.
    let raw_fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw_fd < 0 {
        return Err(map_open_errno(last_errno()));
    }
    // SAFETY: `raw_fd` es un descriptor válido recién abierto por `libc::open`.
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    let st = fstat_fd(&fd)?;
    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(StorageError::CorruptedState);
    }
    Ok(fd)
}

pub(crate) fn fstat_fd(fd: &OwnedFd) -> Result<libc::stat, StorageError> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fd` está abierto y `st` apunta a memoria válida escribible.
    let rc = unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) };
    if rc != 0 {
        return Err(StorageError::IoError);
    }
    // SAFETY: `fstat` devolvió 0, por lo que `st` quedó inicializado.
    Ok(unsafe { st.assume_init() })
}

pub(crate) fn fstatat_nofollow(
    dir_fd: &OwnedFd,
    name: &str,
) -> Result<Option<libc::stat>, StorageError> {
    let c_name = name_to_cstr(name)?;
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `dir_fd` está abierto, `c_name` es una cadena C válida y `st` es escribible.
    let rc = unsafe {
        libc::fstatat(
            dir_fd.as_raw_fd(),
            c_name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        let errno = last_errno();
        if errno == libc::ENOENT {
            return Ok(None);
        }
        return Err(map_open_errno(errno));
    }
    // SAFETY: `fstatat` devolvió 0, por lo que `st` quedó inicializado.
    Ok(Some(unsafe { st.assume_init() }))
}

/// Abre un subdirectorio de origen relativo a `root_fd` con `O_DIRECTORY | O_NOFOLLOW`.
/// Devuelve `Ok(None)` si no existe y `create == false`.
pub(crate) fn open_origin_dir(
    root_fd: &OwnedFd,
    origin_id: &str,
    create: bool,
) -> Result<Option<OwnedFd>, StorageError> {
    let c_name = name_to_cstr(origin_id)?;
    let open_flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `root_fd` está abierto y `c_name` es una cadena C válida.
    let mut raw_fd = unsafe { libc::openat(root_fd.as_raw_fd(), c_name.as_ptr(), open_flags) };
    if raw_fd < 0 {
        let errno = last_errno();
        if errno == libc::ENOENT {
            if !create {
                return Ok(None);
            }
            // SAFETY: `root_fd` está abierto y `c_name` es una cadena C válida.
            let mk_rc = unsafe { libc::mkdirat(root_fd.as_raw_fd(), c_name.as_ptr(), 0o700) };
            if mk_rc != 0 {
                let mk_errno = last_errno();
                if mk_errno != libc::EEXIST {
                    return Err(map_open_errno(mk_errno));
                }
            }
            // SAFETY: `root_fd` está abierto y `c_name` es una cadena C válida.
            raw_fd = unsafe { libc::openat(root_fd.as_raw_fd(), c_name.as_ptr(), open_flags) };
            if raw_fd < 0 {
                return Err(map_open_errno(last_errno()));
            }
        } else if errno == libc::ENOTDIR {
            if let Ok(Some(st)) = fstatat_nofollow(root_fd, origin_id)
                && (st.st_mode & libc::S_IFMT) == libc::S_IFLNK
            {
                return Err(StorageError::SymlinkDenied);
            }
            return Err(StorageError::CorruptedState);
        } else {
            return Err(map_open_errno(errno));
        }
    }
    // SAFETY: `raw_fd` es un descriptor válido recién abierto por `libc::openat`.
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    let st = fstat_fd(&fd)?;
    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(StorageError::CorruptedState);
    }
    Ok(Some(fd))
}

/// Abre un registro regular con `O_NOFOLLOW` y rechaza *hardlinks* (`st_nlink > 1`).
pub(crate) fn open_regular_nofollow(
    dir_fd: &OwnedFd,
    name: &str,
) -> Result<(File, u64), StorageError> {
    let c_name = name_to_cstr(name)?;
    // SAFETY: `dir_fd` está abierto y `c_name` es una cadena C válida.
    let raw_fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw_fd < 0 {
        return Err(map_open_errno(last_errno()));
    }
    // SAFETY: `raw_fd` es un descriptor válido recién abierto por `libc::openat`.
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    let st = fstat_fd(&fd)?;
    let ftype = st.st_mode & libc::S_IFMT;
    if ftype == libc::S_IFLNK {
        return Err(StorageError::SymlinkDenied);
    }
    if ftype != libc::S_IFREG {
        return Err(StorageError::CorruptedState);
    }
    if st.st_nlink > 1 {
        return Err(StorageError::SymlinkDenied);
    }
    let len = u64::try_from(st.st_size).map_err(|_| StorageError::CorruptedState)?;
    Ok((File::from(fd), len))
}

/// Verifica que un nombre existente (si existe) no sea symlink, hardlink ni archivo especial.
pub(crate) fn check_target_safe_or_absent(
    dir_fd: &OwnedFd,
    name: &str,
) -> Result<bool, StorageError> {
    let Some(st) = fstatat_nofollow(dir_fd, name)? else {
        return Ok(false);
    };
    let ftype = st.st_mode & libc::S_IFMT;
    if ftype == libc::S_IFLNK {
        return Err(StorageError::SymlinkDenied);
    }
    if ftype != libc::S_IFREG {
        return Err(StorageError::CorruptedState);
    }
    if st.st_nlink > 1 {
        return Err(StorageError::SymlinkDenied);
    }
    Ok(true)
}

pub(crate) fn unlink_file_at(dir_fd: &OwnedFd, name: &str) -> Result<(), StorageError> {
    let c_name = name_to_cstr(name)?;
    // SAFETY: `dir_fd` está abierto y `c_name` es una cadena C válida.
    let rc = unsafe { libc::unlinkat(dir_fd.as_raw_fd(), c_name.as_ptr(), 0) };
    if rc != 0 {
        return Err(StorageError::IoError);
    }
    Ok(())
}

pub(crate) fn unlink_dir_at(root_fd: &OwnedFd, name: &str) -> Result<(), StorageError> {
    let c_name = name_to_cstr(name)?;
    // SAFETY: `root_fd` está abierto y `c_name` es una cadena C válida.
    let rc = unsafe { libc::unlinkat(root_fd.as_raw_fd(), c_name.as_ptr(), libc::AT_REMOVEDIR) };
    if rc != 0 {
        return Err(StorageError::IoError);
    }
    Ok(())
}

/// Escribe un registro de forma atómica relativo a `origin_fd` con `O_NOFOLLOW | O_EXCL`
/// y `renameat`, rechazando symlinks y hardlinks tanto en `tmp` como en `dst`.
pub(crate) fn write_record_atomic_at(
    origin_fd: &OwnedFd,
    tmp_name: &str,
    dst_name: &str,
    magic: &[u8; 4],
    key: &str,
    value: &[u8],
) -> Result<(), StorageError> {
    let _ = check_target_safe_or_absent(origin_fd, dst_name)?;
    if check_target_safe_or_absent(origin_fd, tmp_name)? {
        unlink_file_at(origin_fd, tmp_name)?;
    }

    let key_bytes = key.as_bytes();
    let key_len = u16::try_from(key_bytes.len()).map_err(|_| StorageError::InvalidKey)?;
    let val_len = u32::try_from(value.len()).map_err(|_| StorageError::ValueTooLarge)?;

    let c_tmp = name_to_cstr(tmp_name)?;
    let c_dst = name_to_cstr(dst_name)?;
    // SAFETY: `origin_fd` está abierto y `c_tmp` es una cadena C válida.
    let raw_fd = unsafe {
        libc::openat(
            origin_fd.as_raw_fd(),
            c_tmp.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::mode_t,
        )
    };
    if raw_fd < 0 {
        return Err(map_open_errno(last_errno()));
    }
    // SAFETY: `raw_fd` es un descriptor válido recién abierto por `libc::openat`.
    let mut file = File::from(unsafe { OwnedFd::from_raw_fd(raw_fd) });

    let write_res = (|| -> std::io::Result<()> {
        file.write_all(magic)?;
        file.write_all(&key_len.to_le_bytes())?;
        file.write_all(&val_len.to_le_bytes())?;
        file.write_all(key_bytes)?;
        file.write_all(value)?;
        file.sync_all()
    })();

    drop(file);
    if write_res.is_err() {
        let _ = unlink_file_at(origin_fd, tmp_name);
        return Err(StorageError::IoError);
    }

    // SAFETY: `origin_fd` está abierto y ambas cadenas C son válidas.
    let rn_rc = unsafe {
        libc::renameat(
            origin_fd.as_raw_fd(),
            c_tmp.as_ptr(),
            origin_fd.as_raw_fd(),
            c_dst.as_ptr(),
        )
    };
    if rn_rc != 0 {
        let _ = unlink_file_at(origin_fd, tmp_name);
        return Err(StorageError::IoError);
    }
    Ok(())
}

/// Enumera los nombres de entrada dentro de `dir_fd` (omitiendo `.` y `..`).
pub(crate) fn read_dir_names(dir_fd: &OwnedFd) -> Result<Vec<String>, StorageError> {
    // SAFETY: duplicamos `dir_fd` para que `closedir` no cierre el descriptor original.
    let dup_fd = unsafe { libc::fcntl(dir_fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if dup_fd < 0 {
        return Err(StorageError::IoError);
    }
    // SAFETY: `dup_fd` es un descriptor de directorio válido de nuestra propiedad.
    let dirp = unsafe { libc::fdopendir(dup_fd) };
    if dirp.is_null() {
        unsafe {
            libc::close(dup_fd);
        }
        return Err(StorageError::IoError);
    }
    // Rebobinar para no depender del cursor previo de la tabla de archivo abierta.
    unsafe {
        libc::rewinddir(dirp);
    }

    struct DirGuard(*mut libc::DIR);
    impl Drop for DirGuard {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let _guard = DirGuard(dirp);

    let mut names = Vec::new();
    loop {
        // Limpiar errno para distinguir fin de directorio de error real.
        let errno_ptr = unsafe { libc::__errno_location() };
        unsafe {
            *errno_ptr = 0;
        }
        let ent = unsafe { libc::readdir(dirp) };
        if ent.is_null() {
            if unsafe { *errno_ptr } != 0 {
                return Err(StorageError::IoError);
            }
            break;
        }
        let c_name = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) };
        let bytes = c_name.to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        let name = std::str::from_utf8(bytes)
            .map_err(|_| StorageError::CorruptedState)?
            .to_owned();
        names.push(name);
    }
    Ok(names)
}

/// Elimina de forma segura un subdirectorio de origen y todos sus archivos regulares.
pub(crate) fn remove_origin_dir_checked(
    root_fd: &OwnedFd,
    origin_id: &str,
) -> Result<(), StorageError> {
    let Some(st) = fstatat_nofollow(root_fd, origin_id)? else {
        return Ok(());
    };
    let ftype = st.st_mode & libc::S_IFMT;
    if ftype == libc::S_IFLNK {
        return Err(StorageError::SymlinkDenied);
    }
    if ftype != libc::S_IFDIR {
        return Err(StorageError::CorruptedState);
    }
    let Some(origin_fd) = open_origin_dir(root_fd, origin_id, false)? else {
        return Ok(());
    };
    for name in read_dir_names(&origin_fd)? {
        let Some(fst) = fstatat_nofollow(&origin_fd, &name)? else {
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
        unlink_file_at(&origin_fd, &name)?;
    }
    drop(origin_fd);
    unlink_dir_at(root_fd, origin_id)
}
