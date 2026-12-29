//! Slots de memoria compartida (`memfd` sellados) para transporte de frames RGBA (FB02/FB03).

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
use std::io;

pub const ABI_SHM_SLOT0_FD: i32 = 3;
pub const ABI_SHM_SLOT1_FD: i32 = 4;
pub const ABI_AOT_FD: i32 = 5;
pub const ABI_SHM_FORMAT_RGBA8: u8 = 1;
pub const DEFAULT_SHM_SLOT_BYTES: usize = 16 * 1024 * 1024;
pub const SHARED_FRAME_DESC_BYTES: usize = 30;

/// Descriptor compacto enviado en el canal de control (`0` bytes RGBA en pipe).
/// Layout little-endian (30 bytes):
/// - `slot: u8`
/// - `format: u8`
/// - `width: u32`
/// - `height: u32`
/// - `stride: u32`
/// - `offset: u32`
/// - `seq: u64`
/// - `gen: u32`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedFrameDesc {
    pub slot: u8,
    pub format: u8,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub seq: u64,
    pub generation: u32,
}

impl SharedFrameDesc {
    pub fn encode(self) -> [u8; SHARED_FRAME_DESC_BYTES] {
        let mut out = [0u8; SHARED_FRAME_DESC_BYTES];
        out[0] = self.slot;
        out[1] = self.format;
        out[2..6].copy_from_slice(&self.width.to_le_bytes());
        out[6..10].copy_from_slice(&self.height.to_le_bytes());
        out[10..14].copy_from_slice(&self.stride.to_le_bytes());
        out[14..18].copy_from_slice(&self.offset.to_le_bytes());
        out[18..26].copy_from_slice(&self.seq.to_le_bytes());
        out[26..30].copy_from_slice(&self.generation.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != SHARED_FRAME_DESC_BYTES {
            return None;
        }
        Some(Self {
            slot: bytes[0],
            format: bytes[1],
            width: u32::from_le_bytes(bytes[2..6].try_into().ok()?),
            height: u32::from_le_bytes(bytes[6..10].try_into().ok()?),
            stride: u32::from_le_bytes(bytes[10..14].try_into().ok()?),
            offset: u32::from_le_bytes(bytes[14..18].try_into().ok()?),
            seq: u64::from_le_bytes(bytes[18..26].try_into().ok()?),
            generation: u32::from_le_bytes(bytes[26..30].try_into().ok()?),
        })
    }

    pub fn validate_against(
        self,
        expected_slot: u8,
        expected_seq: u64,
        expected_gen: u32,
        slot_bytes: usize,
    ) -> Result<(usize, usize, usize), &'static str> {
        if self.slot > 1 || self.slot != expected_slot {
            return Err("slot compartido inválido o fuera de turno");
        }
        if self.format != ABI_SHM_FORMAT_RGBA8 {
            return Err("formato de frame compartido inválido");
        }
        if self.seq != expected_seq {
            return Err("secuencia de frame compartido inválida");
        }
        if self.generation != expected_gen {
            return Err("generación de frame compartido obsoleta");
        }
        if self.width == 0 || self.height == 0 {
            return Err("dimensiones compartidas nulas");
        }
        let row_bytes = (self.width as usize)
            .checked_mul(4)
            .ok_or("overflow en row_bytes")?;
        let stride = self.stride as usize;
        if stride < row_bytes || !stride.is_multiple_of(4) {
            return Err("stride de frame compartido inválido");
        }
        let offset = self.offset as usize;
        if !offset.is_multiple_of(4) {
            return Err("offset de frame compartido no alineado");
        }
        let total = (self.height as usize)
            .checked_mul(stride)
            .ok_or("overflow en tamaño de frame compartido")?;
        let end = offset
            .checked_add(total)
            .ok_or("overflow en offset+tamaño de frame compartido")?;
        if end > slot_bytes {
            return Err("frame compartido excede capacidad del slot");
        }
        Ok((offset, stride, row_bytes))
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use super::{ABI_SHM_SLOT0_FD, ABI_SHM_SLOT1_FD};
    use std::{
        ffi::CStr,
        io,
        os::unix::io::{AsRawFd, FromRawFd, OwnedFd},
        ptr,
    };

    const REQUIRED_SEALS: libc::c_int = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
    const REQUIRED_AOT_SEALS: libc::c_int =
        libc::F_SEAL_WRITE | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

    struct MappedRegion {
        fd: Option<OwnedFd>,
        ptr: *mut libc::c_void,
        len: usize,
    }

    // SAFETY: el puntero solo se lee con `read_volatile` (padre) o se escribe desde el único hilo
    // dueño (hijo) mientras `MappedRegion` está vivo.
    unsafe impl Send for MappedRegion {}

    impl MappedRegion {
        fn create_sealed(name: &CStr, len: usize) -> io::Result<Self> {
            if len == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "len == 0"));
            }
            // SAFETY: `name` es un literal C válido terminado en NUL.
            let raw_fd = unsafe {
                libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING)
            };
            if raw_fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `raw_fd` es un descriptor propio recién creado.
            let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
            // SAFETY: `fd` es válido y `len > 0`.
            if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `fd` admite sellos porque se creó con `MFD_ALLOW_SEALING`.
            if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, REQUIRED_SEALS) } < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: mapeo `PROT_READ` de longitud exacta sellada contra shrink/grow.
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    fd.as_raw_fd(),
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                fd: Some(fd),
                ptr,
                len,
            })
        }

        fn map_inherited_rw(raw_fd: i32) -> io::Result<Self> {
            // SAFETY: verifica que el descriptor heredado es un memfd sellado antes de mapear.
            let seals = unsafe { libc::fcntl(raw_fd, libc::F_GET_SEALS) };
            if seals < 0 || (seals & REQUIRED_SEALS) != REQUIRED_SEALS {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "slot compartido sin sellos requeridos",
                ));
            }
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstat(raw_fd, &mut st) } < 0 {
                return Err(io::Error::last_os_error());
            }
            if st.st_size <= 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "slot compartido vacío",
                ));
            }
            let len = st.st_size as usize;
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    raw_fd,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { fd: None, ptr, len })
        }

        fn raw_fd(&self) -> Option<i32> {
            self.fd.as_ref().map(AsRawFd::as_raw_fd)
        }

        /// Libera las páginas físicas del `memfd` (llenándolas de ceros) sin
        /// cambiar su tamaño ni romper los sellos `F_SEAL_SHRINK|GROW|SEAL`.
        fn reclaim_pages(&self) -> io::Result<()> {
            let Some(fd) = self.fd.as_ref() else {
                return Ok(());
            };
            // SAFETY: `fd` es un `memfd` válido y propio; `len > 0`.
            // `FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE` descarta las páginas
            // shmem respaldadas por el kernel manteniendo intacto el tamaño sellado.
            let rc = unsafe {
                libc::fallocate(
                    fd.as_raw_fd(),
                    libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE,
                    0,
                    self.len as libc::off_t,
                )
            };
            if rc < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// Copia volátil segura frente a escritura concurrente de un proceso hijo hostil.
        fn read_volatile_into(&self, offset: usize, dst: &mut [u8]) -> io::Result<()> {
            let end = offset
                .checked_add(dst.len())
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "overflow"))?;
            if end > self.len {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "lectura fuera de rango",
                ));
            }
            // SAFETY: `ptr..ptr+len` es un mapeo `PROT_READ` válido y `offset + dst.len() <= len`.
            // Usamos `read_unaligned` / `read_volatile` sin crear referencias `&[u8]` sobre memoria
            // compartida mutable por el hijo, evitando UB por data race en referencias Rust.
            unsafe {
                let mut src = self.ptr.cast::<u8>().add(offset);
                let mut out = dst.as_mut_ptr();
                let mut rem = dst.len();
                while rem >= 8 {
                    let word = ptr::read_volatile(src.cast::<u64>());
                    ptr::write_unaligned(out.cast::<u64>(), word);
                    src = src.add(8);
                    out = out.add(8);
                    rem -= 8;
                }
                while rem > 0 {
                    ptr::write(out, ptr::read_volatile(src));
                    src = src.add(1);
                    out = out.add(1);
                    rem -= 1;
                }
            }
            Ok(())
        }

        fn write_bytes(&mut self, offset: usize, src: &[u8]) -> io::Result<()> {
            let end = offset
                .checked_add(src.len())
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "overflow"))?;
            if end > self.len {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "escritura fuera de rango",
                ));
            }
            // SAFETY: en el hijo, `ptr..ptr+len` está mapeado `PROT_READ | PROT_WRITE`.
            unsafe {
                let mut dst = self.ptr.cast::<u8>().add(offset);
                let mut inp = src.as_ptr();
                let mut rem = src.len();
                while rem >= 8 {
                    let word = ptr::read_unaligned(inp.cast::<u64>());
                    ptr::write_volatile(dst.cast::<u64>(), word);
                    dst = dst.add(8);
                    inp = inp.add(8);
                    rem -= 8;
                }
                while rem > 0 {
                    ptr::write_volatile(dst, ptr::read(inp));
                    dst = dst.add(1);
                    inp = inp.add(1);
                    rem -= 1;
                }
            }
            Ok(())
        }
    }

    impl Drop for MappedRegion {
        fn drop(&mut self) {
            if !self.ptr.is_null() && self.len > 0 {
                // SAFETY: `ptr` y `len` proceden de `mmap` en este struct.
                unsafe {
                    let _ = libc::munmap(self.ptr, self.len);
                }
                self.ptr = ptr::null_mut();
                self.len = 0;
            }
        }
    }

    pub struct ParentSharedSlots {
        slots: [MappedRegion; 2],
        slot_bytes: usize,
    }

    impl ParentSharedSlots {
        pub fn create(slot_bytes: usize) -> io::Result<Self> {
            let s0 = MappedRegion::create_sealed(c"wasos-abi-frame-0", slot_bytes)?;
            let s1 = MappedRegion::create_sealed(c"wasos-abi-frame-1", slot_bytes)?;
            Ok(Self {
                slots: [s0, s1],
                slot_bytes,
            })
        }

        pub fn slot_bytes(&self) -> usize {
            self.slot_bytes
        }

        pub fn extra_fds(&self) -> [(i32, i32); 2] {
            [
                (self.slots[0].raw_fd().unwrap_or(-1), ABI_SHM_SLOT0_FD),
                (self.slots[1].raw_fd().unwrap_or(-1), ABI_SHM_SLOT1_FD),
            ]
        }

        pub fn raw_fd(&self, slot: usize) -> Option<i32> {
            self.slots.get(slot)?.raw_fd()
        }

        pub fn reclaim_pages(&self) -> io::Result<()> {
            self.slots[0].reclaim_pages()?;
            self.slots[1].reclaim_pages()
        }

        pub fn read_frame_copy(
            &self,
            slot: usize,
            offset: usize,
            height: usize,
            stride: usize,
            row_bytes: usize,
        ) -> io::Result<Vec<u8>> {
            let region = self
                .slots
                .get(slot)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "slot inválido"))?;
            let packed_len = height
                .checked_mul(row_bytes)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "overflow"))?;
            let mut out = vec![0u8; packed_len];
            if stride == row_bytes {
                region.read_volatile_into(offset, &mut out)?;
            } else {
                for y in 0..height {
                    let src_off = offset
                        .checked_add(y.checked_mul(stride).ok_or_else(|| {
                            io::Error::new(io::ErrorKind::InvalidInput, "overflow")
                        })?)
                        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "overflow"))?;
                    let dst_off = y * row_bytes;
                    region.read_volatile_into(src_off, &mut out[dst_off..dst_off + row_bytes])?;
                }
            }
            Ok(out)
        }
    }

    pub struct ChildSharedSlots {
        slots: [MappedRegion; 2],
        slot_bytes: usize,
    }

    impl ChildSharedSlots {
        pub fn from_inherited_fds() -> io::Result<Self> {
            let s0 = MappedRegion::map_inherited_rw(ABI_SHM_SLOT0_FD)?;
            let s1 = MappedRegion::map_inherited_rw(ABI_SHM_SLOT1_FD)?;
            if s0.len != s1.len {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "tamaños de slot compartido distintos",
                ));
            }
            let slot_bytes = s0.len;
            Ok(Self {
                slots: [s0, s1],
                slot_bytes,
            })
        }

        pub fn slot_bytes(&self) -> usize {
            self.slot_bytes
        }

        pub fn write_slot(&mut self, slot: usize, rgba: &[u8]) -> io::Result<()> {
            let region = self
                .slots
                .get_mut(slot)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "slot inválido"))?;
            region.write_bytes(0, rgba)
        }
    }

    /// `memfd` inmutable (sellado con `F_SEAL_WRITE`) para pasar artefactos `.cwasm`
    /// verificados a `wasos-abi-child` sin copiar cientos de MiB por tubería IPC (AOT02).
    pub struct SealedAotArtifact {
        fd: OwnedFd,
        len: usize,
    }

    impl SealedAotArtifact {
        pub fn create_from_bytes(bytes: &[u8]) -> io::Result<Self> {
            if bytes.is_empty() || bytes.len() > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "artefacto AOT vacío o fuera de cuota",
                ));
            }
            // SAFETY: literal C válido terminado en NUL.
            let raw_fd = unsafe {
                libc::memfd_create(
                    c"wasos-abi-aot".as_ptr(),
                    libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
                )
            };
            if raw_fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: descriptor propio recién creado.
            let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
            let mut off = 0usize;
            while off < bytes.len() {
                let chunk = &bytes[off..];
                let wrote = unsafe {
                    libc::write(
                        fd.as_raw_fd(),
                        chunk.as_ptr().cast::<libc::c_void>(),
                        chunk.len(),
                    )
                };
                if wrote < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(err);
                }
                if wrote == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "escritura corta en memfd AOT",
                    ));
                }
                off += wrote as usize;
            }
            // SAFETY: `fd` admite sellos porque se creó con `MFD_ALLOW_SEALING`.
            if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, REQUIRED_AOT_SEALS) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                fd,
                len: bytes.len(),
            })
        }

        pub fn raw_fd(&self) -> i32 {
            self.fd.as_raw_fd()
        }

        pub fn len(&self) -> usize {
            self.len
        }

        pub fn is_empty(&self) -> bool {
            self.len == 0
        }
    }

    /// Mapeo de solo lectura de un `memfd` AOT sellado heredado en `ABI_AOT_FD`.
    /// Cierra `raw_fd` inmediatamente tras `mmap` para reducir FDs dentro del sandbox.
    pub struct MappedAotArtifact {
        ptr: *mut libc::c_void,
        len: usize,
    }

    // SAFETY: el mapeo es `PROT_READ` sobre un `memfd` sellado con `F_SEAL_WRITE`.
    unsafe impl Send for MappedAotArtifact {}

    impl MappedAotArtifact {
        pub fn map_inherited_ro(raw_fd: i32) -> io::Result<Self> {
            // SAFETY: inspecciona sellos y metadatos del descriptor heredado.
            let seals = unsafe { libc::fcntl(raw_fd, libc::F_GET_SEALS) };
            if seals < 0 || (seals & REQUIRED_AOT_SEALS) != REQUIRED_AOT_SEALS {
                let _ = unsafe { libc::close(raw_fd) };
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "descriptor AOT sin sellos inmutables requeridos",
                ));
            }
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstat(raw_fd, &mut st) } < 0 {
                let err = io::Error::last_os_error();
                let _ = unsafe { libc::close(raw_fd) };
                return Err(err);
            }
            if (st.st_mode & libc::S_IFMT) != libc::S_IFREG
                || st.st_size <= 0
                || st.st_size as usize > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES
            {
                let _ = unsafe { libc::close(raw_fd) };
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "tamaño o tipo de artefacto AOT inválido",
                ));
            }
            let len = st.st_size as usize;
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    raw_fd,
                    0,
                )
            };
            let map_err = if ptr == libc::MAP_FAILED {
                Some(io::Error::last_os_error())
            } else {
                None
            };
            let _ = unsafe { libc::close(raw_fd) };
            if let Some(err) = map_err {
                return Err(err);
            }
            Ok(Self { ptr, len })
        }

        pub fn as_bytes(&self) -> &[u8] {
            // SAFETY: `ptr..ptr+len` es un mapeo `PROT_READ` válido de un `memfd` con
            // `F_SEAL_WRITE | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_SEAL`.
            unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
        }
    }

    impl Drop for MappedAotArtifact {
        fn drop(&mut self) {
            if !self.ptr.is_null() && self.len > 0 {
                // SAFETY: `ptr` y `len` proceden de `mmap` en este struct.
                unsafe {
                    let _ = libc::munmap(self.ptr, self.len);
                }
                self.ptr = ptr::null_mut();
                self.len = 0;
            }
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use linux::{ChildSharedSlots, MappedAotArtifact, ParentSharedSlots, SealedAotArtifact};

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub struct ParentSharedSlots;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
impl ParentSharedSlots {
    pub fn create(_slot_bytes: usize) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "memfd solo disponible en Linux x86_64",
        ))
    }

    pub fn slot_bytes(&self) -> usize {
        0
    }

    pub fn raw_fd(&self, _slot: usize) -> Option<i32> {
        None
    }

    pub fn reclaim_pages(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn read_frame_copy(
        &self,
        _slot: usize,
        _offset: usize,
        _height: usize,
        _stride: usize,
        _row_bytes: usize,
    ) -> io::Result<Vec<u8>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "memfd solo disponible en Linux x86_64",
        ))
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub struct ChildSharedSlots;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
impl ChildSharedSlots {
    pub fn from_inherited_fds() -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "memfd solo disponible en Linux x86_64",
        ))
    }

    pub fn slot_bytes(&self) -> usize {
        0
    }

    pub fn write_slot(&mut self, _slot: usize, _rgba: &[u8]) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "memfd solo disponible en Linux x86_64",
        ))
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub struct SealedAotArtifact;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
impl SealedAotArtifact {
    pub fn create_from_bytes(_bytes: &[u8]) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "memfd solo disponible en Linux x86_64",
        ))
    }

    pub fn raw_fd(&self) -> i32 {
        -1
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub struct MappedAotArtifact;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
impl MappedAotArtifact {
    pub fn map_inherited_ro(_raw_fd: i32) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "memfd solo disponible en Linux x86_64",
        ))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &[]
    }
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn shared_frame_desc_roundtrip_and_bounds() {
        let desc = SharedFrameDesc {
            slot: 0,
            format: ABI_SHM_FORMAT_RGBA8,
            width: 64,
            height: 32,
            stride: 256,
            offset: 0,
            seq: 7,
            generation: 2,
        };
        let decoded = SharedFrameDesc::decode(&desc.encode()).unwrap();
        assert_eq!(decoded, desc);
        assert_eq!(
            decoded.validate_against(0, 7, 2, 16 * 1024),
            Ok((0, 256, 256))
        );
        assert!(decoded.validate_against(1, 7, 2, 16 * 1024).is_err());
        assert!(decoded.validate_against(0, 6, 2, 16 * 1024).is_err());
        assert!(decoded.validate_against(0, 7, 1, 16 * 1024).is_err());
        assert!(decoded.validate_against(0, 7, 2, 1024).is_err());
    }

    #[test]
    fn sealed_memfd_rejects_truncate() {
        let slots = ParentSharedSlots::create(4096).unwrap();
        let fd = slots.raw_fd(0).unwrap();
        let rc = unsafe { libc::ftruncate(fd, 0) };
        assert_eq!(rc, -1);
        let err = std::io::Error::last_os_error();
        assert_eq!(err.raw_os_error(), Some(libc::EPERM));
    }

    #[test]
    fn sealed_aot_memfd_roundtrip_and_rejects_unsealed() {
        let sample = b"WASMTIME-PRECOMPILED-TEST-BYTES";
        let sealed = SealedAotArtifact::create_from_bytes(sample).unwrap();
        let raw_fd = sealed.raw_fd();
        // Intento de escritura tras sellado debe fallar con EPERM.
        let rc = unsafe { libc::write(raw_fd, b"x".as_ptr().cast::<libc::c_void>(), 1) };
        assert_eq!(rc, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPERM)
        );

        // Duplicar y mapear como solo lectura (simula herencia en ABI_AOT_FD).
        let dup_fd = unsafe { libc::dup(raw_fd) };
        assert!(dup_fd >= 0);
        let mapped = MappedAotArtifact::map_inherited_ro(dup_fd).unwrap();
        assert_eq!(mapped.as_bytes(), sample);
        // `map_inherited_ro` cierra el descriptor heredado tras `mmap`.
        assert_eq!(unsafe { libc::fcntl(dup_fd, libc::F_GETFD) }, -1);

        // Un `memfd` sin `F_SEAL_WRITE` debe ser rechazado (fail-closed).
        let bad_fd = unsafe {
            libc::memfd_create(
                c"wasos-abi-aot-bad".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        assert!(bad_fd >= 0);
        assert_eq!(
            unsafe { libc::write(bad_fd, sample.as_ptr().cast::<libc::c_void>(), sample.len()) },
            sample.len() as isize
        );
        let partial_seals = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
        assert_eq!(
            unsafe { libc::fcntl(bad_fd, libc::F_ADD_SEALS, partial_seals) },
            0
        );
        assert!(MappedAotArtifact::map_inherited_ro(bad_fd).is_err());
        assert_eq!(unsafe { libc::fcntl(bad_fd, libc::F_GETFD) }, -1);
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn parent_shared_slots_reclaim_pages_zeroes_and_allows_reuse() {
        let slots = ParentSharedSlots::create(64 * 1024).unwrap();
        let raw_fd = slots.raw_fd(0).unwrap();
        let mut child = {
            let mut fds = [slots.raw_fd(0).unwrap(), slots.raw_fd(1).unwrap()];
            // Duplicar para no cerrar los fds propiedad de `ParentSharedSlots`.
            fds[0] = unsafe { libc::dup(fds[0]) };
            fds[1] = unsafe { libc::dup(fds[1]) };
            assert!(fds[0] >= 0 && fds[1] >= 0);
            // SAFETY: map_inherited_rw solo verifica sellos y fstat.
            let mapped = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    64 * 1024,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    raw_fd,
                    0,
                )
            };
            assert_ne!(mapped, libc::MAP_FAILED);
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
                std::ptr::write_bytes(mapped.cast::<u8>(), 0xAB, 64 * 1024);
            }
            mapped
        };
        let before = slots.read_frame_copy(0, 0, 16, 64, 64).unwrap();
        assert!(before.iter().all(|&b| b == 0xAB));

        slots.reclaim_pages().unwrap();

        let after = slots.read_frame_copy(0, 0, 16, 64, 64).unwrap();
        assert!(after.iter().all(|&b| b == 0));

        // Verificar que la región sigue utilizable tras liberar páginas.
        unsafe {
            std::ptr::write_bytes(child.cast::<u8>(), 0xCD, 64 * 1024);
        }
        let reused = slots.read_frame_copy(0, 0, 16, 64, 64).unwrap();
        assert!(reused.iter().all(|&b| b == 0xCD));
        unsafe {
            let _ = libc::munmap(child, 64 * 1024);
        }
        let _ = std::mem::replace(&mut child, std::ptr::null_mut());
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn parent_shared_slots_reclaim_keeps_seals_intact_attack() {
        let len = 64 * 1024;
        let slots = ParentSharedSlots::create(len).unwrap();
        let required = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
        let fd0 = slots.raw_fd(0).unwrap();
        let fd1 = slots.raw_fd(1).unwrap();

        slots.reclaim_pages().unwrap();

        for fd in [fd0, fd1] {
            let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
            assert!(seals >= 0, "F_GET_SEALS falló tras reclaim_pages");
            assert_eq!(seals & required, required, "sellos perdidos tras reclaim");
            assert_eq!(unsafe { libc::ftruncate(fd, (len / 2) as libc::off_t) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EPERM)
            );
            assert_eq!(unsafe { libc::ftruncate(fd, (len * 2) as libc::off_t) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EPERM)
            );
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::fstat(fd, &mut st) }, 0);
            assert_eq!(st.st_size as usize, len);
        }
    }
}
