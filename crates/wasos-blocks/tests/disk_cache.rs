use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use wasos_blocks::{DiskBlockCache, StaticIndex, publish_bao};
use wasos_protocol::{BlockDiskCacheLimits, BlockError, NetUrl, VerifiedOrigin};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wasos-t06-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_payload(len: usize, seed: u32) -> Vec<u8> {
    (0..len)
        .map(|i| {
            let x = (i as u32).wrapping_add(seed);
            ((x.wrapping_mul(37) ^ (x >> 5) ^ (x >> 11)) & 0xFF) as u8
        })
        .collect()
}

fn build_pack(url_str: &str, data: &[u8]) -> (StaticIndex, Vec<u8>) {
    let url = NetUrl::parse_https(url_str).unwrap();
    let mut pack = Vec::new();
    let (header, root) = publish_bao(&url, data, &mut pack).unwrap();
    let index = StaticIndex::open(&header, &url, root, data.len() as u64).unwrap();
    (index, pack)
}

fn proof_for<'a>(index: &StaticIndex, pack: &'a [u8], block_idx: u64) -> &'a [u8] {
    let range = index.proof_range(block_idx * 65536).unwrap();
    &pack[range.start as usize..=range.end as usize]
}

#[test]
fn disk_cache_put_get_and_quota() {
    let dir = TempDir::new("put_get_quota");
    let data = sample_payload(200_123, 7); // 4 bloques: 0, 1, 2, 3
    let (index, pack) = build_pack("https://a.example/data.bao", &data);
    let oa = VerifiedOrigin::https("a.example", None).unwrap();
    let ob = VerifiedOrigin::https("b.example", None).unwrap();

    // Límite que permite 2 entradas por origen y 3 en total.
    let limits =
        BlockDiskCacheLimits::new(128 * 1024, 2 * 128 * 1024, 3 * 128 * 1024, 2, 3).unwrap();
    let cache = DiskBlockCache::open(dir.path(), limits).unwrap();

    // Miss inicial.
    assert_eq!(cache.get_verified_block(&oa, &index, 0), Ok(None));
    assert_eq!(cache.stats().misses, 1);

    let p0 = proof_for(&index, &pack, 0);
    let p1 = proof_for(&index, &pack, 1);
    let p2 = proof_for(&index, &pack, 2);
    let p3 = proof_for(&index, &pack, 3);

    let n0 = cache.put_verified_block(&oa, &index, 0, p0).unwrap();
    let n1 = cache.put_verified_block(&oa, &index, 1, p1).unwrap();
    assert!(n0 > p0.len() && n1 > p1.len());
    assert_eq!(cache.origin_entries(&oa), 2);
    assert_eq!(cache.origin_bytes(&oa), (n0 + n1) as u64);

    // Hit en bloque 0 lo vuelve más reciente que bloque 1.
    let got0 = cache.get_verified_block(&oa, &index, 0).unwrap().unwrap();
    assert_eq!(got0, &data[0..65536]);
    assert_eq!(cache.stats().hits, 1);

    // Guardar un archivo .tmp-* simulando caída previa y comprobar persistencia al reabrir.
    let leftover_tmp = dir.path().join(".tmp-crash");
    fs::write(&leftover_tmp, b"partial-junk").unwrap();
    drop(cache);

    let cache = DiskBlockCache::open(dir.path(), limits).unwrap();
    assert!(!leftover_tmp.exists(), ".tmp-* debió limpiarse al abrir");
    assert_eq!(cache.stats().entries, 2);
    assert_eq!(cache.stats().total_bytes, (n0 + n1) as u64);
    assert_eq!(
        cache.get_verified_block(&oa, &index, 0).unwrap().unwrap(),
        &data[0..65536]
    );

    // Guardar bloque 0 en origen B no desaloja nada todavía (total 3 == max 3).
    cache.put_verified_block(&ob, &index, 0, p0).unwrap();
    assert_eq!(cache.stats().entries, 3);
    assert_eq!(cache.origin_entries(&ob), 1);

    // Bloque 2 en origen A supera cuota por origen (2): debe desalojar LRU de A (bloque 1),
    // manteniendo bloque 0 de A y bloque 0 de B intactos.
    cache.put_verified_block(&oa, &index, 2, p2).unwrap();
    assert_eq!(cache.origin_entries(&oa), 2);
    assert_eq!(cache.origin_entries(&ob), 1);
    assert_eq!(cache.stats().entries, 3);
    assert!(cache.stats().evictions >= 1);
    assert_eq!(cache.get_verified_block(&oa, &index, 1), Ok(None));
    assert_eq!(
        cache.get_verified_block(&oa, &index, 0).unwrap().unwrap(),
        &data[0..65536]
    );
    assert_eq!(
        cache.get_verified_block(&oa, &index, 2).unwrap().unwrap(),
        &data[131072..196608]
    );
    assert_eq!(
        cache.get_verified_block(&ob, &index, 0).unwrap().unwrap(),
        &data[0..65536]
    );

    // Añadir bloque 3 en origen B fuerza desalojo global (total <= 3).
    cache.put_verified_block(&ob, &index, 3, p3).unwrap();
    assert!(cache.stats().entries <= limits.max_total_entries);
    assert!(cache.stats().total_bytes <= limits.max_total_bytes);

    // clear_origin borra solo origen A.
    let removed_a = cache.clear_origin(&oa).unwrap();
    assert!(removed_a >= 1);
    assert_eq!(cache.origin_entries(&oa), 0);
    assert_eq!(cache.origin_bytes(&oa), 0);
    assert!(cache.origin_entries(&ob) >= 1);

    // clear_all deja todo a cero.
    let removed_rest = cache.clear_all().unwrap();
    assert!(removed_rest >= 1);
    let st = cache.stats();
    assert_eq!(st.entries, 0);
    assert_eq!(st.total_bytes, 0);
    assert_eq!(st.origins, 0);
}

