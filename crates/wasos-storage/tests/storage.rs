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
