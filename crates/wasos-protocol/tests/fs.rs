use wasos_protocol::{FileError, FileHandle, FileLimits, FileRights};

#[test]
fn file_types() {
    let h1 = FileHandle {
        id: 1,
        generation: 1,
    };
    let h2 = FileHandle {
        id: 1,
        generation: 2,
    };
    assert_ne!(h1, h2);

    assert!(FileRights::Read.can_read());
    assert!(!FileRights::Read.can_write());
    assert!(!FileRights::Read.can_export());

    assert!(!FileRights::Write.can_read());
    assert!(FileRights::Write.can_write());
    assert!(!FileRights::Write.can_export());

    assert!(!FileRights::Export.can_read());
    assert!(!FileRights::Export.can_write());
    assert!(FileRights::Export.can_export());

    let defaults = FileLimits::default();
    assert_eq!(defaults.max_grants, 32);
    assert_eq!(defaults.max_read_bytes, 1024 * 1024);
    assert_eq!(defaults.max_write_bytes, 1024 * 1024);

    let custom = FileLimits::new(4, 1024, 2048).unwrap();
    assert_eq!(custom.max_grants, 4);
    assert_eq!(custom.max_read_bytes, 1024);
    assert_eq!(custom.max_write_bytes, 2048);
}

#[test]
fn malformed_file_limits() {
    assert_eq!(
        FileLimits::new(0, 1024, 1024),
        Err(FileError::InvalidLimits)
    );
    assert_eq!(FileLimits::new(4, 0, 1024), Err(FileError::InvalidLimits));
    assert_eq!(FileLimits::new(4, 1024, 0), Err(FileError::InvalidLimits));
}
