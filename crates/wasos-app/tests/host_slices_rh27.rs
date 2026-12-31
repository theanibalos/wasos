//! Pruebas de integración RH27: despiece vertical de `host/fs.rs` y `host/abi.rs`.

use std::fs;
use std::path::{Path, PathBuf};

fn host_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/host")
}

fn collect_rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("no se pudo leer {}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().and_then(|s| s.to_str()) == Some("rs"))
        .collect();
    files.sort();
    files
}

fn forbidden_provider_crates() -> &'static [&'static str] {
    &[
        "wasos_abi",
        "wasos_audio",
        "wasos_blocks",
        "wasos_browser",
        "wasos_cache",
        "wasos_display",
        "wasos_fs",
        "wasos_gpu",
        "wasos_https",
        "wasos_input",
        "wasos_media",
        "wasos_net",
        "wasos_storage",
        "wasos_surface",
        "wasos_worker",
    ]
}

fn all_backend_traits() -> &'static [&'static str] {
    &[
        "AbiBackend",
        "AudioBackend",
        "BlockBackend",
        "BrowserBackend",
        "CacheBackend",
        "DisplayBackend",
        "FsBackend",
        "GpuBackend",
        "HttpsBackend",
        "InputBackend",
        "MediaBackend",
        "NetBackend",
        "StorageBackend",
        "SurfaceBackend",
        "WorkerBackend",
    ]
}

#[test]
fn host_slice_fs_abi_parity() {
    let host = wasos_app::boot().unwrap();
    let session = host.open_session().unwrap();

    #[cfg(feature = "fs")]
    {
        use wasos_protocol::{FileError, FileRights};

        let dir = std::env::temp_dir().join(format!("wasos-rh27-fs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("note.txt");
        fs::write(&file_path, b"hello").unwrap();

        let rh = host
            .grant_file(session.id(), &dir, "note.txt", FileRights::Read)
            .unwrap();
        assert_eq!(host.read_file(session.id(), rh).unwrap(), b"hello");
        let wh = host
            .grant_file(session.id(), &dir, "note.txt", FileRights::Write)
            .unwrap();
        assert_eq!(
            host.read_file(session.id(), wh),
            Err(FileError::PermissionDenied)
        );
        host.write_file(session.id(), wh, b"world").unwrap();
        assert_eq!(host.read_file(session.id(), rh).unwrap(), b"world");
        assert!(host.fs_stats().unwrap().active_grants >= 2);

        host.queue_picked_file(session.id(), &dir, "note.txt", FileRights::Read)
            .unwrap();
        assert_eq!(host.pending_picked_files(session.id()), 1);
        host.clear_picked_files(session.id());
        assert_eq!(host.pending_picked_files(session.id()), 0);

        host.revoke_file(rh).unwrap();
        host.revoke_file(wh).unwrap();
        assert_eq!(host.read_file(session.id(), rh), Err(FileError::Revoked));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "abi")]
    {
        const MINIMAL_V0_WASM: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
            0x01, 0x0a, 0x02, 0x60, 0x02, 0x7f, 0x7f, 0x00, 0x60, 0x01, 0x7f, 0x00, // types
            0x03, 0x03, 0x02, 0x00, 0x01, // funcs
            0x05, 0x03, 0x01, 0x00, 0x01, // memory (1 page)
            0x07, 0x25, 0x03, // exports
            0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00, // memory
            0x0a, b'w', b'a', b's', b'o', b's', b'_', b'i', b'n', b'i', b't', 0x00,
            0x00, // wasos_init
            0x0b, b'w', b'a', b's', b'o', b's', b'_', b'f', b'r', b'a', b'm', b'e', 0x00,
            0x01, // wasos_frame
            0x0a, 0x07, 0x02, 0x02, 0x00, 0x0b, 0x02, 0x00, 0x0b, // code
        ];

        let base_limits = host.abi_limits().unwrap();
        assert_eq!(host.session_abi_limits(session.id()).unwrap(), base_limits);

        let heavy = host
            .grant_session_heavy_profile(session.id(), None)
            .unwrap();
        assert_eq!(host.session_abi_limits(session.id()).unwrap(), heavy);
        host.revoke_session_abi_profile(session.id());
        assert_eq!(host.session_abi_limits(session.id()).unwrap(), base_limits);

        let id = host
            .spawn_abi_app(session.id(), MINIMAL_V0_WASM, 64, 64)
            .unwrap();
        assert!(host.abi_stats().unwrap().active_instances >= 1);
        assert_eq!(host.abi_session_instances(session.id()).unwrap(), 1);
        let _report = host
            .step_abi_app(session.id(), id, 16, 16, Vec::new())
            .unwrap();
        host.destroy_abi_app(session.id(), id).unwrap();
        assert_eq!(host.abi_session_instances(session.id()).unwrap(), 0);
    }

    let _ = session;
}

#[test]
fn host_slice_cross_domain_denied() {
    let base = host_dir();

    for (facade_rel, mod_rs_rel, slice_dir_rel, own_backend) in [
        ("fs.rs", "fs/mod.rs", "fs", "FsBackend"),
        ("abi.rs", "abi/mod.rs", "abi", "AbiBackend"),
    ] {
        let facade = base.join(facade_rel);
        assert!(facade.is_file(), "falta fachada {}", facade.display());
        assert!(
            !base.join(mod_rs_rel).exists(),
            "no debe usarse {} (bootstrap.rs espera fachada .rs)",
            mod_rs_rel
        );
        let facade_src = fs::read_to_string(&facade).unwrap();
        let line_count = facade_src.lines().count();
        assert!(
            line_count < 250,
            "{} tiene {} líneas (límite < 250)",
            facade_rel,
            line_count
        );

        let mut files = vec![facade];
        files.extend(collect_rs_files(&base.join(slice_dir_rel)));
        assert!(
            files.len() >= 4,
            "se esperaban fachada + slices en {}",
            slice_dir_rel
        );

        for path in files {
            let src = fs::read_to_string(&path).unwrap();
            assert!(
                !src.contains("#[cfg(feature") && !src.contains("cfg!(feature"),
                "{} no debe contener gates cfg(feature)",
                path.display()
            );
            for krate in forbidden_provider_crates() {
                assert!(
                    !src.contains(krate),
                    "{} no debe referenciar al proveedor {}",
                    path.display(),
                    krate
                );
            }
            for backend in all_backend_traits() {
                if *backend != own_backend {
                    assert!(
                        !src.contains(backend),
                        "{} no debe importar el backend de otro dominio ({})",
                        path.display(),
                        backend
                    );
                }
            }
        }
    }
}
