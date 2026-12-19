#[test]
fn storage_feature() {
    #[cfg(not(feature = "storage"))]
    {
        use wasos_protocol::StorageError;
        let host = wasos_app::boot().unwrap();
        assert!(!host.has_storage_backend());
        assert!(!host.provider_ids().contains(&19));
        assert_eq!(host.storage_stats(), Err(StorageError::Unavailable));
    }

    #[cfg(feature = "storage")]
    {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--quiet",
                "--offline",
                "--locked",
                "--no-default-features",
                "--features",
                "storage",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "WasOS: 1 providers\nprovider 19\n"
        );

        let host = wasos_app::boot().unwrap();
        assert!(host.has_storage_backend());
        assert!(host.provider_ids().contains(&19));
        assert_eq!(host.storage_stats(), Ok(wasos_app::StorageStats::default()));
    }
}

#[cfg(feature = "storage")]
mod persistent_tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use wasos_protocol::{StorageError, StorageLimits, VerifiedOrigin};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "wasos-host-storage-{tag}-{}-{n}",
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
    fn host_storage_origin_isolation_and_quota() {
        let dir = TempDir::new("iso");
        let limits = StorageLimits::new(4, 8, 64, 96, 128).unwrap();
        let o1 = VerifiedOrigin::https("notes.example", None).unwrap();
        let o2 = VerifiedOrigin::https("player.example", None).unwrap();

        {
            let host = wasos_app::Host::default();
            host.install_storage_dir(&dir.0, limits).unwrap();
            assert!(host.provider_ids().contains(&19));
            host.storage_set(&o1, "theme", b"dark").unwrap();
            host.storage_set(&o2, "theme", b"light").unwrap();
            assert_eq!(
                host.storage_get(&o1, "theme").unwrap(),
                Some(b"dark".to_vec())
            );
            assert_eq!(
                host.storage_get(&o2, "theme").unwrap(),
                Some(b"light".to_vec())
            );
            assert_eq!(host.storage_origin_bytes(&o1).unwrap(), 4);
            assert_eq!(host.storage_origin_bytes(&o2).unwrap(), 5);
            host.shutdown();
        }

        // Reinstall against same directory and verify persisted data remains isolated.
        let host = wasos_app::Host::default();
        host.install_storage_dir(&dir.0, limits).unwrap();
        assert_eq!(
            host.storage_get(&o1, "theme").unwrap(),
            Some(b"dark".to_vec())
        );
        assert_eq!(
            host.storage_get(&o2, "theme").unwrap(),
            Some(b"light".to_vec())
        );
        assert_eq!(host.storage_stats().unwrap().total_bytes, 9);
        assert!(host.storage_delete(&o1, "theme").unwrap());
        assert_eq!(host.storage_get(&o1, "theme").unwrap(), None);
        assert_eq!(
            host.storage_get(&o2, "theme").unwrap(),
            Some(b"light".to_vec())
        );
    }

    #[test]
    fn host_storage_attack_and_shutdown() {
        let dir = TempDir::new("atk");
        let limits = StorageLimits::new(2, 2, 16, 20, 24).unwrap();
        let o1 = VerifiedOrigin::https("a.example", None).unwrap();
        let o2 = VerifiedOrigin::https("b.example", None).unwrap();

        let host = wasos_app::Host::default();
        host.install_storage_dir(&dir.0, limits).unwrap();
        assert_eq!(
            host.storage_set(&o1, "../escape", b"x"),
            Err(StorageError::InvalidKey)
        );
        assert_eq!(
            host.storage_set(&o1, "v", &[0u8; 17]),
            Err(StorageError::ValueTooLarge)
        );
        host.storage_set(&o1, "k1", &[1u8; 16]).unwrap();
        assert_eq!(
            host.storage_set(&o2, "k1", &[2u8; 9]),
            Err(StorageError::QuotaExceeded)
        );

        host.storage_wipe_all().unwrap();
        assert_eq!(
            host.storage_stats().unwrap(),
            wasos_app::StorageStats {
                active_origins: 0,
                total_keys: 0,
                total_bytes: 0,
                persistent: true,
            }
        );

        // In-memory default backend is wiped on remove_storage / shutdown.
        let mem = wasos_app::boot().unwrap();
        mem.storage_set(&o1, "ephemeral", b"123").unwrap();
        assert!(mem.remove_storage());
        assert!(!mem.remove_storage());
        assert_eq!(mem.storage_stats(), Err(StorageError::Unavailable));
    }
}
