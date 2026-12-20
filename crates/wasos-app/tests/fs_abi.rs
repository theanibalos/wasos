#[cfg(all(
    feature = "abi",
    feature = "fs",
    feature = "nav",
    feature = "shell",
    feature = "input",
    feature = "surface"
))]
mod fs_abi_tests {
    use std::path::PathBuf;
    use wasos_protocol::{AbiEvent, AbiEventKind, AppRoute, FileRights, VerifiedOrigin};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("wasos-st02-fs-abi-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn i32_log_wat(body: &str, data_section: &str) -> Vec<u8> {
        let src = format!(
            r#"(module
  (import "wasos_v0" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
  (import "wasos_v0" "fs_pick_open" (func $fs_pick_open (param i32) (result i64)))
  (import "wasos_v0" "fs_read" (func $fs_read (param i64 i64 i32 i32) (result i32)))
  (import "wasos_v0" "fs_write" (func $fs_write (param i64 i32 i32) (result i32)))
  (import "wasos_v0" "fs_close" (func $fs_close (param i64) (result i32)))
  (memory (export "memory") 1)
  {data_section}
  (global $saved_h (mut i64) (i64.const 0))
  (global $saved_w (mut i64) (i64.const 0))
  ;; Escribe i32 con signo en decimal ASCII en [2048..) y lo envía a log.
  (func $log_i32 (param $v i32)
    (local $neg i32)
    (local $n i32)
    (local $pos i32)
    (local.set $pos (i32.const 2080))
    (if (i32.lt_s (local.get $v) (i32.const 0))
      (then
        (local.set $neg (i32.const 1))
        (local.set $n (i32.sub (i32.const 0) (local.get $v)))
      )
      (else
        (local.set $n (local.get $v))
      )
    )
    (if (i32.eqz (local.get $n))
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 48))
      )
      (else
        (block $done
          (loop $lp
            (br_if $done (i32.eqz (local.get $n)))
            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
            (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
            (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
            (br $lp)
          )
        )
      )
    )
    (if (local.get $neg)
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 45))
      )
    )
    (drop (call $log (local.get $pos) (i32.sub (i32.const 2080) (local.get $pos))))
  )
  (func (export "wasos_init") (param i32 i32))
  (func (export "wasos_frame") (param $dt i32)
    {body}
  )
)"#
        );
        wat::parse_str(&src).expect("WAT válido")
    }

    #[test]
    fn wasm_fs_pick_read_write_close() {
        let host = wasos_app::boot().unwrap();
        let dir = TempDir::new("valid");
        std::fs::write(dir.path().join("video.txt"), b"hello-wasos-fs-stream").unwrap();
        std::fs::write(dir.path().join("out.txt"), b"").unwrap();
        std::fs::write(dir.path().join("exp.txt"), b"").unwrap();

        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("app.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        host.host_navigate(s1.id(), origin, route).unwrap();

        host.queue_picked_file(s1.id(), dir.path(), "video.txt", FileRights::Read)
            .unwrap();
        host.queue_picked_file(s1.id(), dir.path(), "out.txt", FileRights::Write)
            .unwrap();
        host.queue_picked_file(s1.id(), dir.path(), "exp.txt", FileRights::Export)
            .unwrap();
        assert_eq!(host.pending_picked_files(s1.id()), 3);

        let body = r#"
    (local $h i64)
    (local $n i32)
    (drop (call $input_poll (i32.const 0)))
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (local.set $h (call $fs_pick_open (i32.const 0)))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        ;; Chunk 1: offset 0, cap 8 -> "hello-wa"
        (local.set $n (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        ;; Chunk 2: offset 8, cap 32 -> "sos-fs-stream"
        (local.set $n (call $fs_read (local.get $h) (i64.const 8) (i32.const 512) (i32.const 32)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        ;; Chunk 3: EOF
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 21) (i32.const 512) (i32.const 16)))
        (call $log_i32 (call $fs_close (local.get $h)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (local.set $h (call $fs_pick_open (i32.const 1)))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const 1024) (i32.const 9)))
        (call $log_i32 (call $fs_close (local.get $h)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (local.set $h (call $fs_pick_open (i32.const 2)))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const 1056) (i32.const 6)))
        (call $log_i32 (call $fs_close (local.get $h)))
      )
    )
