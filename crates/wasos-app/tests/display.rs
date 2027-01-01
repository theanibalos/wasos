use wasos_protocol::DisplayError;

#[cfg(feature = "display")]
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
fn display_feature() {
    #[cfg(not(feature = "display"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&16));
        assert_eq!(host.display_stats(), Err(DisplayError::Unavailable));
    }

    #[cfg(feature = "display")]
    {
        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("display", "WasOS: 1 providers\nprovider 16\n"),
            (
                "alpha,display",
                "WasOS: 2 providers\nprovider 1\nprovider 16\n",
            ),
            (
                "beta,display",
                "WasOS: 2 providers\nprovider 2\nprovider 16\n",
            ),
            (
                "alpha,beta,display",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 16\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }

        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane",
            feature = "surface",
            feature = "input",
            feature = "fs",
            feature = "net",
            feature = "https",
            feature = "nav",
            feature = "cache",
            feature = "blocks",
            feature = "abi"
        )) {
            assert_eq!(
                boot_output(
                    "alpha,beta,worker-process,shell,data-plane,surface,input,fs,net,https,nav,cache,blocks,abi,display"
                ),
                "WasOS: 15 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\nprovider 8\nprovider 9\nprovider 10\nprovider 11\nprovider 12\nprovider 13\nprovider 14\nprovider 15\nprovider 16\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.display_stats(), Err(DisplayError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&16));
        assert!(host.install_display().is_err());
        assert_eq!(
            host.display_stats(),
            Ok(wasos_app::DisplayStats { active: true })
        );
    }
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
mod desktop_suite {
    use std::path::Path;
    use wasos_protocol::{
        ColorRgba, InputError, InputEvent, KeyAction, PointerAction, Rect, VerifiedOrigin,
    };

    fn demo_wasm() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../www/canvas.wasm");
        std::fs::read(path).unwrap()
    }

    pub fn run_demo_app() {
        let host = wasos_app::boot().unwrap();
        let bytes = demo_wasm();

        let tab_a = host
            .open_tab(VerifiedOrigin::https("canvas.wasos.local", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_a = host.spawn_abi_app(s_a, &bytes, 160, 100).unwrap();

        let tab_b = host
            .open_tab(VerifiedOrigin::https("pad.wasos.local", None).unwrap())
            .unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_b = host.spawn_abi_app(s_b, &bytes, 160, 100).unwrap();

        let cursor_border = ColorRgba::new(245, 250, 255, 255);
        let cursor_green = ColorRgba::new(0, 235, 140, 255);
        let brush_magenta = ColorRgba::new(255, 80, 190, 255);

        host.activate_tab(tab_a).unwrap();
        host.step_interactive_session(s_a, inst_a, surf_a, 16, 100)
            .unwrap();
        host.step_interactive_session(s_b, inst_b, surf_b, 16, 100)
            .unwrap();

        assert_eq!(
            host.surface_pixel(s_a, surf_a, 76, 46),
            Ok(Some(cursor_border))
        );
        assert_eq!(
            host.surface_pixel(s_a, surf_a, 77, 47),
            Ok(Some(cursor_green))
        );

        host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
            .unwrap();
        host.dispatch_input(InputEvent::key(4, KeyAction::Down).unwrap())
            .unwrap();
        let rep = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 116)
            .unwrap();
        assert_eq!(rep.events_consumed, 2);
        assert_eq!(
            host.surface_pixel(s_a, surf_a, 81, 51),
            Ok(Some(cursor_green))
        );
        assert_eq!(
            host.surface_pixel(s_b, surf_b, 77, 47),
            Ok(Some(cursor_green))
        );

        host.dispatch_input(InputEvent::pointer(30, 20, PointerAction::Down))
            .unwrap();
        host.dispatch_input(InputEvent::pointer(45, 20, PointerAction::Move))
            .unwrap();
        host.dispatch_input(InputEvent::pointer(45, 20, PointerAction::Up))
            .unwrap();
        let rep_paint = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 132)
            .unwrap();
        assert_eq!(rep_paint.events_consumed, 3);
        let fb = host.surface_framebuffer(s_a, surf_a).unwrap().unwrap();
        assert_eq!(fb.len(), 160 * 100 * 4);
        assert_eq!(
            host.surface_pixel(s_a, surf_a, 32, 22),
            Ok(Some(brush_magenta))
        );

        host.activate_tab(tab_b).unwrap();
        host.dispatch_input(InputEvent::key(1, KeyAction::Down).unwrap())
            .unwrap();
        let rep_b = host
            .step_interactive_session(s_b, inst_b, surf_b, 16, 148)
            .unwrap();
        assert_eq!(rep_b.events_consumed, 1);
        assert_eq!(
            host.surface_pixel(s_b, surf_b, 73, 47),
            Ok(Some(cursor_green))
        );
    }

    pub fn run_demo_isolation() {
        let host = wasos_app::boot().unwrap();
        let bytes = demo_wasm();

        let tab_a = host
            .open_tab(VerifiedOrigin::https("a.wasos.local", None).unwrap())
            .unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_a = host.spawn_abi_app(s_a, &bytes, 160, 100).unwrap();

        let tab_b = host
            .open_tab(VerifiedOrigin::https("b.wasos.local", None).unwrap())
            .unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 48, 160, 100).unwrap())
            .unwrap();
        let inst_b = host.spawn_abi_app(s_b, &bytes, 160, 100).unwrap();

        host.activate_tab(tab_a).unwrap();
        host.enter_host_dialog().unwrap();
        assert_eq!(
            host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap()),
            Err(InputError::HostDialogActive)
        );
        let locked_rep = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 200)
            .unwrap();
        assert_eq!(locked_rep.events_consumed, 0);

        host.leave_host_dialog().unwrap();
        host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
            .unwrap();
        let active_rep = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 216)
            .unwrap();
        assert_eq!(active_rep.events_consumed, 1);

        assert_eq!(host.close_tab(tab_a), Ok(true));
        assert_eq!(host.abi_session_instances(s_a), Ok(0));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 1
            })
        );
        assert!(
            host.step_interactive_session(s_b, inst_b, surf_b, 16, 232)
                .is_ok()
        );
    }
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_demo_app() {
    desktop_suite::run_demo_app();
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_demo_isolation() {
    desktop_suite::run_demo_isolation();
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_tab_open_close_lifecycle() {
    use std::path::Path;
    use wasos_protocol::{Rect, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let bytes =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../www/canvas.wasm")).unwrap();

    let tab1 = host
        .open_tab(VerifiedOrigin::https("one.wasos.local", None).unwrap())
        .unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    let surf1 = host
        .create_tab_surface(tab1, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let inst1 = host.spawn_abi_app(s1, &bytes, 160, 100).unwrap();

    let tab2 = host
        .open_tab(VerifiedOrigin::https("two.wasos.local", None).unwrap())
        .unwrap();
    let s2 = host.tab_session(tab2).unwrap();
    let surf2 = host
        .create_tab_surface(tab2, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let inst2 = host.spawn_abi_app(s2, &bytes, 160, 100).unwrap();

    let tab3 = host
        .open_tab(VerifiedOrigin::https("three.wasos.local", None).unwrap())
        .unwrap();
    let s3 = host.tab_session(tab3).unwrap();
    let _surf3 = host
        .create_tab_surface(tab3, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let _inst3 = host.spawn_abi_app(s3, &bytes, 160, 100).unwrap();

    assert_eq!(host.active_tab_id(), Ok(Some(tab3)));
    host.activate_tab(tab2).unwrap();
    assert_eq!(host.active_tab_id(), Ok(Some(tab2)));

    // Cerrar la pestaña activa (tab2) libera su instancia y permite reasignar foco a tab1
    assert_eq!(host.close_tab(tab2), Ok(true));
    assert_eq!(host.abi_session_instances(s2), Ok(0));
    assert!(
        host.step_interactive_session(s2, inst2, surf2, 16, 100)
            .is_err()
    );
    host.activate_tab(tab1).unwrap();
    assert_eq!(host.active_tab_id(), Ok(Some(tab1)));
    assert!(
        host.step_interactive_session(s1, inst1, surf1, 16, 116)
            .is_ok()
    );

    assert_eq!(host.close_tab(tab3), Ok(true));
    assert_eq!(host.abi_session_instances(s3), Ok(0));
    assert_eq!(
        host.abi_stats(),
        Ok(wasos_app::AbiStats {
            active_instances: 1
        })
    );
    assert_eq!(host.close_tab(tab1), Ok(true));
    assert_eq!(host.active_tab_id(), Ok(None));
    assert_eq!(
        host.abi_stats(),
        Ok(wasos_app::AbiStats {
            active_instances: 0
        })
    );
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_tab_limit_and_stale_close_attack() {
    use wasos_protocol::{ShellError, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let mut tabs = Vec::new();
    for i in 0..wasos_shell::DEFAULT_MAX_TABS {
        let origin = VerifiedOrigin::https(&format!("tab{i}.wasos.local"), None).unwrap();
        tabs.push(host.open_tab(origin).unwrap());
    }
    assert_eq!(tabs.len(), 32);
    assert_eq!(
        host.open_tab(VerifiedOrigin::https("overflow.wasos.local", None).unwrap()),
        Err(ShellError::TabLimitReached)
    );

    let victim = tabs.pop().unwrap();
    assert_eq!(host.close_tab(victim), Ok(true));
    // Doble cierre y activación de pestaña cerrada fallan de forma segura
    assert_eq!(host.close_tab(victim), Ok(false));
    assert_eq!(host.activate_tab(victim), Err(ShellError::TabClosed));

    // Tras cerrar una, se puede volver a abrir dentro del límite
    let fresh = host
        .open_tab(VerifiedOrigin::https("reused.wasos.local", None).unwrap())
        .unwrap();
    assert_ne!(fresh, victim);
    tabs.push(fresh);

    for t in tabs {
        assert_eq!(host.close_tab(t), Ok(true));
    }
    assert_eq!(host.active_tab_id(), Ok(None));
    assert_eq!(host.active_sessions(), 0);
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi",
    feature = "audio",
    feature = "blocks",
    feature = "net",
    feature = "https",
    feature = "nav",
    feature = "cache"
))]
mod ui00_suite {
    use std::collections::BTreeMap;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;
    use wasos_blocks::publish_bao;
    use wasos_protocol::{
        AppRoute, Blake3Hash, BlockError, ByteRange, ColorRgba, FetchDnsResolver, FetchError,
        FetchLimits, FetchRequest, FetchTransport, InputEvent, KeyAction, NetUrl, RangeResponse,
        RangeTransport, Rect, VerifiedOrigin,
    };

    struct StaticDns {
        entries: BTreeMap<String, Vec<IpAddr>>,
    }

    impl FetchDnsResolver for StaticDns {
        fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, FetchError> {
            self.entries
                .get(&host.to_ascii_lowercase())
                .cloned()
                .ok_or(FetchError::TransportFailed)
        }
    }

    struct HoldingFetchTransport {
        cancelled_count: Arc<AtomicUsize>,
        started: Arc<(Mutex<bool>, Condvar)>,
        release: Arc<AtomicBool>,
    }

    impl FetchTransport for HoldingFetchTransport {
        fn send_fetch(
            &self,
            _resolved: SocketAddr,
            _req: &FetchRequest,
            _limits: FetchLimits,
            cancelled: &AtomicBool,
        ) -> Result<(u16, Option<String>, Vec<u8>), FetchError> {
            {
                let (lock, cv) = &*self.started;
                *lock.lock().unwrap() = true;
                cv.notify_all();
            }
            for _ in 0..80 {
                if cancelled.load(Ordering::Acquire) {
                    self.cancelled_count.fetch_add(1, Ordering::AcqRel);
                    return Err(FetchError::Cancelled);
                }
                if self.release.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if cancelled.load(Ordering::Acquire) {
                self.cancelled_count.fetch_add(1, Ordering::AcqRel);
                return Err(FetchError::Cancelled);
            }
            Ok((200, Some("text/plain".to_owned()), b"ok".to_vec()))
        }
    }

    struct HoldingRangeTransport {
        data: Vec<u8>,
        release: Arc<AtomicBool>,
        calls: Arc<AtomicUsize>,
    }

    impl RangeTransport for HoldingRangeTransport {
        fn fetch_range(
            &self,
            _url: &NetUrl,
            range: ByteRange,
        ) -> Result<RangeResponse, BlockError> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            for _ in 0..40 {
                if self.release.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let start = range.start as usize;
            let end = range.end as usize;
            if start >= self.data.len() || end >= self.data.len() || start > end {
                return Err(BlockError::InvalidRange);
            }
            Ok(RangeResponse {
                status: 206,
                content_range: format!("bytes {start}-{end}/{}", self.data.len()),
                body: self.data[start..=end].to_vec(),
            })
        }
    }

    /// Contador visible en píxel (0,0)=R(frames), (1,0)=G(input events), (2,0)=255(B), (3,0)=255(A).
    /// Si `trap_on_frame > 0`, ejecuta `unreachable` en ese número de frame.
    fn counter_wasm(trap_on_frame: u32) -> Vec<u8> {
        let trap_block = if trap_on_frame > 0 {
            format!(
                "(if (i32.eq (global.get $frames) (i32.const {trap_on_frame})) (then (unreachable)))"
            )
        } else {
            String::new()
        };
        let src = format!(
            r#"
            (module
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
                (memory (export "memory") 1)
                (global $frames (mut i32) (i32.const 0))
                (global $events (mut i32) (i32.const 0))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (global.set $frames (i32.add (global.get $frames) (i32.const 1)))
                    {trap_block}
                    (loop $drain
                        (if (i32.eq (call $input_poll (i32.const 1024)) (i32.const 1))
                            (then
                                (global.set $events (i32.add (global.get $events) (i32.const 1)))
                                (br $drain)
                            )
                        )
                    )
                    ;; píxel (0,0) en offset 0: R=frames, G=events, B=128, A=255
                    (i32.store8 (i32.const 0) (global.get $frames))
                    (i32.store8 (i32.const 1) (global.get $events))
                    (i32.store8 (i32.const 2) (i32.const 128))
                    (i32.store8 (i32.const 3) (i32.const 255))
                    (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))
                )
            )
            "#
        );
        wat::parse_str(&src).expect("compilar counter_wasm")
    }

    /// App hostil que abre audio, escribe PCM, inicia lectura de recurso y fetch,
    /// presenta un frame rojo y en el frame 2 escribe más PCM y ejecuta `unreachable`
    /// (o bucle infinito si `fuel_loop == true`).
    fn hostile_media_net_wasm(res_id: u64, fetch_path: &str, fuel_loop: bool) -> Vec<u8> {
        let plen = fetch_path.len();
        let fault = if fuel_loop {
            "(loop $spin (br $spin))"
        } else {
            "(unreachable)"
        };
        let src = format!(
            r#"
            (module
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
                (import "wasos_v1" "audio_write_pcm" (func $audio_write (param i64 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 256) "{fetch_path}")
                (global $stream (mut i64) (i64.const -1))
                (global $frames (mut i32) (i32.const 0))
                (func $audio_open (param $rate i32) (param $ch i32) (param $fmt i32) (param $ring i32) (result i64)
                    (local $rc i32)
                    (i32.store (i32.const 4096) (local.get $rate))
                    (i32.store (i32.const 4100) (local.get $ch))
                    (i32.store (i32.const 4104) (local.get $fmt))
                    (i32.store (i32.const 4108) (local.get $ring))
                    (memory.fill (i32.const 4112) (i32.const 0) (i32.const 96))
                    (i64.store (i32.const 4112) (i64.const 1))
                    (i32.store16 (i32.const 4120) (i32.const 30))
                    (i32.store (i32.const 4160) (i32.const 4096))
                    (i32.store (i32.const 4164) (i32.const 16))
                    (local.set $rc (call $io_submit (i32.const 4112) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
                    (local.set $rc (call $io_poll (i32.const 4176) (i32.const 1)))
                    (if (i32.le_s (local.get $rc) (i32.const 0)) (then (return (i64.const -5))))
                    (local.set $rc (i32.load (i32.const 4184)))
                    (if (local.get $rc) (then (return (i64.extend_i32_s (local.get $rc)))))
                    (i64.load (i32.const 4192))
                )
                (func $rr_start (param $res i64) (param $off i64) (param $len i32) (result i64)
                    (memory.fill (i32.const 4112) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 4112) (i64.const 2))
                    (i32.store16 (i32.const 4120) (i32.const 11))
                    (i64.store (i32.const 4128) (local.get $res))
                    (i64.store (i32.const 4136) (local.get $off))
                    (i64.store (i32.const 4144) (i64.extend_i32_u (local.get $len)))
                    (drop (call $io_submit (i32.const 4112) (i32.const 1)))
                    (i64.const 2)
                )
                (func $fetch_start (param $method i32) (param $ptr i32) (param $len i32) (param $out_ptr i32) (param $out_cap i32) (result i64)
                    (memory.fill (i32.const 4112) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 4112) (i64.const 3))
                    (i32.store16 (i32.const 4120) (i32.const 20))
                    (i64.store (i32.const 4144) (i64.extend_i32_u (local.get $method)))
                    (i32.store (i32.const 4160) (local.get $ptr))
                    (i32.store (i32.const 4164) (local.get $len))
                    (i32.store (i32.const 4168) (local.get $out_ptr))
                    (i32.store (i32.const 4172) (local.get $out_cap))
                    (drop (call $io_submit (i32.const 4112) (i32.const 1)))
                    (i64.const 3)
                )
                (func (export "wasos_init") (param i32 i32)
                    (global.set $stream (call $audio_open (i32.const 48000) (i32.const 2) (i32.const 1) (i32.const 9600)))
                    ;; píxel rojo en offset 0
                    (i32.store8 (i32.const 0) (i32.const 255))
                    (i32.store8 (i32.const 1) (i32.const 0))
                    (i32.store8 (i32.const 2) (i32.const 0))
                    (i32.store8 (i32.const 3) (i32.const 255))
                )
                (func (export "wasos_frame") (param i32)
                    (global.set $frames (i32.add (global.get $frames) (i32.const 1)))
                    (if (i32.eq (global.get $frames) (i32.const 1))
                        (then
                            (drop (call $audio_write (global.get $stream) (i32.const 512) (i32.const 1920)))
                            (drop (call $rr_start (i64.const {res_id}) (i64.const 0) (i32.const 16)))
                            (drop (call $fetch_start (i32.const 1) (i32.const 256) (i32.const {plen}) (i32.const 0) (i32.const 0)))
                            (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))
                        )
                        (else
                            ;; Escribe más audio justo antes del fallo para comprobar silencio residual.
                            (drop (call $audio_write (global.get $stream) (i32.const 512) (i32.const 1920)))
                            {fault}
                        )
                    )
                )
            )
            "#
        );
        wat::parse_str(&src).expect("compilar hostile_media_net_wasm")
    }

    pub fn desktop_frame_recovery() {
        let host = wasos_app::boot().unwrap();
        let origin1 = VerifiedOrigin::local("trap.wasm").unwrap();
        let origin2 = VerifiedOrigin::local("counter.wasm").unwrap();
        let tab1 = host.open_tab(origin1.clone()).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let surf1 = host
            .create_tab_surface(tab1, Rect::new(0, 56, 160, 100).unwrap())
            .unwrap();
        let trap_wasm = counter_wasm(2);
        let loaded1 = host
            .load_local_wasm(s1, origin1.clone(), &trap_wasm, 160, 100, None)
            .unwrap();
        let mut inst1 = Some(loaded1.instance);

        let tab2 = host.open_tab(origin2.clone()).unwrap();
        let s2 = host.tab_session(tab2).unwrap();
        let surf2 = host
            .create_tab_surface(tab2, Rect::new(0, 56, 160, 100).unwrap())
            .unwrap();
        let good_wasm = counter_wasm(0);
        let loaded2 = host
            .load_local_wasm(s2, origin2, &good_wasm, 160, 100, None)
            .unwrap();
        let mut inst2 = Some(loaded2.instance);

        host.activate_tab(tab1).unwrap();
        assert!(matches!(
            host.step_tab_frame_isolated(s1, &mut inst1, surf1, 16, 100, &[]),
            Ok(Some(_))
        ));
        assert_eq!(
            host.surface_pixel(s1, surf1, 0, 0),
            Ok(Some(ColorRgba::new(1, 0, 128, 255)))
        );

        host.activate_tab(tab2).unwrap();
        assert!(matches!(
            host.step_tab_frame_isolated(s2, &mut inst2, surf2, 16, 116, &[]),
            Ok(Some(_))
        ));
        assert_eq!(
            host.surface_pixel(s2, surf2, 0, 0),
            Ok(Some(ColorRgba::new(1, 0, 128, 255)))
        );

        // Frame 2 en tab1 trapea: la ruta aislada debe invalidar la instancia afectada.
        host.activate_tab(tab1).unwrap();
        let err = host.step_tab_frame_isolated(s1, &mut inst1, surf1, 16, 132, &[]);
        assert!(err.is_err(), "tab1 debe trapear en frame 2");
        assert!(inst1.is_none(), "tab1 atrapada debe limpiar su referencia");
        assert_eq!(
            host.abi_session_instances(s1),
            Ok(0),
            "tab1 atrapada debe quedar invalidada y destruida"
        );
        // En los ticks siguientes tab1 no se ejecuta.
        assert!(matches!(
            host.step_tab_frame_isolated(s1, &mut inst1, surf1, 16, 140, &[]),
            Ok(None)
        ));

        // tab2 sigue activa, interactiva y avanzando su contador visible.
        host.activate_tab(tab2).unwrap();
        host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
            .unwrap();
        assert!(matches!(
            host.step_tab_frame_isolated(s2, &mut inst2, surf2, 16, 148, &[]),
            Ok(Some(_))
        ));
        assert_eq!(
            host.surface_pixel(s2, surf2, 0, 0),
            Ok(Some(ColorRgba::new(2, 1, 128, 255)))
        );

        // tab1 puede recargarse limpiamente tras el trap.
        let reloaded = host
            .load_local_wasm(s1, origin1, &good_wasm, 160, 100, inst1)
            .unwrap();
        inst1 = Some(reloaded.instance);
        host.activate_tab(tab1).unwrap();
        assert!(matches!(
            host.step_tab_frame_isolated(s1, &mut inst1, surf1, 16, 164, &[]),
            Ok(Some(_))
        ));
        assert_eq!(
            host.surface_pixel(s1, surf1, 0, 0),
            Ok(Some(ColorRgba::new(1, 0, 128, 255)))
        );

        // Cerrar tab1 y repetir cierre sin doble liberación.
        assert_eq!(host.close_tab(tab1), Ok(true));
        assert_eq!(host.close_tab(tab1), Ok(false));
        assert_eq!(host.abi_session_instances(s1), Ok(0));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 1
            })
        );

        host.activate_tab(tab2).unwrap();
        assert!(matches!(
            host.step_tab_frame_isolated(s2, &mut inst2, surf2, 16, 180, &[]),
            Ok(Some(_))
        ));
        assert_eq!(
            host.surface_pixel(s2, surf2, 0, 0),
            Ok(Some(ColorRgba::new(3, 1, 128, 255)))
        );
        inst2 = None;
        let _ = inst2;
        assert_eq!(host.close_tab(tab2), Ok(true));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 0
            })
        );
    }

    pub fn desktop_frame_trap_isolated() {
        let host = wasos_app::boot().unwrap();
        let release = Arc::new(AtomicBool::new(false));
        let fetch_cancelled = Arc::new(AtomicUsize::new(0));
        let fetch_started = Arc::new((Mutex::new(false), Condvar::new()));
        let range_calls = Arc::new(AtomicUsize::new(0));

        let mut dns = BTreeMap::new();
        dns.insert(
            "trap.wasos.local".to_owned(),
            vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 40))],
        );
        host.set_net_fetch_dns_resolver(Arc::new(StaticDns { entries: dns }))
            .unwrap();
        host.set_net_fetch_transport(Arc::new(HoldingFetchTransport {
            cancelled_count: Arc::clone(&fetch_cancelled),
            started: Arc::clone(&fetch_started),
            release: Arc::clone(&release),
        }))
        .unwrap();

        let origin1 = VerifiedOrigin::https("trap.wasos.local", None).unwrap();
        let tab1 = host.open_tab(origin1.clone()).unwrap();
        let s1 = host.tab_session(tab1).unwrap();
        let surf1 = host
            .create_tab_surface(tab1, Rect::new(0, 56, 160, 100).unwrap())
            .unwrap();
        let nav1 = host
            .host_navigate(s1, origin1.clone(), AppRoute::parse("/").unwrap())
            .unwrap();

        let payload = vec![0x5au8; 4096];
        let mut pack = Vec::new();
        let res_url = NetUrl::parse_https("https://trap.wasos.local/assets/blob.bao").unwrap();
        let (idx_bytes, root) = publish_bao(&res_url, &payload, &mut pack).unwrap();
        let res_id = host
            .register_verified_resource_with_transport(
                s1,
                &origin1,
                nav1.generation,
                res_url,
                Blake3Hash(*root.as_bytes()),
                payload.len() as u64,
                &idx_bytes,
                Arc::new(HoldingRangeTransport {
                    data: pack,
                    release: Arc::clone(&release),
                    calls: Arc::clone(&range_calls),
                }),
            )
            .unwrap();

        let hostile_wasm = hostile_media_net_wasm(res_id.0, "/api/hang", false);
        let stale_inst1 = host.spawn_abi_app(s1, &hostile_wasm, 160, 100).unwrap();
        let mut inst1 = Some(stale_inst1);

        let origin2 = VerifiedOrigin::local("ok.wasm").unwrap();
        let tab2 = host.open_tab(origin2.clone()).unwrap();
        let s2 = host.tab_session(tab2).unwrap();
        let surf2 = host
            .create_tab_surface(tab2, Rect::new(0, 56, 160, 100).unwrap())
            .unwrap();
        let loaded2 = host
            .load_local_wasm(s2, origin2, &counter_wasm(0), 160, 100, None)
            .unwrap();
        let mut inst2 = Some(loaded2.instance);

        host.activate_tab(tab1).unwrap();
        assert!(matches!(
            host.step_tab_frame_isolated(s1, &mut inst1, surf1, 16, 100, &[]),
            Ok(Some(_))
        ));
        // Esperar a que el fetch entre al transporte para confirmar cancelación real en vuelo.
        {
            let (lock, cv) = &*fetch_started;
            let guard = lock.lock().unwrap();
            let _ = cv
                .wait_timeout_while(guard, Duration::from_millis(200), |s| !*s)
                .unwrap();
        }
        assert_eq!(host.audio_stats().unwrap().active_streams, 1);
        assert!(host.audio_stats().unwrap().buffered_bytes > 0);
        assert!(host.blocks_async_stats().unwrap().inflight_reads >= 1);
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 1);

        // Frame 2 escribe más audio y ejecuta unreachable.
        let err = host.step_tab_frame_isolated(s1, &mut inst1, surf1, 16, 116, &[]);
        assert!(err.is_err(), "tab1 debe trapear en frame 2");
        assert!(
            inst1.is_none(),
            "referencia de tab1 debe limpiarse tras trap"
        );
        assert_eq!(
            host.abi_session_instances(s1),
            Ok(0),
            "cero instancias residuales tras trap"
        );
        assert_eq!(
            host.audio_stats().unwrap().active_streams,
            0,
            "cero streams de audio activos tras trap"
        );
        assert_eq!(
            host.audio_stats().unwrap().buffered_bytes,
            0,
            "cero PCM residual tras trap"
        );
        assert_eq!(host.audio_drain_all(4800), Ok(0));
        assert_eq!(
            host.blocks_async_stats().unwrap().inflight_reads,
            0,
            "cero lecturas de bloques en vuelo tras trap"
        );
        assert_eq!(
            host.fetch_stats().unwrap().inflight_requests,
            0,
            "cero solicitudes fetch en vuelo tras trap"
        );
        assert!(matches!(
            host.step_tab_frame_isolated(s1, &mut inst1, surf1, 16, 124, &[]),
            Ok(None)
        ));

        // Esperar brevemente para comprobar que el transporte fetch observó la cancelación.
        for _ in 0..40 {
            if fetch_cancelled.load(Ordering::Acquire) >= 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            fetch_cancelled.load(Ordering::Acquire) >= 1,
            "fetch en vuelo debió recibir cancelación"
        );

        // La instancia atrapada no puede reactivarse.
        assert!(
            host.step_interactive_session_with_events(s1, stale_inst1, surf1, 16, 132, &[])
                .is_err()
        );

        // Comprobar también contención de agotamiento de combustible (bucle infinito).
        let loop_wasm = hostile_media_net_wasm(res_id.0, "/api/hang", true);
        let mut loop_inst = Some(host.spawn_abi_app(s1, &loop_wasm, 160, 100).unwrap());
        assert!(matches!(
            host.step_tab_frame_isolated(s1, &mut loop_inst, surf1, 16, 136, &[]),
            Ok(Some(_))
        ));
        let loop_err = host.step_tab_frame_isolated(s1, &mut loop_inst, surf1, 16, 140, &[]);
        assert_eq!(loop_err, Err(wasos_protocol::AbiError::Timeout));
        assert!(loop_inst.is_none());
        assert_eq!(host.abi_session_instances(s1), Ok(0));
        assert_eq!(host.audio_stats().unwrap().active_streams, 0);
        assert_eq!(host.audio_stats().unwrap().buffered_bytes, 0);
        assert_eq!(host.blocks_async_stats().unwrap().inflight_reads, 0);
        assert_eq!(host.fetch_stats().unwrap().inflight_requests, 0);

        // tab2 no se ve afectada.
        host.activate_tab(tab2).unwrap();
        assert!(matches!(
            host.step_tab_frame_isolated(s2, &mut inst2, surf2, 16, 148, &[]),
            Ok(Some(_))
        ));
        assert_eq!(
            host.surface_pixel(s2, surf2, 0, 0),
            Ok(Some(ColorRgba::new(1, 0, 128, 255)))
        );

        release.store(true, Ordering::Release);
        assert_eq!(host.close_tab(tab1), Ok(true));
        assert_eq!(host.close_tab(tab1), Ok(false));
        assert_eq!(host.close_tab(tab2), Ok(true));
        assert_eq!(
            host.abi_stats(),
            Ok(wasos_app::AbiStats {
                active_instances: 0
            })
        );
    }
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi",
    feature = "audio",
    feature = "blocks",
    feature = "net",
    feature = "https",
    feature = "nav",
    feature = "cache"
))]
#[test]
fn desktop_frame_recovery() {
    ui00_suite::desktop_frame_recovery();
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi",
    feature = "audio",
    feature = "blocks",
    feature = "net",
    feature = "https",
    feature = "nav",
    feature = "cache"
))]
#[test]
fn desktop_frame_trap_isolated() {
    ui00_suite::desktop_frame_trap_isolated();
}

