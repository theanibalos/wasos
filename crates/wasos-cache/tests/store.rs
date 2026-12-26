use wasos_cache::ContentCache;
use wasos_protocol::{CacheError, CacheLimits, SessionId, VerifiedOrigin, sha256};

#[test]
fn cache_put_get() {
    let mut cache = ContentCache::new();
    let s1 = SessionId(1);
    let origin = VerifiedOrigin::https("cdn.example", None).unwrap();
    let payload = b"wasm-module-payload-v1".to_vec();
    let hash = sha256(&payload);

    let stage = cache.begin_stage(s1, &origin, payload.len(), hash).unwrap();
    assert_eq!(cache.staged_count(), 1);
    cache.write_stage(s1, stage, &payload[..8]).unwrap();
    // Antes de commit_stage la entrada no es visible.
    assert_eq!(cache.get(&origin, hash), Err(CacheError::NotFound));
    assert_eq!(cache.entry_count(), 0);

    cache.write_stage(s1, stage, &payload[8..]).unwrap();
    assert_eq!(cache.commit_stage(s1, stage), Ok(hash));
    assert_eq!(cache.staged_count(), 0);
    assert_eq!(cache.entry_count(), 1);
    assert_eq!(cache.total_bytes(), payload.len());
    assert_eq!(cache.get(&origin, hash), Ok(payload));

    let payload2 = b"second-entry".to_vec();
    let hash2 = sha256(&payload2);
    assert_eq!(
        cache.put_verified(s1, &origin, hash2, payload2.clone()),
        Ok(hash2)
    );
    assert_eq!(cache.entry_count(), 2);
    assert_eq!(cache.get(&origin, hash2), Ok(payload2));
}

#[test]
fn cache_integrity() {
    let mut cache = ContentCache::with_limits(CacheLimits::new(2, 32, 48).unwrap()).unwrap();
    let s1 = SessionId(1);
    let origin = VerifiedOrigin::https("apps.example", None).unwrap();

    // 1. Publicación parcial rechazada sin exponerse jamás.
    let partial_hash = sha256(b"0123456789");
    let st = cache.begin_stage(s1, &origin, 10, partial_hash).unwrap();
    cache.write_stage(s1, st, b"0123").unwrap();
    assert_eq!(cache.commit_stage(s1, st), Err(CacheError::PartialWrite));
    assert_eq!(cache.get(&origin, partial_hash), Err(CacheError::NotFound));
    assert_eq!(cache.entry_count(), 0);

    // 2. Hash incorrecto en put_verified rechazado sin publicar.
    let wrong_hash = sha256(b"expected");
    assert_eq!(
        cache.put_verified(s1, &origin, wrong_hash, b"tampered".to_vec()),
        Err(CacheError::IntegrityMismatch)
    );
    assert_eq!(cache.entry_count(), 0);

    // 3. Corrupción en almacenamiento detectada en lectura.
    let data = b"valid-block".to_vec();
    let h = sha256(&data);
    cache.put_verified(s1, &origin, h, data).unwrap();
    assert!(cache.corrupt_for_test(&origin, h));
    assert_eq!(cache.get(&origin, h), Err(CacheError::IntegrityMismatch));

    // 4. Exceso de cuota por entrada, total y por número de entradas.
    let too_big = vec![0xAA; 33];
    assert_eq!(
        cache.begin_stage(s1, &origin, too_big.len(), sha256(&too_big)),
        Err(CacheError::QuotaExceeded)
    );
    let b2 = vec![0xBB; 30];
    cache.put_verified(s1, &origin, sha256(&b2), b2).unwrap();
    let b3 = vec![0xCC; 10]; // total 11 + 30 + 10 = 51 > 48
    assert_eq!(
        cache.put_verified(s1, &origin, sha256(&b3), b3),
        Err(CacheError::QuotaExceeded)
    );
    let b4 = vec![0xDD; 4]; // entrada 3 con 11 + 30 + 4 = 45 <= 48 pero max_entries = 2
    assert_eq!(
        cache.put_verified(s1, &origin, sha256(&b4), b4),
        Err(CacheError::QuotaExceeded)
    );
}
