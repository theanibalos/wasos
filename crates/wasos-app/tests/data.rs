use wasos_protocol::{BufferError, BufferRights};

#[cfg(feature = "data-plane")]
fn boot_output(features: &str) -> String {
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--offline",
            "--locked",
            "--no-default-features",
            "--features",
            features,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn data_feature() {
    #[cfg(not(feature = "data-plane"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&6));
        assert_eq!(host.data_plane_stats(), Err(BufferError::Unavailable));
        let s = host.open_session().unwrap();
        assert_eq!(
            host.allocate_buffer(s.id(), 16, BufferRights::ReadWrite),
            Err(BufferError::Unavailable)
        );
    }

    #[cfg(feature = "data-plane")]
    {
        use wasos_protocol::BufferRange;
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("data-plane", "WasOS: 1 providers\nprovider 6\n"),
            (
                "alpha,data-plane",
                "WasOS: 2 providers\nprovider 1\nprovider 6\n",
            ),
            (
                "beta,data-plane",
                "WasOS: 2 providers\nprovider 2\nprovider 6\n",
            ),
            (
                "alpha,beta,data-plane",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 6\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
        if cfg!(all(feature = "worker-process", feature = "shell")) {
            assert_eq!(
                boot_output("alpha,beta,worker-process,shell,data-plane"),
                "WasOS: 5 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.data_plane_stats(), Err(BufferError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&6));
        assert!(host.install_data_plane().is_err());

        let s1 = host.open_session().unwrap();
        let s1_id = s1.id();
        let s2 = host.open_session().unwrap();

        let handle = host
            .allocate_buffer(s1_id, 64, BufferRights::ReadWrite)
            .unwrap();
        host.write_buffer(s1_id, handle, 0, b"data").unwrap();
        host.seal_buffer(s1_id, handle).unwrap();
        let lease = host.lease_buffer(s1_id, handle, s2.id()).unwrap();

        assert_eq!(
            host.data_plane_stats(),
            Ok(wasos_app::DataPlaneStats {
                active_buffers: 1,
                active_leases: 1,
                total_bytes: 64,
            })
        );
        assert_eq!(host.session_buffer_bytes(s1_id), Ok(64));

        drop(s1);

        assert_eq!(
            host.data_plane_stats(),
            Ok(wasos_app::DataPlaneStats {
                active_buffers: 0,
                active_leases: 0,
                total_bytes: 0,
            })
        );
        assert_eq!(host.session_buffer_bytes(s1_id), Ok(0));
        assert_eq!(
            host.read_lease(s2.id(), lease, BufferRange { offset: 0, len: 4 }),
            Err(BufferError::InvalidLease)
        );
    }
}

#[cfg(feature = "data-plane")]
#[test]
fn buffer_transfer() {
    use wasos_protocol::{BufferRange, BufferRights};

    let host = wasos_app::boot().unwrap();
    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    let s1_id = s1.id();
    let s2_id = s2.id();

    let h = host
        .allocate_buffer(s1_id, 1024, BufferRights::ReadWrite)
        .unwrap();
    host.write_buffer(s1_id, h, 0, b"header-v1").unwrap();
    host.write_buffer(s1_id, h, 512, b"body-chunk").unwrap();
    host.seal_buffer(s1_id, h).unwrap();

    let lease = host.lease_buffer(s1_id, h, s2_id).unwrap();
    assert_eq!(
        host.read_lease(s2_id, lease, BufferRange { offset: 0, len: 9 }),
        Ok(b"header-v1".to_vec())
    );
    assert_eq!(
        host.read_lease(
            s2_id,
            lease,
            BufferRange {
                offset: 512,
                len: 10,
            }
        ),
        Ok(b"body-chunk".to_vec())
    );
    assert_eq!(
        host.data_plane_stats(),
        Ok(wasos_app::DataPlaneStats {
            active_buffers: 1,
            active_leases: 1,
            total_bytes: 1024,
        })
    );
    assert_eq!(host.session_buffer_bytes(s1_id), Ok(1024));
    assert_eq!(host.session_buffer_bytes(s2_id), Ok(0));

    host.return_lease(s2_id, lease).unwrap();
    host.free_buffer(s1_id, h).unwrap();
    assert_eq!(
        host.data_plane_stats(),
        Ok(wasos_app::DataPlaneStats {
            active_buffers: 0,
            active_leases: 0,
            total_bytes: 0,
        })
    );
    assert_eq!(host.session_buffer_bytes(s1_id), Ok(0));

    let h2 = host
        .allocate_buffer(s1_id, 256, BufferRights::ReadWrite)
        .unwrap();
    host.write_buffer(s1_id, h2, 0, b"ephemeral").unwrap();
    host.seal_buffer(s1_id, h2).unwrap();
    let l2 = host.lease_buffer(s1_id, h2, s2_id).unwrap();
    drop(s1);

    assert_eq!(
        host.read_lease(s2_id, l2, BufferRange { offset: 0, len: 9 }),
        Err(BufferError::InvalidLease)
    );
    assert_eq!(
        host.data_plane_stats(),
        Ok(wasos_app::DataPlaneStats {
            active_buffers: 0,
            active_leases: 0,
            total_bytes: 0,
        })
    );

    let h3 = host
        .allocate_buffer(s2_id, 64, BufferRights::ReadWrite)
        .unwrap();
    assert_eq!(
        host.read_buffer(s2_id, h3, BufferRange { offset: 0, len: 64 }),
        Ok(vec![0u8; 64])
    );
    host.free_buffer(s2_id, h3).unwrap();
    assert_eq!(
        host.data_plane_stats(),
        Ok(wasos_app::DataPlaneStats {
            active_buffers: 0,
            active_leases: 0,
            total_bytes: 0,
        })
    );
}

#[cfg(feature = "data-plane")]
#[test]
fn invalid_buffer() {
    use wasos_protocol::{BufferRange, BufferRights, DataPlaneLimits};

    let host = wasos_app::Host::default();
    host.install_data_plane_with_limits(DataPlaneLimits::new(2, 64, 64, 96).unwrap())
        .unwrap();

    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    let s1_id = s1.id();
    let s2_id = s2.id();

    let h_good = host
        .allocate_buffer(s2_id, 32, BufferRights::ReadWrite)
        .unwrap();
    host.write_buffer(s2_id, h_good, 0, b"healthy-state")
        .unwrap();
    host.seal_buffer(s2_id, h_good).unwrap();

    let h_bad = host
        .allocate_buffer(s1_id, 64, BufferRights::ReadWrite)
        .unwrap();
    host.write_buffer(s1_id, h_bad, 0, b"ok").unwrap();

    assert_eq!(
        host.write_buffer(s1_id, h_bad, 60, b"12345"),
        Err(BufferError::OutOfBounds)
    );
    assert_eq!(
        host.read_buffer(
            s1_id,
            h_bad,
            BufferRange {
                offset: usize::MAX,
                len: 1,
            }
        ),
        Err(BufferError::OutOfBounds)
    );

    assert_eq!(
        host.allocate_buffer(s1_id, 65, BufferRights::ReadWrite),
        Err(BufferError::QuotaExceeded)
    );
    assert_eq!(
        host.allocate_buffer(s1_id, 1, BufferRights::ReadWrite),
        Err(BufferError::QuotaExceeded)
    );
    assert_eq!(
        host.allocate_buffer(s2_id, 33, BufferRights::ReadWrite),
        Err(BufferError::QuotaExceeded)
    );

    assert_eq!(
        host.read_buffer(s1_id, h_good, BufferRange { offset: 0, len: 13 }),
        Err(BufferError::WrongOwner)
    );
    assert_eq!(
        host.write_buffer(s1_id, h_good, 0, b"evil"),
        Err(BufferError::WrongOwner)
    );
    assert_eq!(
        host.seal_buffer(s1_id, h_good),
        Err(BufferError::WrongOwner)
    );
    assert_eq!(
        host.lease_buffer(s1_id, h_good, s1_id),
        Err(BufferError::WrongOwner)
    );
    assert_eq!(
        host.free_buffer(s1_id, h_good),
        Err(BufferError::WrongOwner)
    );

    host.seal_buffer(s1_id, h_bad).unwrap();
    assert_eq!(
        host.write_buffer(s1_id, h_bad, 0, b"late"),
        Err(BufferError::Sealed)
    );

    let lease = host.lease_buffer(s1_id, h_bad, s2_id).unwrap();
    assert_eq!(
        host.free_buffer(s1_id, h_bad),
        Err(BufferError::ActiveLeases)
    );
    assert_eq!(
        host.return_lease(s1_id, lease),
        Err(BufferError::WrongOwner)
    );
    host.return_lease(s2_id, lease).unwrap();

    host.free_buffer(s1_id, h_bad).unwrap();
    let h_new = host
        .allocate_buffer(s1_id, 16, BufferRights::ReadWrite)
        .unwrap();
    assert_ne!(h_new, h_bad);
    assert_eq!(
        host.read_buffer(s1_id, h_bad, BufferRange { offset: 0, len: 2 }),
        Err(BufferError::StaleHandle)
    );
    assert_eq!(
        host.write_buffer(s1_id, h_bad, 0, b"x"),
        Err(BufferError::StaleHandle)
    );
    assert_eq!(
        host.seal_buffer(s1_id, h_bad),
        Err(BufferError::StaleHandle)
    );
    assert_eq!(
        host.free_buffer(s1_id, h_bad),
        Err(BufferError::StaleHandle)
    );

    assert_eq!(
        host.read_buffer(s2_id, h_good, BufferRange { offset: 0, len: 13 }),
        Ok(b"healthy-state".to_vec())
    );
    host.free_buffer(s2_id, h_good).unwrap();
    host.free_buffer(s1_id, h_new).unwrap();

    drop(s1);
    drop(s2);
    assert_eq!(host.active_sessions(), 0);
    assert_eq!(
        host.data_plane_stats(),
        Ok(wasos_app::DataPlaneStats {
            active_buffers: 0,
            active_leases: 0,
            total_bytes: 0,
        })
    );
}
