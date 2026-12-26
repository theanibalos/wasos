use crate::shell::Rect;

/// Identificador opaco de superficie asignado por el host/gestor gráfico.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SurfaceId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl ColorRgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn to_bytes(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawCommand {
    Clear(ColorRgba),
    FillRect { rect: Rect, color: ColorRgba },
}

#[derive(Debug, PartialEq, Eq)]
pub enum SurfaceError {
    InvalidLimits,
    InvalidDimensions,
    BudgetExceeded,
    TooManyCommands,
    InvalidCommand,
    WrongOwner,
    SurfaceNotFound,
    ChromeOverlap,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceLimits {
    pub max_surfaces: usize,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels_per_surface: usize,
    pub max_total_bytes: usize,
    pub max_commands_per_frame: usize,
}

impl SurfaceLimits {
    pub const fn new(
        max_surfaces: usize,
        max_width: u32,
        max_height: u32,
        max_pixels_per_surface: usize,
        max_total_bytes: usize,
        max_commands_per_frame: usize,
    ) -> Result<Self, SurfaceError> {
        if max_surfaces == 0
            || max_width == 0
            || max_height == 0
            || max_pixels_per_surface == 0
            || max_commands_per_frame == 0
        {
            return Err(SurfaceError::InvalidLimits);
        }
        let Some(min_bytes) = max_pixels_per_surface.checked_mul(4) else {
            return Err(SurfaceError::InvalidLimits);
        };
        if max_total_bytes < min_bytes {
            return Err(SurfaceError::InvalidLimits);
        }
        Ok(Self {
            max_surfaces,
            max_width,
            max_height,
            max_pixels_per_surface,
            max_total_bytes,
            max_commands_per_frame,
        })
    }

    pub fn validate_dimensions(&self, width: u32, height: u32) -> Result<usize, SurfaceError> {
        if width == 0 || height == 0 {
            return Err(SurfaceError::InvalidDimensions);
        }
        if width > self.max_width || height > self.max_height {
            return Err(SurfaceError::BudgetExceeded);
        }
        let Ok(w) = usize::try_from(width) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        let Ok(h) = usize::try_from(height) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        let Some(pixels) = w.checked_mul(h) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        if pixels > self.max_pixels_per_surface {
            return Err(SurfaceError::BudgetExceeded);
        }
        let Some(bytes) = pixels.checked_mul(4) else {
            return Err(SurfaceError::BudgetExceeded);
        };
        if bytes > self.max_total_bytes {
            return Err(SurfaceError::BudgetExceeded);
        }
        Ok(bytes)
    }
}

impl Default for SurfaceLimits {
    fn default() -> Self {
        Self {
            max_surfaces: 16,
            max_width: 4096,
            max_height: 4096,
            max_pixels_per_surface: 2048 * 2048,
            max_total_bytes: 64 * 1024 * 1024,
            max_commands_per_frame: 256,
        }
    }
}
