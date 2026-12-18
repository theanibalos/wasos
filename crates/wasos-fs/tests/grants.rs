use std::fs;
use std::path::{Path, PathBuf};
use wasos_fs::FileService;
use wasos_protocol::{FileError, FileLimits, FileRights, SessionId};

struct TempArea(PathBuf);

impl TempArea {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wasos-fs-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempArea {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn file_grant_io() {
    let area = TempArea::new("grant");
    let root = area.path().join("root");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("doc.txt"), b"hola wasos").unwrap();
    fs::write(root.join("edit.txt"), b"old").unwrap();
    fs::write(root.join("out.txt"), b"").unwrap();
    fs::write(root.join("sub/nested.txt"), b"nested").unwrap();

    let mut svc = FileService::default();
    let s1 = SessionId(1);

    let h_r = svc
        .grant_chosen(s1, &root, "doc.txt", FileRights::Read)
        .unwrap();
    let h_w = svc
        .grant_chosen(s1, &root, "edit.txt", FileRights::Write)
        .unwrap();
    let h_e = svc
        .grant_chosen(s1, &root, "out.txt", FileRights::Export)
        .unwrap();
    let h_n = svc
        .grant_chosen(s1, &root, "sub/nested.txt", FileRights::Read)
        .unwrap();

    assert_eq!(svc.active_grants(), 4);
    assert_eq!(svc.read(s1, h_r), Ok(b"hola wasos".to_vec()));
    assert_eq!(svc.read(s1, h_n), Ok(b"nested".to_vec()));
    assert_eq!(svc.write(s1, h_w, b"updated"), Ok(()));
    assert_eq!(fs::read(root.join("edit.txt")).unwrap(), b"updated");
    assert_eq!(svc.export(s1, h_e, b"exported-v1"), Ok(()));
    assert_eq!(fs::read(root.join("out.txt")).unwrap(), b"exported-v1");

    assert_eq!(svc.write(s1, h_r, b"x"), Err(FileError::PermissionDenied));
    assert_eq!(svc.export(s1, h_r, b"x"), Err(FileError::PermissionDenied));
    assert_eq!(svc.read(s1, h_w), Err(FileError::PermissionDenied));
    assert_eq!(svc.export(s1, h_w, b"x"), Err(FileError::PermissionDenied));
    assert_eq!(svc.read(s1, h_e), Err(FileError::PermissionDenied));
    assert_eq!(svc.write(s1, h_e, b"x"), Err(FileError::PermissionDenied));
}

#[test]
fn file_escape_unit() {
    let area = TempArea::new("escape");
    let root = area.path().join("root");
    let out_dir = area.path().join("outside_dir");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir_all(&out_dir).unwrap();
    fs::write(root.join("chosen.txt"), b"ok").unwrap();
    fs::write(root.join("neighbor.txt"), b"secret-neighbor").unwrap();
    fs::write(root.join("swap.txt"), b"safe").unwrap();
    fs::write(root.join("big.txt"), b"123456789").unwrap();
    let outside = area.path().join("outside.txt");
    fs::write(&outside, b"top-secret").unwrap();
    fs::write(out_dir.join("outside.txt"), b"dir-secret").unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("link_out.txt")).unwrap();
        std::os::unix::fs::symlink(&out_dir, root.join("link_dir")).unwrap();
        std::os::unix::fs::symlink(root.join("chosen.txt"), root.join("link_in.txt")).unwrap();
    }

    let mut svc = FileService::with_limits(FileLimits::new(2, 8, 8).unwrap()).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    for bad in [
        "",
        "/etc/passwd",
        "../outside.txt",
        "sub/../../outside.txt",
        "a\\b",
        "chosen.txt\0",
        "sub",
    ] {
        assert_eq!(
            svc.grant_chosen(s1, &root, bad, FileRights::Read),
            Err(FileError::EscapeDenied),
            "debe denegar {bad:?}"
        );
    }
    #[cfg(unix)]
    for bad in ["link_out.txt", "link_dir/outside.txt", "link_in.txt"] {
        assert_eq!(
            svc.grant_chosen(s1, &root, bad, FileRights::Read),
            Err(FileError::EscapeDenied),
            "debe denegar symlink {bad:?}"
        );
    }
    assert_eq!(
        svc.grant_chosen(s1, &root, "missing.txt", FileRights::Read),
        Err(FileError::NotFound)
    );

    let h_chosen = svc
        .grant_chosen(s1, &root, "chosen.txt", FileRights::Read)
        .unwrap();
    assert_eq!(svc.read(s2, h_chosen), Err(FileError::WrongOwner));
    assert_eq!(svc.write(s2, h_chosen, b"x"), Err(FileError::WrongOwner));
    assert_eq!(svc.export(s2, h_chosen, b"x"), Err(FileError::WrongOwner));

    let h_big = svc
        .grant_chosen(s1, &root, "big.txt", FileRights::Read)
        .unwrap();
    assert_eq!(svc.read(s1, h_big), Err(FileError::SizeExceeded));
    assert_eq!(
        svc.grant_chosen(s1, &root, "swap.txt", FileRights::Read),
        Err(FileError::SizeExceeded)
    );

    let mut svc2 = FileService::with_limits(FileLimits::new(4, 8, 8).unwrap()).unwrap();
    let h_w = svc2
        .grant_chosen(s1, &root, "chosen.txt", FileRights::Write)
        .unwrap();
    assert_eq!(
        svc2.write(s1, h_w, b"123456789"),
        Err(FileError::SizeExceeded)
    );
    let h_e = svc2
        .grant_chosen(s1, &root, "chosen.txt", FileRights::Export)
        .unwrap();
    assert_eq!(
        svc2.export(s1, h_e, b"123456789"),
        Err(FileError::SizeExceeded)
    );

    #[cfg(unix)]
    {
        let h_swap = svc2
            .grant_chosen(s1, &root, "swap.txt", FileRights::Read)
            .unwrap();
        fs::remove_file(root.join("swap.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("swap.txt")).unwrap();
        assert_eq!(svc2.read(s1, h_swap), Err(FileError::EscapeDenied));
    }
}
