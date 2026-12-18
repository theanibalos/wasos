use wasos_data::DataPlane;
use wasos_protocol::{BufferError, BufferRange, BufferRights, DataPlaneLimits, SessionId};

#[test]
fn buffer_alloc() {
    let default_plane = DataPlane::default();
    assert_eq!(default_plane.limits(), DataPlaneLimits::default());
    assert_eq!(default_plane.active_buffers(), 0);
    assert_eq!(default_plane.total_bytes(), 0);

    let limits = DataPlaneLimits::new(4, 64, 96, 128).unwrap();
    let mut plane = DataPlane::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    let h1 = plane.allocate(s1, 64, BufferRights::ReadWrite).unwrap();
    let h2 = plane.allocate(s1, 32, BufferRights::ReadWrite).unwrap();
    let h3 = plane.allocate(s2, 32, BufferRights::ReadWrite).unwrap();

    assert_eq!(plane.active_buffers(), 3);
    assert_eq!(plane.total_bytes(), 128);
    assert_eq!(plane.session_bytes(s1), 96);
    assert_eq!(plane.session_bytes(s2), 32);
    assert_eq!(plane.capacity(s1, h1), Ok(64));

    assert_eq!(
        plane.read(s1, h1, BufferRange::checked(0, 64, 64).unwrap()),
        Ok(&[0u8; 64][..])
    );

    plane.write(s1, h1, 0, b"wasos").unwrap();
    plane.write(s1, h1, 10, b"data-plane").unwrap();

    assert_eq!(
        plane.read(s1, h1, BufferRange::checked(0, 5, 64).unwrap()),
        Ok(&b"wasos"[..])
    );
    assert_eq!(
        plane.read(s1, h1, BufferRange::checked(5, 5, 64).unwrap()),
        Ok(&[0u8; 5][..])
    );
    assert_eq!(
        plane.read(s1, h1, BufferRange::checked(10, 10, 64).unwrap()),
        Ok(&b"data-plane"[..])
    );
    assert_eq!(
        plane.read(s1, h1, BufferRange::checked(64, 0, 64).unwrap()),
        Ok(&[][..])
    );

    plane.free(s1, h1).unwrap();
    plane.free(s1, h2).unwrap();
    plane.free(s2, h3).unwrap();

    assert_eq!(plane.active_buffers(), 0);
    assert_eq!(plane.total_bytes(), 0);
    assert_eq!(plane.session_bytes(s1), 0);
    assert_eq!(plane.session_bytes(s2), 0);

    let new_h = plane.allocate(s1, 64, BufferRights::ReadWrite).unwrap();
    assert_eq!(plane.active_buffers(), 1);
    assert_eq!(plane.total_bytes(), 64);
    assert_eq!(plane.session_bytes(s1), 64);
    if new_h.id == h1.id {
        assert!(new_h.generation > h1.generation);
    }
}

#[test]
fn buffer_quota() {
    let invalid = DataPlaneLimits {
        max_buffers: 2,
        max_buffer_bytes: 64,
        max_session_bytes: 32,
        max_total_bytes: 128,
    };
    assert!(matches!(
        DataPlane::with_limits(invalid),
        Err(BufferError::InvalidLimits)
    ));

    let limits = DataPlaneLimits::new(3, 64, 80, 96).unwrap();
    let mut plane = DataPlane::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    assert_eq!(
        plane.allocate(s1, 0, BufferRights::ReadWrite),
        Err(BufferError::InvalidSize)
    );
    assert_eq!(
        plane.allocate(s1, 65, BufferRights::ReadWrite),
        Err(BufferError::QuotaExceeded)
    );
    assert_eq!(plane.active_buffers(), 0);
    assert_eq!(plane.total_bytes(), 0);

    let h1 = plane.allocate(s1, 64, BufferRights::ReadWrite).unwrap();
    assert_eq!(
        plane.allocate(s1, 17, BufferRights::ReadWrite),
        Err(BufferError::QuotaExceeded)
    );
    assert_eq!(plane.active_buffers(), 1);
    assert_eq!(plane.total_bytes(), 64);
    assert_eq!(plane.session_bytes(s1), 64);

    let h2 = plane.allocate(s2, 16, BufferRights::ReadWrite).unwrap();
    assert_eq!(
        plane.allocate(s2, 17, BufferRights::ReadWrite),
        Err(BufferError::QuotaExceeded)
    );
    assert_eq!(plane.active_buffers(), 2);
    assert_eq!(plane.total_bytes(), 80);
    assert_eq!(plane.session_bytes(s2), 16);

    let h3 = plane.allocate(s2, 8, BufferRights::ReadWrite).unwrap();
    assert_eq!(
        plane.allocate(s1, 8, BufferRights::ReadWrite),
        Err(BufferError::QuotaExceeded)
    );
    assert_eq!(plane.active_buffers(), 3);
    assert_eq!(plane.total_bytes(), 88);

    plane.write(s1, h1, 0, b"secret").unwrap();
    assert_eq!(
        plane.write(s1, h1, 60, b"12345"),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(
        plane.write(s1, h1, usize::MAX, b"x"),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(plane.write(s1, h1, 65, b""), Err(BufferError::OutOfBounds));
    assert_eq!(
        plane.read(s1, h1, BufferRange { offset: 60, len: 5 }),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(
        plane.read(
            s1,
            h1,
            BufferRange {
                offset: usize::MAX,
                len: 1,
            }
        ),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(
        plane.read(s1, h1, BufferRange { offset: 65, len: 0 }),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(
        plane.read(s1, h1, BufferRange { offset: 0, len: 6 }),
        Ok(&b"secret"[..])
    );

    assert_eq!(
        plane.read(s2, h1, BufferRange { offset: 0, len: 6 }),
        Err(BufferError::WrongOwner)
    );
    assert_eq!(plane.write(s2, h1, 0, b"pwn"), Err(BufferError::WrongOwner));
    assert_eq!(plane.free(s2, h1), Err(BufferError::WrongOwner));
    assert_eq!(plane.capacity(s2, h1), Err(BufferError::WrongOwner));
    assert_eq!(
        plane.read(s1, h1, BufferRange { offset: 0, len: 6 }),
        Ok(&b"secret"[..])
    );

    plane.free(s2, h2).unwrap();
    plane.free(s2, h3).unwrap();
    let ro = plane.allocate(s2, 16, BufferRights::Read).unwrap();
    assert_eq!(plane.write(s2, ro, 0, b"nope"), Err(BufferError::ReadOnly));
    assert_eq!(
        plane.read(s2, ro, BufferRange { offset: 0, len: 4 }),
        Ok(&[0u8; 4][..])
    );

    plane.free(s1, h1).unwrap();
    assert_eq!(plane.free(s1, h1), Err(BufferError::StaleHandle));
    assert_eq!(
        plane.read(s1, h1, BufferRange { offset: 0, len: 1 }),
        Err(BufferError::StaleHandle)
    );
    assert_eq!(plane.write(s1, h1, 0, b"a"), Err(BufferError::StaleHandle));
}
