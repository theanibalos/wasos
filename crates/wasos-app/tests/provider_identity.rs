#[cfg(all(feature = "net", feature = "https", feature = "media", feature = "fs"))]
mod provider_identity_tests {
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use wasos_https::test_support::TestPki;
    use wasos_protocol::{FileRights, HttpsError, MediaError, MediaLimits, NetError};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "wasos-provider-identity-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn provider_live_state() {
        let dir = unique_temp_dir("live");
        let file_path = dir.join("sample.txt");
        let helper_path = dir.join("helper-stub");
        std::fs::write(&file_path, b"wasos-rh17").unwrap();
        std::fs::write(&helper_path, b"").unwrap();

        let host = wasos_app::Host::default();
        host.install_net().unwrap();
        host.install_https().unwrap();
        host.install_media_with_limits(MediaLimits::default())
            .unwrap();
        host.install_fs().unwrap();

        let session = host.open_session().unwrap();
        host.allow_net_destination(session.id(), "example.invalid", 443)
            .unwrap();
        assert_eq!(host.net_stats().unwrap().total_grants, 1);
        assert_eq!(host.net_grant_count(session.id()).unwrap(), 1);

        let pki = TestPki::generate("localhost");
        host.add_https_trusted_ca(pki.ca_der).unwrap();
        assert_eq!(host.https_stats().unwrap().trusted_cas, 1);

        host.configure_media_helper(&helper_path, Duration::from_secs(2), 64 * 1024)
            .unwrap();
        assert!(host.media_stats().unwrap().helper_configured);

        let handle = host
            .grant_file(session.id(), &dir, "sample.txt", FileRights::Read)
            .unwrap();
        assert_eq!(host.fs_stats().unwrap().active_grants, 1);
        assert_eq!(host.read_file(session.id(), handle).unwrap(), b"wasos-rh17");

        host.shutdown();

        assert_eq!(host.net_stats().unwrap().total_grants, 0);
        assert_eq!(host.net_grant_count(session.id()).unwrap(), 0);
        assert_eq!(host.https_stats().unwrap().trusted_cas, 0);
        let media_after = host.media_stats().unwrap();
        assert_eq!(media_after.active_sessions, 0);
        assert_eq!(media_after.active_helpers, 0);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn provider_reinstall_stale() {
        let dir = unique_temp_dir("reinstall");
        let helper_path = dir.join("helper-stub");
        std::fs::write(&helper_path, b"").unwrap();

        let host = wasos_app::Host::default();
        host.install_net().unwrap();
        host.install_https().unwrap();
        host.install_media().unwrap();

        let session = host.open_session().unwrap();
        host.allow_net_destination(session.id(), "example.invalid", 443)
            .unwrap();
        assert_eq!(host.net_stats().unwrap().total_grants, 1);

        let pki = TestPki::generate("localhost");
        host.add_https_trusted_ca(pki.ca_der).unwrap();
        assert_eq!(host.https_stats().unwrap().trusted_cas, 1);

        host.configure_media_helper(&helper_path, Duration::from_secs(2), 64 * 1024)
            .unwrap();
        assert!(host.media_stats().unwrap().helper_configured);

        assert!(host.remove_net());
        assert!(host.remove_https());
        assert!(host.remove_media());

        assert_eq!(host.net_stats(), Err(NetError::Unavailable));
        assert_eq!(host.https_stats(), Err(HttpsError::Unavailable));
        assert_eq!(host.media_stats(), Err(MediaError::Unavailable));

        host.install_net().unwrap();
        host.install_https().unwrap();
        host.install_media().unwrap();

        assert_eq!(host.net_stats().unwrap().total_grants, 0);
        assert_eq!(host.net_grant_count(session.id()).unwrap(), 0);
        assert_eq!(host.https_stats().unwrap().trusted_cas, 0);
        assert!(!host.media_stats().unwrap().helper_configured);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
