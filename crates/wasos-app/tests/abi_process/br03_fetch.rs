use super::*;
use std::net::IpAddr;
use std::sync::{Arc, Condvar, Mutex, atomic::AtomicBool};
use wasos_protocol::{FetchDnsResolver, FetchError, FetchLimits, FetchRequest, FetchTransport};

struct FixedDns(Vec<IpAddr>);
impl FetchDnsResolver for FixedDns {
    fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, FetchError> {
        Ok(self.0.clone())
    }
}

struct ControlledFetchTransport {
    released: Mutex<bool>,
    cv: Condvar,
    body: Vec<u8>,
}

impl ControlledFetchTransport {
    fn new(start_released: bool, body: Vec<u8>) -> Self {
        Self {
            released: Mutex::new(start_released),
            cv: Condvar::new(),
            body,
        }
    }
    fn release(&self) {
        let mut g = self.released.lock().unwrap();
        *g = true;
        self.cv.notify_all();
    }
}

impl FetchTransport for ControlledFetchTransport {
    fn send_fetch(
        &self,
        _resolved: std::net::SocketAddr,
        _req: &FetchRequest,
        _limits: FetchLimits,
        cancelled: &AtomicBool,
    ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
        let mut g = self.released.lock().unwrap();
        while !*g {
            if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                return Err(FetchError::Cancelled);
            }
            let (ng, _) = self.cv.wait_timeout(g, Duration::from_millis(5)).unwrap();
            g = ng;
        }
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err(FetchError::Cancelled);
        }
        Ok((200, Some("text/plain".to_owned()), self.body.clone()))
    }
}

fn fetch_probe_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "io_cancel" (func $cancel (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "https://api.example/data")
                (data (i32.const 1100) "https://127.0.0.1/secret")
                (global $req (mut i64) (i64.const 0))
                (global $next_req (mut i64) (i64.const 1))

                (func $start (param $method i32) (param $url_ptr i32) (param $url_len i32) (param $out_ptr i32) (param $out_cap i32) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 20))
                    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $method)))
                    (i32.store (i32.const 8240) (local.get $url_ptr))
                    (i32.store (i32.const 8244) (local.get $url_len))
                    (i32.store (i32.const 8248) (local.get $out_ptr))
                    (i32.store (i32.const 8252) (local.get $out_cap))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -1)))
                    )
                    (if (i32.gt_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then
                            (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                                (then (return (i64.extend_i32_s (i32.load (i32.const 8328)))))
                            )
                            (return (i64.load (i32.const 8336)))
                        )
                    )
                    (local.get $req)
                )
                (func $poll (result i32)
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const 0)))
                    )
                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                        (then (return (i32.load (i32.const 8328))))
                    )
                    (i32.wrap_i64 (i64.load (i32.const 8336)))
                )

                (func $log_i64 (param $v i64)
                    (local $neg i32)
                    (local $n i64)
                    (local $pos i32)
                    (local.set $pos (i32.const 4096))
                    (if (i64.lt_s (local.get $v) (i64.const 0))
                        (then
                            (local.set $neg (i32.const 1))
                            (local.set $n (i64.sub (i64.const 0) (local.get $v)))
                        )
                        (else (local.set $n (local.get $v)))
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
                    (drop (call $log (local.get $pos) (i32.sub (i32.const 4096) (local.get $pos))))
                )

                (func (export "wasos_init") (param i32 i32))

                (func (export "wasos_frame") (param $dt i32)
                    (local $r i64)
                    (local $n i32)
                    ;; dt=1: GET https://api.example/data
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $r (call $start (i32.const 1) (i32.const 1024) (i32.const 24) (i32.const 2048) (i32.const 256)))
                            (global.set $req (local.get $r))
                            (call $log_i64 (local.get $r))
                        )
                    )
                    ;; dt=2: poll
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (local.set $n (call $poll))
                            (call $log_i64 (i64.extend_i32_s (local.get $n)))
                        )
                    )
                    ;; dt=3: cancel
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $cancel (global.get $req))))
                            (drop (call $io_poll (i32.const 8320) (i32.const 1)))
                        )
                    )
                    ;; dt=4: GET private https://127.0.0.1/secret
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i64 (call $start (i32.const 1) (i32.const 1100) (i32.const 24) (i32.const 2048) (i32.const 256)))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
}

