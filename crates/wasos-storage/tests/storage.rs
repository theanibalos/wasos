use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use wasos_protocol::Provider;
use wasos_protocol::{StorageBridge, StorageError, StorageLimits, VerifiedOrigin};
use wasos_storage::{STORAGE_PROVIDER_ID, StorageService};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "wasos-storage-test-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn storage_origin_quota_and_persistence() {
    let dir = TempDir::new("persist");
    let limits = StorageLimits::new(3, 4, 64, 100, 150).unwrap();
    let o1 = VerifiedOrigin::https("app-a.example", None).unwrap();
    let o2 = VerifiedOrigin::https("app-b.example", None).unwrap();

    {
        let mut svc = StorageService::open_dir(&dir.0, limits).unwrap();
        assert_eq!(svc.id(), STORAGE_PROVIDER_ID);
        assert!(svc.stats().persistent);

        svc.set(&o1, "Prefs", b"hello-1").unwrap();
        svc.set(&o1, "prefs", b"hello-2").unwrap();
        assert_eq!(svc.get(&o1, "Prefs").unwrap(), Some(b"hello-1".to_vec()));
        assert_eq!(svc.get(&o1, "prefs").unwrap(), Some(b"hello-2".to_vec()));
        assert_eq!(svc.get(&o2, "Prefs").unwrap(), None);
        assert_eq!(svc.list_keys(&o1).unwrap(), vec!["Prefs", "prefs"]);
        assert_eq!(svc.origin_bytes(&o1).unwrap(), 14);

        // Overwriting a key replaces its quota accounting cleanly.
        svc.set(&o1, "prefs", &[b'x'; 50]).unwrap();
        assert_eq!(svc.origin_bytes(&o1).unwrap(), 57);

        // Second origin uses remaining global budget.
        svc.set(&o2, "state", &[b'y'; 60]).unwrap();
        assert_eq!(svc.stats().active_origins, 2);
        assert_eq!(svc.stats().total_keys, 3);
        assert_eq!(svc.stats().total_bytes, 117);
    }

    // Reopen from disk and confirm persistence + accounting survive restart.
    let mut reopened = StorageService::open_dir(&dir.0, limits).unwrap();
    assert_eq!(reopened.stats().active_origins, 2);
    assert_eq!(reopened.stats().total_keys, 3);
    assert_eq!(reopened.stats().total_bytes, 117);
    assert_eq!(
        reopened.get(&o1, "Prefs").unwrap(),
        Some(b"hello-1".to_vec())
    );
    assert_eq!(reopened.get(&o1, "prefs").unwrap(), Some(vec![b'x'; 50]));
    assert_eq!(reopened.get(&o2, "state").unwrap(), Some(vec![b'y'; 60]));

    // Deleting and clearing only affect the target origin.
    assert!(reopened.delete(&o1, "Prefs").unwrap());
    assert!(!reopened.delete(&o1, "Prefs").unwrap());
    assert_eq!(reopened.get(&o1, "Prefs").unwrap(), None);
    assert_eq!(reopened.origin_bytes(&o1).unwrap(), 50);

    reopened.clear_origin(&o1).unwrap();
    assert_eq!(reopened.stats().active_origins, 1);
    assert_eq!(reopened.stats().total_bytes, 60);
    assert_eq!(reopened.get(&o2, "state").unwrap(), Some(vec![b'y'; 60]));
}

