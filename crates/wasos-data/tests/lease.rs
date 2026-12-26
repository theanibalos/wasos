use wasos_data::{BufferState, DataPlane};
use wasos_protocol::{BufferError, BufferRange, BufferRights, DataPlaneLimits, LeaseId, SessionId};

#[test]
fn buffer_seal_lease() {
    let limits = DataPlaneLimits::new(1, 64, 64, 64).unwrap();
    let mut plane = DataPlane::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let s3 = SessionId(3);

    let h1 = plane.allocate(s1, 64, BufferRights::ReadWrite).unwrap();
    plane.write(s1, h1, 0, b"secret-frame-v1").unwrap();
    plane.write(s1, h1, 60, b"tail").unwrap();
    assert_eq!(plane.state(s1, h1), Ok(BufferState::Mutable));

    plane.seal(s1, h1).unwrap();
    assert_eq!(plane.state(s1, h1), Ok(BufferState::Sealed));
    assert_eq!(
        plane.read(s1, h1, BufferRange::checked(0, 15, 64).unwrap()),
        Ok(&b"secret-frame-v1"[..])
    );

    let l1 = plane.lease(s1, h1, s2).unwrap();
    let l2 = plane.lease(s1, h1, s3).unwrap();
    assert_eq!(plane.active_leases(), 2);
    assert_ne!(l1, l2);

    assert_eq!(plane.lease_capacity(s2, l1), Ok(64));
    assert_eq!(
        plane.read_lease(s2, l1, BufferRange::checked(0, 15, 64).unwrap()),
        Ok(&b"secret-frame-v1"[..])
    );
    assert_eq!(
        plane.read_lease(s2, l1, BufferRange::checked(60, 4, 64).unwrap()),
        Ok(&b"tail"[..])
    );
    assert_eq!(
        plane.read_lease(s3, l2, BufferRange::checked(0, 15, 64).unwrap()),
        Ok(&b"secret-frame-v1"[..])
    );

    plane.return_lease(s2, l1).unwrap();
    assert_eq!(plane.active_leases(), 1);
    assert_eq!(
        plane.read_lease(s3, l2, BufferRange::checked(60, 4, 64).unwrap()),
        Ok(&b"tail"[..])
    );

    plane.return_lease(s3, l2).unwrap();
    assert_eq!(plane.active_leases(), 0);

    plane.free(s1, h1).unwrap();
    assert_eq!(plane.active_buffers(), 0);
    assert_eq!(plane.total_bytes(), 0);
    assert_eq!(plane.session_bytes(s1), 0);

    let h2 = plane.allocate(s2, 64, BufferRights::ReadWrite).unwrap();
    assert_eq!(h2.id, h1.id);
    assert!(h2.generation > h1.generation);
    assert_eq!(plane.state(s2, h2), Ok(BufferState::Mutable));
    assert_eq!(
        plane.read(s2, h2, BufferRange::checked(0, 64, 64).unwrap()),
        Ok(&[0u8; 64][..])
    );
}

#[test]
fn buffer_stale_lease() {
    let limits = DataPlaneLimits::new(1, 32, 32, 32).unwrap();
    let mut plane = DataPlane::with_limits(limits).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let s3 = SessionId(3);

    let h1 = plane.allocate(s1, 32, BufferRights::ReadWrite).unwrap();
    plane.write(s1, h1, 0, b"payload").unwrap();

    assert_eq!(plane.lease(s1, h1, s2), Err(BufferError::NotSealed));
    assert_eq!(plane.seal(s2, h1), Err(BufferError::WrongOwner));

    plane.seal(s1, h1).unwrap();
    assert_eq!(plane.seal(s1, h1), Err(BufferError::Sealed));
    assert_eq!(plane.write(s1, h1, 0, b"mutate"), Err(BufferError::Sealed));
    assert_eq!(
        plane.read(s1, h1, BufferRange::checked(0, 7, 32).unwrap()),
        Ok(&b"payload"[..])
    );
    assert_eq!(plane.lease(s2, h1, s3), Err(BufferError::WrongOwner));

    let l1 = plane.lease(s1, h1, s2).unwrap();
    assert_eq!(
        plane.read_lease(s3, l1, BufferRange::checked(0, 7, 32).unwrap()),
        Err(BufferError::WrongOwner)
    );
    assert_eq!(
        plane.read_lease(s2, l1, BufferRange { offset: 30, len: 3 }),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(
        plane.read_lease(
            s2,
            l1,
            BufferRange {
                offset: usize::MAX,
                len: 1,
            }
        ),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(plane.return_lease(s3, l1), Err(BufferError::WrongOwner));
    assert_eq!(plane.return_lease(s1, l1), Err(BufferError::WrongOwner));
    assert_eq!(plane.active_leases(), 1);

    assert_eq!(plane.free(s1, h1), Err(BufferError::ActiveLeases));
    assert_eq!(plane.state(s1, h1), Ok(BufferState::Sealed));
    assert_eq!(
        plane.read_lease(s2, l1, BufferRange::checked(0, 7, 32).unwrap()),
        Ok(&b"payload"[..])
    );

    plane.return_lease(s2, l1).unwrap();
    assert_eq!(plane.return_lease(s2, l1), Err(BufferError::InvalidLease));
    assert_eq!(
        plane.read_lease(s2, l1, BufferRange::checked(0, 7, 32).unwrap()),
        Err(BufferError::InvalidLease)
    );
    assert_eq!(
        plane.return_lease(s2, LeaseId(999)),
        Err(BufferError::InvalidLease)
    );

    plane.free(s1, h1).unwrap();
    let h2 = plane.allocate(s1, 32, BufferRights::ReadWrite).unwrap();
    assert_eq!(h2.id, h1.id);
    assert!(h2.generation > h1.generation);

    assert_eq!(
        plane.read(s1, h1, BufferRange { offset: 0, len: 1 }),
        Err(BufferError::StaleHandle)
    );
    assert_eq!(plane.write(s1, h1, 0, b"a"), Err(BufferError::StaleHandle));
    assert_eq!(plane.seal(s1, h1), Err(BufferError::StaleHandle));
    assert_eq!(plane.lease(s1, h1, s2), Err(BufferError::StaleHandle));
    assert_eq!(plane.free(s1, h1), Err(BufferError::StaleHandle));
    assert_eq!(plane.state(s1, h1), Err(BufferError::StaleHandle));
    assert_eq!(plane.capacity(s1, h1), Err(BufferError::StaleHandle));

    assert_eq!(plane.state(s1, h2), Ok(BufferState::Mutable));
    assert_eq!(
        plane.read(s1, h2, BufferRange::checked(0, 32, 32).unwrap()),
        Ok(&[0u8; 32][..])
    );
}
