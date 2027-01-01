use super::*;
use wasos_protocol::StorageLimits;

fn storage_probe_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "clave")
                (data (i32.const 1040) "valor")
                (data (i32.const 1060) "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef01")
                (global $next_req (mut i64) (i64.const 1))

                (func $v1_exec (param $op i32) (param $ptr i32) (param $len i32) (param $out_ptr i32) (param $out_cap i32) (result i32)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (local.get $op))
                    (i32.store (i32.const 8240) (local.get $ptr))
                    (i32.store (i32.const 8244) (local.get $len))
                    (i32.store (i32.const 8248) (local.get $out_ptr))
                    (i32.store (i32.const 8252) (local.get $out_cap))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -5)))
                    )
                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                        (then (return (i32.load (i32.const 8328))))
                    )
                    (i32.wrap_i64 (i64.load (i32.const 8336)))
                )
                (func $get (param $kp i32) (param $kl i32) (param $vp i32) (param $vc i32) (result i32)
                    (call $v1_exec (i32.const 60) (local.get $kp) (local.get $kl) (local.get $vp) (local.get $vc))
                )
                (func $set (param $kp i32) (param $kl i32) (param $vp i32) (param $vl i32) (result i32)
                    (local $rc i32)
                    (local.set $rc (call $v1_exec (i32.const 61) (local.get $kp) (local.get $kl) (local.get $vp) (local.get $vl)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0))
                        (then (return (local.get $rc)))
                    )
                    (i32.const 0)
                )
                (func $del (param $kp i32) (param $kl i32) (result i32)
                    (call $v1_exec (i32.const 62) (local.get $kp) (local.get $kl) (i32.const 0) (i32.const 0))
                )

                (func $log_i32 (param $v i32)
                    (local $neg i32)
                    (local $n i32)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i32.lt_s (local.get $v) (i32.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i32.sub (i32.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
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
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    ;; dt=1: roundtrip ausente(-3) -> set vacío(0) -> get(0) -> set "valor"(0) -> get(5) -> del(1) -> get(-3)
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1040) (i32.const 0)))
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1040) (i32.const 5)))
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $del (i32.const 1024) (i32.const 5)))
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                        )
                    )
                    ;; dt=2: OOB ptr (-10) + exceso de cuota (-4)
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i32 (call $get (i32.const 65530) (i32.const 16) (i32.const 2048) (i32.const 32)))
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1060) (i32.const 64)))
                        )
                    )
                    ;; dt=3: solo get (para verificar aislamiento de origen)
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i32 (call $get (i32.const 1024) (i32.const 5) (i32.const 2048) (i32.const 32)))
                        )
                    )
                    ;; dt=4: set "valor"
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i32 (call $set (i32.const 1024) (i32.const 5) (i32.const 1040) (i32.const 5)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
}

fn run_storage_roundtrip(use_process: bool) -> (Vec<String>, Vec<String>) {
    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
    }
    let origin = VerifiedOrigin::https("store.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let s = host.tab_session(tab).unwrap();
    host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
        .unwrap();
    let inst = host.spawn_abi_app(s, &storage_probe_wasm(), 4, 4).unwrap();
    let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
    assert_eq!(r1, vec!["-3", "0", "0", "0", "5", "1", "-3"]);

    assert!(host.remove_storage());
    let r2 = host.step_abi_app(s, inst, 3, 20, vec![]).unwrap().logs;
    assert_eq!(r2, vec!["-8"]);

    host.shutdown();
    assert!(live_children().is_empty());
    (r1, r2)
}

#[test]
fn child_storage_roundtrip() {
    supervised("br09_storage::child_storage_roundtrip", || {
        let local = run_storage_roundtrip(false);
        let child = run_storage_roundtrip(true);
        assert_eq!(child, local, "paridad local (15) vs hijo (20) en storage");
    });
}