"#;
        let data = r#"
  (data (i32.const 1024) "saved-123")
  (data (i32.const 1056) "exp-ok")
"#;
        let wasm = i32_log_wat(body, data);
        let inst = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();

        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 4,
            b: 4,
            c: 0,
        };
        let key = AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 65,
            b: 0,
            c: 0,
        };

        let r1 = host
            .step_abi_app(s1.id(), inst, 1, 10, vec![click])
            .unwrap();
        assert_eq!(
            r1.logs,
            vec!["1", "8", "hello-wa", "13", "sos-fs-stream", "0", "0"]
        );

        let r2 = host.step_abi_app(s1.id(), inst, 2, 20, vec![key]).unwrap();
        assert_eq!(r2.logs, vec!["2", "9", "0"]);

        let r3 = host
            .step_abi_app(s1.id(), inst, 3, 30, vec![click])
            .unwrap();
        assert_eq!(r3.logs, vec!["3", "6", "0"]);

        assert_eq!(
            std::fs::read(dir.path().join("out.txt")).unwrap(),
            b"saved-123"
        );
        assert_eq!(
            std::fs::read(dir.path().join("exp.txt")).unwrap(),
            b"exp-ok"
        );
        assert_eq!(host.pending_picked_files(s1.id()), 0);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        host.destroy_abi_app(s1.id(), inst).unwrap();
    }

    #[test]
    fn wasm_fs_gesture_rights_oob_and_stale_gen_attack() {
        let host = wasos_app::boot().unwrap();
        let dir = TempDir::new("attack");
        std::fs::write(dir.path().join("readonly.txt"), b"immutable").unwrap();
        std::fs::write(dir.path().join("writeonly.txt"), b"initial").unwrap();

        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("app.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        host.host_navigate(s1.id(), origin.clone(), route.clone())
            .unwrap();
        host.host_navigate(s2.id(), origin, route).unwrap();

        let body = r#"
    (local $h i64)
    (drop (call $input_poll (i32.const 0)))
    ;; dt=1: sin gesto previo -> -9
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    ;; dt=2: evento MouseMove (no activación) -> -9
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    ;; dt=3: un solo MouseDown -> primera apertura OK (1), segunda -9 (one-shot)
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (local.set $h (call $fs_pick_open (i32.const 0)))
        (global.set $saved_h (local.get $h))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    ;; dt=4: derechos inválidos (99) -> -1
    (if (i32.eq (local.get $dt) (i32.const 4))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 99))))
      )
    )
    ;; dt=5: mismatch de derechos (host encoló Read, guest pide Write=1) -> -5
    (if (i32.eq (local.get $dt) (i32.const 5))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 1))))
      )
    )
    ;; dt=6: cola vacía (cancelado) -> -8
    (if (i32.eq (local.get $dt) (i32.const 6))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    ;; dt=7: handles inválidos/falsos, offset negativo, OOB, escribir en Read
    (if (i32.eq (local.get $dt) (i32.const 7))
      (then
        (call $log_i32 (call $fs_read (i64.const 0) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_read (i64.const -1) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_read (i64.const 999) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_write (i64.const 999) (i32.const 1024) (i32.const 4)))
        (call $log_i32 (call $fs_close (i64.const 999)))
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const -1) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 65536) (i32.const 8)))
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 65530) (i32.const 16)))
        (call $log_i32 (call $fs_write (global.get $saved_h) (i32.const 1024) (i32.const 4)))
      )
    )
    ;; dt=8: abrir handle Write, probar lectura denegada y OOB de escritura
    (if (i32.eq (local.get $dt) (i32.const 8))
      (then
        (local.set $h (call $fs_pick_open (i32.const 1)))
        (global.set $saved_w (local.get $h))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const 65530) (i32.const 16)))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const -1) (i32.const 4)))
      )
    )
    ;; dt=9: tras nav_reload, saved_h y saved_w quedan revocados (-7)
    (if (i32.eq (local.get $dt) (i32.const 9))
      (then
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_write (global.get $saved_w) (i32.const 1024) (i32.const 4)))
        (call $log_i32 (call $fs_close (global.get $saved_h)))
      )
    )
    ;; dt=10: sesión ajena intenta leer/cerrar token 1 -> -7
    (if (i32.eq (local.get $dt) (i32.const 10))
      (then
        (call $log_i32 (call $fs_read (i64.const 1) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_close (i64.const 1)))
      )
    )
    ;; dt=11: abrir handle sin cerrarlo (se limpiará al destruir instancia)
    (if (i32.eq (local.get $dt) (i32.const 11))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
"#;
        let data = r#"(data (i32.const 1024) "pwn!")"#;
        let wasm = i32_log_wat(body, data);
        let inst1 = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let inst2 = host.spawn_abi_app(s2.id(), &wasm, 16, 16).unwrap();

        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 2,
            b: 2,
            c: 0,
        };
        let move_ev = AbiEvent {
            kind: AbiEventKind::MouseMove,
            a: 3,
            b: 3,
            c: 0,
        };

        host.queue_picked_file(s1.id(), dir.path(), "readonly.txt", FileRights::Read)
            .unwrap();
        // dt=1: sin gesto, no consume la cola
        let r = host.step_abi_app(s1.id(), inst1, 1, 1, vec![]).unwrap();
        assert_eq!(r.logs, vec!["-9"]);
        assert_eq!(host.pending_picked_files(s1.id()), 1);

        // dt=2: MouseMove no activa gesto, no consume la cola
        let r = host
            .step_abi_app(s1.id(), inst1, 2, 2, vec![move_ev])
            .unwrap();
        assert_eq!(r.logs, vec!["-9"]);
        assert_eq!(host.pending_picked_files(s1.id()), 1);

        // dt=3: un solo MouseDown -> primera apertura OK, segunda bloqueada
        let r = host
            .step_abi_app(s1.id(), inst1, 3, 3, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["1", "-9"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 1);

        // dt=4: derechos inválidos
        let r = host
            .step_abi_app(s1.id(), inst1, 4, 4, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-1"]);

        // dt=5: mismatch de derechos
        host.queue_picked_file(s1.id(), dir.path(), "readonly.txt", FileRights::Read)
            .unwrap();
        let r = host
            .step_abi_app(s1.id(), inst1, 5, 5, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-5"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 1);

        // dt=6: cola vacía
        let r = host
            .step_abi_app(s1.id(), inst1, 6, 6, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-8"]);

        // dt=7: handles inválidos/OOB/escribir en Read
        let r = host.step_abi_app(s1.id(), inst1, 7, 7, vec![]).unwrap();
        assert_eq!(
            r.logs,
            vec!["-1", "-1", "-7", "-7", "-7", "-1", "-2", "-2", "-5"]
        );

        // dt=8: abrir Write, rechazar lectura y OOB
        host.queue_picked_file(s1.id(), dir.path(), "writeonly.txt", FileRights::Write)
            .unwrap();
        let r = host
            .step_abi_app(s1.id(), inst1, 8, 8, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["2", "-5", "-2", "-2"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 2);

        // s2 no puede acceder al token 1 de s1
        let r = host.step_abi_app(s2.id(), inst2, 10, 10, vec![]).unwrap();
        assert_eq!(r.logs, vec!["-7", "-7"]);

        // nav_reload revoca inmediatamente ambos handles
        host.nav_reload(s1.id()).unwrap();
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        let r = host.step_abi_app(s1.id(), inst1, 9, 11, vec![]).unwrap();
        assert_eq!(r.logs, vec!["-7", "-7", "-7"]);

        // Destruir instancia libera handles abiertos sin cerrar
        host.queue_picked_file(s1.id(), dir.path(), "readonly.txt", FileRights::Read)
            .unwrap();
        let r = host
            .step_abi_app(s1.id(), inst1, 11, 12, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["3"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 1);
        host.destroy_abi_app(s1.id(), inst1).unwrap();
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // Archivos originales intactos
        assert_eq!(
            std::fs::read(dir.path().join("readonly.txt")).unwrap(),
            b"immutable"
        );
        assert_eq!(
            std::fs::read(dir.path().join("writeonly.txt")).unwrap(),
            b"initial"
        );

        host.queue_picked_file(s2.id(), dir.path(), "readonly.txt", FileRights::Read)
            .unwrap();
        host.shutdown();
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        assert_eq!(host.pending_picked_files(s2.id()), 0);
    }

    fn write_sparse_marked_file(path: &std::path::Path, size: u64, head: &[u8], tail: &[u8]) {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::File::create(path).unwrap();
        f.set_len(size).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        f.write_all(head).unwrap();
        f.seek(SeekFrom::Start(size - tail.len() as u64)).unwrap();
        f.write_all(tail).unwrap();
        f.sync_all().unwrap();
    }

    #[test]
    fn chosen_file_large_ranges() {
        let host = wasos_app::boot().unwrap();
        let dir = TempDir::new("large");
        let size: u64 = 2 * 1024 * 1024 + 17; // > 1 MiB
        let head = b"HEAD-MARK-01";
        let tail = b"TAIL-MARK-99";
        let file_path = dir.path().join("big.mp4");
        write_sparse_marked_file(&file_path, size, head, tail);

        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        host.host_navigate(s1.id(), origin, route).unwrap();
        host.queue_picked_file(s1.id(), dir.path(), "big.mp4", FileRights::Read)
            .unwrap();

        let tail_off = size - tail.len() as u64;
        let short_off = size - 5;
        let eof_off = size;
        let past_eof_off = size + 4096;
        let body = format!(
            r#"
    (local $h i64)
    (local $n i32)
    (drop (call $input_poll (i32.const 0)))
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (local.set $h (call $fs_pick_open (i32.const 0)))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        ;; Inicio
        (local.set $n (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 12)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        ;; Final exacto (> 2 MiB)
        (local.set $n (call $fs_read (local.get $h) (i64.const {tail_off}) (i32.const 512) (i32.const 12)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        ;; Lectura corta al final (5 bytes disponibles, pide 16)
        (local.set $n (call $fs_read (local.get $h) (i64.const {short_off}) (i32.const 512) (i32.const 16)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        ;; EOF exacto y más allá de EOF
        (call $log_i32 (call $fs_read (local.get $h) (i64.const {eof_off}) (i32.const 512) (i32.const 16)))
        (call $log_i32 (call $fs_read (local.get $h) (i64.const {past_eof_off}) (i32.const 512) (i32.const 16)))
        ;; Longitud 0
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 0)))
        (call $log_i32 (call $fs_close (local.get $h)))
      )
    )
"#
        );
        let wasm = i32_log_wat(&body, "");
        let inst = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 4,
            b: 4,
            c: 0,
        };
        let r = host
            .step_abi_app(s1.id(), inst, 1, 10, vec![click])
            .unwrap();
        assert_eq!(
            r.logs,
            vec![
                "1",
                "12",
                "HEAD-MARK-01",
                "12",
                "TAIL-MARK-99",
                "5",
                "RK-99",
                "0",
                "0",
                "0",
                "0"
            ]
        );
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        host.destroy_abi_app(s1.id(), inst).unwrap();

        // Comprobación directa del límite por operación (1 MiB intacto) y lectura acotada.
        let direct_h = host
            .grant_file(s1.id(), dir.path(), "big.mp4", FileRights::Read)
            .unwrap();
        let max_chunk = host
            .read_file_range(s1.id(), direct_h, 0, 1024 * 1024)
            .unwrap();
        assert_eq!(max_chunk.len(), 1024 * 1024);
        assert_eq!(&max_chunk[..head.len()], head);
        assert_eq!(
            host.read_file_range(s1.id(), direct_h, 0, 1024 * 1024 + 1),
            Err(wasos_protocol::FileError::SizeExceeded)
        );
        assert_eq!(
            host.read_file_range(s1.id(), direct_h, u64::MAX - 4, 16),
            Err(wasos_protocol::FileError::InvalidLimits)
        );
        assert_eq!(
            host.read_file_range(s1.id(), direct_h, u64::MAX, 0),
            Ok(Vec::new())
        );
        assert_eq!(
            host.read_file(s1.id(), direct_h),
            Err(wasos_protocol::FileError::SizeExceeded)
        );
        host.revoke_file(direct_h).unwrap();
    }

    #[test]
    fn chosen_file_range_attack() {
        let host = wasos_app::boot().unwrap();
        let dir = TempDir::new("range-attack");
        let size: u64 = 2 * 1024 * 1024 + 32;
        let target = dir.path().join("movie.mp4");
        let decoy = dir.path().join("decoy.mp4");
        write_sparse_marked_file(&target, size, b"ORIGINAL-HEAD", b"ORIGINAL-TAIL");
        std::fs::write(&decoy, b"SWAPPED-SECRET-DATA").unwrap();

        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        host.host_navigate(s1.id(), origin, route).unwrap();
        host.queue_picked_file(s1.id(), dir.path(), "movie.mp4", FileRights::Read)
            .unwrap();

        let body = r#"
    (local $h i64)
    (drop (call $input_poll (i32.const 0)))
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (local.set $h (call $fs_pick_open (i32.const 0)))
        (global.set $saved_h (local.get $h))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        ;; Desbordamiento i64/u64: offset extremo + cap > 0 -> -1 antes de E/S
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 9223372036854775800) (i32.const 512) (i32.const 16)))
        ;; Offset negativo -> -1
        (call $log_i32 (call $fs_read (local.get $h) (i64.const -5) (i32.const 512) (i32.const 8)))
        ;; Destino OOB y suma ptr+cap overflow -> -2
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 65530) (i32.const 16)))
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 2147483640) (i32.const 16)))
        ;; Lectura válida inicial antes de sustitución
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 13)))
      )
    )
    ;; dt=2: archivo sustituido por otro inodo -> EscapeDenied (-3)
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 512) (i32.const 13)))
      )
    )
    ;; dt=3: token revocado por nav_reload -> -7
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 512) (i32.const 13)))
      )
    )
