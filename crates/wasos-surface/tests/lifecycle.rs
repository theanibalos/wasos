use wasos_protocol::{
    ColorRgba, DrawCommand, Provider, Rect, SessionId, SurfaceError, SurfaceLimits,
};
use wasos_surface::{SURFACE_PROVIDER_ID, SurfaceManager, SurfaceState};

#[test]
fn surface_lifecycle() {
    assert_eq!(SURFACE_PROVIDER_ID, 7);

    let limits = SurfaceLimits::new(4, 32, 32, 64, 64 * 4 * 2, 16).unwrap();
    let mut mgr = SurfaceManager::with_limits(limits).unwrap();
    assert_eq!(Provider::id(&mgr), 7);

    let s1 = SessionId(1);
    let s2 = SessionId(2);

    let id1 = mgr.create(s1, 8, 8).unwrap();
    let c1 = ColorRgba::new(11, 22, 33, 255);
    let c2 = ColorRgba::new(44, 55, 66, 255);
    assert_eq!(mgr.present(s1, id1, &[DrawCommand::Clear(c1)]), Ok(1));
    assert_eq!(mgr.present(s1, id1, &[DrawCommand::Clear(c2)]), Ok(2));
    assert_eq!(mgr.framebuffer(s1, id1).unwrap().unwrap().len(), 8 * 8 * 4);
    assert_eq!(
        &mgr.framebuffer(s1, id1).unwrap().unwrap()[..4],
        &c2.to_bytes()
    );

    mgr.resize(s1, id1, 4, 4).unwrap();
    assert_eq!(mgr.state(s1, id1), Ok(SurfaceState::Uninitialized));
    assert_eq!(mgr.allocated_bytes(), 0);
    assert_eq!(mgr.dimensions(s1, id1), Ok((4, 4)));
    assert_eq!(mgr.framebuffer(s1, id1), Ok(None));

    let c3 = ColorRgba::new(77, 88, 99, 255);
    assert_eq!(mgr.present(s1, id1, &[DrawCommand::Clear(c3)]), Ok(3));
    assert_eq!(mgr.allocated_bytes(), 4 * 4 * 4);
    assert_eq!(mgr.framebuffer(s1, id1).unwrap().unwrap().len(), 4 * 4 * 4);
    assert_eq!(mgr.pixel(s1, id1, 3, 3), Ok(Some(c3)));

    let id2 = mgr.create(s2, 4, 4).unwrap();
    assert_eq!(mgr.present(s2, id2, &[DrawCommand::Clear(c1)]), Ok(1));
    assert_eq!(mgr.allocated_bytes(), 4 * 4 * 4 * 2);

    mgr.close_session(s1);
    mgr.close_session(s1);
    assert_eq!(mgr.active_surfaces(), 1);
    assert_eq!(mgr.allocated_bytes(), 4 * 4 * 4);
    assert_eq!(mgr.pixel(s2, id2, 0, 0), Ok(Some(c1)));

    Provider::stop(&mut mgr);
    assert_eq!(mgr.active_surfaces(), 0);
    assert_eq!(mgr.allocated_bytes(), 0);
}

#[test]
fn surface_isolation() {
    let limits = SurfaceLimits::new(4, 16, 16, 64, 64 * 4 * 2, 4).unwrap();
    let mut mgr = SurfaceManager::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    let id1 = mgr.create(s1, 8, 8).unwrap();
    let id2 = mgr.create(s2, 8, 8).unwrap();
    let c1 = ColorRgba::new(10, 20, 30, 255);
    let c2 = ColorRgba::new(200, 210, 220, 255);
    let bad = ColorRgba::new(255, 0, 0, 255);

    assert_eq!(mgr.present(s1, id1, &[DrawCommand::Clear(c1)]), Ok(1));
    assert_eq!(mgr.present(s2, id2, &[DrawCommand::Clear(c2)]), Ok(1));

    assert_eq!(
        mgr.present(
            s1,
            id1,
            &[
                DrawCommand::Clear(bad),
                DrawCommand::FillRect {
                    rect: Rect::new(6, 0, 4, 2).unwrap(),
                    color: bad,
                },
            ]
        ),
        Err(SurfaceError::InvalidCommand)
    );
    assert_eq!(
        mgr.resize(s1, id1, 17, 4),
        Err(SurfaceError::BudgetExceeded)
    );
    assert_eq!(
        mgr.resize(s1, id1, 0, 0),
        Err(SurfaceError::InvalidDimensions)
    );
    assert_eq!(mgr.frame_seq(s1, id1), Ok(1));
    assert_eq!(mgr.dimensions(s1, id1), Ok((8, 8)));
    assert_eq!(mgr.pixel(s1, id1, 0, 0), Ok(Some(c1)));
    assert_eq!(mgr.pixel(s2, id2, 0, 0), Ok(Some(c2)));

    assert_eq!(mgr.resize(s2, id1, 4, 4), Err(SurfaceError::WrongOwner));

    mgr.close_session(s1);
    assert_eq!(mgr.state(s1, id1), Err(SurfaceError::SurfaceNotFound));
    assert_eq!(
        mgr.present(s1, id1, &[DrawCommand::Clear(c1)]),
        Err(SurfaceError::SurfaceNotFound)
    );
    assert_eq!(
        mgr.resize(s1, id1, 4, 4),
        Err(SurfaceError::SurfaceNotFound)
    );
    assert_eq!(mgr.pixel(s1, id1, 0, 0), Err(SurfaceError::SurfaceNotFound));
    assert_eq!(mgr.framebuffer(s1, id1), Err(SurfaceError::SurfaceNotFound));
    assert_eq!(mgr.destroy(s1, id1), Err(SurfaceError::SurfaceNotFound));

    assert_eq!(mgr.present(s2, id2, &[DrawCommand::Clear(c1)]), Ok(2));
    assert_eq!(mgr.pixel(s2, id2, 0, 0), Ok(Some(c1)));
}
