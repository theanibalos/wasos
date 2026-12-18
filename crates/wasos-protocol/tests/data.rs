use wasos_protocol::{
    BufferError, BufferHandle, BufferRange, BufferRights, DataPlaneLimits, LeaseId,
};

#[test]
fn buffer_types() {
    let h1 = BufferHandle {
        id: 1,
        generation: 1,
    };
    let h2 = BufferHandle {
        id: 1,
        generation: 2,
    };
    assert_eq!(h1, h1);
    assert_ne!(h1, h2);
    assert!(LeaseId(1) < LeaseId(2));

    assert!(BufferRights::Read.can_read());
    assert!(!BufferRights::Read.can_write());
    assert!(!BufferRights::Write.can_read());
    assert!(BufferRights::Write.can_write());
    assert!(BufferRights::ReadWrite.can_read());
    assert!(BufferRights::ReadWrite.can_write());

    assert_eq!(
        BufferRange::checked(0, 0, 0),
        Ok(BufferRange { offset: 0, len: 0 })
    );
    let r1 = BufferRange::checked(0, 16, 16).unwrap();
    assert_eq!(r1.end(), Some(16));
    let r2 = BufferRange::checked(8, 8, 16).unwrap();
    assert_eq!(r2.end(), Some(16));

    let defaults = DataPlaneLimits::default();
    assert_eq!(defaults.max_buffers, 64);
    assert_eq!(defaults.max_buffer_bytes, 1024 * 1024);
    assert_eq!(defaults.max_session_bytes, 4 * 1024 * 1024);
    assert_eq!(defaults.max_total_bytes, 16 * 1024 * 1024);

    let custom = DataPlaneLimits::new(4, 1024, 2048, 4096).unwrap();
    assert_eq!(custom.max_buffers, 4);
    assert_eq!(custom.max_buffer_bytes, 1024);
    assert_eq!(custom.max_session_bytes, 2048);
    assert_eq!(custom.max_total_bytes, 4096);
}

#[test]
fn malformed_range() {
    for (offset, len, capacity) in [
        (usize::MAX, 1, usize::MAX),
        (1, usize::MAX, usize::MAX),
        (usize::MAX - 4, 10, usize::MAX),
        (0, 17, 16),
        (16, 1, 16),
        (17, 0, 16),
    ] {
        assert_eq!(
            BufferRange::checked(offset, len, capacity),
            Err(BufferError::OutOfBounds),
            "rango aceptado: {offset}..+{len} / {capacity}"
        );
    }

    assert_eq!(
        BufferRange {
            offset: usize::MAX,
            len: 1
        }
        .end(),
        None
    );

    for (max_buffers, max_buffer_bytes, max_session_bytes, max_total_bytes) in [
        (0, 1024, 2048, 4096),
        (4, 0, 2048, 4096),
        (4, 1024, 512, 4096),
        (4, 1024, 2048, 1024),
    ] {
        assert_eq!(
            DataPlaneLimits::new(
                max_buffers,
                max_buffer_bytes,
                max_session_bytes,
                max_total_bytes
            ),
            Err(BufferError::InvalidLimits)
        );
    }
}