#[test]
fn storage_isolation_traversal_and_quota_attack() {
    let dir = TempDir::new("attack");
    let limits = StorageLimits::new(2, 2, 32, 48, 60).unwrap();
    let o1 = VerifiedOrigin::https("site.example", None).unwrap();
    let o2 = VerifiedOrigin::https("site.example", Some(8443)).unwrap();
    let o3 = VerifiedOrigin::local("tool").unwrap();

    let mut svc = StorageService::open_dir(&dir.0, limits).unwrap();

    // Key traversal / invalid characters rejected.
    for bad in ["../secret", "a/b", "a\\b", ".hidden", "", "a\0b"] {
        assert_eq!(svc.set(&o1, bad, b"1"), Err(StorageError::InvalidKey));
        assert_eq!(svc.get(&o1, bad), Err(StorageError::InvalidKey));
        assert_eq!(svc.delete(&o1, bad), Err(StorageError::InvalidKey));
    }

    // Value size limit, key limit, origin quota, global quota, and origin limit.
    assert_eq!(
        svc.set(&o1, "big", &[0u8; 33]),
        Err(StorageError::ValueTooLarge)
    );
    svc.set(&o1, "k1", &[1u8; 30]).unwrap();
    assert_eq!(
        svc.set(&o1, "k2", &[2u8; 19]),
        Err(StorageError::QuotaExceeded)
    );
    svc.set(&o1, "k2", &[2u8; 18]).unwrap();
    assert_eq!(svc.set(&o1, "k3", b"x"), Err(StorageError::KeyLimitReached));

    // Port isolation: https://site.example != https://site.example:8443.
    assert_eq!(svc.get(&o2, "k1").unwrap(), None);
    assert_eq!(
        svc.set(&o2, "k1", &[3u8; 13]),
        Err(StorageError::QuotaExceeded)
    );
    svc.set(&o2, "k1", &[3u8; 12]).unwrap();
    assert_eq!(
        svc.set(&o3, "k1", b"x"),
        Err(StorageError::OriginLimitReached)
    );

    // Tampered file header on disk must be rejected on reopen.
    let corrupt_dir = TempDir::new("corrupt");
    {
        let mut s = StorageService::open_dir(&corrupt_dir.0, limits).unwrap();
        s.set(&o1, "ok", b"data").unwrap();
    }
    let origin_subdir = fs::read_dir(&corrupt_dir.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let record_file = fs::read_dir(&origin_subdir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut bytes = fs::read(&record_file).unwrap();
    bytes[0] = b'X';
    fs::write(&record_file, &bytes).unwrap();
    assert_eq!(
        StorageService::open_dir(&corrupt_dir.0, limits).err(),
        Some(StorageError::CorruptedState)
    );

    // Symlink inside root must be rejected.
    #[cfg(unix)]
    {
        let sym_dir = TempDir::new("symlink");
        let outside = TempDir::new("outside");
        let link = sym_dir.0.join("0".repeat(64));
        std::os::unix::fs::symlink(&outside.0, &link).unwrap();
        assert_eq!(
            StorageService::open_dir(&sym_dir.0, limits).err(),
            Some(StorageError::SymlinkDenied)
        );
    }
}

#[test]
fn storage_nofollow_openat_roundtrip() {
    let dir = TempDir::new("nofollow-rt");
    let limits = StorageLimits::new(4, 8, 128, 256, 512).unwrap();
    let o1 = VerifiedOrigin::https("notes.example", None).unwrap();
    let o2 = VerifiedOrigin::https("reader.example", None).unwrap();

    {
        let mut svc = StorageService::open_dir(&dir.0, limits).unwrap();
        assert!(svc.stats().persistent);

        svc.set(&o1, "k1", b"alpha").unwrap();
        svc.set(&o1, "k2", b"beta").unwrap();
        svc.set(&o2, "k1", b"gamma").unwrap();

        assert_eq!(svc.get(&o1, "k1").unwrap(), Some(b"alpha".to_vec()));
        assert_eq!(svc.get(&o1, "k2").unwrap(), Some(b"beta".to_vec()));
        assert_eq!(svc.get(&o2, "k1").unwrap(), Some(b"gamma".to_vec()));
        assert_eq!(svc.origin_bytes(&o1).unwrap(), 9);
        assert_eq!(svc.origin_bytes(&o2).unwrap(), 5);

        // Overwrite existing key atomically.
        svc.set(&o1, "k1", b"alpha-updated").unwrap();
        assert_eq!(svc.get(&o1, "k1").unwrap(), Some(b"alpha-updated".to_vec()));
        assert_eq!(svc.origin_bytes(&o1).unwrap(), 17);

        // Delete one key and verify accounting.
        assert!(svc.delete(&o1, "k2").unwrap());
        assert!(!svc.delete(&o1, "k2").unwrap());
        assert_eq!(svc.get(&o1, "k2").unwrap(), None);
        assert_eq!(svc.origin_bytes(&o1).unwrap(), 13);
        assert_eq!(svc.stats().total_keys, 2);
        assert_eq!(svc.stats().total_bytes, 18);
    }

    // Reopen from disk and verify persisted data + isolation.
    let mut reopened = StorageService::open_dir(&dir.0, limits).unwrap();
    assert_eq!(reopened.stats().active_origins, 2);
    assert_eq!(reopened.stats().total_keys, 2);
    assert_eq!(reopened.stats().total_bytes, 18);
    assert_eq!(
        reopened.get(&o1, "k1").unwrap(),
        Some(b"alpha-updated".to_vec())
    );
    assert_eq!(reopened.get(&o2, "k1").unwrap(), Some(b"gamma".to_vec()));

    // Clear one origin leaving the other intact.
    reopened.clear_origin(&o1).unwrap();
    assert_eq!(reopened.stats().active_origins, 1);
    assert_eq!(reopened.stats().total_keys, 1);
    assert_eq!(reopened.stats().total_bytes, 5);
    assert_eq!(reopened.get(&o1, "k1").unwrap(), None);
    assert_eq!(reopened.get(&o2, "k1").unwrap(), Some(b"gamma".to_vec()));

    // Wipe remaining state cleanly.
    reopened.wipe_all().unwrap();
    assert_eq!(reopened.stats().active_origins, 0);
    assert_eq!(reopened.stats().total_keys, 0);
    assert_eq!(reopened.stats().total_bytes, 0);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn storage_symlink_and_hardlink_attack() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let limits = StorageLimits::new(4, 8, 128, 256, 512).unwrap();
        let o1 = VerifiedOrigin::https("victim.example", None).unwrap();

        // Case A: Root directory is a symlink.
        let outside_root = TempDir::new("hl-root-out");
        let root_link_parent = TempDir::new("hl-root-parent");
        let root_link = root_link_parent.0.join("storage-link");
        symlink(&outside_root.0, &root_link).unwrap();
        assert_eq!(
            StorageService::open_dir(&root_link, limits).err(),
            Some(StorageError::SymlinkDenied)
        );

        // Case B: Hardlink in .wst record rejected during open_dir / scan_disk.
        let dir_b = TempDir::new("hl-scan");
        let ext_b_dir = TempDir::new("hl-scan-ext");
        let ext_b_file = ext_b_dir.0.join("secret.wst");
        let (origin_dir_b, record_path_b) = {
            let mut svc = StorageService::open_dir(&dir_b.0, limits).unwrap();
            svc.set(&o1, "k", b"payload").unwrap();
            let od = fs::read_dir(&dir_b.0)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let rf = fs::read_dir(&od).unwrap().next().unwrap().unwrap().path();
            (od, rf)
        };
        let original_bytes_b = fs::read(&record_path_b).unwrap();
        fs::write(&ext_b_file, &original_bytes_b).unwrap();
        fs::remove_file(&record_path_b).unwrap();
        fs::hard_link(&ext_b_file, &record_path_b).unwrap();
        assert!(origin_dir_b.exists());
        assert_eq!(
            StorageService::open_dir(&dir_b.0, limits).err(),
            Some(StorageError::SymlinkDenied)
        );
        assert_eq!(fs::read(&ext_b_file).unwrap(), original_bytes_b);

        // Case C: Hardlink swapped in live after open_dir.
        let dir_c = TempDir::new("hl-live");
        let ext_c_dir = TempDir::new("hl-live-ext");
        let ext_c_file = ext_c_dir.0.join("external.txt");
        let mut svc_c = StorageService::open_dir(&dir_c.0, limits).unwrap();
        svc_c.set(&o1, "k", b"secret-v1").unwrap();
        let origin_dir_c = fs::read_dir(&dir_c.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let record_path_c = fs::read_dir(&origin_dir_c)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let original_bytes_c = fs::read(&record_path_c).unwrap();
        fs::write(&ext_c_file, &original_bytes_c).unwrap();
        fs::remove_file(&record_path_c).unwrap();
        fs::hard_link(&ext_c_file, &record_path_c).unwrap();

        assert_eq!(svc_c.get(&o1, "k"), Err(StorageError::SymlinkDenied));
        assert_eq!(
            svc_c.set(&o1, "k", b"overwrite"),
            Err(StorageError::SymlinkDenied)
        );
        assert_eq!(svc_c.delete(&o1, "k"), Err(StorageError::SymlinkDenied));
        assert_eq!(fs::read(&ext_c_file).unwrap(), original_bytes_c);

        // Case D: Symlink swapped in live for .wst record.
        let dir_d = TempDir::new("sym-live-file");
        let ext_d_dir = TempDir::new("sym-live-file-ext");
        let ext_d_file = ext_d_dir.0.join("external.txt");
        fs::write(&ext_d_file, b"do-not-touch").unwrap();
        let mut svc_d = StorageService::open_dir(&dir_d.0, limits).unwrap();
        svc_d.set(&o1, "k", b"val").unwrap();
        let origin_dir_d = fs::read_dir(&dir_d.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let record_path_d = fs::read_dir(&origin_dir_d)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::remove_file(&record_path_d).unwrap();
        symlink(&ext_d_file, &record_path_d).unwrap();

        assert_eq!(svc_d.get(&o1, "k"), Err(StorageError::SymlinkDenied));
        assert_eq!(
            svc_d.set(&o1, "k", b"overwrite"),
            Err(StorageError::SymlinkDenied)
        );
        assert_eq!(svc_d.delete(&o1, "k"), Err(StorageError::SymlinkDenied));
        assert_eq!(fs::read(&ext_d_file).unwrap(), b"do-not-touch");

        // Case E: Symlink swapped in live for origin subdirectory.
        let dir_e = TempDir::new("sym-live-dir");
        let ext_e_dir = TempDir::new("sym-live-dir-ext");
        let ext_e_marker = ext_e_dir.0.join("marker.txt");
        fs::write(&ext_e_marker, b"external-dir").unwrap();
        let mut svc_e = StorageService::open_dir(&dir_e.0, limits).unwrap();
        svc_e.set(&o1, "k", b"val").unwrap();
        let origin_dir_e = fs::read_dir(&dir_e.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::remove_dir_all(&origin_dir_e).unwrap();
        symlink(&ext_e_dir.0, &origin_dir_e).unwrap();

        assert_eq!(svc_e.get(&o1, "k"), Err(StorageError::SymlinkDenied));
        assert_eq!(
            svc_e.set(&o1, "k", b"overwrite"),
            Err(StorageError::SymlinkDenied)
        );
        assert_eq!(svc_e.delete(&o1, "k"), Err(StorageError::SymlinkDenied));
        assert_eq!(svc_e.clear_origin(&o1), Err(StorageError::SymlinkDenied));
        assert_eq!(fs::read(&ext_e_marker).unwrap(), b"external-dir");
    }
}