fn run_fetch_granted(use_process: bool) -> (String, String, String, String) {
    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
    }
    host.set_net_fetch_dns_resolver(Arc::new(FixedDns(vec!["93.184.216.34".parse().unwrap()])))
        .unwrap();
    let tr = Arc::new(ControlledFetchTransport::new(
        false,
        b"hello-fetch".to_vec(),
    ));
    host.set_net_fetch_transport(tr.clone()).unwrap();

    let origin = VerifiedOrigin::https("app.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let s = host.tab_session(tab).unwrap();
    host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
        .unwrap();
    host.allow_net_destination(s, "api.example", 443).unwrap();

    let inst = host.spawn_abi_app(s, &fetch_probe_wasm(), 4, 4).unwrap();
    let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs[0].clone();
    assert!(r1.parse::<i64>().unwrap() > 0);
    tr.release();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut r2 = "0".to_owned();
    while Instant::now() < deadline {
        r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs[0].clone();
        if r2 != "0" {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(r2.parse::<i32>().unwrap() > 0);

    // Mantener la segunda petición pendiente hasta que el guest la cancele.
    *tr.released.lock().unwrap() = false;
    let _ = host.step_abi_app(s, inst, 1, 30, vec![]).unwrap();
    let r3 = host.step_abi_app(s, inst, 3, 40, vec![]).unwrap().logs[0].clone();
    assert_eq!(r3, "0");

    // Sin proveedor net -> Unavailable (-8)
    assert!(host.remove_net());
    let r4 = host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs[0].clone();
    assert_eq!(r4, "-8");

    host.shutdown();
    assert!(live_children().is_empty());
    (r1, r2, r3, r4)
}

#[test]
fn child_fetch_granted() {
    supervised("br03_fetch::child_fetch_granted", || {
        let local = run_fetch_granted(false);
        let child = run_fetch_granted(true);
        assert_eq!(child, local, "paridad local (15) vs hijo (20) en fetch");
    });
}

#[test]
fn child_fetch_destination_attack() {
    supervised("br03_fetch::child_fetch_destination_attack", || {
        let wasm = fetch_probe_wasm();
        for use_process in [false, true] {
            let host = wasos_app::boot().unwrap();
            if use_process {
                assert!(host.remove_abi());
                host.install_abi_process().unwrap();
            }
            host.set_net_fetch_dns_resolver(Arc::new(FixedDns(vec![
                "93.184.216.34".parse().unwrap(),
            ])))
            .unwrap();
            let tr = Arc::new(ControlledFetchTransport::new(false, b"late".to_vec()));
            host.set_net_fetch_transport(tr.clone()).unwrap();

            let origin = VerifiedOrigin::https("app.example", None).unwrap();
            let tab = host.open_tab(origin.clone()).unwrap();
            let s = host.tab_session(tab).unwrap();
            host.host_navigate(s, origin.clone(), AppRoute::parse("/").unwrap())
                .unwrap();
            let inst = host.spawn_abi_app(s, &wasm, 4, 4).unwrap();

            // Sin concesión y destino privado -> -2 (PermissionDenied)
            assert_eq!(
                host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs,
                vec!["-2"]
            );
            assert_eq!(
                host.step_abi_app(s, inst, 4, 20, vec![]).unwrap().logs,
                vec!["-2"]
            );

            // Concesión y cancelación al navegar
            host.allow_net_destination(s, "api.example", 443).unwrap();
            let r_start = host.step_abi_app(s, inst, 1, 30, vec![]).unwrap().logs;
            assert!(r_start[0].parse::<i64>().unwrap() > 0);
            assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);
            host.host_navigate(s, origin.clone(), AppRoute::parse("/next").unwrap())
                .unwrap();
            let r_late = host.step_abi_app(s, inst, 2, 40, vec![]).unwrap().logs;
            assert!(r_late[0] == "-13" || r_late[0] == "-3", "late={r_late:?}");
            assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);

            // Concesión revocada -> -2 (PermissionDenied)
            assert_eq!(host.revoke_net_destination(s, "api.example", 443), Ok(true));
            assert_eq!(
                host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs,
                vec!["-2"]
            );

            // Caída SIGKILL con fetch en vuelo libera cuota
            if use_process {
                host.allow_net_destination(s, "api.example", 443).unwrap();
                let _ = host.step_abi_app(s, inst, 1, 60, vec![]).unwrap();
                assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);
                let pid = host.abi_child_pid(s, inst).unwrap().unwrap();
                assert!(
                    Command::new("kill")
                        .args(["-KILL", &pid.to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
                assert_eq!(
                    host.step_abi_app(s, inst, 2, 70, vec![]),
                    Err(AbiError::ExecutionFailed)
                );
                wait_no_pid(pid);
                assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);
            }

            tr.release();
            host.shutdown();
            assert!(live_children().is_empty());
        }
    });
}
