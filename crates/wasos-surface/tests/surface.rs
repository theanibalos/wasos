use wasos_protocol::{ColorRgba, DrawCommand, Rect, SessionId, SurfaceError, SurfaceLimits};
use wasos_surface::{SurfaceManager, SurfaceState};

#[test]
fn surface_lazy_init() {
    let default_mgr = SurfaceManager::default();
    assert_eq!(default_mgr.active_surfaces(), 0);
    assert_eq!(default_mgr.allocated_bytes(), 0);

    let limits = SurfaceLimits::new(4, 64, 64, 16 * 8, 16 * 8 * 4 * 2, 16).unwrap();
    let mut mgr = SurfaceManager::with_limits(limits).unwrap();
    let s1 = SessionId(1);

    let id = mgr.create(s1, 16, 8).unwrap();
    assert_eq!(mgr.active_surfaces(), 1);
    assert_eq!(mgr.allocated_bytes(), 0);
    assert_eq!(mgr.state(s1, id), Ok(SurfaceState::Uninitialized));
    assert_eq!(mgr.frame_seq(s1, id), Ok(0));
    assert_eq!(mgr.dimensions(s1, id), Ok((16, 8)));
    assert_eq!(mgr.pixel(s1, id, 0, 0), Ok(None));

    let bg = ColorRgba::new(10, 20, 30, 255);
    let fg = ColorRgba::new(200, 100, 50, 255);
    let seq = mgr
        .present(
            s1,
            id,
            &[
                DrawCommand::Clear(bg),
                DrawCommand::FillRect {
                    rect: Rect::new(2, 1, 4, 3).unwrap(),
                    color: fg,
                },
            ],
        )
        .unwrap();
    assert_eq!(seq, 1);
    assert_eq!(mgr.state(s1, id), Ok(SurfaceState::Ready));
    assert_eq!(mgr.allocated_bytes(), 16 * 8 * 4);
    assert_eq!(mgr.pixel(s1, id, 0, 0), Ok(Some(bg)));
    assert_eq!(mgr.pixel(s1, id, 2, 1), Ok(Some(fg)));
    assert_eq!(mgr.pixel(s1, id, 5, 3), Ok(Some(fg)));
    assert_eq!(mgr.pixel(s1, id, 6, 3), Ok(Some(bg)));

    mgr.destroy(s1, id).unwrap();
    assert_eq!(mgr.active_surfaces(), 0);
    assert_eq!(mgr.allocated_bytes(), 0);
}

