mod caps;
mod commands;
mod limits;

pub use caps::*;
pub use commands::*;
pub use limits::*;

/// Flags de pipeline compatibles con `wasos_v0::gpu_create_pipeline`.
pub const GPU_PIPELINE_FLAG_DEPTH_TEST: u32 = 1 << 0;
pub const GPU_PIPELINE_FLAG_CULL_BACK: u32 = 1 << 1;
pub const GPU_PIPELINE_FLAG_ALPHA_BLEND: u32 = 1 << 2;
pub const GPU_PIPELINE_FLAG_LINE_LIST: u32 = 1 << 3;
pub const GPU_PIPELINE_FLAGS_MASK: u32 = GPU_PIPELINE_FLAG_DEPTH_TEST
    | GPU_PIPELINE_FLAG_CULL_BACK
    | GPU_PIPELINE_FLAG_ALPHA_BLEND
    | GPU_PIPELINE_FLAG_LINE_LIST;

/// Formato DRM ABGR8888 (bytes RGBA8 en little-endian).
pub const DRM_FORMAT_ABGR8888: u32 = 0x3432_4241;
pub const DRM_FORMAT_MOD_LINEAR: u64 = 0;
pub const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// Descriptor universal de superficie compartida en VRAM entre `--gpu-child` y el host.
/// En Linux transporta un DMA-BUF; en otros sistemas servirá para DXGI o IOSurface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuSharedSurfaceDesc {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub drm_fourcc: u32,
    pub modifier: u64,
    pub drm_vendor_id: u32,
    pub drm_device_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GpuHandle(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuTextureFormat {
    Rgba8Unorm = 1,
    R8Unorm = 2,
    Depth32Float = 3,
}

impl GpuTextureFormat {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::Rgba8Unorm),
            2 => Some(Self::R8Unorm),
            3 => Some(Self::Depth32Float),
            _ => None,
        }
    }

    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8Unorm => 4,
            Self::R8Unorm => 1,
            Self::Depth32Float => 4,
        }
    }

    pub const fn is_color(self) -> bool {
        matches!(self, Self::Rgba8Unorm | Self::R8Unorm)
    }

    pub const fn is_depth(self) -> bool {
        matches!(self, Self::Depth32Float)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTextureDesc {
    pub width: u32,
    pub height: u32,
    pub format: GpuTextureFormat,
}

impl GpuTextureDesc {
    /// Coste del plano sin padding. Los consumos incluyen los demás recursos GPU.
    pub fn vram_bytes(
        self,
        limits: &GpuLimits,
        session_used: usize,
        total_used: usize,
    ) -> Result<usize, GpuError> {
        if self.width == 0 || self.height == 0 {
            return Err(GpuError::InvalidArgument);
        }
        if self.width.max(self.height) > GPU_MAX_TEXTURE_DIMENSION {
            return Err(GpuError::QuotaExceeded);
        }
        let bytes = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(self.format.bytes_per_pixel()))
            .ok_or(GpuError::QuotaExceeded)?;
        if bytes > limits.max_session_vram_bytes.saturating_sub(session_used)
            || bytes > limits.max_total_vram_bytes.saturating_sub(total_used)
        {
            return Err(GpuError::QuotaExceeded);
        }
        Ok(bytes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTextureCopy {
    pub src_x: u32,
    pub src_y: u32,
    pub dst_x: u32,
    pub dst_y: u32,
    pub width: u32,
    pub height: u32,
}

impl GpuTextureCopy {
    pub fn validate_against(
        self,
        src: GpuTextureDesc,
        dst: GpuTextureDesc,
    ) -> Result<(), GpuError> {
        if !src.format.is_color()
            || !dst.format.is_color()
            || src.format != dst.format
            || self.width == 0
            || self.height == 0
        {
            return Err(GpuError::InvalidArgument);
        }
        let src_max_x = self
            .src_x
            .checked_add(self.width)
            .ok_or(GpuError::InvalidArgument)?;
        let src_max_y = self
            .src_y
            .checked_add(self.height)
            .ok_or(GpuError::InvalidArgument)?;
        let dst_max_x = self
            .dst_x
            .checked_add(self.width)
            .ok_or(GpuError::InvalidArgument)?;
        let dst_max_y = self
            .dst_y
            .checked_add(self.height)
            .ok_or(GpuError::InvalidArgument)?;
        if src_max_x > src.width
            || src_max_y > src.height
            || dst_max_x > dst.width
            || dst_max_y > dst.height
        {
            return Err(GpuError::InvalidArgument);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuError {
    Unavailable,
    InvalidLimits,
    InvalidArgument,
    InvalidHandle,
    PermissionDenied,
    QuotaExceeded,
    ShaderInvalid,
    MalformedCommandStream,
    DeviceUnavailable,
    RenderFailed,
    TimedOut,
}

/// Error combinado de subida directa `FileHandle -> GPU buffer` (CMP02).
#[derive(Debug, PartialEq, Eq)]
pub enum GpuFileUploadError {
    File(crate::FileError),
    Gpu(GpuError),
    ShortRead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeWindowHandle {
    Wayland { display: usize, surface: usize },
    X11 { display: usize, window: u64 },
}