#[test]
fn child_storage_origin_oob_attack() {
    supervised("br09_storage::child_storage_origin_oob_attack", || {
        let wasm = storage_probe_wasm();
        for use_process in [false, true] {
            let host = wasos_app::boot().unwrap();
            if use_process {
                assert!(host.remove_abi());
                host.install_abi_process().unwrap();
            }
            assert!(host.remove_storage());
            host.install_storage_with_limits(StorageLimits::new(8, 8, 32, 64, 128).unwrap())
                .unwrap();

            let origin_a = VerifiedOrigin::https("a.store.example", None).unwrap();
            let tab_a = host.open_tab(origin_a.clone()).unwrap();
            let s_a = host.tab_session(tab_a).unwrap();
            host.host_navigate(s_a, origin_a, AppRoute::parse("/").unwrap())
                .unwrap();
            let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();

            let origin_b = VerifiedOrigin::https("b.store.example", None).unwrap();
            let tab_b = host.open_tab(origin_b.clone()).unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            host.host_navigate(s_b, origin_b, AppRoute::parse("/").unwrap())
                .unwrap();
            let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

            assert_eq!(
                host.step_abi_app(s_a, i_a, 4, 10, vec![]).unwrap().logs,
                vec!["0"]
            );
            // Origen B no ve la clave escrita por A (-3 NotFound)
            assert_eq!(
                host.step_abi_app(s_b, i_b, 3, 20, vec![]).unwrap().logs,
                vec!["-3"]
            );
            // Puntero fuera de rango (-10 MemoryFault) y exceso de cuota (-4 QuotaExceeded)
            assert_eq!(
                host.step_abi_app(s_a, i_a, 2, 30, vec![]).unwrap().logs,
                vec!["-10", "-4"]
            );

            host.shutdown();
            assert!(live_children().is_empty());
        }
    });
}

#[test]
fn child_storage_local_document_roundtrip() {
    supervised(
        "br09_storage::child_storage_local_document_roundtrip",
        || {
            let wasm = storage_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let origin = VerifiedOrigin::local("document.wasm").unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                let session = host.tab_session(tab).unwrap();
                let a = host
                    .load_local_wasm(session, origin.clone(), &wasm, 4, 4, None)
                    .unwrap();
                if use_process {
                    assert!(host.provider_ids().contains(&20));
                    assert!(host.abi_child_pid(session, a.instance).unwrap().is_some());
                }
                assert_eq!(
                    host.step_abi_app(session, a.instance, 4, 10, vec![])
                        .unwrap()
                        .logs,
                    ["0"]
                );
                assert_eq!(
                    host.step_abi_app(session, a.instance, 3, 20, vec![])
                        .unwrap()
                        .logs,
                    ["5"]
                );
                // Una carga provisional fallida no debe borrar el documento vigente.
                assert!(
                    host.load_local_wasm(
                        session,
                        origin.clone(),
                        b"invalid",
                        4,
                        4,
                        Some(a.instance)
                    )
                    .is_err()
                );
                assert_eq!(
                    host.step_abi_app(session, a.instance, 3, 30, vec![])
                        .unwrap()
                        .logs,
                    ["5"]
                );
                host.shutdown();
                assert!(live_children().is_empty());
            }
        },
    );
}

#[test]
fn child_storage_local_document_replacement_isolated() {
    supervised(
        "br09_storage::child_storage_local_document_replacement_isolated",
        || {
            let wasm = storage_probe_wasm();
            for use_process in [true, false] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let origin = VerifiedOrigin::local("document.wasm").unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                let session = host.tab_session(tab).unwrap();
                let mut a = host
                    .load_local_wasm(session, origin.clone(), &wasm, 4, 4, None)
                    .unwrap();
                for destination in [origin, VerifiedOrigin::local("other.wasm").unwrap()] {
                    assert_eq!(
                        host.step_abi_app(session, a.instance, 4, 10, vec![])
                            .unwrap()
                            .logs,
                        ["0"]
                    );
                    assert_eq!(
                        host.step_abi_app(session, a.instance, 3, 20, vec![])
                            .unwrap()
                            .logs,
                        ["5"]
                    );
                    let b = host
                        .load_local_wasm(session, destination, &wasm, 4, 4, Some(a.instance))
                        .unwrap();
                    assert!(
                        host.step_abi_app(session, a.instance, 3, 30, vec![])
                            .is_err()
                    );
                    if use_process {
                        assert!(host.provider_ids().contains(&20));
                        assert!(host.abi_child_pid(session, b.instance).unwrap().is_some());
                    }
                    assert_eq!(
                        host.step_abi_app(session, b.instance, 3, 40, vec![])
                            .unwrap()
                            .logs,
                        ["-3"],
                        "el documento entrante no puede heredar el almacenamiento local saliente"
                    );
                    a = b;
                }
                host.shutdown();
                assert!(live_children().is_empty());
            }
        },
    );
}

