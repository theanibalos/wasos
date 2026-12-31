use wasos_app::{ErrorClass, Host, ProviderDiagnostic, ProviderHealth};

#[test]
fn diagnostics_live_backend() {
    let host = Host::default();
    assert!(host.provider_diagnostics().is_empty());
    assert_eq!(
        host.provider_diagnostic(999),
        ProviderDiagnostic {
            id: 999,
            name: "unknown",
            health: ProviderHealth::NotInstalled,
            active_resources: 0,
        }
    );

    #[cfg(feature = "data-plane")]
    {
        use wasos_protocol::BufferRights;

        host.install_data_plane().unwrap();
        let data_diag = host
            .provider_diagnostics()
            .into_iter()
            .find(|d| d.name == "data-plane")
            .expect("data-plane diagnostic present");
        assert_eq!(data_diag.health, ProviderHealth::Ready);
        assert_eq!(data_diag.active_resources, 0);

        let session = host.open_session().unwrap();
        let borrower = host.open_session().unwrap();
        let handle = host
            .allocate_buffer(session.id(), 64, BufferRights::ReadWrite)
            .unwrap();
        assert_eq!(
            host.provider_diagnostic(data_diag.id).active_resources,
            1,
            "allocating a buffer increments active_resources"
        );

        host.seal_buffer(session.id(), handle).unwrap();
        let lease = host
            .lease_buffer(session.id(), handle, borrower.id())
            .unwrap();
        assert_eq!(
            host.provider_diagnostic(data_diag.id).active_resources,
            2,
            "acquiring a lease increments active_resources"
        );

        host.return_lease(borrower.id(), lease).unwrap();
        assert_eq!(
            host.provider_diagnostic(data_diag.id).active_resources,
            1,
            "returning a lease decrements active_resources"
        );

        host.free_buffer(session.id(), handle).unwrap();
        assert_eq!(
            host.provider_diagnostic(data_diag.id).active_resources,
            0,
            "freeing the buffer decrements active_resources back to 0"
        );
    }

    #[cfg(feature = "storage")]
    {
        use wasos_protocol::VerifiedOrigin;

        host.install_storage().unwrap();
        let storage_diag = host
            .provider_diagnostics()
            .into_iter()
            .find(|d| d.name == "storage")
            .expect("storage diagnostic present");
        assert_eq!(storage_diag.health, ProviderHealth::Ready);
        assert_eq!(storage_diag.active_resources, 0);

        let origin = VerifiedOrigin::https("example.invalid", None).unwrap();
        host.storage_set(&origin, "theme", b"dark").unwrap();
        assert_eq!(
            host.provider_diagnostic(storage_diag.id).active_resources,
            1
        );

        host.storage_delete(&origin, "theme").unwrap();
        assert_eq!(
            host.provider_diagnostic(storage_diag.id).active_resources,
            0
        );
    }

    #[cfg(feature = "media")]
    {
        host.install_media().unwrap();
        let media_diag = host
            .provider_diagnostics()
            .into_iter()
            .find(|d| d.name == "media")
            .expect("media diagnostic present");
        assert_eq!(
            media_diag.health,
            ProviderHealth::Registered,
            "media without configured helper is Registered, not Ready"
        );
        assert_eq!(media_diag.active_resources, 0);
    }

    #[cfg(feature = "display")]
    {
        host.install_display().unwrap();
        let display_diag = host
            .provider_diagnostics()
            .into_iter()
            .find(|d| d.name == "display")
            .expect("display diagnostic present");
        assert_eq!(display_diag.health, ProviderHealth::Ready);
        assert_eq!(display_diag.active_resources, 1);
    }
}

#[test]
fn diagnostics_invalid_input() {
    let host = Host::default();

    #[cfg(feature = "data-plane")]
    {
        use wasos_protocol::{BufferError, BufferRights};

        host.install_data_plane().unwrap();
        let diag_before = host
            .provider_diagnostics()
            .into_iter()
            .find(|d| d.name == "data-plane")
            .expect("data-plane diagnostic present");
        assert_eq!(diag_before.health, ProviderHealth::Ready);

        let session = host.open_session().unwrap();
        let borrower = host.open_session().unwrap();
        let secret_marker = "secret-session-payload";
        assert_eq!(
            host.allocate_buffer(session.id(), 0, BufferRights::ReadWrite),
            Err(BufferError::InvalidSize)
        );
        let handle = host
            .allocate_buffer(session.id(), 32, BufferRights::ReadWrite)
            .unwrap();
        assert_eq!(
            host.lease_buffer(session.id(), handle, borrower.id()),
            Err(BufferError::NotSealed)
        );
        host.free_buffer(session.id(), handle).unwrap();

        host.record_provider_error(diag_before.id, ErrorClass::SessionOrInput);
        let diag_after_input_err = host.provider_diagnostic(diag_before.id);
        assert_eq!(
            diag_after_input_err.health,
            ProviderHealth::Ready,
            "SessionOrInput must not degrade provider health"
        );
        let formatted = format!("{diag_after_input_err:?}");
        assert!(!formatted.contains("session"));
        assert!(!formatted.contains(secret_marker));

        host.record_provider_error(diag_before.id, ErrorClass::InfrastructureUnavailable);
        assert_eq!(
            host.provider_diagnostic(diag_before.id).health,
            ProviderHealth::Unavailable,
            "InfrastructureUnavailable must mark provider Unavailable"
        );

        host.clear_provider_health(diag_before.id);
        assert_eq!(
            host.provider_diagnostic(diag_before.id).health,
            ProviderHealth::Ready,
            "clear_provider_health must restore Ready state"
        );
    }

    #[cfg(not(feature = "data-plane"))]
    {
        host.record_provider_error(999, ErrorClass::SessionOrInput);
        assert_eq!(
            host.provider_diagnostic(999).health,
            ProviderHealth::NotInstalled
        );
        host.record_provider_error(999, ErrorClass::InfrastructureUnavailable);
        assert_eq!(
            host.provider_diagnostic(999).health,
            ProviderHealth::NotInstalled
        );
        host.clear_provider_health(999);
    }
}
