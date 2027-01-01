use super::*;
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, atomic::AtomicBool};
use wasos_protocol::{
    FetchDnsResolver, FetchError, WsConnection, WsError, WsLimits, WsMessage, WsTransport, WsUrl,
};

struct FixedWsDns(Vec<IpAddr>);
impl FetchDnsResolver for FixedWsDns {
    fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, FetchError> {
        Ok(self.0.clone())
    }
}

struct EchoWsConn {
    queue: Mutex<VecDeque<WsMessage>>,
    hold_tx: Arc<AtomicBool>,
}
impl WsConnection for EchoWsConn {
    fn send_message(&mut self, msg: &WsMessage) -> Result<(), WsError> {
        while self.hold_tx.load(std::sync::atomic::Ordering::Acquire) {
            thread::sleep(Duration::from_millis(2));
        }
        self.queue.lock().unwrap().push_back(msg.clone());
        Ok(())
    }
    fn recv_message(&mut self, _max_bytes: usize) -> Result<Option<WsMessage>, WsError> {
        Ok(self.queue.lock().unwrap().pop_front())
    }
    fn close(&mut self) {}
}

struct EchoWsTransport {
    hold_tx: Arc<AtomicBool>,
}
impl EchoWsTransport {
    fn new(hold_tx: bool) -> Self {
        Self {
            hold_tx: Arc::new(AtomicBool::new(hold_tx)),
        }
    }
}
impl WsTransport for EchoWsTransport {
    fn connect(
        &self,
        _resolved: SocketAddr,
        _url: &WsUrl,
        _limits: WsLimits,
        _cancelled: &AtomicBool,
    ) -> Result<Box<dyn WsConnection>, WsError> {
        Ok(Box::new(EchoWsConn {
            queue: Mutex::new(VecDeque::new()),
            hold_tx: self.hold_tx.clone(),
        }))
    }
}

fn ws_probe_wasm() -> Vec<u8> {
    wat::parse_str(
            r#"(module
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "handle_close" (func $close (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 1024) "wss://ws.example/echo")
                (data (i32.const 1100) "hola")
                (global $ch (mut i64) (i64.const 0))
                (global $next_req (mut i64) (i64.const 1))

                (func $open (param $ptr i32) (param $len i32) (result i64)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 21))
                    (i32.store (i32.const 8240) (local.get $ptr))
                    (i32.store (i32.const 8244) (local.get $len))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i64.const -5)))
                    )
                    (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                        (then (return (i64.extend_i32_s (i32.load (i32.const 8328)))))
                    )
                    (i64.load (i32.const 8336))
                )
                (func $send (param $h i64) (param $kind i32) (param $ptr i32) (param $len i32) (result i32)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 22))
                    (i64.store (i32.const 8208) (local.get $h))
                    (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $kind)))
                    (i32.store (i32.const 8240) (local.get $ptr))
                    (i32.store (i32.const 8244) (local.get $len))
                    (if (i32.lt_s (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -1)))
                    )
                    (if (i32.le_s (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 0))
                        (then (return (i32.const -5)))
                    )
                    (i32.load (i32.const 8328))
                )
                (func $recv (param $h i64) (param $out_ptr i32) (param $out_cap i32) (result i32)
                    (local $req i64)
                    (local.set $req (global.get $next_req))
                    (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
                    (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 8192) (local.get $req))
                    (i32.store16 (i32.const 8200) (i32.const 23))
                    (i64.store (i32.const 8208) (local.get $h))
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
                    (local $c i64)
                    ;; dt=1: open
                    (if (i32.eq (local.get $dt) (i32.const 1))
                        (then
                            (local.set $c (call $open (i32.const 1024) (i32.const 21)))
                            (global.set $ch (local.get $c))
                            (call $log_i64 (local.get $c))
                        )
                    )
                    ;; dt=2: send text "hola"
                    (if (i32.eq (local.get $dt) (i32.const 2))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                        )
                    )
                    ;; dt=3: recv
                    (if (i32.eq (local.get $dt) (i32.const 3))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $recv (global.get $ch) (i32.const 2048) (i32.const 256))))
                        )
                    )
                    ;; dt=4: close
                    (if (i32.eq (local.get $dt) (i32.const 4))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $close (global.get $ch))))
                        )
                    )
                    ;; dt=5: send to foreign channel 1
                    (if (i32.eq (local.get $dt) (i32.const 5))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $send (i64.const 1) (i32.const 1) (i32.const 1100) (i32.const 4))))
                            (call $log_i64 (i64.extend_i32_s (call $close (i64.const 1))))
                        )
                    )
                    ;; dt=6: saturate TX queue (3 sends with max_tx_queue_messages=1)
                    (if (i32.eq (local.get $dt) (i32.const 6))
                        (then
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                            (call $log_i64 (i64.extend_i32_s (call $send (global.get $ch) (i32.const 1) (i32.const 1100) (i32.const 4))))
                        )
                    )
                )
            )"#,
        )
        .unwrap()
}

