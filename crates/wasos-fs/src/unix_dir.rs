//! Operaciones Unix confinadas para carpetas concedidas (`openat`, `O_NOFOLLOW`,
//! `O_DIRECTORY`, rechazo de *hardlinks* `st_nlink > 1` y archivos especiales).

use std::ffi::{CStr, CString};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use wasos_protocol::{DirEntry, DirEntryKind, FileError, FileRights};

const MAX_RAW_DIR_ENTRIES_SCAN: usize = 4096;

struct DirStreamGuard(*mut libc::DIR);

impl Drop for DirStreamGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` es un puntero válido devuelto por `libc::fdopendir`.
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
}

fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn map_open_errno(err: i32) -> FileError {
    match err {
        libc::ELOOP | libc::ENOTDIR | libc::EISDIR => FileError::EscapeDenied,
        libc::ENOENT => FileError::NotFound,
        libc::EACCES | libc::EPERM => FileError::PermissionDenied,
        _ => FileError::IoError,
    }
}

fn path_to_cstr(path: &Path) -> Result<CString, FileError> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| FileError::EscapeDenied)
}

fn seg_to_cstr(seg: &str) -> Result<CString, FileError> {
    if seg.is_empty() || seg == "." || seg == ".." || seg.contains('/') || seg.contains('\0') {
        return Err(FileError::EscapeDenied);
    }
    CString::new(seg.as_bytes()).map_err(|_| FileError::EscapeDenied)
}

fn dup_cloexec(fd: &OwnedFd) -> Result<OwnedFd, FileError> {
    // SAFETY: `fd` es un descriptor válido abierto.
    let raw = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if raw < 0 {
        return Err(FileError::IoError);
    }
    // SAFETY: `raw` es un descriptor recién duplicado por `fcntl`.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

pub(crate) fn fstat_raw_fd(fd: libc::c_int) -> Result<libc::stat, FileError> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `fd` es un descriptor abierto y `st` es escribible.
    let rc = unsafe { libc::fstat(fd, st.as_mut_ptr()) };
    if rc != 0 {
        return Err(map_open_errno(last_errno()));
    }
    // SAFETY: `fstat` devolvió 0, por lo que `st` está inicializado.
    Ok(unsafe { st.assume_init() })
}

/// Verifica que el descriptor corresponde a un archivo regular sin *hardlinks*.
pub(crate) fn fstat_file_safe(file: &File) -> Result<(u64, u64), FileError> {
    let st = fstat_raw_fd(file.as_raw_fd())?;
    let ftype = st.st_mode & libc::S_IFMT;
    if ftype != libc::S_IFREG || st.st_nlink > 1 {
        return Err(FileError::EscapeDenied);
    }
    Ok((st.st_dev as u64, st.st_ino as u64))
}

/// Abre el directorio raíz con `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`.
pub(crate) fn open_dir_root_nofollow(path: &Path) -> Result<(OwnedFd, (u64, u64)), FileError> {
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
    let st = fstat_raw_fd(fd.as_raw_fd())?;
    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(FileError::EscapeDenied);
    }
    Ok((fd, (st.st_dev as u64, st.st_ino as u64)))
}

/// Recorre `segments` relativos a `root_fd` con `openat(..., O_DIRECTORY | O_NOFOLLOW)`.
pub(crate) fn open_subdir_nofollow(
    root_fd: &OwnedFd,
    segments: &[&str],
) -> Result<OwnedFd, FileError> {
    let mut cur = dup_cloexec(root_fd)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    for seg in segments {
        let c_seg = seg_to_cstr(seg)?;
        // SAFETY: `cur` es un descriptor de directorio abierto y `c_seg` es válido.
        let raw_next = unsafe { libc::openat(cur.as_raw_fd(), c_seg.as_ptr(), flags) };
        if raw_next < 0 {
            return Err(map_open_errno(last_errno()));
        }
        // SAFETY: `raw_next` es un descriptor recién abierto por `openat`.
        let next = unsafe { OwnedFd::from_raw_fd(raw_next) };
        let st = fstat_raw_fd(next.as_raw_fd())?;
        if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
            return Err(FileError::EscapeDenied);
        }
        cur = next;
    }
    Ok(cur)
}

/// Lista entradas seguras de `dir_fd` omitiendo enlaces simbólicos, *hardlinks*
/// y archivos especiales (FIFO, socket, dispositivos).
pub(crate) fn list_dir_confined(
    dir_fd: &OwnedFd,
    max_entries: usize,
) -> Result<Vec<DirEntry>, FileError> {
    let dup = dup_cloexec(dir_fd)?;
    let raw_dup = dup.as_raw_fd();
    // SAFETY: transferimos propiedad de `raw_dup` a `fdopendir` mediante `into_raw_fd`.
    let dir_ptr = unsafe { libc::fdopendir(std::os::fd::IntoRawFd::into_raw_fd(dup)) };
    if dir_ptr.is_null() {
        return Err(FileError::IoError);
    }
    let _guard = DirStreamGuard(dir_ptr);

    let mut entries = Vec::new();
    let mut scanned = 0usize;
    while scanned < MAX_RAW_DIR_ENTRIES_SCAN {
        // SAFETY: `dir_ptr` es un stream válido; no hay acceso concurrente al mismo `DIR*`.
        let ent = unsafe { libc::readdir(dir_ptr) };
        if ent.is_null() {
            break;
        }
        scanned += 1;
        // SAFETY: `ent` no es nulo y `d_name` termina en NUL.
        let c_name = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) };
        let Ok(name) = c_name.to_str() else {
            continue;
        };
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            continue;
        }
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `raw_dup` sigue abierto dentro de `_guard` y `c_name` termina en NUL.
        let rc = unsafe {
            libc::fstatat(
                raw_dup,
                c_name.as_ptr(),
                st.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 {
            continue;
        }
        // SAFETY: `fstatat` devolvió 0.
        let st = unsafe { st.assume_init() };
        let ftype = st.st_mode & libc::S_IFMT;
        if ftype == libc::S_IFREG {
            if st.st_nlink > 1 {
                continue;
            }
            let size = u64::try_from(st.st_size).unwrap_or(0);
            entries.push(DirEntry {
                name: name.to_owned(),
                kind: DirEntryKind::File,
                size,
            });
        } else if ftype == libc::S_IFDIR {
            entries.push(DirEntry {
                name: name.to_owned(),
                kind: DirEntryKind::Dir,
                size: 0,
            });
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries.truncate(max_entries);
    Ok(entries)
}

/// Abre un archivo regular relativo a `root_fd` sin seguir symlinks y rechazando
/// *hardlinks* (`st_nlink > 1`) y archivos especiales. En escritura no usa `O_TRUNC`
/// para no alterar nunca un destino enlazado antes de comprobar `fstat`.
pub(crate) fn open_file_in_dir_confined(
    root_fd: &OwnedFd,
    parent_segs: &[&str],
    file_name: &str,
    rights: FileRights,
) -> Result<(File, (u64, u64)), FileError> {
    let parent_fd = open_subdir_nofollow(root_fd, parent_segs)?;
    let c_name = seg_to_cstr(file_name)?;
    let (flags, mode) = match rights {
        FileRights::Read => (
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            0,
        ),
        FileRights::Write => (
            libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            0o600,
        ),
        FileRights::Export => return Err(FileError::PermissionDenied),
    };
    // SAFETY: `parent_fd` es un descriptor de directorio abierto y `c_name` es válido.
    let raw_fd = unsafe { libc::openat(parent_fd.as_raw_fd(), c_name.as_ptr(), flags, mode) };
    if raw_fd < 0 {
        return Err(map_open_errno(last_errno()));
    }
    // SAFETY: `raw_fd` es un descriptor recién abierto por `openat`.
    let file = File::from(unsafe { OwnedFd::from_raw_fd(raw_fd) });
    let identity = fstat_file_safe(&file)?;
    Ok((file, identity))
}

/// Escribe completamente en un descriptor ya fijado revalidando `S_IFREG` y `st_nlink <= 1`.
pub(crate) fn write_pinned_file(file: &File, data: &[u8]) -> Result<(), FileError> {
    let _ = fstat_file_safe(file)?;
    let fd = file.as_raw_fd();
    // SAFETY: `fd` es un descriptor regular abierto para escritura.
    let rc = unsafe { libc::ftruncate(fd, 0) };
    if rc != 0 {
        return Err(FileError::IoError);
    }
    let mut written = 0usize;
    while written < data.len() {
        let remaining = &data[written..];
        let off = i64::try_from(written).map_err(|_| FileError::SizeExceeded)?;
        // SAFETY: `fd` es válido y `remaining` apunta a `remaining.len()` bytes legibles.
        let n = unsafe {
            libc::pwrite(
                fd,
                remaining.as_ptr().cast::<libc::c_void>(),
                remaining.len(),
                off,
            )
        };
        if n < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            return Err(FileError::IoError);
        }
        if n == 0 {
            return Err(FileError::IoError);
        }
        written += n as usize;
    }
    Ok(())
}
