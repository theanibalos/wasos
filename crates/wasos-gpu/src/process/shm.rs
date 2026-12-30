use super::{GPU_SHM_BYTES, GPU_SHM_FD, GPU_UPLOAD_SHM_BYTES, GPU_UPLOAD_SHM_FD, GpuError};
use std::io;
use std::os::unix::io::RawFd;
use std::ptr;

const REQUIRED_SEALS: libc::c_int = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

pub(super) struct GpuShmParent {
    fd: RawFd,
    ptr: *mut u8,
    len: usize,
}

// SAFETY: `GpuShmParent` solo se usa bajo `&mut ProcessGpuService`; el mapeo es `PROT_READ`.
unsafe impl Send for GpuShmParent {}

impl GpuShmParent {
    pub(super) fn new(len: usize) -> io::Result<Self> {
        let fd = unsafe {
            libc::memfd_create(
                c"wasos-gpu-frame".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::ftruncate(fd, len as libc::off_t) } < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(err);
        }
        if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, REQUIRED_SEALS) } < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(err);
        }
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(err);
        }
        Ok(Self {
            fd,
            ptr: ptr.cast::<u8>(),
            len,
        })
    }

    pub(super) fn raw_fd(&self) -> RawFd {
        self.fd
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// Lectura volátil defensiva: segura frente a un hijo hostil que escriba concurrentemente.
    pub(super) fn read_volatile_vec(&self, byte_len: usize) -> Result<Vec<u8>, GpuError> {
        if byte_len > self.len {
            return Err(GpuError::DeviceUnavailable);
        }
        let mut out = vec![0u8; byte_len];
        let chunks = byte_len / 8;
        let rem = byte_len % 8;
        // SAFETY: `self.ptr` apunta a `self.len` bytes sellados (`PROT_READ`), `byte_len <= self.len`.
        unsafe {
            let src_u64 = self.ptr.cast::<u64>();
            let dst_u64 = out.as_mut_ptr().cast::<u64>();
            for i in 0..chunks {
                let word = ptr::read_volatile(src_u64.add(i));
                ptr::write_unaligned(dst_u64.add(i), word);
            }
            let base = chunks * 8;
            for i in 0..rem {
                let b = ptr::read_volatile(self.ptr.add(base + i));
                out[base + i] = b;
            }
        }
        Ok(out)
    }
}

impl Drop for GpuShmParent {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                let _ = libc::munmap(self.ptr.cast(), self.len);
            }
            if self.fd >= 0 {
                let _ = libc::close(self.fd);
            }
        }
    }
}

pub(super) struct GpuShmChild {
    fd: RawFd,
    ptr: *mut u8,
    len: usize,
}

impl GpuShmChild {
    pub(super) fn adopt_from_fd3() -> Option<Self> {
        Self::adopt_from_fd(GPU_SHM_FD, GPU_SHM_BYTES)
    }

    pub(super) fn adopt_from_fd(fd: RawFd, expected_len: usize) -> Option<Self> {
        let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
        if seals < 0 || (seals & REQUIRED_SEALS) != REQUIRED_SEALS {
            return None;
        }
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &mut st) } < 0 {
            return None;
        }
        if st.st_size < 0 || (st.st_size as usize) != expected_len {
            return None;
        }
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                expected_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        Some(Self {
            fd,
            ptr: ptr.cast::<u8>(),
            len: expected_len,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: El subproceso `--gpu-child` es el único escritor del mapeo mientras atiende
        // de forma síncrona el RPC `OP_RENDER_OFFSCREEN_SHM`.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for GpuShmChild {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                let _ = libc::munmap(self.ptr.cast(), self.len);
            }
            if self.fd >= 0 {
                let _ = libc::close(self.fd);
            }
        }
    }
}

/// Canal `memfd` sellado y unidireccional (host `PROT_READ|PROT_WRITE` → hijo `PROT_READ`)
/// para subir planos Y/U/V y texturas a `--gpu-child` sin serializar megabytes por socket.
pub(super) struct GpuShmUploadParent {
    fd: RawFd,
    ptr: *mut u8,
    len: usize,
}

// SAFETY: `GpuShmUploadParent` solo se usa bajo `&mut GpuProcessService`.
unsafe impl Send for GpuShmUploadParent {}

impl GpuShmUploadParent {
    pub(super) fn new(len: usize) -> io::Result<Self> {
        let fd = unsafe {
            libc::memfd_create(
                c"wasos-gpu-upload".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::ftruncate(fd, len as libc::off_t) } < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(err);
        }
        if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, REQUIRED_SEALS) } < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(err);
        }
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            let err = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(err);
        }
        Ok(Self {
            fd,
            ptr: ptr.cast::<u8>(),
            len,
        })
    }

    pub(super) fn raw_fd(&self) -> RawFd {
        self.fd
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn write_slice(&mut self, data: &[u8]) -> Result<(), GpuError> {
        if data.len() > self.len {
            return Err(GpuError::InvalidArgument);
        }
        // SAFETY: `self.ptr` mapea `self.len` bytes RW sellados; el hijo solo tiene `PROT_READ`
        // y atiende RPC síncronos uno a uno.
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), self.ptr, data.len());
        }
        Ok(())
    }
}

impl Drop for GpuShmUploadParent {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                let _ = libc::munmap(self.ptr.cast(), self.len);
            }
            if self.fd >= 0 {
                let _ = libc::close(self.fd);
            }
        }
    }
}

pub(super) struct GpuShmUploadChild {
    fd: RawFd,
    ptr: *const u8,
    len: usize,
}

impl GpuShmUploadChild {
    pub(super) fn adopt_from_fd4() -> Option<Self> {
        Self::adopt_from_fd(GPU_UPLOAD_SHM_FD, GPU_UPLOAD_SHM_BYTES)
    }

    pub(super) fn adopt_from_fd(fd: RawFd, expected_len: usize) -> Option<Self> {
        let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
        if seals < 0 || (seals & REQUIRED_SEALS) != REQUIRED_SEALS {
            return None;
        }
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &mut st) } < 0 {
            return None;
        }
        if st.st_size < 0 || (st.st_size as usize) < expected_len {
            return None;
        }
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                expected_len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        Some(Self {
            fd,
            ptr: ptr.cast::<u8>(),
            len: expected_len,
        })
    }

    pub(super) fn slice(&self, byte_len: usize) -> Result<&[u8], GpuError> {
        if byte_len > self.len {
            return Err(GpuError::InvalidArgument);
        }
        // SAFETY: `self.ptr` apunta a `self.len` bytes sellados (`PROT_READ`).
        Ok(unsafe { std::slice::from_raw_parts(self.ptr, byte_len) })
    }
}

impl Drop for GpuShmUploadChild {
    fn drop(&mut self) {
        unsafe {
            if !self.ptr.is_null() {
                let _ = libc::munmap(self.ptr.cast_mut().cast(), self.len);
            }
            if self.fd >= 0 {
                let _ = libc::close(self.fd);
            }
        }
    }
}