#[test]
fn surface_budget() {
    let bad_limits = SurfaceLimits {
        max_surfaces: 1,
        max_width: 16,
        max_height: 16,
        max_pixels_per_surface: 64,
        max_total_bytes: 64 * 4 - 1,
        max_commands_per_frame: 2,
    };
    assert!(matches!(
        SurfaceManager::with_limits(bad_limits),
        Err(SurfaceError::InvalidLimits)
    ));

    let limits = SurfaceLimits::new(2, 16, 16, 64, 64 * 4, 2).unwrap();
    let mut mgr = SurfaceManager::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    assert_eq!(mgr.create(s1, 0, 8), Err(SurfaceError::InvalidDimensions));
    assert_eq!(mgr.create(s1, 8, 0), Err(SurfaceError::InvalidDimensions));
    assert_eq!(mgr.create(s1, 17, 4), Err(SurfaceError::BudgetExceeded));
    assert_eq!(mgr.create(s1, 4, 17), Err(SurfaceError::BudgetExceeded));
    assert_eq!(mgr.create(s1, 16, 8), Err(SurfaceError::BudgetExceeded));
    assert_eq!(mgr.allocated_bytes(), 0);

    let id1 = mgr.create(s1, 8, 8).unwrap();
    let id2 = mgr.create(s2, 8, 8).unwrap();
    assert_eq!(mgr.create(s1, 4, 4), Err(SurfaceError::BudgetExceeded));

    let c1 = ColorRgba::new(1, 2, 3, 255);
    let c2 = ColorRgba::new(9, 8, 7, 255);
    assert_eq!(mgr.present(s1, id1, &[DrawCommand::Clear(c1)]), Ok(1));
    assert_eq!(mgr.allocated_bytes(), 64 * 4);

    assert_eq!(
        mgr.present(s2, id2, &[DrawCommand::Clear(c2)]),
        Err(SurfaceError::BudgetExceeded)
    );
    assert_eq!(mgr.state(s2, id2), Ok(SurfaceState::Uninitialized));
    assert_eq!(mgr.pixel(s1, id1, 0, 0), Ok(Some(c1)));

    assert_eq!(
        mgr.present(
            s1,
            id1,
            &[
                DrawCommand::Clear(c2),
                DrawCommand::Clear(c2),
                DrawCommand::Clear(c2),
            ]
        ),
        Err(SurfaceError::TooManyCommands)
    );
    assert_eq!(mgr.pixel(s1, id1, 0, 0), Ok(Some(c1)));

    assert_eq!(
        mgr.present(
            s1,
            id1,
            &[DrawCommand::FillRect {
                rect: Rect::new(6, 0, 4, 2).unwrap(),
                color: c2,
            }]
        ),
        Err(SurfaceError::InvalidCommand)
    );
    assert_eq!(
        mgr.present(
            s1,
            id1,
            &[DrawCommand::FillRect {
                rect: Rect {
                    x: u32::MAX,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                color: c2,
            }]
        ),
        Err(SurfaceError::InvalidCommand)
    );
    assert_eq!(
        mgr.present(
            s1,
            id1,
            &[DrawCommand::FillRect {
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 1,
                },
                color: c2,
            }]
        ),
        Err(SurfaceError::InvalidCommand)
    );
    assert_eq!(mgr.pixel(s1, id1, 0, 0), Ok(Some(c1)));

    assert_eq!(mgr.state(s2, id1), Err(SurfaceError::WrongOwner));
    assert_eq!(
        mgr.present(s2, id1, &[DrawCommand::Clear(c2)]),
        Err(SurfaceError::WrongOwner)
    );
    assert_eq!(mgr.pixel(s2, id1, 0, 0), Err(SurfaceError::WrongOwner));
    assert_eq!(mgr.destroy(s2, id1), Err(SurfaceError::WrongOwner));
}

#[test]
fn surface_present_rgba() {
    let limits = SurfaceLimits::new(2, 16, 16, 16, 64, 4).unwrap();
    let mut mgr = SurfaceManager::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let id1 = mgr.create(s1, 4, 4).unwrap();
    let id2 = mgr.create(s2, 4, 4).unwrap();

    let mut rgba = vec![0u8; 4 * 4 * 4];
    rgba[0..4].copy_from_slice(&[11, 22, 33, 255]);
    rgba[60..64].copy_from_slice(&[99, 88, 77, 255]);

    assert_eq!(mgr.present_rgba(s1, id1, 4, 4, &rgba), Ok(1));
    assert_eq!(mgr.state(s1, id1), Ok(SurfaceState::Ready));
    assert_eq!(mgr.allocated_bytes(), 64);
    assert_eq!(
        mgr.pixel(s1, id1, 0, 0),
        Ok(Some(ColorRgba::new(11, 22, 33, 255)))
    );
    assert_eq!(
        mgr.pixel(s1, id1, 3, 3),
        Ok(Some(ColorRgba::new(99, 88, 77, 255)))
    );

    assert_eq!(
        mgr.present_rgba(s1, id1, 2, 4, &rgba[..32]),
        Err(SurfaceError::InvalidDimensions)
    );
    assert_eq!(
        mgr.present_rgba(s1, id1, 4, 4, &rgba[..60]),
        Err(SurfaceError::InvalidCommand)
    );
    assert_eq!(
        mgr.present_rgba(s2, id1, 4, 4, &rgba),
        Err(SurfaceError::WrongOwner)
    );
    assert_eq!(
        mgr.present_rgba(s2, id2, 4, 4, &rgba),
        Err(SurfaceError::BudgetExceeded)
    );
    assert_eq!(mgr.state(s2, id2), Ok(SurfaceState::Uninitialized));
}