#[cfg(all(feature = "display", feature = "shell"))]
#[test]
fn desktop_close_batch() {
    use wasos_display::TabCloseBatch;
    use wasos_protocol::VerifiedOrigin;

    let host = wasos_app::boot().unwrap();
    let tab_a = host
        .open_tab(VerifiedOrigin::local("a.wasm").unwrap())
        .unwrap();
    let tab_b = host
        .open_tab(VerifiedOrigin::local("b.wasm").unwrap())
        .unwrap();
    let tab_c = host
        .open_tab(VerifiedOrigin::local("c.wasm").unwrap())
        .unwrap();
    host.activate_tab(tab_c).unwrap();

    let mut open_ids = vec![tab_a, tab_b, tab_c];
    let mut active_idx = 2usize;
    let mut batch = TabCloseBatch::new();

    // Dos cierres en el mismo lote usando índices previos al cierre.
    assert!(batch.push_index(&open_ids, 0));
    assert!(batch.push_index(&open_ids, 1));

    let closed = batch.apply(&mut open_ids, &mut active_idx);
    assert_eq!(closed, vec![tab_a, tab_b]);
    for id in closed {
        assert_eq!(host.close_tab(id), Ok(true));
    }
    assert_eq!(open_ids, vec![tab_c]);
    assert_eq!(active_idx, 0);
    host.activate_tab(open_ids[active_idx]).unwrap();
    assert_eq!(host.active_tab_id(), Ok(Some(tab_c)));
}

