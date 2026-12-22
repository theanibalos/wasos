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

    #[test]
    fn wasm_storage_roundtrip() {
        use wasos_protocol::{STORAGE_ABI_BUFFER_TOO_SMALL, STORAGE_ABI_NOT_FOUND, STORAGE_ABI_OK};
        let wat_src = r#"
        (module
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_set" (func $sset (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_delete" (func $sdel (param i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          ;; 0..4: "pref", 16..21: "empty", 32..36: "dark", 40..45: "light"
          (data (i32.const 0) "pref")
          (data (i32.const 16) "empty")
          (data (i32.const 32) "dark")
          (data (i32.const 40) "light")
          ;; 64..68: i32 rc slot, 128..160: out buffer, 200..216: mode/op byte at 200
          ;; op=0: roundtrip for origin A ("dark" + empty vs absent + size probe + short buf + delete)
          ;; op=1: set "pref"="light" for origin B and probe/read
          ;; op=2: read "pref" into 128..160 and log rc at 64 (4 bytes)
          (global $op (mut i32) (i32.const 0))
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (local $rc i32)
            (local $mode i32)
            (local.set $mode (i32.load8_u (i32.const 200)))
            (if (i32.eq (local.get $mode) (i32.const 0))
              (then
                ;; 1. absent key -> -1
                (i32.store (i32.const 64) (call $sget (i32.const 0) (i32.const 4) (i32.const 128) (i32.const 16)))
                ;; 2. set empty value -> 0, get -> 0 (distinto de -1)
                (i32.store (i32.const 68) (call $sset (i32.const 16) (i32.const 5) (i32.const 32) (i32.const 0)))
                (i32.store (i32.const 72) (call $sget (i32.const 16) (i32.const 5) (i32.const 128) (i32.const 16)))
                ;; 3. set "pref"="dark"
                (i32.store (i32.const 76) (call $sset (i32.const 0) (i32.const 4) (i32.const 32) (i32.const 4)))
                ;; 4. size probe (out_cap = 0) -> 4
                (i32.store (i32.const 80) (call $sget (i32.const 0) (i32.const 4) (i32.const 0) (i32.const 0)))
                ;; 5. buffer too small (out_cap = 2) -> -7
                (i32.store (i32.const 84) (call $sget (i32.const 0) (i32.const 4) (i32.const 128) (i32.const 2)))
                ;; 6. full read (out_cap = 16) -> 4
                (i32.store (i32.const 88) (call $sget (i32.const 0) (i32.const 4) (i32.const 128) (i32.const 16)))
                ;; 7. delete "empty" -> 1, delete again -> 0
                (i32.store (i32.const 92) (call $sdel (i32.const 16) (i32.const 5)))
                (i32.store (i32.const 96) (call $sdel (i32.const 16) (i32.const 5)))
                ;; Log 4 bytes value ("dark")
                (drop (call $log (i32.const 128) (i32.const 4)))
              )
            )
          )
        )
        "#;
        let wasm_a = wat::parse_str(wat_src).unwrap();
        let wat_b = r#"
        (module
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_set" (func $sset (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "pref")
          (data (i32.const 40) "light")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            ;; Debe ver -1 (no la clave de A), escribir "light" y leer 5 bytes.
            (i32.store8 (i32.const 64) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 0) (i32.const 4) (i32.const 128) (i32.const 16)) (i32.const -1))))
            (i32.store8 (i32.const 65) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 0) (i32.const 4) (i32.const 40) (i32.const 5)) (i32.const 0))))
            (i32.store8 (i32.const 66) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 0) (i32.const 4) (i32.const 128) (i32.const 16)) (i32.const 5))))
            (drop (call $log (i32.const 64) (i32.const 3)))
          )
        )
        "#;
        let wasm_b = wat::parse_str(wat_b).unwrap();

        let host = wasos_app::boot().unwrap();
        let o1 = VerifiedOrigin::https("notes.example", None).unwrap();
        let o2 = VerifiedOrigin::https("player.example", None).unwrap();
        let t1 = host.open_tab(o1.clone()).unwrap();
        let t2 = host.open_tab(o2.clone()).unwrap();
        let s1 = host.tab_session(t1).unwrap();
        let s2 = host.tab_session(t2).unwrap();

        let app1 = host
            .load_local_wasm(s1, o1.clone(), &wasm_a, 16, 16, None)
            .unwrap();
        let app2 = host
            .load_local_wasm(s2, o2.clone(), &wasm_b, 16, 16, None)
            .unwrap();

        // Ejecutar A primero: escribe "pref"="dark" y verifica vacío vs ausente y probe/short-buf/delete.
        let r1 = host
            .step_abi_app(s1, app1.instance, 16, 16, Vec::new())
            .unwrap();
        assert_eq!(r1.logs, vec!["dark"]);
        assert_eq!(
            host.storage_get(&o1, "pref").unwrap(),
            Some(b"dark".to_vec())
        );
        assert_eq!(host.storage_get(&o1, "empty").unwrap(), None);

        // Ejecutar B: no debe ver "dark" de A, escribe "light".
        let r2 = host
            .step_abi_app(s2, app2.instance, 16, 16, Vec::new())
            .unwrap();
        assert_eq!(r2.logs, vec!["111"]);
        assert_eq!(
            host.storage_get(&o1, "pref").unwrap(),
            Some(b"dark".to_vec())
        );
        assert_eq!(
            host.storage_get(&o2, "pref").unwrap(),
            Some(b"light".to_vec())
        );

        // Verificar códigos exactos de retorno desde una instancia que los transforma a ASCII '0'..'9' / letras.
        let wat_codes = format!(
            r#"
        (module
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_set" (func $sset (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_delete" (func $sdel (param i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "missing")
          (data (i32.const 16) "empty")
          (data (i32.const 32) "pref")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (i32.store8 (i32.const 64) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 0) (i32.const 7) (i32.const 128) (i32.const 16)) (i32.const {not_found}))))
            (i32.store8 (i32.const 65) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 16) (i32.const 5) (i32.const 0) (i32.const 0)) (i32.const {ok}))))
            (i32.store8 (i32.const 66) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 16) (i32.const 5) (i32.const 128) (i32.const 16)) (i32.const 0))))
            (i32.store8 (i32.const 67) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 32) (i32.const 4) (i32.const 0) (i32.const 0)) (i32.const 4))))
            (i32.store8 (i32.const 68) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 32) (i32.const 4) (i32.const 128) (i32.const 2)) (i32.const {too_small}))))
            (i32.store8 (i32.const 69) (select (i32.const 49) (i32.const 48) (i32.eq (call $sdel (i32.const 16) (i32.const 5)) (i32.const 1))))
            (i32.store8 (i32.const 70) (select (i32.const 49) (i32.const 48) (i32.eq (call $sdel (i32.const 16) (i32.const 5)) (i32.const 0))))
            (drop (call $log (i32.const 64) (i32.const 7)))
          )
        )
        "#,
            not_found = STORAGE_ABI_NOT_FOUND,
            ok = STORAGE_ABI_OK,
            too_small = STORAGE_ABI_BUFFER_TOO_SMALL,
        );
        let wasm_codes = wat::parse_str(&wat_codes).unwrap();
        let t3 = host.open_tab(o1.clone()).unwrap();
        let s3 = host.tab_session(t3).unwrap();
        let app3 = host
            .load_local_wasm(s3, o1, &wasm_codes, 16, 16, None)
            .unwrap();
        let r3 = host
            .step_abi_app(s3, app3.instance, 16, 32, Vec::new())
            .unwrap();
        assert_eq!(r3.logs, vec!["1111111"]);

        host.close_tab(t1).unwrap();
        host.close_tab(t2).unwrap();
        host.close_tab(t3).unwrap();
        host.shutdown();
    }

    #[test]
    fn wasm_storage_origin_oob_attack() {
        use wasos_protocol::{
            STORAGE_ABI_INVALID_KEY, STORAGE_ABI_INVALID_PTR, STORAGE_ABI_NOT_FOUND,
            STORAGE_ABI_QUOTA, STORAGE_ABI_UNAVAILABLE,
        };
        let wat_atk = format!(
            r#"
        (module
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_set" (func $sset (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_delete" (func $sdel (param i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "../escape")
          (data (i32.const 16) "sec")
          (data (i32.const 32) "ok")
          (data (i32.const 48) "123456789")
          (data (i32.const 64) "k")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (i32.store8 (i32.const 100) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 0) (i32.const 9) (i32.const 32) (i32.const 2)) (i32.const {bad_key}))))
            (i32.store8 (i32.const 101) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 16) (i32.const 0) (i32.const 32) (i32.const 2)) (i32.const {bad_key}))))
            (i32.store8 (i32.const 102) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 16) (i32.const 129) (i32.const 32) (i32.const 2)) (i32.const {bad_key}))))
            (i32.store8 (i32.const 103) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const -1) (i32.const 3) (i32.const 128) (i32.const 16)) (i32.const {bad_ptr}))))
            (i32.store8 (i32.const 104) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 65530) (i32.const 10) (i32.const 128) (i32.const 16)) (i32.const {bad_ptr}))))
            (i32.store8 (i32.const 105) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 16) (i32.const 3) (i32.const 65534) (i32.const 10)) (i32.const {bad_ptr}))))
            (i32.store8 (i32.const 106) (select (i32.const 49) (i32.const 48) (i32.eq (call $sdel (i32.const 65534) (i32.const 5)) (i32.const {bad_ptr}))))
            (i32.store8 (i32.const 107) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 16) (i32.const 3) (i32.const 128) (i32.const 16)) (i32.const {not_found}))))
            (i32.store8 (i32.const 108) (select (i32.const 49) (i32.const 48) (i32.eq (call $sdel (i32.const 16) (i32.const 3)) (i32.const 0))))
            (i32.store8 (i32.const 109) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 64) (i32.const 1) (i32.const 48) (i32.const 9)) (i32.const {quota}))))
            (drop (call $log (i32.const 100) (i32.const 10)))
          )
        )
        "#,
            bad_key = STORAGE_ABI_INVALID_KEY,
            bad_ptr = STORAGE_ABI_INVALID_PTR,
            not_found = STORAGE_ABI_NOT_FOUND,
            quota = STORAGE_ABI_QUOTA,
        );
        let wasm_atk = wat::parse_str(&wat_atk).unwrap();

        let limits = StorageLimits::new(2, 4, 8, 8, 16).unwrap();
        let host = wasos_app::Host::default();
        host.install_storage_with_limits(limits).unwrap();
        host.install_abi().unwrap();
        host.install_nav().unwrap();
        host.install_shell().unwrap();
        host.install_surface().unwrap();

        let o_victim = VerifiedOrigin::https("victim.example", None).unwrap();
        let o_attacker = VerifiedOrigin::https("attacker.example", None).unwrap();
        host.storage_set(&o_victim, "sec", b"top").unwrap();
        host.storage_set(&o_attacker, "k", b"ok").unwrap();

        let tab = host.open_tab(o_attacker.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let app = host
            .load_local_wasm(session, o_attacker.clone(), &wasm_atk, 16, 16, None)
            .unwrap();
        let report = host
            .step_abi_app(session, app.instance, 16, 16, Vec::new())
            .unwrap();
        assert_eq!(report.logs, vec!["1111111111"]);
        // El valor de la víctima sigue intacto y la cuota fallida preservó el valor anterior del atacante.
        assert_eq!(
            host.storage_get(&o_victim, "sec").unwrap(),
            Some(b"top".to_vec())
        );
        assert_eq!(
            host.storage_get(&o_attacker, "k").unwrap(),
            Some(b"ok".to_vec())
        );

        // Cambio de generación invalida el acceso de la instancia previa.
        let _ = host.nav_reload(session).unwrap();
        assert!(
            host.step_abi_app(session, app.instance, 16, 32, Vec::new())
                .is_err()
        );

        // Sin proveedor `storage` devuelve STORAGE_ABI_UNAVAILABLE.
        let wat_unavail = format!(
            r#"
        (module
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "k")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (i32.store8 (i32.const 64) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 0) (i32.const 1) (i32.const 128) (i32.const 8)) (i32.const {unavail}))))
            (drop (call $log (i32.const 64) (i32.const 1)))
          )
        )
        "#,
            unavail = STORAGE_ABI_UNAVAILABLE,
        );
        let wasm_unavail = wat::parse_str(&wat_unavail).unwrap();
        assert!(host.remove_storage());
        let app2 = host
            .load_local_wasm(session, o_attacker, &wasm_unavail, 16, 16, None)
            .unwrap();
        let rep2 = host
            .step_abi_app(session, app2.instance, 16, 48, Vec::new())
            .unwrap();
        assert_eq!(rep2.logs, vec!["1"]);

        assert!(host.remove_abi());
        assert!(!host.remove_abi());
        host.shutdown();
    }

    #[test]
    fn desktop_storage_restart_clear() {
        let dir = TempDir::new("kv02-restart");
        let limits = StorageLimits::new(8, 16, 128, 1024, 4096).unwrap();
        let o1 = VerifiedOrigin::https("notes.example", None).unwrap();
        let o2 = VerifiedOrigin::https("prefs.example", None).unwrap();

        // Por defecto, boot() mantiene almacenamiento en memoria (no persistente).
        let default_host = wasos_app::boot().unwrap();
        assert!(!default_host.storage_is_persistent());
        default_host.shutdown();

        let wat_write = r#"
        (module
          (import "wasos_v0" "storage_set" (func $sset (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "theme")
          (data (i32.const 16) "dark")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (i32.store8 (i32.const 64) (select (i32.const 49) (i32.const 48) (i32.eq (call $sset (i32.const 0) (i32.const 5) (i32.const 16) (i32.const 4)) (i32.const 0))))
            (drop (call $log (i32.const 64) (i32.const 1)))
          )
        )
        "#;
        let wasm_write = wat::parse_str(wat_write).unwrap();

        let wat_read = r#"
        (module
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "theme")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (local $n i32)
            (local.set $n (call $sget (i32.const 0) (i32.const 5) (i32.const 128) (i32.const 32)))
            (if (i32.gt_s (local.get $n) (i32.const 0))
              (then (drop (call $log (i32.const 128) (local.get $n))))
              (else (drop (call $log (i32.const 0) (i32.const 0)))))
          )
        )
        "#;
        let wasm_read = wat::parse_str(wat_read).unwrap();

        // 1. Escribir en dos orígenes con persistencia explícita y cerrar host.
        {
            let host = wasos_app::boot().unwrap();
            host.enable_persistent_storage(&dir.0, limits).unwrap();
            assert!(host.storage_is_persistent());
            let t1 = host.open_tab(o1.clone()).unwrap();
            let s1 = host.tab_session(t1).unwrap();
            let app1 = host
                .load_local_wasm(s1, o1.clone(), &wasm_write, 16, 16, None)
                .unwrap();
            assert_eq!(
                host.step_abi_app(s1, app1.instance, 16, 16, Vec::new())
                    .unwrap()
                    .logs,
                vec!["1"]
            );
            host.storage_set(&o2, "theme", b"solarized").unwrap();
            host.shutdown();
        }

        // 2. Reiniciar host, confirmar persistencia de ambos y borrar SOLO o1.
        {
            let host = wasos_app::boot().unwrap();
            host.enable_persistent_storage(&dir.0, limits).unwrap();
            let t1 = host.open_tab(o1.clone()).unwrap();
            let s1 = host.tab_session(t1).unwrap();
            let app1 = host
                .load_local_wasm(s1, o1.clone(), &wasm_read, 16, 16, None)
                .unwrap();
            assert_eq!(
                host.step_abi_app(s1, app1.instance, 16, 16, Vec::new())
                    .unwrap()
                    .logs,
                vec!["dark"]
            );
            assert_eq!(
                host.storage_get(&o2, "theme").unwrap(),
                Some(b"solarized".to_vec())
            );
            host.storage_clear_origin(&o1).unwrap();
            host.shutdown();
        }

        // 3. Reiniciar de nuevo: o1 está vacío y o2 sigue intacto.
        {
            let host = wasos_app::boot().unwrap();
            host.enable_persistent_storage(&dir.0, limits).unwrap();
            assert_eq!(host.storage_get(&o1, "theme").unwrap(), None);
            assert_eq!(
                host.storage_get(&o2, "theme").unwrap(),
                Some(b"solarized".to_vec())
            );
            assert_eq!(host.storage_stats().unwrap().active_origins, 1);
            assert!(host.remove_storage());
            host.shutdown();
        }
    }

    #[test]
    fn desktop_storage_local_collision_attack() {
        let store_dir = TempDir::new("kv02-local-store");
        let dir_a = TempDir::new("kv02-dir-a");
        let dir_b = TempDir::new("kv02-dir-b");
        let limits = StorageLimits::new(8, 16, 128, 1024, 4096).unwrap();

        let wat_writer = r#"
        (module
          (import "wasos_v0" "storage_set" (func $sset (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "secret")
          (data (i32.const 16) "from-a")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (drop (call $sset (i32.const 0) (i32.const 6) (i32.const 16) (i32.const 6)))
            (drop (call $log (i32.const 128) (call $sget (i32.const 0) (i32.const 6) (i32.const 128) (i32.const 16))))
          )
        )
        "#;
        let wat_reader = r#"
        (module
          (import "wasos_v0" "storage_get" (func $sget (param i32 i32 i32 i32) (result i32)))
          (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "secret")
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param i32)
            (i32.store8 (i32.const 64) (select (i32.const 49) (i32.const 48) (i32.eq (call $sget (i32.const 0) (i32.const 6) (i32.const 128) (i32.const 16)) (i32.const -1))))
            (drop (call $log (i32.const 64) (i32.const 1)))
          )
        )
        "#;
        let path_a = dir_a.0.join("app.wasm");
        let path_b = dir_b.0.join("app.wasm");
        fs::write(&path_a, wat::parse_str(wat_writer).unwrap()).unwrap();
        fs::write(&path_b, wat::parse_str(wat_reader).unwrap()).unwrap();

        let bytes_a = fs::read(&path_a).unwrap();
        let bytes_b = fs::read(&path_b).unwrap();
        let origin_a =
            VerifiedOrigin::local(path_a.file_name().unwrap().to_str().unwrap()).unwrap();
        let origin_b =
            VerifiedOrigin::local(path_b.file_name().unwrap().to_str().unwrap()).unwrap();
        assert_eq!(origin_a, origin_b);

        {
            let host = wasos_app::boot().unwrap();
            host.enable_persistent_storage(&store_dir.0, limits)
                .unwrap();
            let ta = host.open_tab(origin_a.clone()).unwrap();
            let tb = host.open_tab(origin_b.clone()).unwrap();
            let sa = host.tab_session(ta).unwrap();
            let sb = host.tab_session(tb).unwrap();

            let app_a = host
                .load_local_wasm(sa, origin_a.clone(), &bytes_a, 16, 16, None)
                .unwrap();
            let app_b = host
                .load_local_wasm(sb, origin_b.clone(), &bytes_b, 16, 16, None)
                .unwrap();

            // A puede leer lo que ella misma escribió en su memoria efímera de sesión.
            let rep_a = host
                .step_abi_app(sa, app_a.instance, 16, 16, Vec::new())
                .unwrap();
            assert_eq!(rep_a.logs, vec!["from-a"]);

            // B (mismo nombre app.wasm en otra carpeta) NO ve nada (-1).
            let rep_b = host
                .step_abi_app(sb, app_b.instance, 16, 16, Vec::new())
                .unwrap();
            assert_eq!(rep_b.logs, vec!["1"]);

            // Ningún byte fue persistido en disco para orígenes local:.
            assert_eq!(host.storage_stats().unwrap().active_origins, 0);
            assert_eq!(host.storage_stats().unwrap().total_keys, 0);
            assert_eq!(fs::read_dir(&store_dir.0).unwrap().count(), 0);
            host.shutdown();
        }

        // Al reiniciar, nada del origen local: existe en disco ni en el nuevo host.
        let host = wasos_app::boot().unwrap();
        host.enable_persistent_storage(&store_dir.0, limits)
            .unwrap();
        assert_eq!(host.storage_stats().unwrap().total_keys, 0);
        assert_eq!(host.storage_get(&origin_a, "secret").unwrap(), None);
        host.shutdown();
    }
}