fn run_ws_echo(
    use_process: bool,
) -> (
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
) {
    let host = wasos_app::boot().unwrap();
    if use_process {
        assert!(host.remove_abi());
        host.install_abi_process().unwrap();
    }
    host.set_net_ws_dns_resolver(Arc::new(FixedWsDns(vec!["93.184.216.34".parse().unwrap()])))
        .unwrap();
    host.set_net_ws_transport(Arc::new(EchoWsTransport::new(false)))
        .unwrap();

    let origin = VerifiedOrigin::https("app.example", None).unwrap();
    let tab = host.open_tab(origin.clone()).unwrap();
    let s = host.tab_session(tab).unwrap();
    host.host_navigate(s, origin, AppRoute::parse("/").unwrap())
        .unwrap();
    host.allow_net_destination(s, "ws.example", 443).unwrap();

    let inst = host.spawn_abi_app(s, &ws_probe_wasm(), 4, 4).unwrap();
    let r1 = host.step_abi_app(s, inst, 1, 10, vec![]).unwrap().logs;
    let r2 = host.step_abi_app(s, inst, 2, 20, vec![]).unwrap().logs;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut r3 = vec!["-5".to_owned()];
    while Instant::now() < deadline {
        r3 = host.step_abi_app(s, inst, 3, 30, vec![]).unwrap().logs;
        if r3[0] != "-5" {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(r3, vec!["4"]); // 4 bytes "hola" (kind goes in CqEntry::aux)
    let r4 = host.step_abi_app(s, inst, 4, 40, vec![]).unwrap().logs;
    assert_eq!(r4, vec!["0"]);
    assert_eq!(host.ws_stats().unwrap().active_channels, 0);

    assert!(host.remove_net());
    let r5 = host.step_abi_app(s, inst, 1, 50, vec![]).unwrap().logs;
    assert_eq!(r5, vec!["-8"]);

    host.shutdown();
    assert!(live_children().is_empty());
    (r1, r2, r3, r4, r5)
}

#[test]
fn child_ws_echo_close() {
    supervised("br04_ws::child_ws_echo_close", || {
        let local = run_ws_echo(false);
        let child = run_ws_echo(true);
        assert_eq!(child, local, "paridad local (15) vs hijo (20) en ws");
    });
}

#[test]
fn child_ws_queue_attack() {
    supervised("br04_ws::child_ws_queue_attack", || {
        let wasm = ws_probe_wasm();
        for use_process in [false, true] {
            let host = wasos_app::boot().unwrap();
            if use_process {
                assert!(host.remove_abi());
                host.install_abi_process().unwrap();
            }
            host.set_net_ws_dns_resolver(Arc::new(FixedWsDns(vec![
                "93.184.216.34".parse().unwrap(),
            ])))
            .unwrap();
            let ws_tr = Arc::new(EchoWsTransport::new(true));
            host.set_net_ws_transport(ws_tr.clone()).unwrap();
            host.set_net_ws_limits(WsLimits::new(1024, 64, 4, 16, 1, 64, 1, 64, 5_000).unwrap())
                .unwrap();

            let origin = VerifiedOrigin::https("app.example", None).unwrap();
            let tab_a = host.open_tab(origin.clone()).unwrap();
            let s_a = host.tab_session(tab_a).unwrap();
            host.host_navigate(s_a, origin.clone(), AppRoute::parse("/").unwrap())
                .unwrap();
            host.allow_net_destination(s_a, "ws.example", 443).unwrap();
            let i_a = host.spawn_abi_app(s_a, &wasm, 4, 4).unwrap();

            let tab_b = host.open_tab(origin.clone()).unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            host.host_navigate(s_b, origin.clone(), AppRoute::parse("/b").unwrap())
                .unwrap();
            host.allow_net_destination(s_b, "ws.example", 443).unwrap();
            let i_b = host.spawn_abi_app(s_b, &wasm, 4, 4).unwrap();

            assert!(
                host.step_abi_app(s_a, i_a, 1, 10, vec![]).unwrap().logs[0]
                    .parse::<i64>()
                    .unwrap()
                    > 0
            );
            let foreign = host.step_abi_app(s_b, i_b, 5, 20, vec![]).unwrap().logs;
            assert_eq!(foreign, vec!["-1", "-3"]);
            let q = host.step_abi_app(s_a, i_a, 6, 30, vec![]).unwrap().logs;
            ws_tr
                .hold_tx
                .store(false, std::sync::atomic::Ordering::Release);
            assert!(
                q.iter().any(|x| x == "-5"),
                "se esperaba Busy/QueueFull (-5): {q:?}"
            );

            // Liberación al navegar
            host.host_navigate(s_a, origin.clone(), AppRoute::parse("/next").unwrap())
                .unwrap();
            assert_eq!(host.ws_stats().unwrap().active_channels, 0);

            // Liberación tras SIGKILL en hijo
            if use_process {
                assert!(
                    host.step_abi_app(s_b, i_b, 1, 40, vec![]).unwrap().logs[0]
                        .parse::<i64>()
                        .unwrap()
                        > 0
                );
                assert_eq!(host.ws_stats().unwrap().active_channels, 1);
                let pid_b = host.abi_child_pid(s_b, i_b).unwrap().unwrap();
                assert!(
                    Command::new("kill")
                        .args(["-KILL", &pid_b.to_string()])
                        .status()
                        .unwrap()
                        .success()
                );
                assert_eq!(
                    host.step_abi_app(s_b, i_b, 3, 50, vec![]),
                    Err(AbiError::ExecutionFailed)
                );
                wait_no_pid(pid_b);
                assert_eq!(host.ws_stats().unwrap().active_channels, 0);
            }

            host.shutdown();
            assert!(live_children().is_empty());
        }
    });
}
