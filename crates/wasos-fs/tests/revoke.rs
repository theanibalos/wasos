use std::fs;
use std::path::{Path, PathBuf};
use wasos_fs::{FS_PROVIDER_ID, FileService};
use wasos_protocol::{FileError, FileLimits, FileRights, Provider, SessionId};

struct TempArea(PathBuf);

impl TempArea {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wasos-fs-rev-{}-{tag}", std::process::id()));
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
fn file_revoke_lifecycle() {
    assert_eq!(FS_PROVIDER_ID, 9);

    let area = TempArea::new("lifecycle");
    fs::write(area.path().join("a.txt"), b"alpha").unwrap();
    fs::write(area.path().join("b.txt"), b"beta").unwrap();
    fs::write(area.path().join("c.txt"), b"gamma").unwrap();

    let mut svc = FileService::default();
    assert_eq!(Provider::id(&svc), 9);

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let h_a = svc
        .grant_chosen(s1, area.path(), "a.txt", FileRights::Read)
        .unwrap();
    let h_b = svc
        .grant_chosen(s1, area.path(), "b.txt", FileRights::Read)
        .unwrap();
    let h_c = svc
        .grant_chosen(s2, area.path(), "c.txt", FileRights::Read)
        .unwrap();
    assert_eq!(svc.active_grants(), 3);

    svc.revoke(h_a).unwrap();
    assert_eq!(svc.active_grants(), 2);
    assert_eq!(svc.read(s1, h_a), Err(FileError::Revoked));
    assert_eq!(svc.read(s1, h_b), Ok(b"beta".to_vec()));

    svc.close_session(s1);
    svc.close_session(s1);
    assert_eq!(svc.active_grants(), 1);
    assert_eq!(svc.read(s1, h_b), Err(FileError::Revoked));
    assert_eq!(svc.read(s2, h_c), Ok(b"gamma".to_vec()));

    Provider::stop(&mut svc);
    assert_eq!(svc.active_grants(), 0);
    assert_eq!(svc.read(s2, h_c), Err(FileError::Revoked));
}

#[test]
fn file_stale_grant() {
    let area = TempArea::new("stale");
    fs::write(area.path().join("doc.txt"), b"initial").unwrap();
    fs::write(area.path().join("next.txt"), b"second").unwrap();

    let mut svc = FileService::with_limits(FileLimits::new(1, 64, 64).unwrap()).unwrap();
    let s1 = SessionId(1);

    let h1 = svc
        .grant_chosen(s1, area.path(), "doc.txt", FileRights::Write)
        .unwrap();
    svc.revoke(h1).unwrap();
    assert_eq!(svc.revoke(h1), Err(FileError::Revoked));
    assert_eq!(svc.read(s1, h1), Err(FileError::Revoked));
    assert_eq!(svc.write(s1, h1, b"x"), Err(FileError::Revoked));
    assert_eq!(svc.export(s1, h1, b"x"), Err(FileError::Revoked));

    let h2 = svc
        .grant_chosen(s1, area.path(), "next.txt", FileRights::Read)
        .unwrap();
    assert_eq!(h2.id, h1.id);
    assert!(h2.generation > h1.generation);
    assert_eq!(svc.write(s1, h1, b"x"), Err(FileError::Revoked));
    assert_eq!(svc.read(s1, h2), Ok(b"second".to_vec()));

    svc.close_session(s1);
    assert_eq!(svc.read(s1, h2), Err(FileError::Revoked));
}