"#;
        let wasm = i32_log_wat(body, "");
        let inst = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 4,
            b: 4,
            c: 0,
        };
        let r1 = host
            .step_abi_app(s1.id(), inst, 1, 10, vec![click])
            .unwrap();
        assert_eq!(r1.logs, vec!["1", "-1", "-1", "-2", "-2", "13"]);

        // Sustituir movie.mp4 por un archivo con distinto inodo.
        std::fs::rename(&decoy, &target).unwrap();
        let r2 = host.step_abi_app(s1.id(), inst, 2, 20, vec![]).unwrap();
        assert_eq!(r2.logs, vec!["-3"]);

        // Revocar por recarga de navegación.
        host.nav_reload(s1.id()).unwrap();
        let r3 = host.step_abi_app(s1.id(), inst, 3, 30, vec![]).unwrap();
        assert_eq!(r3.logs, vec!["-7"]);

        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        host.destroy_abi_app(s1.id(), inst).unwrap();
    }

    fn async_picker_wat(body: &str) -> Vec<u8> {
        let src = format!(
            r#"(module
  (import "wasos_v0" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v0" "log" (func $log (param i32 i32) (result i32)))
  (import "wasos_v0" "fs_pick_open" (func $fs_pick_open (param i32) (result i64)))
  (import "wasos_v0" "fs_pick_poll" (func $fs_pick_poll (result i64)))
  (import "wasos_v0" "fs_pick_cancel" (func $fs_pick_cancel (result i32)))
  (import "wasos_v0" "fs_read" (func $fs_read (param i64 i64 i32 i32) (result i32)))
  (import "wasos_v0" "fs_close" (func $fs_close (param i64) (result i32)))
  (memory (export "memory") 1)
  (global $saved_h (mut i64) (i64.const 0))
  (func $log_i32 (param $v i32)
    (local $neg i32)
    (local $n i32)
    (local $pos i32)
    (local.set $pos (i32.const 2080))
    (if (i32.lt_s (local.get $v) (i32.const 0))
      (then
        (local.set $neg (i32.const 1))
        (local.set $n (i32.sub (i32.const 0) (local.get $v)))
      )
      (else
        (local.set $n (local.get $v))
      )
    )
    (if (i32.eqz (local.get $n))
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 48))
      )
      (else
        (block $done
          (loop $lp
            (br_if $done (i32.eqz (local.get $n)))
            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
            (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.rem_u (local.get $n) (i32.const 10))))
            (local.set $n (i32.div_u (local.get $n) (i32.const 10)))
            (br $lp)
          )
        )
      )
    )
    (if (local.get $neg)
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 45))
      )
    )
    (drop (call $log (local.get $pos) (i32.sub (i32.const 2080) (local.get $pos))))
  )
  (func (export "wasos_init") (param i32 i32))
  (func (export "wasos_frame") (param $dt i32)
    {body}
  )
)"#
        );
        wat::parse_str(&src).expect("WAT asíncrono válido")
    }

    #[test]
    fn picker_pending_cancel() {
        use std::time::Instant;
        use wasos_protocol::FileError;

        let host = wasos_app::boot().unwrap();
        let dir = TempDir::new("picker-async");
        std::fs::write(dir.path().join("clip.txt"), b"async-ok").unwrap();

        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        let nav1 = host
            .host_navigate(s1.id(), origin.clone(), route.clone())
            .unwrap();
        host.host_navigate(s2.id(), origin, route).unwrap();
        host.enable_async_picker(s1.id(), true).unwrap();
        host.enable_async_picker(s2.id(), true).unwrap();

        let body = r#"
    (local $h i64)
    (local $n i32)
    (local $ev i32)
    (local.set $ev (call $input_poll (i32.const 0)))
    ;; dt=1: un gesto -> primera apertura queda pendiente (0), segunda en mismo frame -> -9
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    ;; dt=2: nuevo gesto mientras sigue pendiente -> -11 (Pending), sondeo -> 0, evento atendido
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (call $log_i32 (local.get $ev))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
      )
    )
    ;; dt=3: otro frame sin gesto mientras espera (no bloquea, sigue recibiendo eventos)
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (call $log_i32 (local.get $ev))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
      )
    )
    ;; dt=4: respuesta lista -> entrega token una sola vez y lee; segundo poll -> -8; cancel -> 0
    (if (i32.eq (local.get $dt) (i32.const 4))
      (then
        (local.set $h (call $fs_pick_poll))
        (global.set $saved_h (local.get $h))
        (call $log_i32 (i32.wrap_i64 (local.get $h)))
        (local.set $n (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 16)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
        (call $log_i32 (call $fs_pick_cancel))
        (call $log_i32 (call $fs_close (local.get $h)))
      )
    )
    ;; dt=5: nueva solicitud pendiente
    (if (i32.eq (local.get $dt) (i32.const 5))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    ;; dt=6: cancelación del guest (1), segunda cancelación idempotente (0), poll -> -8
    (if (i32.eq (local.get $dt) (i32.const 6))
      (then
        (call $log_i32 (call $fs_pick_cancel))
        (call $log_i32 (call $fs_pick_cancel))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
      )
    )
    ;; dt=7: nueva solicitud cancelada desde el host
    (if (i32.eq (local.get $dt) (i32.const 7))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    ;; dt=8: sondear tras cancelación del host -> -8, cancel idempotente -> 0
    (if (i32.eq (local.get $dt) (i32.const 8))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
        (call $log_i32 (call $fs_pick_cancel))
      )
    )
    ;; dt=9: otra pestaña sigue atendiendo eventos sin bloquearse
    (if (i32.eq (local.get $dt) (i32.const 9))
      (then
        (call $log_i32 (local.get $ev))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
      )
    )
"#;
        let wasm = async_picker_wat(body);
        let inst1 = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let inst2 = host.spawn_abi_app(s2.id(), &wasm, 16, 16).unwrap();

        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 4,
            b: 4,
            c: 0,
        };
        let move_ev = AbiEvent {
            kind: AbiEventKind::MouseMove,
            a: 8,
            b: 9,
            c: 0,
        };

        // Frame 1: abre selector asíncrono sin bloquear y consume un único gesto.
        let t0 = Instant::now();
        let r1 = host
            .step_abi_app(s1.id(), inst1, 1, 10, vec![click])
            .unwrap();
        assert!(t0.elapsed().as_millis() < 200);
        assert_eq!(r1.logs, vec!["0", "-9"]);
        let req1 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("solicitud pendiente registrada");
        assert_eq!(req1.session, s1.id());
        assert_eq!(req1.instance, inst1);
        assert_eq!(req1.nav_gen, Some(nav1.generation));
        assert_eq!(req1.rights, FileRights::Read);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // Frame 2: nuevo clic no duplica el diálogo (-11); sondeo sigue pendiente (0).
        let r2 = host
            .step_abi_app(s1.id(), inst1, 2, 20, vec![click])
            .unwrap();
        assert_eq!(r2.logs, vec!["1", "-11", "0"]);

        // Mientras s1 espera, s2 sigue atendiendo eventos sin bloquearse.
        let r_other = host
            .step_abi_app(s2.id(), inst2, 9, 25, vec![move_ev])
            .unwrap();
        assert_eq!(r_other.logs, vec!["1", "-8"]);

        // Frame 3: s1 recibe eventos de movimiento mientras espera.
        let r3 = host
            .step_abi_app(s1.id(), inst1, 3, 30, vec![move_ev])
            .unwrap();
        assert_eq!(r3.logs, vec!["1", "0"]);

        // Host completa exactamente una vez; un segundo intento es rechazado.
        host.complete_picked_file(
            req1.request_id,
            s1.id(),
            inst1,
            nav1.generation,
            dir.path(),
            "clip.txt",
            FileRights::Read,
        )
        .unwrap();
        assert_eq!(
            host.complete_picked_file(
                req1.request_id,
                s1.id(),
                inst1,
                nav1.generation,
                dir.path(),
                "clip.txt",
                FileRights::Read,
            ),
            Err(FileError::Revoked)
        );

        // Frame 4: guest obtiene el token una vez, lee, no puede duplicar, cierra.
        let r4 = host.step_abi_app(s1.id(), inst1, 4, 40, vec![]).unwrap();
        assert_eq!(r4.logs, vec!["1", "8", "async-ok", "-8", "0", "0"]);
        assert!(host.pending_pick_request(s1.id(), inst1).is_none());
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // Frame 5-6: cancelación iniciada por el guest; respuesta tardía rechazada.
        let r5 = host
            .step_abi_app(s1.id(), inst1, 5, 50, vec![click])
            .unwrap();
        assert_eq!(r5.logs, vec!["0"]);
        let req2 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("segunda solicitud pendiente");
        assert_ne!(req2.request_id, req1.request_id);

        let r6 = host.step_abi_app(s1.id(), inst1, 6, 60, vec![]).unwrap();
        assert_eq!(r6.logs, vec!["1", "0", "-8"]);
        assert_eq!(
            host.complete_picked_file(
                req2.request_id,
                s1.id(),
                inst1,
                nav1.generation,
                dir.path(),
                "clip.txt",
                FileRights::Read,
            ),
            Err(FileError::Revoked)
        );
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // Frame 7-8: cancelación iniciada por el host; idempotente.
        let r7 = host
            .step_abi_app(s1.id(), inst1, 7, 70, vec![click])
            .unwrap();
        assert_eq!(r7.logs, vec!["0"]);
        let req3 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("tercera solicitud pendiente");
        assert!(host.cancel_picked_file(req3.request_id, s1.id(), inst1));
        assert!(!host.cancel_picked_file(req3.request_id, s1.id(), inst1));
        assert_eq!(
            host.complete_picked_file(
                req3.request_id,
                s1.id(),
                inst1,
                nav1.generation,
                dir.path(),
                "clip.txt",
                FileRights::Read,
            ),
            Err(FileError::Revoked)
        );
        let r8 = host.step_abi_app(s1.id(), inst1, 8, 80, vec![]).unwrap();
        assert_eq!(r8.logs, vec!["-8", "0"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        host.destroy_abi_app(s1.id(), inst1).unwrap();
        host.destroy_abi_app(s2.id(), inst2).unwrap();
    }

    #[test]
    fn picker_late_result_attack() {
        use wasos_protocol::FileError;

        let host = wasos_app::boot().unwrap();
        let dir = TempDir::new("picker-late");
        std::fs::write(dir.path().join("secret.txt"), b"must-not-grant").unwrap();

        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        let nav1 = host
            .host_navigate(s1.id(), origin.clone(), route.clone())
            .unwrap();
        host.host_navigate(s2.id(), origin, route).unwrap();
        host.enable_async_picker(s1.id(), true).unwrap();
        host.enable_async_picker(s2.id(), true).unwrap();

        let body = r#"
    (drop (call $input_poll (i32.const 0)))
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_open (i32.const 0))))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
        (call $log_i32 (i32.wrap_i64 (call $fs_pick_poll)))
      )
    )
