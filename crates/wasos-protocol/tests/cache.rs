use wasos_protocol::{CacheError, CacheLimits, ContentHash, StagingId, sha256};

#[test]
fn cache_types() {
    let empty_hash = sha256(b"");
    assert_eq!(
        empty_hash.to_hex(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let abc_hash = sha256(b"abc");
    assert_eq!(
        abc_hash.to_hex(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(sha256(b"abc"), ContentHash(abc_hash.0));

    let def = CacheLimits::default();
    assert_eq!(def.max_entries, 64);
    assert_eq!(def.max_entry_bytes, 2 * 1024 * 1024);
    assert_eq!(def.max_total_bytes, 16 * 1024 * 1024);

    let custom = CacheLimits::new(8, 1024, 4096).unwrap();
    assert_eq!(custom.max_entries, 8);
    assert_eq!(custom.max_entry_bytes, 1024);
    assert_eq!(custom.max_total_bytes, 4096);

    assert_ne!(StagingId(1), StagingId(2));
}

#[test]
fn malformed_cache_limits() {
    assert_eq!(
        CacheLimits::new(0, 1024, 4096),
        Err(CacheError::InvalidLimits)
    );
    assert_eq!(CacheLimits::new(4, 0, 4096), Err(CacheError::InvalidLimits));
    assert_eq!(CacheLimits::new(4, 1024, 0), Err(CacheError::InvalidLimits));
    assert_eq!(
        CacheLimits::new(4, 8192, 4096),
        Err(CacheError::InvalidLimits)
    );
}
