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
  (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
  (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
  (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
  (import "wasos_v1" "handle_close" (func $fs_close (param i64) (result i32)))
  (memory (export "memory") 1)
  {data_section}
  (global $saved_h (mut i64) (i64.const 0))
  (global $saved_w (mut i64) (i64.const 0))
  (global $next_req (mut i64) (i64.const 1))
  (func $fs_pick_open (param $rights i32) (result i64)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 1))
    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i64.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i64.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
    )
    (i64.load (i32.const 8272))
  )
  (func $fs_read (param $h i64) (param $off i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 3))
    (i64.store (i32.const 8208) (local.get $h))
    (i64.store (i32.const 8216) (local.get $off))
    (i32.store (i32.const 8248) (local.get $out_ptr))
    (i32.store (i32.const 8252) (local.get $out_cap))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $fs_export (param $h i64) (param $ptr i32) (param $len i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 4))
    (i32.store16 (i32.const 8202) (i32.const 1))
    (i64.store (i32.const 8208) (local.get $h))
    (i32.store (i32.const 8240) (local.get $ptr))
    (i32.store (i32.const 8244) (local.get $len))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (drop (call $io_poll (i32.const 8256) (i32.const 1)))
    (if (i32.lt_s (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $fs_write (param $h i64) (param $ptr i32) (param $len i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 4))
    (i64.store (i32.const 8208) (local.get $h))
    (i32.store (i32.const 8240) (local.get $ptr))
    (i32.store (i32.const 8244) (local.get $len))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  ;; Escribe i64 con signo en decimal ASCII en [2048..) y lo envía a log.
  (func $log_i64 (param $v i64)
    (local $neg i32)
    (local $n i64)
    (local $pos i32)
    (local.set $pos (i32.const 2080))
    (if (i64.lt_s (local.get $v) (i64.const 0))
      (then
        (local.set $neg (i32.const 1))
        (local.set $n (i64.sub (i64.const 0) (local.get $v)))
      )
      (else
        (local.set $n (local.get $v))
      )
    )
    (if (i64.eqz (local.get $n))
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 48))
      )
      (else
        (block $done
          (loop $lp
            (br_if $done (i64.eqz (local.get $n)))
            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
            (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
            (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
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
  ;; Escribe i32 con signo en decimal ASCII en [2048..) y lo envía a log.
  (func $log_i32 (param $v i32)
    (call $log_i64 (i64.extend_i32_s (local.get $v)))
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
        host.focus_session(s1.id()).unwrap();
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
        (call $log_i64 (local.get $h))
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
        (call $log_i64 (local.get $h))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const 1024) (i32.const 9)))
        (call $log_i32 (call $fs_close (local.get $h)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (local.set $h (call $fs_pick_open (i32.const 2)))
        (call $log_i64 (local.get $h))
        (call $log_i32 (call $fs_export (local.get $h) (i32.const 1056) (i32.const 6)))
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
            vec![
                "4294967296",
                "8",
                "hello-wa",
                "13",
                "sos-fs-stream",
                "0",
                "0"
            ]
        );

        let r2 = host.step_abi_app(s1.id(), inst, 2, 20, vec![key]).unwrap();
        assert_eq!(r2.logs, vec!["4294967297", "9", "0"]);

        let r3 = host
            .step_abi_app(s1.id(), inst, 3, 30, vec![click])
            .unwrap();
        assert_eq!(r3.logs, vec!["4294967298", "6", "0"]);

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
        host.focus_session(s1.id()).unwrap();
        let origin = VerifiedOrigin::https("app.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        host.host_navigate(s1.id(), origin.clone(), route.clone())
            .unwrap();
        host.host_navigate(s2.id(), origin, route).unwrap();

        let body = r#"
    (local $h i64)
    (drop (call $input_poll (i32.const 0)))
    ;; dt=1: sin gesto previo -> -2 (PermissionDenied)
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 0)))
      )
    )
    ;; dt=2: evento MouseMove (no activación) -> -2
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 0)))
      )
    )
    ;; dt=3: un solo MouseDown -> primera apertura OK (4294967296), segunda -2 (one-shot)
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (local.set $h (call $fs_pick_open (i32.const 0)))
        (global.set $saved_h (local.get $h))
        (call $log_i64 (local.get $h))
        (call $log_i64 (call $fs_pick_open (i32.const 0)))
      )
    )
    ;; dt=4: derechos inválidos (99) -> -1
    (if (i32.eq (local.get $dt) (i32.const 4))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 99)))
      )
    )
    ;; dt=5: mismatch de derechos (host encoló Read, guest pide Write=1) -> -2
    (if (i32.eq (local.get $dt) (i32.const 5))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 1)))
      )
    )
    ;; dt=6: cola vacía (cancelado) -> -6 (Canceled)
    (if (i32.eq (local.get $dt) (i32.const 6))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 0)))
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
        (call $log_i64 (local.get $h))
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const 65530) (i32.const 16)))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const -1) (i32.const 4)))
      )
    )
    ;; dt=9: tras nav_reload, saved_h y saved_w quedan revocados (-12 Closed)
    (if (i32.eq (local.get $dt) (i32.const 9))
      (then
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_write (global.get $saved_w) (i32.const 1024) (i32.const 4)))
        (call $log_i32 (call $fs_close (global.get $saved_h)))
      )
    )
    ;; dt=10: sesión ajena intenta leer/cerrar handle 4294967296 -> -1 / -3
    (if (i32.eq (local.get $dt) (i32.const 10))
      (then
        (call $log_i32 (call $fs_read (i64.const 4294967296) (i64.const 0) (i32.const 512) (i32.const 8)))
        (call $log_i32 (call $fs_close (i64.const 4294967296)))
      )
    )
    ;; dt=11: abrir handle sin cerrarlo (se limpiará al destruir instancia)
    (if (i32.eq (local.get $dt) (i32.const 11))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 0)))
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
        assert_eq!(r.logs, vec!["-2"]);
        assert_eq!(host.pending_picked_files(s1.id()), 1);

        // dt=2: MouseMove no activa gesto, no consume la cola
        let r = host
            .step_abi_app(s1.id(), inst1, 2, 2, vec![move_ev])
            .unwrap();
        assert_eq!(r.logs, vec!["-2"]);
        assert_eq!(host.pending_picked_files(s1.id()), 1);

        // dt=3: un solo MouseDown -> primera apertura OK, segunda bloqueada
        let r = host
            .step_abi_app(s1.id(), inst1, 3, 3, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["4294967296", "-2"]);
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
        assert_eq!(r.logs, vec!["-2"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 1);

        // dt=6: cola vacía
        let r = host
            .step_abi_app(s1.id(), inst1, 6, 6, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["-3"]);

        // dt=7: handles inválidos/OOB/escribir en Read
        let r = host.step_abi_app(s1.id(), inst1, 7, 7, vec![]).unwrap();
        assert_eq!(
            r.logs,
            vec!["-1", "-1", "-1", "-1", "-3", "-2", "-10", "-10", "-2"]
        );

        // dt=8: abrir Write, rechazar lectura y OOB
        host.queue_picked_file(s1.id(), dir.path(), "writeonly.txt", FileRights::Write)
            .unwrap();
        let r = host
            .step_abi_app(s1.id(), inst1, 8, 8, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["4294967297", "-2", "-10", "-10"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 2);

        // s2 no puede acceder al handle 4294967296 de s1
        let r = host.step_abi_app(s2.id(), inst2, 10, 10, vec![]).unwrap();
        assert_eq!(r.logs, vec!["-1", "-3"]);

        // nav_reload revoca inmediatamente ambos handles
        host.nav_reload(s1.id()).unwrap();
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        let r = host.step_abi_app(s1.id(), inst1, 9, 11, vec![]).unwrap();
        assert_eq!(r.logs, vec!["-12", "-12", "-12"]);

        // Destruir instancia libera handles abiertos sin cerrar
        host.queue_picked_file(s1.id(), dir.path(), "readonly.txt", FileRights::Read)
            .unwrap();
        let r = host
            .step_abi_app(s1.id(), inst1, 11, 12, vec![click])
            .unwrap();
        assert_eq!(r.logs, vec!["4294967298"]);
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
        host.focus_session(s1.id()).unwrap();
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
        (call $log_i64 (local.get $h))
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
                "4294967296",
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
        host.focus_session(s1.id()).unwrap();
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
        (call $log_i64 (local.get $h))
        ;; Desbordamiento i64/u64: offset extremo + cap > 0 -> -1 antes de E/S
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 9223372036854775800) (i32.const 512) (i32.const 16)))
        ;; Offset negativo -> -2 (PermissionDenied)
        (call $log_i32 (call $fs_read (local.get $h) (i64.const -5) (i32.const 512) (i32.const 8)))
        ;; Destino OOB y suma ptr+cap overflow -> -10 (MemoryFault)
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 65530) (i32.const 16)))
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 2147483640) (i32.const 16)))
        ;; Lectura válida inicial antes de sustitución
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 13)))
      )
    )
    ;; dt=2: archivo sustituido por otro inodo -> EscapeDenied -> PermissionDenied (-2)
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 512) (i32.const 13)))
      )
    )
    ;; dt=3: token revocado por nav_reload -> Closed (-12)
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
        assert_eq!(r1.logs, vec!["4294967296", "-11", "-2", "-10", "-10", "13"]);

        // Sustituir movie.mp4 por un archivo con distinto inodo.
        std::fs::rename(&decoy, &target).unwrap();
        let r2 = host.step_abi_app(s1.id(), inst, 2, 20, vec![]).unwrap();
        assert_eq!(r2.logs, vec!["-2"]);

        // Revocar por recarga de navegación.
        host.nav_reload(s1.id()).unwrap();
        let r3 = host.step_abi_app(s1.id(), inst, 3, 30, vec![]).unwrap();
        assert_eq!(r3.logs, vec!["-12"]);

        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        host.destroy_abi_app(s1.id(), inst).unwrap();
    }

    fn async_picker_wat(body: &str) -> Vec<u8> {
        let src = format!(
            r#"(module
  (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
  (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
  (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
  (import "wasos_v1" "io_cancel" (func $io_cancel (param i64) (result i32)))
  (import "wasos_v1" "handle_close" (func $fs_close (param i64) (result i32)))
  (memory (export "memory") 1)
  (global $saved_h (mut i64) (i64.const 0))
  (global $next_req (mut i64) (i64.const 1))
  (global $pick_req_id (mut i64) (i64.const 0))
  (func $fs_pick_open (param $rights i32) (result i64)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 1))
    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i64.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then
        (global.set $pick_req_id (local.get $req))
        (return (i64.const 0))
      )
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
    )
    (i64.load (i32.const 8272))
  )
  (func $fs_pick_poll (result i64)
    (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then
        (global.set $pick_req_id (i64.const 0))
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
          (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
        )
        (return (i64.load (i32.const 8272)))
      )
    )
    (if (i64.ne (global.get $pick_req_id) (i64.const 0))
      (then (return (i64.const 0)))
    )
    (i64.const -3)
  )
  (func $fs_pick_cancel (result i32)
    (call $io_cancel (global.get $pick_req_id))
  )
  (func $fs_read (param $h i64) (param $off i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 3))
    (i64.store (i32.const 8208) (local.get $h))
    (i64.store (i32.const 8216) (local.get $off))
    (i32.store (i32.const 8248) (local.get $out_ptr))
    (i32.store (i32.const 8252) (local.get $out_cap))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $log_i64 (param $v i64)
    (local $neg i32)
    (local $n i64)
    (local $pos i32)
    (local.set $pos (i32.const 2080))
    (if (i64.lt_s (local.get $v) (i64.const 0))
      (then
        (local.set $neg (i32.const 1))
        (local.set $n (i64.sub (i64.const 0) (local.get $v)))
      )
      (else
        (local.set $n (local.get $v))
      )
    )
    (if (i64.eqz (local.get $n))
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 48))
      )
      (else
        (block $done
          (loop $lp
            (br_if $done (i64.eqz (local.get $n)))
            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
            (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
            (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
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
  (func $log_i32 (param $v i32)
    (call $log_i64 (i64.extend_i32_s (local.get $v)))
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
        host.focus_session(s1.id()).unwrap();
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
    ;; dt=4: respuesta lista -> entrega token una sola vez y lee; segundo poll -> -3; cancel -> -3
    (if (i32.eq (local.get $dt) (i32.const 4))
      (then
        (local.set $h (call $fs_pick_poll))
        (global.set $saved_h (local.get $h))
        (call $log_i64 (local.get $h))
        (local.set $n (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 16)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        (call $log_i64 (call $fs_pick_poll))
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
        assert_eq!(r1.logs, vec!["0", "-2"]);
        let req1 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("solicitud pendiente registrada");
        assert_eq!(req1.session, s1.id());
        assert_eq!(req1.instance, inst1);
        assert_eq!(req1.nav_gen, Some(nav1.generation));
        assert_eq!(req1.rights, FileRights::Read);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // Frame 2: nuevo clic no duplica el diálogo (-5 Busy); sondeo sigue pendiente (0).
        let r2 = host
            .step_abi_app(s1.id(), inst1, 2, 20, vec![click])
            .unwrap();
        assert_eq!(r2.logs, vec!["1", "-5", "0"]);

        // Mientras s1 espera, s2 sigue atendiendo eventos sin bloquearse.
        let r_other = host
            .step_abi_app(s2.id(), inst2, 9, 25, vec![move_ev])
            .unwrap();
        assert_eq!(r_other.logs, vec!["1", "-3"]);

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
        assert_eq!(
            r4.logs,
            vec!["4294967296", "8", "async-ok", "-3", "-3", "0"]
        );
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
        assert_eq!(r6.logs, vec!["0", "-3", "-6"]);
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
        assert_eq!(r8.logs, vec!["-3", "-3"]);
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
        host.focus_session(s1.id()).unwrap();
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
        assert_eq!(r_no_gesture.logs, vec!["-2"]);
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
        assert_eq!(r_s2.logs, vec!["-3", "-3"]);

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

        // El guest recibe -12 (Closed/Revoked) una vez y luego -3 (NotFound).
        let r2 = host.step_abi_app(s1.id(), inst1, 2, 20, vec![]).unwrap();
        assert_eq!(r2.logs, vec!["-12", "-3"]);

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
        assert_eq!(r4.logs, vec!["-12", "-3"]);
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

    #[test]
    fn desktop_native_pick_read() {
        let host = wasos_app::boot().unwrap();
        let base = TempDir::new("native-read");
        let sub_dir = base.path().join("carpeta con espacios ñ");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let chosen_name = "Mi Vídeo áéíóú 日本語.txt";
        let chosen_path = sub_dir.join(chosen_name);
        let neighbor_path = sub_dir.join("vecino secreto.txt");
        let save_path = sub_dir.join("salida guardada ñ.txt");
        let chosen_content = b"SOLO-ARCHIVO-ELEGIDO-1234567890";
        std::fs::write(&chosen_path, chosen_content).unwrap();
        std::fs::write(&neighbor_path, b"VECINO-PROHIBIDO").unwrap();
        std::fs::write(&save_path, b"").unwrap();

        let s1 = host.open_session().unwrap();
        let s2 = host.open_session().unwrap();
        host.focus_session(s1.id()).unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        let nav1 = host
            .host_navigate(s1.id(), origin.clone(), route.clone())
            .unwrap();
        host.host_navigate(s2.id(), origin, route).unwrap();
        host.enable_async_picker(s1.id(), true).unwrap();
        host.enable_async_picker(s2.id(), true).unwrap();

        let src = r#"(module
  (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
  (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
  (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
  (import "wasos_v1" "handle_close" (func $fs_close (param i64) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "ok-unicode")
  (global $saved_h (mut i64) (i64.const 0))
  (global $next_req (mut i64) (i64.const 1))
  (global $pick_req_id (mut i64) (i64.const 0))
  (func $fs_pick_open (param $rights i32) (result i64)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 1))
    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i64.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then
        (global.set $pick_req_id (local.get $req))
        (return (i64.const 0))
      )
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
    )
    (i64.load (i32.const 8272))
  )
  (func $fs_pick_poll (result i64)
    (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then
        (global.set $pick_req_id (i64.const 0))
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
          (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
        )
        (return (i64.load (i32.const 8272)))
      )
    )
    (if (i64.ne (global.get $pick_req_id) (i64.const 0))
      (then (return (i64.const 0)))
    )
    (i64.const -3)
  )
  (func $fs_read (param $h i64) (param $off i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 3))
    (i64.store (i32.const 8208) (local.get $h))
    (i64.store (i32.const 8216) (local.get $off))
    (i32.store (i32.const 8248) (local.get $out_ptr))
    (i32.store (i32.const 8252) (local.get $out_cap))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $fs_export (param $h i64) (param $ptr i32) (param $len i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 4))
    (i32.store16 (i32.const 8202) (i32.const 1))
    (i64.store (i32.const 8208) (local.get $h))
    (i32.store (i32.const 8240) (local.get $ptr))
    (i32.store (i32.const 8244) (local.get $len))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (drop (call $io_poll (i32.const 8256) (i32.const 1)))
    (if (i32.lt_s (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $fs_write (param $h i64) (param $ptr i32) (param $len i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 4))
    (i64.store (i32.const 8208) (local.get $h))
    (i32.store (i32.const 8240) (local.get $ptr))
    (i32.store (i32.const 8244) (local.get $len))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $log_i64 (param $v i64)
    (local $neg i32)
    (local $n i64)
    (local $pos i32)
    (local.set $pos (i32.const 2080))
    (if (i64.lt_s (local.get $v) (i64.const 0))
      (then
        (local.set $neg (i32.const 1))
        (local.set $n (i64.sub (i64.const 0) (local.get $v)))
      )
      (else
        (local.set $n (local.get $v))
      )
    )
    (if (i64.eqz (local.get $n))
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 48))
      )
      (else
        (block $done
          (loop $lp
            (br_if $done (i64.eqz (local.get $n)))
            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
            (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
            (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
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
  (func $log_i32 (param $v i32)
    (call $log_i64 (i64.extend_i32_s (local.get $v)))
  )
  (func (export "wasos_init") (param i32 i32))
  (func (export "wasos_frame") (param $dt i32)
    (local $h i64)
    (local $n i32)
    (drop (call $input_poll (i32.const 0)))
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 0)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (local.set $h (call $fs_pick_poll))
        (global.set $saved_h (local.get $h))
        (call $log_i64 (local.get $h))
        ;; FSR01 range reads
        (local.set $n (call $fs_read (local.get $h) (i64.const 0) (i32.const 512) (i32.const 12)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        (local.set $n (call $fs_read (local.get $h) (i64.const 12) (i32.const 512) (i32.const 32)))
        (call $log_i32 (local.get $n))
        (drop (call $log (i32.const 512) (local.get $n)))
        (call $log_i32 (call $fs_read (local.get $h) (i64.const 31) (i32.const 512) (i32.const 16)))
        ;; Escritura no aprobada en token de solo lectura -> -2 (PermissionDenied)
        (call $log_i32 (call $fs_write (local.get $h) (i32.const 1024) (i32.const 10)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        ;; Sesión ajena intenta leer el handle 4294967296 -> -1 (InvalidArg)
        (call $log_i32 (call $fs_read (i64.const 4294967296) (i64.const 0) (i32.const 512) (i32.const 8)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 4))
      (then
        (call $log_i32 (call $fs_close (global.get $saved_h)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 5))
      (then
        (call $log_i64 (call $fs_pick_open (i32.const 1)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 6))
      (then
        (local.set $h (call $fs_pick_poll))
        (call $log_i64 (local.get $h))
        (call $log_i32 (call $fs_write (local.get $h) (i32.const 1024) (i32.const 10)))
        (call $log_i32 (call $fs_close (local.get $h)))
      )
    )
  )
)"#;
        let wasm = wat::parse_str(src).expect("WAT válido");
        let inst1 = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let inst2 = host.spawn_abi_app(s2.id(), &wasm, 16, 16).unwrap();

        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 4,
            b: 4,
            c: 0,
        };

        let r1 = host
            .step_abi_app(s1.id(), inst1, 1, 10, vec![click])
            .unwrap();
        assert_eq!(r1.logs, vec!["0"]);
        let req1 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("solicitud pendiente");

        host.complete_native_picked_file(
            req1.request_id,
            s1.id(),
            inst1,
            nav1.generation,
            &chosen_path,
            FileRights::Read,
        )
        .unwrap();

        let r2 = host.step_abi_app(s1.id(), inst1, 2, 20, vec![]).unwrap();
        assert_eq!(
            r2.logs,
            vec![
                "4294967296",
                "12",
                "SOLO-ARCHIVO",
                "19",
                "-ELEGIDO-1234567890",
                "0",
                "-2"
            ]
        );
        // Ningún log ni dato revela la ruta completa, la carpeta ni el nombre.
        let full_path_str = chosen_path.to_string_lossy();
        for entry in &r2.logs {
            assert!(!entry.contains(full_path_str.as_ref()));
            assert!(!entry.contains("carpeta con espacios"));
            assert!(!entry.contains(chosen_name));
            assert!(!entry.contains("VECINO-PROHIBIDO"));
        }

        // s2 no puede leer el token de s1.
        let r_other = host.step_abi_app(s2.id(), inst2, 3, 25, vec![]).unwrap();
        assert_eq!(r_other.logs, vec!["-1"]);

        let r4 = host.step_abi_app(s1.id(), inst1, 4, 30, vec![]).unwrap();
        assert_eq!(r4.logs, vec!["0"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // Segundo ciclo: escritura explícitamente aprobada sobre archivo con espacios/Unicode.
        let r5 = host
            .step_abi_app(s1.id(), inst1, 5, 40, vec![click])
            .unwrap();
        assert_eq!(r5.logs, vec!["0"]);
        let req2 = host
            .pending_pick_request(s1.id(), inst1)
            .expect("segunda solicitud pendiente");
        host.complete_native_picked_file(
            req2.request_id,
            s1.id(),
            inst1,
            nav1.generation,
            &save_path,
            FileRights::Write,
        )
        .unwrap();
        let r6 = host.step_abi_app(s1.id(), inst1, 6, 50, vec![]).unwrap();
        assert_eq!(r6.logs, vec!["4294967297", "10", "0"]);
        assert_eq!(std::fs::read(&save_path).unwrap(), b"ok-unicode");
        assert_eq!(std::fs::read(&chosen_path).unwrap(), chosen_content);
        assert_eq!(std::fs::read(&neighbor_path).unwrap(), b"VECINO-PROHIBIDO");
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        host.destroy_abi_app(s1.id(), inst1).unwrap();
        host.destroy_abi_app(s2.id(), inst2).unwrap();
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
    }

    #[test]
    fn desktop_picker_substitution_attack() {
        use wasos_protocol::FileError;

        let host = wasos_app::boot().unwrap();
        let dir = TempDir::new("native-attack");
        let sub_dir = dir.path().join("sub");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let chosen = dir.path().join("elegido con espacio.txt");
        let neighbor = dir.path().join("vecino secreto.txt");
        let replacement = dir.path().join("reemplazo.txt");
        let swap_target = dir.path().join("swap_target.txt");
        let real_in_sub = sub_dir.join("real.txt");
        std::fs::write(&chosen, b"ORIGINAL-CONTENT").unwrap();
        std::fs::write(&neighbor, b"NEIGHBOR-SECRET").unwrap();
        std::fs::write(&replacement, b"SUBSTITUTED-EVIL").unwrap();
        std::fs::write(&swap_target, b"TARGET-OK").unwrap();
        std::fs::write(&real_in_sub, b"REAL-SUB").unwrap();

        let s1 = host.open_session().unwrap();
        host.focus_session(s1.id()).unwrap();
        let origin = VerifiedOrigin::https("player.example", None).unwrap();
        let route = AppRoute::parse("/").unwrap();
        let nav1 = host.host_navigate(s1.id(), origin, route).unwrap();
        host.enable_async_picker(s1.id(), true).unwrap();

        let src = r#"(module
  (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
  (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
  (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
  (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
  (import "wasos_v1" "handle_close" (func $fs_close (param i64) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "pwn!")
  (global $saved_h (mut i64) (i64.const 0))
  (global $next_req (mut i64) (i64.const 1))
  (global $pick_req_id (mut i64) (i64.const 0))
  (func $fs_pick_open (param $rights i32) (result i64)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 1))
    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i64.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then
        (global.set $pick_req_id (local.get $req))
        (return (i64.const 0))
      )
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
    )
    (i64.load (i32.const 8272))
  )
  (func $fs_pick_poll (result i64)
    (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then
        (global.set $pick_req_id (i64.const 0))
        (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
          (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
        )
        (return (i64.load (i32.const 8272)))
      )
    )
    (if (i64.ne (global.get $pick_req_id) (i64.const 0))
      (then (return (i64.const 0)))
    )
    (i64.const -3)
  )
  (func $fs_read (param $h i64) (param $off i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 3))
    (i64.store (i32.const 8208) (local.get $h))
    (i64.store (i32.const 8216) (local.get $off))
    (i32.store (i32.const 8248) (local.get $out_ptr))
    (i32.store (i32.const 8252) (local.get $out_cap))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $fs_export (param $h i64) (param $ptr i32) (param $len i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 4))
    (i32.store16 (i32.const 8202) (i32.const 1))
    (i64.store (i32.const 8208) (local.get $h))
    (i32.store (i32.const 8240) (local.get $ptr))
    (i32.store (i32.const 8244) (local.get $len))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (drop (call $io_poll (i32.const 8256) (i32.const 1)))
    (if (i32.lt_s (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $fs_write (param $h i64) (param $ptr i32) (param $len i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 4))
    (i64.store (i32.const 8208) (local.get $h))
    (i32.store (i32.const 8240) (local.get $ptr))
    (i32.store (i32.const 8244) (local.get $len))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -5)))
    )
    (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $log_i64 (param $v i64)
    (local $neg i32)
    (local $n i64)
    (local $pos i32)
    (local.set $pos (i32.const 2080))
    (if (i64.lt_s (local.get $v) (i64.const 0))
      (then
        (local.set $neg (i32.const 1))
        (local.set $n (i64.sub (i64.const 0) (local.get $v)))
      )
      (else
        (local.set $n (local.get $v))
      )
    )
    (if (i64.eqz (local.get $n))
      (then
        (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
        (i32.store8 (local.get $pos) (i32.const 48))
      )
      (else
        (block $done
          (loop $lp
            (br_if $done (i64.eqz (local.get $n)))
            (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
            (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
            (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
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
  (func $log_i32 (param $v i32)
    (call $log_i64 (i64.extend_i32_s (local.get $v)))
  )
  (func (export "wasos_init") (param i32 i32))
  (func (export "wasos_frame") (param $dt i32)
    (local $h i64)
    (drop (call $input_poll (i32.const 0)))
    (if (i32.eq (local.get $dt) (i32.const 1))
      (then (call $log_i64 (call $fs_pick_open (i32.const 0))))
    )
    (if (i32.eq (local.get $dt) (i32.const 2))
      (then
        (local.set $h (call $fs_pick_poll))
        (global.set $saved_h (local.get $h))
        (call $log_i64 (local.get $h))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 3))
      (then
        (call $log_i32 (call $fs_write (global.get $saved_h) (i32.const 1024) (i32.const 4)))
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 512) (i32.const 16)))
      )
    )
    (if (i32.eq (local.get $dt) (i32.const 4))
      (then
        (call $log_i32 (call $fs_read (global.get $saved_h) (i64.const 0) (i32.const 512) (i32.const 16)))
        (call $log_i32 (call $fs_close (global.get $saved_h)))
      )
    )
  )
)"#;
        let wasm = wat::parse_str(src).expect("WAT válido");
        let inst = host.spawn_abi_app(s1.id(), &wasm, 16, 16).unwrap();
        let click = AbiEvent {
            kind: AbiEventKind::MouseDown,
            a: 3,
            b: 3,
            c: 0,
        };

        // 1. Sustitución de inodo ENTRE selección y concesión (poll).
        let r1 = host
            .step_abi_app(s1.id(), inst, 1, 10, vec![click])
            .unwrap();
        assert_eq!(r1.logs, vec!["0"]);
        let req1 = host.pending_pick_request(s1.id(), inst).unwrap();
        host.complete_native_picked_file(
            req1.request_id,
            s1.id(),
            inst,
            nav1.generation,
            &chosen,
            FileRights::Read,
        )
        .unwrap();
        // Atacante sustituye el archivo antes de que el guest haga poll.
        std::fs::rename(&replacement, &chosen).unwrap();
        let r2 = host.step_abi_app(s1.id(), inst, 2, 20, vec![]).unwrap();
        assert_eq!(r2.logs, vec!["-2"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // 2. Enlaces simbólicos (directo y en padre), rutas vecinas/traversal y permisos erróneos.
        let r3 = host
            .step_abi_app(s1.id(), inst, 1, 30, vec![click])
            .unwrap();
        assert_eq!(r3.logs, vec!["0"]);
        let req2 = host.pending_pick_request(s1.id(), inst).unwrap();

        #[cfg(unix)]
        {
            let link_file = dir.path().join("enlace_directo.txt");
            std::os::unix::fs::symlink(&neighbor, &link_file).unwrap();
            assert_eq!(
                host.complete_native_picked_file(
                    req2.request_id,
                    s1.id(),
                    inst,
                    nav1.generation,
                    &link_file,
                    FileRights::Read,
                ),
                Err(FileError::EscapeDenied)
            );

            let link_dir = dir.path().join("dir_enlace");
            std::os::unix::fs::symlink(&sub_dir, &link_dir).unwrap();
            assert_eq!(
                host.complete_native_picked_file(
                    req2.request_id,
                    s1.id(),
                    inst,
                    nav1.generation,
                    &link_dir.join("real.txt"),
                    FileRights::Read,
                ),
                Err(FileError::EscapeDenied)
            );
        }

        // Rutas vecinas / traversal / relativa / directorio
        let traversal = sub_dir.join("..").join("vecino secreto.txt");
        let curdir = dir.path().join(".").join("vecino secreto.txt");
        for bad in [
            traversal.as_path(),
            curdir.as_path(),
            std::path::Path::new("vecino secreto.txt"),
            dir.path(),
        ] {
            assert_eq!(
                host.complete_native_picked_file(
                    req2.request_id,
                    s1.id(),
                    inst,
                    nav1.generation,
                    bad,
                    FileRights::Read,
                ),
                Err(FileError::EscapeDenied)
            );
        }

        // Permisos distintos de los aprobados
        for bad_right in [FileRights::Write, FileRights::Export] {
            assert_eq!(
                host.complete_native_picked_file(
                    req2.request_id,
                    s1.id(),
                    inst,
                    nav1.generation,
                    &chosen,
                    bad_right,
                ),
                Err(FileError::PermissionDenied)
            );
        }
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // 3. Conceder lectura legítima, negar escritura y negar sustitución posterior (FSR01).
        std::fs::write(&chosen, b"ORIGINAL-CONTENT").unwrap();
        host.complete_native_picked_file(
            req2.request_id,
            s1.id(),
            inst,
            nav1.generation,
            &chosen,
            FileRights::Read,
        )
        .unwrap();
        let r4 = host.step_abi_app(s1.id(), inst, 2, 40, vec![]).unwrap();
        assert_eq!(r4.logs, vec!["4294967296"]);
        let r5 = host.step_abi_app(s1.id(), inst, 3, 50, vec![]).unwrap();
        assert_eq!(r5.logs, vec!["-2", "16"]);
        assert_eq!(std::fs::read(&chosen).unwrap(), b"ORIGINAL-CONTENT");

        // Sustitución posterior a la concesión
        let new_file = dir.path().join("nuevo.txt");
        std::fs::write(&new_file, b"SWAPPED-AFTER-OK").unwrap();
        std::fs::rename(&new_file, &chosen).unwrap();
        let r6 = host.step_abi_app(s1.id(), inst, 4, 60, vec![]).unwrap();
        assert_eq!(r6.logs, vec!["-2", "0"]);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);

        // 4. Sustitución por enlace simbólico ENTRE selección y concesión (poll).
        #[cfg(unix)]
        {
            let r7 = host
                .step_abi_app(s1.id(), inst, 1, 70, vec![click])
                .unwrap();
            assert_eq!(r7.logs, vec!["0"]);
            let req3 = host.pending_pick_request(s1.id(), inst).unwrap();
            host.complete_native_picked_file(
                req3.request_id,
                s1.id(),
                inst,
                nav1.generation,
                &swap_target,
                FileRights::Read,
            )
            .unwrap();
            std::fs::remove_file(&swap_target).unwrap();
            std::os::unix::fs::symlink(&neighbor, &swap_target).unwrap();
            let r8 = host.step_abi_app(s1.id(), inst, 2, 80, vec![]).unwrap();
            assert_eq!(r8.logs, vec!["-2"]);
        }

        assert_eq!(std::fs::read(&neighbor).unwrap(), b"NEIGHBOR-SECRET");
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        host.destroy_abi_app(s1.id(), inst).unwrap();
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
    }

    #[cfg(feature = "storage")]
    #[test]
    fn local_text_workflow() {
        let dir = TempDir::new("app01-wf");
        let store_dir = TempDir::new("app01-store");
        let doc_path = dir.path().join("nota.txt");
        std::fs::write(&doc_path, b"Hola mundo desde WasOS").unwrap();

        let limits = wasos_protocol::StorageLimits::new(8, 16, 128, 1024, 4096).unwrap();
        let texto_wasm = include_bytes!("../../../www/texto.wasm");
        let origin = VerifiedOrigin::https("texto.example", None).unwrap();

        // 1. Sesión inicial: abre archivo elegido (Read), copia al portapapeles, guarda preferencia de tema.
        {
            let host = wasos_app::boot().unwrap();
            host.enable_persistent_storage(&store_dir.0, limits)
                .unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            host.activate_tab(tab).unwrap();
            let session = host.tab_session(tab).unwrap();
            let surface = host
                .create_tab_surface(tab, wasos_protocol::Rect::new(0, 56, 640, 400).unwrap())
                .unwrap();
            let loaded = host
                .load_local_wasm(session, origin.clone(), texto_wasm, 640, 400, None)
                .unwrap();
            host.queue_picked_file(session, &dir.0, "nota.txt", FileRights::Read)
                .unwrap();

            let key = |ch: u8| AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: ch as u32,
                b: 0,
                c: 0,
            };
            let r1 = host
                .step_abi_app(session, loaded.instance, 16, 10, vec![key(b'o')])
                .unwrap();
            assert!(r1.logs.iter().any(|l| l == "pref:default"), "{:?}", r1.logs);
            assert!(r1.logs.iter().any(|l| l == "opened"), "{:?}", r1.logs);

            let r2 = host
                .step_abi_app(session, loaded.instance, 16, 20, vec![key(b'c'), key(b't')])
                .unwrap();
            assert!(r2.logs.iter().any(|l| l == "copied"), "{:?}", r2.logs);
            assert!(r2.logs.iter().any(|l| l == "theme_saved"), "{:?}", r2.logs);
            assert_eq!(
                host.host_clipboard_text().unwrap().as_deref(),
                Some("Hola mundo desde WasOS")
            );
            assert_eq!(
                host.storage_get(&origin, "theme").unwrap(),
                Some(b"light".to_vec())
            );
            let _ = surface;
            host.shutdown();
        }

        // 2. Reiniciar host: recupera la preferencia autorizada ("light").
        let host = wasos_app::boot().unwrap();
        host.enable_persistent_storage(&store_dir.0, limits)
            .unwrap();
        let tab = host.open_tab(origin.clone()).unwrap();
        let session = host.tab_session(tab).unwrap();
        let loaded = host
            .load_local_wasm(session, origin.clone(), texto_wasm, 640, 400, None)
            .unwrap();
        let r = host
            .step_abi_app(session, loaded.instance, 16, 30, vec![])
            .unwrap();
        assert!(r.logs.iter().any(|l| l == "pref:light"), "{:?}", r.logs);
        assert_eq!(std::fs::read(&doc_path).unwrap(), b"Hola mundo desde WasOS");
        host.shutdown();
    }

    #[cfg(feature = "storage")]
    #[test]
    fn local_text_denied_write() {
        let dir = TempDir::new("app01-deny");
        let store_dir = TempDir::new("app01-deny-store");
        let doc_path = dir.path().join("readonly.txt");
        let original = b"Original intacto";
        std::fs::write(&doc_path, original).unwrap();

        let limits = wasos_protocol::StorageLimits::new(8, 16, 128, 1024, 4096).unwrap();
        let texto_wasm = include_bytes!("../../../www/texto.wasm");
        let local_origin = VerifiedOrigin::local("texto.wasm").unwrap();

        let host = wasos_app::boot().unwrap();
        host.enable_persistent_storage(&store_dir.0, limits)
            .unwrap();
        let tab = host.open_tab(local_origin.clone()).unwrap();
        host.activate_tab(tab).unwrap();
        let session = host.tab_session(tab).unwrap();
        let loaded = host
            .load_local_wasm(session, local_origin, texto_wasm, 640, 400, None)
            .unwrap();
        host.queue_picked_file(session, &dir.0, "readonly.txt", FileRights::Read)
            .unwrap();

        let key = |ch: u8| AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: ch as u32,
            b: 0,
            c: 0,
        };
        let r = host
            .step_abi_app(
                session,
                loaded.instance,
                16,
                10,
                vec![key(b'o'), key(b'e'), key(b's'), key(b't')],
            )
            .unwrap();
        assert!(r.logs.iter().any(|l| l == "opened"), "{:?}", r.logs);
        assert!(r.logs.iter().any(|l| l == "edited"), "{:?}", r.logs);
        assert!(r.logs.iter().any(|l| l == "write_denied"), "{:?}", r.logs);

        // El archivo original en disco permanece intacto.
        assert_eq!(std::fs::read(&doc_path).unwrap(), original);
        // Al ser origen local:, no se persiste ninguna preferencia ni contenido en disco.
        assert_eq!(host.storage_stats().unwrap().active_origins, 0);
        assert_eq!(std::fs::read_dir(&store_dir.0).unwrap().count(), 0);
        host.shutdown();
    }

    #[test]
    fn abi_dir_pick_list_and_open_file_roundtrip() {
        let dir = TempDir::new("dir01-ok");
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("a.txt"), b"alfa").unwrap();
        std::fs::write(dir.path().join("sub/b.txt"), b"beta-datos").unwrap();

        let wasm = wat::parse_str(
        r#"
        (module
          (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
          (import "wasos_v1" "handle_close" (func $dir_close (param i64) (result i32)))
          (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 2)
          (global $dh (mut i64) (i64.const 0))
          (global $fh (mut i64) (i64.const 0))
          (global $next_req (mut i64) (i64.const 1))
          (global $pick_req_id (mut i64) (i64.const 0))
          (data (i32.const 0) "sub/b.txt")
          (data (i32.const 32) "sub")
          (data (i32.const 64) "nuevo.txt")
          (data (i32.const 96) "escrito!")
          (func $dir_open (param $rights i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 2))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i64.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then
                (global.set $pick_req_id (local.get $req))
                (return (i64.const 0))
              )
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
            )
            (i64.load (i32.const 8272))
          )
          (func $dir_poll (result i64)
            (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then
                (global.set $pick_req_id (i64.const 0))
                (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
                  (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
                )
                (return (i64.load (i32.const 8272)))
              )
            )
            (if (i64.ne (global.get $pick_req_id) (i64.const 0))
              (then (return (i64.const 0)))
            )
            (i64.const -3)
          )
          (func $dir_list (param $dh i64) (param $sp i32) (param $sl i32) (param $op i32) (param $oc i32) (result i32)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 5))
            (i64.store (i32.const 8208) (local.get $dh))
            (i32.store (i32.const 8240) (local.get $sp))
            (i32.store (i32.const 8244) (local.get $sl))
            (i32.store (i32.const 8248) (local.get $op))
            (i32.store (i32.const 8252) (local.get $oc))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -5)))
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i32.load (i32.const 8264))))
            )
            (i32.wrap_i64 (i64.load (i32.const 8272)))
          )
          (func $dir_open_file (param $dh i64) (param $pp i32) (param $pl i32) (param $rights i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 6))
            (i64.store (i32.const 8208) (local.get $dh))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (i32.store (i32.const 8240) (local.get $pp))
            (i32.store (i32.const 8244) (local.get $pl))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i64.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (return (i64.const -5)))
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
            )
            (i64.load (i32.const 8272))
          )
          (func $fs_read (param $h i64) (param $off i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 3))
            (i64.store (i32.const 8208) (local.get $h))
            (i64.store (i32.const 8216) (local.get $off))
            (i32.store (i32.const 8248) (local.get $out_ptr))
            (i32.store (i32.const 8252) (local.get $out_cap))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -5)))
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i32.load (i32.const 8264))))
            )
            (i32.wrap_i64 (i64.load (i32.const 8272)))
          )
          (func $fs_export (param $h i64) (param $ptr i32) (param $len i32) (result i32)
    (local $req i64)
    (local.set $req (global.get $next_req))
    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
    (i64.store (i32.const 8192) (local.get $req))
    (i32.store16 (i32.const 8200) (i32.const 4))
    (i32.store16 (i32.const 8202) (i32.const 1))
    (i64.store (i32.const 8208) (local.get $h))
    (i32.store (i32.const 8240) (local.get $ptr))
    (i32.store (i32.const 8244) (local.get $len))
    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
      (then (return (i32.const -1)))
    )
    (drop (call $io_poll (i32.const 8256) (i32.const 1)))
    (if (i32.lt_s (i32.load (i32.const 8264)) (i32.const 0))
      (then (return (i32.load (i32.const 8264))))
    )
    (i32.wrap_i64 (i64.load (i32.const 8272)))
  )
  (func $fs_write (param $h i64) (param $ptr i32) (param $len i32) (result i32)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 4))
            (i64.store (i32.const 8208) (local.get $h))
            (i32.store (i32.const 8240) (local.get $ptr))
            (i32.store (i32.const 8244) (local.get $len))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -5)))
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i32.load (i32.const 8264))))
            )
            (i32.wrap_i64 (i64.load (i32.const 8272)))
          )
          (func $log_i64 (param $v i64)
            (local $neg i32)
            (local $n i64)
            (local $pos i32)
            (local.set $pos (i32.const 288))
            (if (i64.lt_s (local.get $v) (i64.const 0))
              (then
                (local.set $neg (i32.const 1))
                (local.set $n (i64.sub (i64.const 0) (local.get $v)))
              )
              (else
                (local.set $n (local.get $v))
              )
            )
            (if (i64.eqz (local.get $n))
              (then
                (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                (i32.store8 (local.get $pos) (i32.const 48))
              )
              (else
                (block $done
                  (loop $lp
                    (br_if $done (i64.eqz (local.get $n)))
                    (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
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
            (drop (call $log (local.get $pos) (i32.sub (i32.const 288) (local.get $pos))))
          )
          (func $log_i32 (param $v i32)
            (call $log_i64 (i64.extend_i32_s (local.get $v)))
          )
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param $dt i32)
            (local $rc i32)
            (local $wh i64)
            (drop (call $input_poll (i32.const 384)))
            (if (i32.eq (local.get $dt) (i32.const 1))
              (then
                (call $log_i64 (call $dir_open (i32.const 1)))
              )
            )
            (if (i32.eq (local.get $dt) (i32.const 2))
              (then
                (global.set $dh (call $dir_poll))
                (call $log_i64 (global.get $dh))
                (local.set $rc (call $dir_list (global.get $dh) (i32.const 0) (i32.const 0) (i32.const 512) (i32.const 1024)))
                (call $log_i32 (i32.load (i32.const 512)))
                (local.set $rc (call $dir_list (global.get $dh) (i32.const 32) (i32.const 3) (i32.const 512) (i32.const 1024)))
                (call $log_i32 (i32.load (i32.const 512)))
                (global.set $fh (call $dir_open_file (global.get $dh) (i32.const 0) (i32.const 9) (i32.const 0)))
                (local.set $rc (call $fs_read (global.get $fh) (i64.const 0) (i32.const 2048) (i32.const 64)))
                (call $log_i32 (local.get $rc))
                (local.set $wh (call $dir_open_file (global.get $dh) (i32.const 64) (i32.const 9) (i32.const 1)))
                (call $log_i32 (call $fs_write (local.get $wh) (i32.const 96) (i32.const 8)))
                (call $log_i32 (call $dir_close (global.get $dh)))
                ;; Lectura tras revocar la carpeta -> -12 (Closed/Revoked) en cascada.
                (call $log_i32 (call $fs_read (global.get $fh) (i64.const 0) (i32.const 2048) (i32.const 64)))
              )
            )
          )
        )
        "#,
    )
    .unwrap();

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("dir-ok.example", None).unwrap();
        let _g1 = host
            .host_navigate(
                s1.id(),
                origin,
                wasos_protocol::AppRoute::parse("/").unwrap(),
            )
            .unwrap();
        host.focus_session(s1.id()).unwrap();
        host.enable_async_picker(s1.id(), true).unwrap();
        let inst = host.spawn_abi_app(s1.id(), &wasm, 64, 64).unwrap();
        let key = AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: b'o' as u32,
            b: 0,
            c: 0,
        };
        let r1 = host.step_abi_app(s1.id(), inst, 1, 10, vec![key]).unwrap();
        assert_eq!(r1.logs, vec!["0"], "debe quedar pendiente: {:?}", r1.logs);

        let req = host.pending_pick_request(s1.id(), inst).unwrap();
        assert_eq!(req.kind, wasos_protocol::FilePickKind::Dir);
        host.complete_picked_dir(
            req.request_id,
            s1.id(),
            inst,
            req.nav_gen.unwrap_or(wasos_protocol::NavGeneration(0)),
            dir.path(),
            FileRights::Write,
        )
        .unwrap();

        let r2 = host.step_abi_app(s1.id(), inst, 2, 20, vec![]).unwrap();
        assert_eq!(
            r2.logs,
            vec!["4294967296", "2", "1", "10", "8", "0", "-12"],
            "logs inesperados: {:?}",
            r2.logs
        );
        assert_eq!(
            std::fs::read(dir.path().join("nuevo.txt")).unwrap(),
            b"escrito!"
        );
        assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
        assert_eq!(host.fs_stats().unwrap().active_grants, 0);
        host.shutdown();
    }

    #[test]
    fn abi_dir_privilege_escalation_and_lifecycle_attack() {
        let dir = TempDir::new("dir01-atk");
        std::fs::write(dir.path().join("nota.txt"), b"priv").unwrap();

        let wasm = wat::parse_str(
        r#"
        (module
          (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
          (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
          (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
          (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
          (memory (export "memory") 1)
          (global $dh (mut i64) (i64.const 0))
          (global $next_req (mut i64) (i64.const 1))
          (global $pick_req_id (mut i64) (i64.const 0))
          (data (i32.const 0) "nota.txt")
          (func $file_open (param $rights i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 1))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i64.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (return (i64.const 0)))
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
            )
            (i64.load (i32.const 8272))
          )
          (func $dir_open (param $rights i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 2))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i64.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then
                (global.set $pick_req_id (local.get $req))
                (return (i64.const 0))
              )
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
            )
            (i64.load (i32.const 8272))
          )
          (func $dir_poll (result i64)
            (if (i32.gt_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then
                (global.set $pick_req_id (i64.const 0))
                (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
                  (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
                )
                (return (i64.load (i32.const 8272)))
              )
            )
            (if (i64.ne (global.get $pick_req_id) (i64.const 0))
              (then (return (i64.const 0)))
            )
            (i64.const -3)
          )
          (func $dir_list (param $dh i64) (param $sp i32) (param $sl i32) (param $op i32) (param $oc i32) (result i32)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 5))
            (i64.store (i32.const 8208) (local.get $dh))
            (i32.store (i32.const 8240) (local.get $sp))
            (i32.store (i32.const 8244) (local.get $sl))
            (i32.store (i32.const 8248) (local.get $op))
            (i32.store (i32.const 8252) (local.get $oc))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (return (i32.const -5)))
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i32.load (i32.const 8264))))
            )
            (i32.wrap_i64 (i64.load (i32.const 8272)))
          )
          (func $dir_open_file (param $dh i64) (param $pp i32) (param $pl i32) (param $rights i32) (result i64)
            (local $req i64)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 96))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 6))
            (i64.store (i32.const 8208) (local.get $dh))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (i32.store (i32.const 8240) (local.get $pp))
            (i32.store (i32.const 8244) (local.get $pl))
            (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
              (then (return (i64.const -1)))
            )
            (if (i32.le_s (call $io_poll (i32.const 8256) (i32.const 1)) (i32.const 0))
              (then (return (i64.const -5)))
            )
            (if (i32.ne (i32.load (i32.const 8264)) (i32.const 0))
              (then (return (i64.extend_i32_s (i32.load (i32.const 8264)))))
            )
            (i64.load (i32.const 8272))
          )
          (func $log_i64 (param $v i64)
            (local $neg i32)
            (local $n i64)
            (local $pos i32)
            (local.set $pos (i32.const 48))
            (if (i64.lt_s (local.get $v) (i64.const 0))
              (then
                (local.set $neg (i32.const 1))
                (local.set $n (i64.sub (i64.const 0) (local.get $v)))
              )
              (else
                (local.set $n (local.get $v))
              )
            )
            (if (i64.eqz (local.get $n))
              (then
                (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                (i32.store8 (local.get $pos) (i32.const 48))
              )
              (else
                (block $done
                  (loop $lp
                    (br_if $done (i64.eqz (local.get $n)))
                    (local.set $pos (i32.sub (local.get $pos) (i32.const 1)))
                    (i32.store8 (local.get $pos) (i32.add (i32.const 48) (i32.wrap_i64 (i64.rem_u (local.get $n) (i64.const 10)))))
                    (local.set $n (i64.div_u (local.get $n) (i64.const 10)))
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
            (drop (call $log (local.get $pos) (i32.sub (i32.const 48) (local.get $pos))))
          )
          (func $log_i32 (param $v i32)
            (call $log_i64 (i64.extend_i32_s (local.get $v)))
          )
          (func (export "wasos_init") (param i32 i32))
          (func (export "wasos_frame") (param $dt i32)
            (drop (call $input_poll (i32.const 384)))
            ;; dt=1: sin gesto -> -2 (PermissionDenied)
            (if (i32.eq (local.get $dt) (i32.const 1))
              (then (call $log_i64 (call $dir_open (i32.const 0))))
            )
            ;; dt=2: Export -> -2 (no consume), luego Read OK (0), luego apilar file_open -> -2 (gesto ya consumido)
            (if (i32.eq (local.get $dt) (i32.const 2))
              (then
                (call $log_i64 (call $dir_open (i32.const 2)))
                (call $log_i64 (call $dir_open (i32.const 0)))
                (call $log_i64 (call $file_open (i32.const 0)))
              )
            )
            ;; dt=3: intento de apilar file_open con dir_pick pendiente (con gesto nuevo) -> -5 Busy
            (if (i32.eq (local.get $dt) (i32.const 3))
              (then (call $log_i64 (call $file_open (i32.const 0))))
            )
            ;; dt=4: recoger carpeta Read, intentar Write -> -2, y list OOB -> -10
            (if (i32.eq (local.get $dt) (i32.const 4))
              (then
                (global.set $dh (call $dir_poll))
                (call $log_i64 (global.get $dh))
                (call $log_i64 (call $dir_open_file (global.get $dh) (i32.const 0) (i32.const 8) (i32.const 1)))
                (call $log_i32 (call $dir_list (global.get $dh) (i32.const 0) (i32.const 0) (i32.const 65536) (i32.const 32)))
              )
            )
            ;; dt=5: tras navegación (nueva generación) la carpeta queda revocada -> -12 (Closed)
            (if (i32.eq (local.get $dt) (i32.const 5))
              (then
                (call $log_i32 (call $dir_list (global.get $dh) (i32.const 0) (i32.const 0) (i32.const 64) (i32.const 256)))
              )
            )
          )
        )
        "#,
    )
    .unwrap();

        let host = wasos_app::boot().unwrap();
        let s1 = host.open_session().unwrap();
        let origin = VerifiedOrigin::https("dir.example", None).unwrap();
        let g1 = host
            .host_navigate(
                s1.id(),
                origin.clone(),
                wasos_protocol::AppRoute::parse("/a").unwrap(),
            )
            .unwrap();
        host.focus_session(s1.id()).unwrap();
        host.enable_async_picker(s1.id(), true).unwrap();
        let inst = host.spawn_abi_app(s1.id(), &wasm, 64, 64).unwrap();
        let key = AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: b'x' as u32,
            b: 0,
            c: 0,
        };

        let r1 = host.step_abi_app(s1.id(), inst, 1, 10, vec![]).unwrap();
        assert_eq!(r1.logs, vec!["-2"]);

        let r2 = host.step_abi_app(s1.id(), inst, 2, 20, vec![key]).unwrap();
        assert_eq!(r2.logs, vec!["-2", "0", "-2"]);

        let r3 = host.step_abi_app(s1.id(), inst, 3, 30, vec![key]).unwrap();
        assert_eq!(r3.logs, vec!["-5"]);

        let req = host.pending_pick_request(s1.id(), inst).unwrap();
        host.complete_picked_dir(
            req.request_id,
            s1.id(),
            inst,
            g1.generation,
            dir.path(),
            FileRights::Read,
        )
        .unwrap();

        let r4 = host.step_abi_app(s1.id(), inst, 4, 40, vec![]).unwrap();
        assert_eq!(r4.logs, vec!["4294967296", "-2", "-10"]);

        // Cambiar de generación revoca el DirHandle.
        let _g2 = host
            .host_navigate(
                s1.id(),
                origin,
                wasos_protocol::AppRoute::parse("/b").unwrap(),
            )
            .unwrap();
        let r5 = host.step_abi_app(s1.id(), inst, 5, 50, vec![]).unwrap();
        assert_eq!(r5.logs, vec!["-12"]);
        assert_eq!(host.fs_active_dir_grants().unwrap(), 0);
        host.shutdown();
    }
}
