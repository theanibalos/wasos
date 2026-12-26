use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use wasos_fs::FileService;
use wasos_protocol::{
    DirEntryKind, FileError, FileLimits, FileRights, MAX_DIR_DEPTH, MAX_DIR_REL_PATH_BYTES,
    SessionId,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("wasos-fs-dir-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn dir_grant_list_open_read_write_roundtrip() {
    let root = TempDir::new("ok");
    fs::create_dir_all(root.path().join("playlist/rock")).unwrap();
    fs::write(root.path().join("readme.txt"), b"hola carpeta").unwrap();
    fs::write(
        root.path().join("playlist/rock/01.mp3"),
        b"audio-bytes-1234",
    )
    .unwrap();

    let mut svc = FileService::new();
    let s1 = SessionId(1);
    let dir = svc.grant_dir(s1, root.path(), FileRights::Write).unwrap();
    assert_eq!(svc.active_dir_grants(), 1);

    let top = svc.list_dir(s1, dir, "").unwrap();
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].name, "playlist");
    assert_eq!(top[0].kind, DirEntryKind::Dir);
    assert_eq!(top[1].name, "readme.txt");
    assert_eq!(top[1].kind, DirEntryKind::File);
    assert_eq!(top[1].size, b"hola carpeta".len() as u64);

    let sub = svc.list_dir(s1, dir, "playlist/rock").unwrap();
    assert_eq!(sub.len(), 1);
    assert_eq!(sub[0].name, "01.mp3");
    assert_eq!(sub[0].kind, DirEntryKind::File);

    let rh = svc
        .open_file_in_dir(s1, dir, "playlist/rock/01.mp3", FileRights::Read)
        .unwrap();
    assert_eq!(svc.read(s1, rh).unwrap(), b"audio-bytes-1234");
    assert_eq!(svc.read_range(s1, rh, 6, 5).unwrap(), b"bytes");

    let wh = svc
        .open_file_in_dir(s1, dir, "playlist/new.m3u", FileRights::Write)
        .unwrap();
    svc.write(s1, wh, b"01.mp3\n").unwrap();
    assert_eq!(
        fs::read(root.path().join("playlist/new.m3u")).unwrap(),
        b"01.mp3\n"
    );
    assert_eq!(svc.active_grants(), 2);

    // Revocar la carpeta revoca en cascada ambos FileHandle derivados.
    let cascaded = svc.revoke_dir(dir).unwrap();
    assert_eq!(cascaded.len(), 2);
    assert_eq!(svc.active_dir_grants(), 0);
    assert_eq!(svc.active_grants(), 0);
    assert_eq!(svc.read(s1, rh), Err(FileError::Revoked));
    assert_eq!(svc.write(s1, wh, b"x"), Err(FileError::Revoked));
    assert_eq!(svc.list_dir(s1, dir, ""), Err(FileError::Revoked));
}