#[test]
fn disk_cache_attack_guards() {
    let dir = TempDir::new("attack_guards");
    let ext = TempDir::new("external");
    let data = sample_payload(150_000, 99); // 3 bloques
    let (index, pack) = build_pack("https://a.example/s.bao", &data);
    let oa = VerifiedOrigin::https("a.example", None).unwrap();
    let ob = VerifiedOrigin::https("b.example", None).unwrap();
    let p0 = proof_for(&index, &pack, 0);
    let p1 = proof_for(&index, &pack, 1);

    // Raíz inexistente, archivo regular o symlink deben rechazarse.
    let missing = dir.path().join("does-not-exist");
    assert_eq!(
        DiskBlockCache::open(&missing, BlockDiskCacheLimits::default()).err(),
        Some(BlockError::InvalidLimits)
    );
    let reg_file = ext.path().join("not-a-dir");
    fs::write(&reg_file, b"hello").unwrap();
    assert_eq!(
        DiskBlockCache::open(&reg_file, BlockDiskCacheLimits::default()).err(),
        Some(BlockError::InvalidLimits)
    );
    let root_symlink = dir.path().join("root-link");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(ext.path(), &root_symlink).unwrap();
        assert_eq!(
            DiskBlockCache::open(&root_symlink, BlockDiskCacheLimits::default()).err(),
            Some(BlockError::InvalidLimits)
        );
    }

    let cache_root = dir.path().join("cache");
    fs::create_dir_all(&cache_root).unwrap();
    let limits = BlockDiskCacheLimits::default();
    let cache = DiskBlockCache::open(&cache_root, limits).unwrap();

    // Rechaza prueba Bao corrupta antes de escribir.
    let mut bad_proof = p0.to_vec();
    let last = bad_proof.len() - 1;
    bad_proof[last] ^= 0xFF;
    assert_eq!(
        cache.put_verified_block(&oa, &index, 0, &bad_proof),
        Err(BlockError::HashMismatch)
    );
    assert_eq!(cache.stats().entries, 0);

    // Rechaza entrada que excede max_entry_bytes sin dañar existentes.
    let tight_entry = BlockDiskCacheLimits::new(1024, 4096, 8192, 2, 4).unwrap();
    let tight_cache = DiskBlockCache::open(&cache_root, tight_entry).unwrap();
    assert_eq!(
        tight_cache.put_verified_block(&oa, &index, 0, p0),
        Err(BlockError::QuotaExceeded)
    );
    assert_eq!(tight_cache.stats().entries, 0);
    drop(tight_cache);

    // Guardar entrada sana para ataques de manipulación en disco.
    cache.put_verified_block(&oa, &index, 0, p0).unwrap();
    let path_a0 = cache.cache_path(&oa, index.root(), index.size(), 0);
    let clean_bytes = fs::read(&path_a0).unwrap();

    // 1. Bit flip en prueba Bao.
    let mut flipped_proof = clean_bytes.clone();
    let last = flipped_proof.len() - 1;
    flipped_proof[last] ^= 0x01;
    fs::write(&path_a0, &flipped_proof).unwrap();
    assert_eq!(
        cache.get_verified_block(&oa, &index, 0),
        Err(BlockError::HashMismatch)
    );
    assert!(!path_a0.exists());
    assert_eq!(cache.stats().entries, 0);
    assert_eq!(cache.stats().total_bytes, 0);
    assert_eq!(cache.stats().revalidation_failures, 1);

    // 2. Bit flip en cabecera de 92 bytes.
    fs::create_dir_all(path_a0.parent().unwrap()).unwrap();
    let mut flipped_hdr = clean_bytes.clone();
    flipped_hdr[10] ^= 0x01;
    fs::write(&path_a0, &flipped_hdr).unwrap();
    assert_eq!(
        cache.get_verified_block(&oa, &index, 0),
        Err(BlockError::HashMismatch)
    );
    assert!(!path_a0.exists());
    assert_eq!(cache.stats().revalidation_failures, 2);

    // 3. Archivo truncado.
    fs::create_dir_all(path_a0.parent().unwrap()).unwrap();
    fs::write(&path_a0, &clean_bytes[..clean_bytes.len() - 1]).unwrap();
    assert_eq!(
        cache.get_verified_block(&oa, &index, 0),
        Err(BlockError::HashMismatch)
    );
    assert!(!path_a0.exists());
    assert_eq!(cache.stats().revalidation_failures, 3);

    // 4. Byte extra al final.
    fs::create_dir_all(path_a0.parent().unwrap()).unwrap();
    let mut extended = clean_bytes.clone();
    extended.push(0x42);
    fs::write(&path_a0, &extended).unwrap();
    assert_eq!(
        cache.get_verified_block(&oa, &index, 0),
        Err(BlockError::HashMismatch)
    );
    assert!(!path_a0.exists());
    assert_eq!(cache.stats().revalidation_failures, 4);

    // 5. Copia entre orígenes: copiar archivo válido de A en la ruta esperada de B.
    let path_b0 = cache.cache_path(&ob, index.root(), index.size(), 0);
    fs::create_dir_all(path_b0.parent().unwrap()).unwrap();
    fs::write(&path_b0, &clean_bytes).unwrap();
    assert_eq!(
        cache.get_verified_block(&ob, &index, 0),
        Err(BlockError::HashMismatch)
    );
    assert!(!path_b0.exists());
    assert_eq!(cache.stats().revalidation_failures, 5);

    // 6. Sustitución de archivo y de directorio de origen por symlink.
    #[cfg(unix)]
    {
        let secret = ext.path().join("secret.txt");
        fs::write(&secret, b"TOP-SECRET").unwrap();
        fs::create_dir_all(path_a0.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&secret, &path_a0).unwrap();
        assert_eq!(
            cache.get_verified_block(&oa, &index, 0),
            Err(BlockError::HashMismatch)
        );
        assert!(
            fs::symlink_metadata(&path_a0).is_err(),
            "symlink malicioso debió eliminarse"
        );
        assert_eq!(fs::read(&secret).unwrap(), b"TOP-SECRET");
        assert_eq!(cache.stats().revalidation_failures, 6);

        let origin_b_dir = path_b0.parent().unwrap();
        let _ = fs::remove_dir_all(origin_b_dir);
        std::os::unix::fs::symlink(ext.path(), origin_b_dir).unwrap();
        assert_eq!(
            cache.get_verified_block(&ob, &index, 0),
            Err(BlockError::HashMismatch)
        );
        assert_eq!(
            cache.put_verified_block(&ob, &index, 0, p0),
            Err(BlockError::HashMismatch)
        );
        assert!(secret.exists(), "directorio externo debió seguir intacto");
        assert_eq!(fs::read(&secret).unwrap(), b"TOP-SECRET");
    }

    // 7. Reabrir con cuotas más estrictas desaloja el exceso existente en disco.
    cache.put_verified_block(&oa, &index, 0, p0).unwrap();
    cache.put_verified_block(&oa, &index, 1, p1).unwrap();
    assert_eq!(cache.stats().entries, 2);
    drop(cache);

    let smaller = BlockDiskCacheLimits::new(128 * 1024, 128 * 1024, 128 * 1024, 1, 1).unwrap();
    let reopened = DiskBlockCache::open(&cache_root, smaller).unwrap();
    assert_eq!(reopened.stats().entries, 1);
    assert!(reopened.stats().total_bytes <= smaller.max_total_bytes);
    assert!(reopened.stats().evictions >= 1);
}
