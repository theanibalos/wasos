use wasos_protocol::{ColorRgba, DrawCommand, Rect, SurfaceError, SurfaceId, SurfaceLimits};

#[test]
fn surface_types() {
    assert!(SurfaceId(1) < SurfaceId(2));

    let color = ColorRgba::new(10, 20, 30, 255);
    assert_eq!(color.to_bytes(), [10, 20, 30, 255]);

    let clear = DrawCommand::Clear(color);
    let rect = Rect::new(4, 8, 16, 12).unwrap();
    let fill = DrawCommand::FillRect { rect, color };
    assert_ne!(clear, fill);

    let defaults = SurfaceLimits::default();
    assert_eq!(defaults.max_surfaces, 16);
    assert_eq!(defaults.max_width, 4096);
    assert_eq!(defaults.max_height, 4096);
    assert_eq!(defaults.max_pixels_per_surface, 2048 * 2048);
    assert_eq!(defaults.max_total_bytes, 64 * 1024 * 1024);
    assert_eq!(defaults.max_commands_per_frame, 256);

    let custom = SurfaceLimits::new(4, 320, 240, 320 * 240, 4 * 320 * 240 * 2, 32).unwrap();
    assert_eq!(custom.validate_dimensions(320, 240), Ok(320 * 240 * 4));
}

#[test]
fn malformed_surface() {
    assert_eq!(
        SurfaceLimits::new(0, 320, 240, 320 * 240, 4 * 320 * 240, 16),
        Err(SurfaceError::InvalidLimits)
    );
    assert_eq!(
        SurfaceLimits::new(4, 0, 240, 320 * 240, 4 * 320 * 240, 16),
        Err(SurfaceError::InvalidLimits)
    );
    assert_eq!(
        SurfaceLimits::new(4, 320, 0, 320 * 240, 4 * 320 * 240, 16),
        Err(SurfaceError::InvalidLimits)
    );
    assert_eq!(
        SurfaceLimits::new(4, 320, 240, 0, 4 * 320 * 240, 16),
        Err(SurfaceError::InvalidLimits)
    );
    assert_eq!(
        SurfaceLimits::new(4, 320, 240, 320 * 240, 4 * 320 * 240, 0),
        Err(SurfaceError::InvalidLimits)
    );
    assert_eq!(
        SurfaceLimits::new(4, 320, 240, 320 * 240, 4 * 320 * 240 - 1, 16),
        Err(SurfaceError::InvalidLimits)
    );
    assert_eq!(
        SurfaceLimits::new(4, 320, 240, usize::MAX, usize::MAX, 16),
        Err(SurfaceError::InvalidLimits)
    );

    let limits = SurfaceLimits::new(4, 320, 240, 1024, 1024 * 4 * 2, 16).unwrap();
    assert_eq!(
        limits.validate_dimensions(0, 10),
        Err(SurfaceError::InvalidDimensions)
    );
    assert_eq!(
        limits.validate_dimensions(10, 0),
        Err(SurfaceError::InvalidDimensions)
    );
    assert_eq!(
        limits.validate_dimensions(321, 1),
        Err(SurfaceError::BudgetExceeded)
    );
    assert_eq!(
        limits.validate_dimensions(1, 241),
        Err(SurfaceError::BudgetExceeded)
    );
    assert_eq!(
        limits.validate_dimensions(64, 17),
        Err(SurfaceError::BudgetExceeded)
    );
    assert_eq!(
        limits.validate_dimensions(u32::MAX, u32::MAX),
        Err(SurfaceError::BudgetExceeded)
    );
}
