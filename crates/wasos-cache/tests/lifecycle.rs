use wasos_cache::{CACHE_PROVIDER_ID, ContentCache};
use wasos_protocol::{CacheError, Provider, SessionId, VerifiedOrigin, sha256};

#[test]
fn cache_lifecycle() {
    assert_eq!(CACHE_PROVIDER_ID, 13);
    let mut cache = ContentCache::new();
    assert_eq!(cache.id(), 13);

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let origin_a = VerifiedOrigin::https("a.example", None).unwrap();
    let origin_b = VerifiedOrigin::https("b.example", None).unwrap();

    let payload = b"shared-stdlib-wasm".to_vec();
    let hash = sha256(&payload);
    cache
        .put_verified(s1, &origin_a, hash, payload.clone())
        .unwrap();

    cache
        .grant_cross_origin(&origin_a, &origin_b, hash)
        .unwrap();
    assert_eq!(cache.get(&origin_b, hash), Ok(payload.clone()));
    assert!(cache.revoke_cross_origin(&origin_b, hash));
    assert_eq!(
        cache.get(&origin_b, hash),
        Err(CacheError::CrossOriginDenied)
    );

    let st1 = cache
        .begin_stage(s1, &origin_a, 8, sha256(b"abcdefgh"))
        .unwrap();
    let st2 = cache
        .begin_stage(s2, &origin_b, 4, sha256(b"1234"))
        .unwrap();
    cache.write_stage(s1, st1, b"abcd").unwrap();
    cache.write_stage(s2, st2, b"1234").unwrap();

    cache.close_session(s1);
    cache.close_session(s1);
    assert_eq!(cache.staged_count(), 1);
    assert_eq!(cache.commit_stage(s2, st2), Ok(sha256(b"1234")));
    assert_eq!(cache.get(&origin_a, hash), Ok(payload));

    cache.stop();
    assert_eq!(cache.entry_count(), 0);
    assert_eq!(cache.total_bytes(), 0);
    assert_eq!(cache.staged_count(), 0);
    assert_eq!(cache.get(&origin_a, hash), Err(CacheError::NotFound));
}

#[test]
fn cache_cross_origin_deny() {
    let mut cache = ContentCache::new();
    let s_closed = SessionId(10);
    let s_owner = SessionId(20);
    let origin_a = VerifiedOrigin::https("a.example", None).unwrap();
    let origin_b = VerifiedOrigin::https("b.example", None).unwrap();

    let payload = b"origin-a-private".to_vec();
    let hash = sha256(&payload);
    cache
        .put_verified(s_owner, &origin_a, hash, payload.clone())
        .unwrap();

    // Lectura desde otro origen sin permiso explícito denegada.
    assert_eq!(
        cache.get(&origin_b, hash),
        Err(CacheError::CrossOriginDenied)
    );

    // Escritura parcial de sesión cerrada descartada y rechazada.
    let partial_hash = sha256(b"incomplete");
    let st = cache
        .begin_stage(s_closed, &origin_b, 10, partial_hash)
        .unwrap();
    cache.write_stage(s_closed, st, b"incom").unwrap();
    cache.close_session(s_closed);
    assert_eq!(cache.commit_stage(s_closed, st), Err(CacheError::NotFound));
    assert_eq!(
        cache.get(&origin_b, partial_hash),
        Err(CacheError::NotFound)
    );

    // Entrada de origin_a sigue intacta.
    assert_eq!(cache.get(&origin_a, hash), Ok(payload));
}