#[cfg(all(feature = "display", feature = "shell"))]
#[test]
fn desktop_close_duplicate_attack() {
    use wasos_display::TabCloseBatch;
    use wasos_protocol::VerifiedOrigin;

    let host = wasos_app::boot().unwrap();
    let tab_a = host
        .open_tab(VerifiedOrigin::local("a.wasm").unwrap())
        .unwrap();
    let tab_b = host
        .open_tab(VerifiedOrigin::local("b.wasm").unwrap())
        .unwrap();
    let tab_c = host
        .open_tab(VerifiedOrigin::local("c.wasm").unwrap())
        .unwrap();
    host.activate_tab(tab_b).unwrap();

    let mut open_ids = vec![tab_a, tab_b, tab_c];
    let mut active_idx = 1usize;
    let mut batch = TabCloseBatch::new();

    // Repetir el cierre de la misma posición no debe cerrar la pestaña que ocupa su lugar.
    assert!(batch.push_index(&open_ids, 0));
    assert!(!batch.push_index(&open_ids, 0));
    assert!(!batch.push_index(&open_ids, 99));

    let closed = batch.apply(&mut open_ids, &mut active_idx);
    assert_eq!(closed, vec![tab_a]);
    for id in closed {
        assert_eq!(host.close_tab(id), Ok(true));
    }
    assert_eq!(open_ids, vec![tab_b, tab_c]);
    assert_eq!(active_idx, 0);
    host.activate_tab(open_ids[active_idx]).unwrap();
    assert_eq!(host.active_tab_id(), Ok(Some(tab_b)));
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_game_resume() {
    use std::path::Path;
    use wasos_protocol::{AbiEvent, AbiEventKind, InputEvent, KeyAction, Rect, VerifiedOrigin};

    let paddle_bytes =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../www/paddle.wasm")).unwrap();
    let scene_bytes =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../www/scene3d.wasm"))
            .unwrap();

    let host = wasos_app::boot().unwrap();
    let tab_paddle = host
        .open_tab(VerifiedOrigin::https("paddle.wasos.local", None).unwrap())
        .unwrap();
    let tab_scene = host
        .open_tab(VerifiedOrigin::https("scene3d.wasos.local", None).unwrap())
        .unwrap();
    let s_paddle = host.tab_session(tab_paddle).unwrap();
    let s_scene = host.tab_session(tab_scene).unwrap();
    host.activate_tab(tab_paddle).unwrap();
    let _surf_paddle = host
        .create_tab_surface(tab_paddle, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    host.activate_tab(tab_scene).unwrap();
    let _surf_scene = host
        .create_tab_surface(tab_scene, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    let inst_paddle = host
        .spawn_abi_app(s_paddle, &paddle_bytes, 160, 100)
        .unwrap();
    let inst_scene = host.spawn_abi_app(s_scene, &scene_bytes, 160, 100).unwrap();

    host.activate_tab(tab_paddle).unwrap();
    let r1 = host
        .step_abi_app(s_paddle, inst_paddle, 16, 100, vec![])
        .unwrap();
    let frame1 = r1.presented.unwrap().2;

    // Tecla derecha mueve la paleta y avanza el estado.
    let key_right = AbiEvent {
        kind: AbiEventKind::KeyDown,
        a: 2,
        b: 0,
        c: 0,
    };
    let r2 = host
        .step_abi_app(s_paddle, inst_paddle, 16, 116, vec![key_right])
        .unwrap();
    let frame2 = r2.presented.unwrap().2;
    assert_ne!(frame1, frame2);

    // Cambiar a la pestaña scene3d y ejecutar un frame ahí.
    host.activate_tab(tab_scene).unwrap();
    host.dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
        .unwrap();
    let _ = host
        .step_abi_app(s_scene, inst_scene, 16, 132, vec![])
        .unwrap();

    // Volver a paddle y confirmar que progresa sin reiniciar ni quedarse congelado.
    host.activate_tab(tab_paddle).unwrap();
    let r3 = host
        .step_abi_app(s_paddle, inst_paddle, 16, 148, vec![])
        .unwrap();
    let frame3 = r3.presented.unwrap().2;
    assert_ne!(frame2, frame3);

    assert_eq!(host.close_tab(tab_paddle), Ok(true));
    assert_eq!(host.close_tab(tab_scene), Ok(true));
    host.shutdown();
}

#[cfg(all(
    feature = "display",
    feature = "shell",
    feature = "surface",
    feature = "input",
    feature = "abi"
))]
#[test]
fn desktop_game_focus_loss() {
    use wasos_protocol::{InputError, InputEvent, KeyAction, VerifiedOrigin};

    let host = wasos_app::boot().unwrap();
    let tab_paddle = host
        .open_tab(VerifiedOrigin::https("paddle.wasos.local", None).unwrap())
        .unwrap();
    let tab_scene = host
        .open_tab(VerifiedOrigin::https("scene3d.wasos.local", None).unwrap())
        .unwrap();

    // Con foco en paddle, una tecla pulsada llega a paddle.
    host.activate_tab(tab_paddle).unwrap();
    host.dispatch_input(InputEvent::key(1, KeyAction::Down).unwrap())
        .unwrap();

    // Al perder foco con tecla pulsada, la cola anterior se limpia y no queda atascada.
    host.activate_tab(tab_scene).unwrap();
    assert_eq!(host.poll_tab_input(tab_paddle), Err(InputError::NotFocused));

    // Teclas mientras paddle está oculta solo van a scene3d.
    let routed = host
        .dispatch_input(InputEvent::key(2, KeyAction::Down).unwrap())
        .unwrap();
    assert_eq!(routed, host.tab_session(tab_scene).unwrap());
    assert_eq!(host.poll_tab_input(tab_paddle), Err(InputError::NotFocused));

    // Al volver a paddle no quedan teclas residuales pendientes.
    host.activate_tab(tab_paddle).unwrap();
    assert_eq!(host.poll_tab_input(tab_paddle), Ok(None));

    assert_eq!(host.close_tab(tab_paddle), Ok(true));
    assert_eq!(host.close_tab(tab_scene), Ok(true));
    host.shutdown();
}