#[test]
fn child_storage_https_same_origin_replacement_preserves_data() {
    supervised(
        "br09_storage::child_storage_https_same_origin_replacement_preserves_data",
        || {
            let wasm = storage_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let origin = VerifiedOrigin::https("store.example", None).unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                let session = host.tab_session(tab).unwrap();
                let a = host
                    .load_local_wasm(session, origin.clone(), &wasm, 4, 4, None)
                    .unwrap();
                assert_eq!(
                    host.step_abi_app(session, a.instance, 4, 10, vec![])
                        .unwrap()
                        .logs,
                    ["0"]
                );
                let b = host
                    .load_local_wasm(session, origin, &wasm, 4, 4, Some(a.instance))
                    .unwrap();
                assert_eq!(
                    host.step_abi_app(session, b.instance, 3, 20, vec![])
                        .unwrap()
                        .logs,
                    ["5"]
                );
                let c = host
                    .load_local_wasm(
                        session,
                        VerifiedOrigin::https("different.example", None).unwrap(),
                        &wasm,
                        4,
                        4,
                        Some(b.instance),
                    )
                    .unwrap();
                assert_eq!(
                    host.step_abi_app(session, c.instance, 3, 30, vec![])
                        .unwrap()
                        .logs,
                    ["-3"]
                );
                host.shutdown();
                assert!(live_children().is_empty());
            }
        },
    );
}

#[test]
fn child_storage_local_instances_are_independent() {
    supervised(
        "br09_storage::child_storage_local_instances_are_independent",
        || {
            let wasm = storage_probe_wasm();
            for use_process in [false, true] {
                let host = wasos_app::boot().unwrap();
                if use_process {
                    assert!(host.remove_abi());
                    host.install_abi_process().unwrap();
                }
                let origin = VerifiedOrigin::local("same.wasm").unwrap();
                let tab = host.open_tab(origin.clone()).unwrap();
                let session = host.tab_session(tab).unwrap();
                host.host_navigate(session, origin, AppRoute::parse("/").unwrap())
                    .unwrap();
                let a = host.spawn_abi_app(session, &wasm, 4, 4).unwrap();
                let b = host.spawn_abi_app(session, &wasm, 4, 4).unwrap();
                assert_eq!(
                    host.step_abi_app(session, a, 4, 10, vec![]).unwrap().logs,
                    ["0"]
                );
                assert_eq!(
                    host.step_abi_app(session, b, 3, 20, vec![]).unwrap().logs,
                    ["-3"]
                );
                assert_eq!(
                    host.step_abi_app(session, a, 3, 30, vec![]).unwrap().logs,
                    ["5"]
                );
                host.destroy_abi_app(session, a).unwrap();
                assert_eq!(
                    host.step_abi_app(session, b, 4, 40, vec![]).unwrap().logs,
                    ["0"]
                );
                let c = host.spawn_abi_app(session, &wasm, 4, 4).unwrap();
                assert_eq!(
                    host.step_abi_app(session, c, 3, 50, vec![]).unwrap().logs,
                    ["-3"]
                );
                assert_eq!(
                    host.step_abi_app(session, b, 3, 60, vec![]).unwrap().logs,
                    ["5"]
                );
                host.shutdown();
                assert!(live_children().is_empty());
            }
        },
    );
}
