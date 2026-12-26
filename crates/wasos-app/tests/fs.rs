use std::path::Path;
use wasos_protocol::{FileError, FileRights};

#[cfg(feature = "fs")]
struct TempArea(std::path::PathBuf);

#[cfg(feature = "fs")]
impl TempArea {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wasos-app-fs-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(feature = "fs")]
impl Drop for TempArea {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "fs")]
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
fn fs_feature() {
    #[cfg(not(feature = "fs"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&9));
        assert_eq!(host.fs_stats(), Err(FileError::Unavailable));
        let s = host.open_session().unwrap();
        assert_eq!(
            host.grant_file(s.id(), Path::new("."), "a.txt", FileRights::Read),
            Err(FileError::Unavailable)
        );
    }

    #[cfg(feature = "fs")]
    {
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("fs", "WasOS: 1 providers\nprovider 9\n"),
            ("alpha,fs", "WasOS: 2 providers\nprovider 1\nprovider 9\n"),
            ("beta,fs", "WasOS: 2 providers\nprovider 2\nprovider 9\n"),
            (
                "alpha,beta,fs",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 9\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface",
            feature = "input"
        )) {
            assert_eq!(
                boot_output("alpha,beta,worker-process,shell,data-plane,surface,input,fs"),
                "WasOS: 8 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.fs_stats(), Err(FileError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&9));
        assert!(host.install_fs().is_err());

        let area = TempArea::new("feature");
        std::fs::write(area.path().join("doc.txt"), b"hello-fs").unwrap();

        let s1 = host.open_session().unwrap();
        let s1_id = s1.id();
        let handle = host
            .grant_file(s1_id, area.path(), "doc.txt", FileRights::Read)
            .unwrap();
        assert_eq!(host.read_file(s1_id, handle), Ok(b"hello-fs".to_vec()));
        assert_eq!(host.fs_stats(), Ok(wasos_app::FsStats { active_grants: 1 }));

        drop(s1);
        assert_eq!(host.fs_stats(), Ok(wasos_app::FsStats { active_grants: 0 }));
        assert_eq!(host.read_file(s1_id, handle), Err(FileError::Revoked));
    }
}

#[cfg(feature = "fs")]
#[test]
fn chosen_file() {
    let host = wasos_app::boot().unwrap();
    let area = TempArea::new("chosen");
    std::fs::write(area.path().join("input.txt"), b"hello-wasos").unwrap();
    std::fs::write(area.path().join("export.txt"), b"").unwrap();
    std::fs::write(area.path().join("other.txt"), b"s2-data").unwrap();

    let s1 = host.open_session().unwrap();
    let s2 = host.open_session().unwrap();
    let s1_id = s1.id();
    let s2_id = s2.id();

    let h_in = host
        .grant_file(s1_id, area.path(), "input.txt", FileRights::Read)
        .unwrap();
    let h_out = host
        .grant_file(s1_id, area.path(), "export.txt", FileRights::Export)
        .unwrap();
    let h_s2 = host
        .grant_file(s2_id, area.path(), "other.txt", FileRights::Read)
        .unwrap();

    let bytes = host.read_file(s1_id, h_in).unwrap();
    let upper: Vec<u8> = bytes.iter().map(|b| b.to_ascii_uppercase()).collect();
    host.export_file(s1_id, h_out, &upper).unwrap();
    assert_eq!(
        std::fs::read(area.path().join("export.txt")).unwrap(),
        b"HELLO-WASOS"
    );
    assert_eq!(
        host.write_file(s1_id, h_in, b"nope"),
        Err(FileError::PermissionDenied)
    );
    assert_eq!(
        host.read_file(s1_id, h_out),
        Err(FileError::PermissionDenied)
    );

    drop(s1);
    assert_eq!(host.fs_stats(), Ok(wasos_app::FsStats { active_grants: 1 }));
    assert_eq!(host.read_file(s2_id, h_s2), Ok(b"s2-data".to_vec()));

    drop(s2);
    assert_eq!(host.fs_stats(), Ok(wasos_app::FsStats { active_grants: 0 }));
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(feature = "fs")]
#[test]
fn file_escape() {
    let host = wasos_app::boot().unwrap();
    let area = TempArea::new("app-escape");
    let root = area.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("chosen.txt"), b"ok").unwrap();
    std::fs::write(root.join("neighbor.txt"), b"secret-neighbor").unwrap();
    std::fs::write(root.join("swap.txt"), b"safe").unwrap();
    let outside = area.path().join("outside.txt");
    std::fs::write(&outside, b"outside").unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("link_outside.txt")).unwrap();
        std::os::unix::fs::symlink(root.join("neighbor.txt"), root.join("link_neighbor.txt"))
            .unwrap();
    }

    let s_evil = host.open_session().unwrap();
    let s_good = host.open_session().unwrap();
    let evil_id = s_evil.id();
    let good_id = s_good.id();

    let h_good = host
        .grant_file(good_id, &root, "neighbor.txt", FileRights::Read)
        .unwrap();
    let h_chosen = host
        .grant_file(evil_id, &root, "chosen.txt", FileRights::Read)
        .unwrap();

    assert_eq!(host.read_file(evil_id, h_good), Err(FileError::WrongOwner));
    assert_eq!(
        host.grant_file(evil_id, &root, "../outside.txt", FileRights::Read),
        Err(FileError::EscapeDenied)
    );
    assert_eq!(
        host.grant_file(evil_id, &root, "/etc/passwd", FileRights::Read),
        Err(FileError::EscapeDenied)
    );
    #[cfg(unix)]
    {
        assert_eq!(
            host.grant_file(evil_id, &root, "link_outside.txt", FileRights::Read),
            Err(FileError::EscapeDenied)
        );
        assert_eq!(
            host.grant_file(evil_id, &root, "link_neighbor.txt", FileRights::Read),
            Err(FileError::EscapeDenied)
        );

        let h_swap = host
            .grant_file(evil_id, &root, "swap.txt", FileRights::Read)
            .unwrap();
        std::fs::remove_file(root.join("swap.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("swap.txt")).unwrap();
        assert_eq!(
            host.read_file(evil_id, h_swap),
            Err(FileError::EscapeDenied)
        );
    }

    host.revoke_file(h_chosen).unwrap();
    assert_eq!(host.revoke_file(h_chosen), Err(FileError::Revoked));
    assert_eq!(host.read_file(evil_id, h_chosen), Err(FileError::Revoked));

    drop(s_evil);
    assert_eq!(
        host.grant_file(evil_id, &root, "chosen.txt", FileRights::Read),
        Err(FileError::WrongOwner)
    );

    assert_eq!(
        host.read_file(good_id, h_good),
        Ok(b"secret-neighbor".to_vec())
    );
    drop(s_good);
    assert_eq!(host.fs_stats(), Ok(wasos_app::FsStats { active_grants: 0 }));
    assert_eq!(host.active_sessions(), 0);
}