"#;
        let wasm = async_picker_wat(body);
        let inst1 = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let inst2 = host.spawn_abi_app(s2.id(), &wasm, 16, 16).unwrap();

        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 3,
            b: 3,
            c: 0,
        };

        // Sin gesto no se registra ninguna solicitud pendiente.
        let r_no_gesture = host.step_abi_app(s1.id(), inst1, 1, 1, vec![]).unwrap();
        assert_eq!(r_no_gesture.logs, vec!["-9"]);
        assert!(host.pending_pick_request(s1.id(), inst1).is_none());

        // Ataque A: solicitud pendiente en gen1, navegación a gen2 y respuesta tardía.
        let r1 = host
            .step_abi_app(s1.id(), inst1, 1, 10, vec![click])
            .unwrap();
        assert_eq!(r1.logs, vec!["0"]);
        let req_gen1 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("solicitud gen1");

        // Cruce de sesión e instancia rechazado sin consumir la solicitud.
        assert_eq!(
            host.complete_picked_file(
                req_gen1.request_id,
                s2.id(),
                inst2,
                nav1.generation,
                dir.path(),
                "secret.txt",
                FileRights::Read,
            ),
            Err(FileError::Revoked)
        );
        // Mismatch de derechos rechazado sin conceder nada.
        assert_eq!(
            host.complete_picked_file(
                req_gen1.request_id,
                s1.id(),
                inst1,
                nav1.generation,
                dir.path(),
                "secret.txt",
                FileRights::Write,
            ),
            Err(FileError::PermissionDenied)
        );
        // s2 no observa la solicitud pendiente de s1.
        let r_s2 = host.step_abi_app(s2.id(), inst2, 2, 15, vec![]).unwrap();
        assert_eq!(r_s2.logs, vec!["-8", "-8"]);

        // Navegación invalida la generación anterior.
        let nav2 = host.nav_reload(s1.id()).unwrap();
        assert_ne!(nav2.generation, nav1.generation);

        // Respuesta tardía con generación anterior o incluso con la nueva generación se descarta.
        assert_eq!(
            host.complete_picked_file(
                req_gen1.request_id,
                s1.id(),
                inst1,
                nav1.generation,
                dir.path(),
                "secret.txt",
                FileRights::Read,
            ),
            Err(FileError::Revoked)
        );
        assert_eq!(
            host.complete_picked_file(
                req_gen1.request_id,
                s1.id(),
                inst1,
                nav2.generation,
                dir.path(),
                "secret.txt",
                FileRights::Read,
            ),
            Err(FileError::Revoked)
        );
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // El guest recibe -7 (Revoked) una vez y luego -8 (NotFound).
        let r2 = host.step_abi_app(s1.id(), inst1, 2, 20, vec![]).unwrap();
        assert_eq!(r2.logs, vec!["-7", "-8"]);

        // Ataque B: el host completa en gen2, pero el host navega a gen3 antes de que el guest sondee.
        let r3 = host
            .step_abi_app(s1.id(), inst1, 1, 30, vec![click])
            .unwrap();
        assert_eq!(r3.logs, vec!["0"]);
        let req_gen2 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("solicitud gen2");
        host.complete_picked_file(
            req_gen2.request_id,
            s1.id(),
            inst1,
            nav2.generation,
            dir.path(),
            "secret.txt",
            FileRights::Read,
        )
        .unwrap();
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        let nav3 = host.nav_reload(s1.id()).unwrap();
        assert_ne!(nav3.generation, nav2.generation);
        let r4 = host.step_abi_app(s1.id(), inst1, 2, 40, vec![]).unwrap();
        assert_eq!(r4.logs, vec!["-7", "-8"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // Ataque C: destruir la instancia con solicitud pendiente cancela y descarta respuesta tardía.
        let r5 = host
            .step_abi_app(s1.id(), inst1, 1, 50, vec![click])
            .unwrap();
        assert_eq!(r5.logs, vec!["0"]);
        let req_gen3 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("solicitud gen3");
        host.destroy_abi_app(s1.id(), inst1).unwrap();
        assert!(host.pending_pick_request(s1.id(), inst1).is_none());
        assert_eq!(
            host.complete_picked_file(
                req_gen3.request_id,
                s1.id(),
                inst1,
                nav3.generation,
                dir.path(),
                "secret.txt",
                FileRights::Read,
            ),
            Err(FileError::Revoked)
        );
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        host.destroy_abi_app(s2.id(), inst2).unwrap();
    }
}
