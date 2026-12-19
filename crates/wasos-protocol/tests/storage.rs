use wasos_protocol::{
    STORAGE_DEFAULT_MAX_KEYS_PER_ORIGIN, STORAGE_DEFAULT_MAX_ORIGINS,
    STORAGE_DEFAULT_MAX_VALUE_BYTES, STORAGE_DEFAULT_ORIGIN_QUOTA_BYTES,
    STORAGE_DEFAULT_TOTAL_QUOTA_BYTES, STORAGE_HARD_MAX_KEYS_PER_ORIGIN, STORAGE_HARD_MAX_ORIGINS,
    STORAGE_HARD_MAX_VALUE_BYTES, STORAGE_KEY_MAX_BYTES, StorageError, StorageKey, StorageLimits,
    StorageStats,
};

#[test]
fn storage_contract_valid() {
    let defaults = StorageLimits::default();
    assert_eq!(defaults.max_origins, STORAGE_DEFAULT_MAX_ORIGINS);
    assert_eq!(
        defaults.max_keys_per_origin,
        STORAGE_DEFAULT_MAX_KEYS_PER_ORIGIN
    );
    assert_eq!(defaults.max_value_bytes, STORAGE_DEFAULT_MAX_VALUE_BYTES);
    assert_eq!(
        defaults.max_origin_bytes,
        STORAGE_DEFAULT_ORIGIN_QUOTA_BYTES
    );
    assert_eq!(defaults.max_total_bytes, STORAGE_DEFAULT_TOTAL_QUOTA_BYTES);

    let custom = StorageLimits::new(4, 16, 1024, 4096, 8192).expect("valid limits");
    assert_eq!(custom.max_origins, 4);
    assert_eq!(custom.max_keys_per_origin, 16);
    assert_eq!(custom.max_value_bytes, 1024);
    assert_eq!(custom.max_origin_bytes, 4096);
    assert_eq!(custom.max_total_bytes, 8192);

    let hard_edge = StorageLimits::new(
        STORAGE_HARD_MAX_ORIGINS,
        STORAGE_HARD_MAX_KEYS_PER_ORIGIN,
        STORAGE_HARD_MAX_VALUE_BYTES,
        STORAGE_HARD_MAX_VALUE_BYTES as u64,
        STORAGE_HARD_MAX_VALUE_BYTES as u64,
    )
    .expect("hard upper bounds valid");
    assert_eq!(hard_edge.max_value_bytes, STORAGE_HARD_MAX_VALUE_BYTES);

    for raw in ["a", "theme.v2", "user-prefs_1", "A09", "a.b.c"] {
        let key = StorageKey::new(raw).expect("valid storage key");
        assert_eq!(key.as_str(), raw);
    }

    let max_key = "k".repeat(STORAGE_KEY_MAX_BYTES);
    assert_eq!(StorageKey::new(&max_key).unwrap().as_str().len(), 128);

    let stats = StorageStats::default();
    assert_eq!(stats.active_origins, 0);
    assert_eq!(stats.total_keys, 0);
    assert_eq!(stats.total_bytes, 0);
    assert!(!stats.persistent);
}

#[test]
fn malformed_storage_limits_and_keys() {
    assert_eq!(
        StorageLimits::new(0, 10, 10, 10, 10),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(10, 0, 10, 10, 10),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(10, 10, 0, 10, 10),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(10, 10, 10, 0, 10),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(10, 10, 10, 10, 0),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(10, 10, 200, 100, 1000),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(10, 10, 100, 2000, 1000),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(STORAGE_HARD_MAX_ORIGINS + 1, 10, 10, 10, 10),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(1, STORAGE_HARD_MAX_KEYS_PER_ORIGIN + 1, 10, 10, 10),
        Err(StorageError::InvalidLimits)
    );
    assert_eq!(
        StorageLimits::new(
            1,
            1,
            STORAGE_HARD_MAX_VALUE_BYTES + 1,
            (STORAGE_HARD_MAX_VALUE_BYTES + 1) as u64,
            (STORAGE_HARD_MAX_VALUE_BYTES + 1) as u64,
        ),
        Err(StorageError::InvalidLimits)
    );

    let too_long = "x".repeat(STORAGE_KEY_MAX_BYTES + 1);
    for bad in [
        "",
        ".",
        "..",
        ".hidden",
        "a..b",
        "a/b",
        "a\\b",
        "a b",
        "a:b",
        "a\0b",
        "a\nb",
        "café",
        too_long.as_str(),
    ] {
        assert_eq!(
            StorageKey::new(bad),
            Err(StorageError::InvalidKey),
            "key must be rejected: {bad:?}"
        );
    }
}
