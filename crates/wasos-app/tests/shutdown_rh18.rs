#[cfg(all(
    feature = "audio",
    feature = "gpu",
    feature = "fs",
    feature = "storage",
    feature = "media",
    feature = "net",
    feature = "https",
    feature = "display",
    feature = "shell",
    feature = "surface"
))]
mod shutdown_rh18_tests {
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use wasos_protocol::{
        AudioError, FileError, FileRights, GpuError, MediaError, MediaLimits, Rect, StorageError,
        VerifiedOrigin,
    };

    fn unique_temp_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "wasos-shutdown-rh18-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn install_main_providers(host: &wasos_app::Host) {
        host.install_shell().unwrap();
        host.install_surface().unwrap();
        host.install_display().unwrap();
        host.install_fs().unwrap();
        host.install_net().unwrap();
        host.install_https().unwrap();
        host.install_gpu().unwrap();
        host.install_audio().unwrap();
        host.install_storage().unwrap();
        host.install_media_with_limits(MediaLimits::default())
            .unwrap();
    }

    #[test]
    fn provider_close_releases() {
        let dir = unique_temp_dir("close-releases");
        let file_path = dir.join("sample.txt");
        let helper_path = dir.join("helper-stub");
        std::fs::write(&file_path, b"rh18-data").unwrap();
        std::fs::write(&helper_path, b"").unwrap();

        // Subcaso 1: Host::shutdown() libera sesiones, recursos y detiene proveedores del kernel.
        {
            let host = wasos_app::Host::default();
            install_main_providers(&host);

            let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            let session = host.tab_session(tab).unwrap();
            let _surface = host
                .create_tab_surface(tab, Rect::new(0, 48, 320, 240).unwrap())
                .unwrap();

            host.set_audio_session_muted(session, true);
            assert!(host.is_audio_session_muted(session));

            let handle = host
                .grant_file(session, &dir, "sample.txt", FileRights::Read)
                .unwrap();
            assert_eq!(host.fs_stats().unwrap().active_grants, 1);
            assert_eq!(host.read_file(session, handle).unwrap(), b"rh18-data");

            host.allow_net_destination(session, "example.invalid", 443)
                .unwrap();
            assert_eq!(host.net_stats().unwrap().total_grants, 1);

            host.storage_set(&origin, "k", b"v").unwrap();
            assert_eq!(host.storage_stats().unwrap().total_keys, 1);

            host.configure_media_helper(&helper_path, Duration::from_secs(2), 64 * 1024)
                .unwrap();
            assert!(host.media_stats().unwrap().helper_configured);

            assert!(!host.provider_ids().is_empty());
            assert_eq!(host.active_sessions(), 1);

            host.shutdown();

            assert_eq!(host.active_sessions(), 0);
            assert!(host.provider_ids().is_empty());

            let audio_after = host.audio_stats().unwrap();
            assert_eq!(audio_after.active_sessions, 0);
            assert_eq!(audio_after.active_streams, 0);
            assert_eq!(audio_after.buffered_bytes, 0);
            assert_eq!(audio_after.muted_sessions, 0);

            let gpu_after = host.gpu_stats().unwrap();
            assert_eq!(gpu_after.active_buffers, 0);
            assert_eq!(gpu_after.active_shaders, 0);
            assert_eq!(gpu_after.active_pipelines, 0);
            assert_eq!(gpu_after.total_vram_bytes, 0);

            assert_eq!(host.fs_stats().unwrap().active_grants, 0);
            assert_eq!(host.net_stats().unwrap().total_grants, 0);
            assert_eq!(host.https_stats().unwrap().trusted_cas, 0);

            let media_after = host.media_stats().unwrap();
            assert_eq!(media_after.active_sessions, 0);
            assert_eq!(media_after.active_helpers, 0);
        }

        // Subcaso 2: retirada explícita mediante remove_* libera cada proveedor e idempotencia.
        {
            let host = wasos_app::Host::default();
            install_main_providers(&host);

            let session = host.open_session().unwrap();
            let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();

            host.set_audio_session_muted(session.id(), true);
            host.grant_file(session.id(), &dir, "sample.txt", FileRights::Read)
                .unwrap();
            host.storage_set(&origin, "k", b"v").unwrap();

            assert!(host.remove_audio());
            assert!(!host.remove_audio());
            assert_eq!(host.audio_stats(), Err(AudioError::Unavailable));

            assert!(host.remove_gpu());
            assert!(!host.remove_gpu());
            assert_eq!(host.gpu_stats(), Err(GpuError::Unavailable));

            assert!(host.remove_fs());
            assert!(!host.remove_fs());
            assert_eq!(host.fs_stats(), Err(FileError::Unavailable));

            assert!(host.remove_storage());
            assert!(!host.remove_storage());
            assert_eq!(host.storage_stats(), Err(StorageError::Unavailable));

            assert!(host.remove_media());
            assert!(!host.remove_media());
            assert_eq!(host.media_stats(), Err(MediaError::Unavailable));

            assert!(host.remove_net());
            assert!(host.remove_https());
            assert!(host.remove_display());
            assert!(host.remove_surface());
            assert!(host.remove_shell());
            assert!(host.provider_ids().is_empty());

            drop(session);
            assert_eq!(host.active_sessions(), 0);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn provider_double_close() {
        let dir = unique_temp_dir("double-close");
        let file_path = dir.join("keep.txt");
        std::fs::write(&file_path, b"still-alive").unwrap();

        // Dos hosts independientes: cerrar host_a dos veces no afecta a host_b.
        let host_a = wasos_app::Host::default();
        install_main_providers(&host_a);
        let host_b = wasos_app::Host::default();
        install_main_providers(&host_b);

        let sa1 = host_a.open_session().unwrap();
        let sa2 = host_a.open_session().unwrap();
        let sb = host_b.open_session().unwrap();

        host_a
            .grant_file(sa1.id(), &dir, "keep.txt", FileRights::Read)
            .unwrap();
        host_a
            .allow_net_destination(sa2.id(), "a.invalid", 443)
            .unwrap();

        let handle_b = host_b
            .grant_file(sb.id(), &dir, "keep.txt", FileRights::Read)
            .unwrap();
        host_b
            .allow_net_destination(sb.id(), "b.invalid", 443)
            .unwrap();

        // Doble cierre idempotente sobre host_a sin pánicos.
        host_a.shutdown();
        host_a.shutdown();

        assert_eq!(host_a.active_sessions(), 0);
        assert!(host_a.provider_ids().is_empty());
        assert_eq!(host_a.fs_stats().unwrap().active_grants, 0);
        assert_eq!(host_a.net_stats().unwrap().total_grants, 0);

        // host_b permanece completamente operativo.
        assert_eq!(host_b.active_sessions(), 1);
        assert!(!host_b.provider_ids().is_empty());
        assert_eq!(host_b.fs_stats().unwrap().active_grants, 1);
        assert_eq!(host_b.read_file(sb.id(), handle_b).unwrap(), b"still-alive");
        assert_eq!(host_b.net_stats().unwrap().total_grants, 1);

        // Cerrar una sesión independiente no afecta a otra sesión activa en el mismo host.
        let sb2 = host_b.open_session().unwrap();
        let sb2_id = sb2.id();
        host_b
            .allow_net_destination(sb2_id, "b2.invalid", 443)
            .unwrap();
        assert_eq!(host_b.active_sessions(), 2);
        assert_eq!(host_b.net_stats().unwrap().total_grants, 2);

        drop(sb2);
        assert_eq!(host_b.active_sessions(), 1);
        assert_eq!(host_b.net_grant_count(sb2_id).unwrap(), 0);
        assert_eq!(host_b.net_grant_count(sb.id()).unwrap(), 1);
        assert_eq!(host_b.read_file(sb.id(), handle_b).unwrap(), b"still-alive");

        drop(sa1);
        drop(sa2);
        drop(sb);
        host_b.shutdown();
        host_b.shutdown();
        assert_eq!(host_b.active_sessions(), 0);
        assert!(host_b.provider_ids().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