#[test]
fn dir_traversal_symlink_hardlink_and_special_file_attack() {
    let root = TempDir::new("atk-root");
    let outside = TempDir::new("atk-out");
    let secret_path = outside.path().join("secret.txt");
    fs::write(&secret_path, b"SECRETO-NO-TOCAR").unwrap();
    fs::create_dir_all(root.path().join("sub")).unwrap();
    fs::write(root.path().join("sub/ok.txt"), b"ok").unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&secret_path, root.path().join("link_file")).unwrap();
        symlink(outside.path(), root.path().join("link_dir")).unwrap();
        symlink(root.path(), outside.path().join("root_symlink")).unwrap();
        fs::hard_link(&secret_path, root.path().join("hard_link")).unwrap();

        let fifo_path =
            std::ffi::CString::new(root.path().join("trap.fifo").to_str().unwrap().as_bytes())
                .unwrap();
        // SAFETY: ruta válida terminada en NUL dentro del directorio temporal de prueba.
        let rc = unsafe { libc::mkfifo(fifo_path.as_ptr(), 0o600) };
        assert_eq!(rc, 0, "mkfifo falló");
    }

    let mut svc = FileService::with_limits(FileLimits::new(8, 1024, 1024).unwrap()).unwrap();
    let s1 = SessionId(1);
    let s2 = SessionId(2);

    // Export sobre carpeta siempre denegado.
    assert_eq!(
        svc.grant_dir(s1, root.path(), FileRights::Export),
        Err(FileError::PermissionDenied)
    );

    #[cfg(unix)]
    {
        // Symlink como raíz denegado.
        assert_eq!(
            svc.grant_dir(s1, &outside.path().join("root_symlink"), FileRights::Read),
            Err(FileError::EscapeDenied)
        );
    }

    let dir_ro = svc.grant_dir(s1, root.path(), FileRights::Read).unwrap();
    let dir_rw = svc.grant_dir(s1, root.path(), FileRights::Write).unwrap();

    // El listado solo incluye `sub` (omite symlinks, hardlinks y FIFO).
    let listed = svc.list_dir(s1, dir_ro, "").unwrap();
    assert_eq!(listed.len(), 1, "entradas inesperadas: {listed:?}");
    assert_eq!(listed[0].name, "sub");
    assert_eq!(listed[0].kind, DirEntryKind::Dir);

    // Traversal y rutas malformadas.
    let bad_rel = [
        "..",
        "../secret.txt",
        "sub/../../secret.txt",
        "/etc/passwd",
        "sub//ok.txt",
        "./sub/ok.txt",
        "sub/",
        "sub\\ok.txt",
        "sub/a\0b",
    ];
    for p in bad_rel {
        assert_eq!(
            svc.open_file_in_dir(s1, dir_ro, p, FileRights::Read),
            Err(FileError::EscapeDenied),
            "debió rechazar {p:?}"
        );
        assert_eq!(
            svc.list_dir(s1, dir_ro, p),
            Err(FileError::EscapeDenied),
            "list_dir debió rechazar {p:?}"
        );
    }

    let too_long = "a".repeat(MAX_DIR_REL_PATH_BYTES + 1);
    assert_eq!(
        svc.open_file_in_dir(s1, dir_ro, &too_long, FileRights::Read),
        Err(FileError::EscapeDenied)
    );
    let too_deep = vec!["d"; MAX_DIR_DEPTH + 1].join("/");
    assert_eq!(
        svc.list_dir(s1, dir_ro, &too_deep),
        Err(FileError::EscapeDenied)
    );

    // Escalada de derechos: Write sobre carpeta Read y Export sobre Write.
    assert_eq!(
        svc.open_file_in_dir(s1, dir_ro, "sub/ok.txt", FileRights::Write),
        Err(FileError::PermissionDenied)
    );
    assert_eq!(
        svc.open_file_in_dir(s1, dir_rw, "sub/ok.txt", FileRights::Export),
        Err(FileError::PermissionDenied)
    );

    // Propietario incorrecto.
    assert_eq!(svc.list_dir(s2, dir_ro, ""), Err(FileError::WrongOwner));
    assert_eq!(
        svc.open_file_in_dir(s2, dir_ro, "sub/ok.txt", FileRights::Read),
        Err(FileError::WrongOwner)
    );

    #[cfg(unix)]
    {
        // Symlink de archivo y de directorio.
        assert_eq!(
            svc.open_file_in_dir(s1, dir_ro, "link_file", FileRights::Read),
            Err(FileError::EscapeDenied)
        );
        assert_eq!(
            svc.open_file_in_dir(s1, dir_ro, "link_dir/secret.txt", FileRights::Read),
            Err(FileError::EscapeDenied)
        );
        assert_eq!(
            svc.list_dir(s1, dir_ro, "link_dir"),
            Err(FileError::EscapeDenied)
        );

        // Hardlink: rechazado tanto en lectura como en escritura SIN truncar el destino.
        assert_eq!(
            svc.open_file_in_dir(s1, dir_ro, "hard_link", FileRights::Read),
            Err(FileError::EscapeDenied)
        );
        assert_eq!(
            svc.open_file_in_dir(s1, dir_rw, "hard_link", FileRights::Write),
            Err(FileError::EscapeDenied)
        );
        assert_eq!(fs::read(&secret_path).unwrap(), b"SECRETO-NO-TOCAR");

        // FIFO: rechazado sin bloquear.
        assert_eq!(
            svc.open_file_in_dir(s1, dir_ro, "trap.fifo", FileRights::Read),
            Err(FileError::EscapeDenied)
        );

        // TOCTOU: añadir hardlink DESPUÉS de abrir un archivo regular en escritura.
        let target = root.path().join("toctou.txt");
        let wh = svc
            .open_file_in_dir(s1, dir_rw, "toctou.txt", FileRights::Write)
            .unwrap();
        svc.write(s1, wh, b"inicial").unwrap();
        fs::hard_link(&target, outside.path().join("stolen_link")).unwrap();
        assert_eq!(
            svc.write(s1, wh, b"SOBRESCRITO"),
            Err(FileError::EscapeDenied)
        );
        assert_eq!(fs::read(&target).unwrap(), b"inicial");

        // TOCTOU de identidad en inspect_native_dir_choice -> grant_dir_verified.
        let swapped = TempDir::new("swapped");
        let (_, wrong_id) = svc.inspect_native_dir_choice(swapped.path()).unwrap();
        assert_eq!(
            svc.grant_dir_verified(s1, root.path(), FileRights::Read, wrong_id),
            Err(FileError::EscapeDenied)
        );
    }

    // Limpieza total.
    svc.clear_all();
    assert_eq!(svc.active_dir_grants(), 0);
    assert_eq!(svc.active_grants(), 0);
}
