use super::*;
use wasos_protocol::{BlockError, ByteRange, ReadPoll, ReadRequestId, ResourceId};
#[test]
fn idle_marker_attack() {
    let marker = r#"(func (export "wasos_on_demand") unreachable)"#;
    let clock = r#"(import "wasos_v1" "time_now_ms" (func (result i64)))"#;
    let mut manager = AbiManager::default();
    for (imports, export, body, expected) in [
        ("", "", "", Ok(false)),
        ("", marker, "", Ok(true)),
        (clock, marker, "", Ok(false)),
        (
            "",
            r#"(func (export "wasos_on_demand") (param i32))"#,
            "",
            Ok(false),
        ),
        ("", marker, "loop br 0 end", Err(AbiError::Timeout)),
    ] {
        let bytes = compile(&format!(
            r#"(module {imports}
                (memory (export "memory") 1) {export}
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32) {body}))"#
        ));
        let id = manager.spawn(SessionId(1), &bytes, 1, 1).unwrap();
        let result = manager.step_frame(SessionId(1), id, 16, 0, vec![]);
        assert_eq!(result.map(|report| report.on_demand), expected);
        manager.destroy(SessionId(1), id).unwrap();
    }
}

fn check_index_frame(w: u32, h: u32, events: Vec<AbiEvent>) {
    let module = ValidatedAbiModule::parse(include_bytes!("../../../../www/index.wasm")).unwrap();
    let limits = AbiLimits::default();
    let engine = AbiInstance::build_engine(&limits).unwrap();
    let mut instance = AbiInstance::instantiate(
        SessionId(1),
        &engine,
        &module,
        limits,
        w,
        h,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let count = events.len();
    let started = std::time::Instant::now();
    let result = instance.step_frame(16, 10, events, None, None, None, None, None, None, None);
    eprintln!("frame_ms: {:.3}", started.elapsed().as_secs_f64() * 1000.0);
    let report = result.unwrap();
    assert_eq!(report.events_consumed as usize, count);
    let (width, height, pixels) = report.presented.unwrap();
    assert_eq!((width, height), (1024, 768));
    assert_eq!(pixels.len(), 1024 * 768 * 4);
    assert!(pixels.chunks_exact(4).all(|p| p[3] == 255));
    assert!(pixels.chunks_exact(4).any(|p| p != &pixels[..4]));
}

#[test]
fn index_frame_budget() {
    check_index_frame(1024, 768, vec![]);
}

#[test]
fn index_resize_attack() {
    check_index_frame(
        320,
        200,
        vec![AbiEvent {
            kind: AbiEventKind::Resize,
            a: i32::MAX as u32,
            b: i32::MAX as u32,
            c: 0,
        }],
    );
}

use wasos_protocol::{ABI_EVENT_BYTES, AbiError, AbiEvent, AbiEventKind, AbiLimits};

fn compile(wat_src: &str) -> Vec<u8> {
    wat::parse_str(wat_src).unwrap()
}

#[test]
fn abi_v1_frame() {
    let guest = compile(
        r#"(module
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (import "wasos_v1" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v1" "time_now_ms" (func $now (result i64)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "tick")
                (global $w (mut i32) (i32.const 0))
                (global $h (mut i32) (i32.const 0))
                (func (export "wasos_init") (param $pw i32) (param $ph i32)
                    local.get $pw
                    global.set $w
                    local.get $ph
                    global.set $h)
                (func (export "wasos_frame") (param $dt i32)
                    (local $tag i32)
                    (drop (call $log (i32.const 128) (i32.const 4)))
                    (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                        (then
                            (local.set $tag (i32.load (i32.const 4)))
                            (i32.store8 (i32.const 256) (local.get $tag))
                            (i32.store8 (i32.const 257) (i32.wrap_i64 (call $now)))
                            (i32.store8 (i32.const 258) (local.get $dt))
                            (i32.store8 (i32.const 259) (i32.const 255))))
                    (drop (call $present (i32.const 256) (global.get $w) (global.get $h))))
            )"#,
    );

    let module = ValidatedAbiModule::parse(&guest).unwrap();
    let limits = AbiLimits::default();
    let engine = AbiInstance::build_engine(&limits).unwrap();
    let mut instance = AbiInstance::instantiate(
        SessionId(1),
        &engine,
        &module,
        limits,
        1,
        1,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let ev = AbiEvent {
        kind: AbiEventKind::KeyDown,
        a: 42,
        b: 0,
        c: 0,
    };
    let report = instance
        .step_frame(16, 0x55, vec![ev], None, None, None, None, None, None, None)
        .unwrap();
    assert_eq!(report.events_consumed, 1);
    assert_eq!(report.logs, vec!["tick"]);
    assert_eq!(report.presented, Some((1, 1, vec![42, 0x55, 16, 255])));
}

#[test]
fn abi_v1_reject() {
    let forbidden = [
        r#"(module (import "env" "foo" (func))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v1" "unknown" (func))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v1" "input_poll" (func (param i64) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v0" "time_now_ms" (func (result i64)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
    ];
    for src in forbidden {
        assert_eq!(
            ValidatedAbiModule::parse(&compile(src)).unwrap_err(),
            AbiError::ForbiddenImport
        );
    }

    let missing = [
        r#"(module
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i64)))"#,
    ];
    for src in missing {
        assert_eq!(
            ValidatedAbiModule::parse(&compile(src)).unwrap_err(),
            AbiError::MissingExport
        );
    }

    assert_eq!(
        ValidatedAbiModule::parse(b"not-wasm").unwrap_err(),
        AbiError::InvalidModule
    );

    let limits = AbiLimits::new(2, 65536, 1000, 2000, 64, 64, 64, 2).unwrap();
    let engine = AbiInstance::build_engine(&limits).unwrap();

    let infinite = compile(
        r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32) loop br 0 end))"#,
    );
    let inf_mod = ValidatedAbiModule::parse(&infinite).unwrap();
    let mut inf_inst = AbiInstance::instantiate(
        SessionId(1),
        &engine,
        &inf_mod,
        limits,
        1,
        1,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        inf_inst.step_frame(16, 10, Vec::new(), None, None, None, None, None, None, None),
        Err(AbiError::Timeout)
    );

    let oob = compile(&format!(
        r#"(module
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (import "wasos_v1" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (drop (call $poll (i32.const {})))
                    (drop (call $present (i32.const 65534) (i32.const 1) (i32.const 1)))
                    (drop (call $log (i32.const 65530) (i32.const 16)))))"#,
        65536 - ABI_EVENT_BYTES + 1
    ));
    let oob_mod = ValidatedAbiModule::parse(&oob).unwrap();
    let mut oob_inst = AbiInstance::instantiate(
        SessionId(1),
        &engine,
        &oob_mod,
        limits,
        1,
        1,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let ev = AbiEvent {
        kind: AbiEventKind::KeyDown,
        a: 1,
        b: 0,
        c: 0,
    };
    let report = oob_inst
        .step_frame(16, 10, vec![ev], None, None, None, None, None, None, None)
        .unwrap();
    assert_eq!(report.presented, None);
    assert_eq!(report.events_consumed, 0);
    assert!(report.logs.is_empty());
}

#[test]
fn abi_v0_import_rejected_with_forbidden_import() {
    let retired_v0_modules = [
        r#"(module (import "wasos_v0" "surface_present" (func (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v0" "gpu_create_buffer" (func (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v0" "resource_info" (func (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
    ];
    let limits = AbiLimits::default();
    for src in retired_v0_modules {
        let wasm = compile(src);
        assert_eq!(
            ValidatedAbiModule::parse(&wasm).unwrap_err(),
            AbiError::ForbiddenImport
        );
        let err = crate::diagnose_abi_module(&wasm, &limits).unwrap_err();
        assert!(err.contains("wasos_v0"), "got: {err}");
    }
}

fn minimal_app(trap_on_frame: bool) -> Vec<u8> {
    let body = if trap_on_frame {
        "unreachable"
    } else {
        r#"
            (i32.store8 (i32.const 0) (i32.const 10))
            (i32.store8 (i32.const 1) (i32.const 20))
            (i32.store8 (i32.const 2) (i32.const 30))
            (i32.store8 (i32.const 3) (i32.const 255))
            (drop (call $present (i32.const 0) (i32.const 1) (i32.const 1)))"#
    };
    compile(&format!(
        r#"(module
                (import "wasos_v1" "surface_present" (func $present (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32) {body}))"#
    ))
}

#[test]
fn abi_lifecycle() {
    use wasos_protocol::{Provider, SessionId};

    assert_eq!(ABI_PROVIDER_ID, 15);
    let limits = AbiLimits::new(2, 65536, 10_000, 10_000, 64, 64, 64, 4).unwrap();
    let mut mgr = AbiManager::with_limits(limits).unwrap();
    assert_eq!(mgr.id(), 15);
    assert_eq!(mgr.limits(), limits);
    assert_eq!(mgr.active_instances(), 0);

    let s1 = SessionId(1);
    let s2 = SessionId(2);
    let bytes = minimal_app(false);

    let i1 = mgr.spawn(s1, &bytes, 1, 1).unwrap();
    let i2 = mgr.spawn(s2, &bytes, 1, 1).unwrap();
    assert_eq!(mgr.active_instances(), 2);
    assert_eq!(mgr.session_instances(s1), 1);
    assert_eq!(mgr.session_instances(s2), 1);
    assert_eq!(
        mgr.spawn(s1, &bytes, 1, 1),
        Err(AbiError::InstanceLimitExceeded)
    );

    let rep = mgr.step_frame(s1, i1, 16, 1, Vec::new()).unwrap();
    assert_eq!(rep.presented, Some((1, 1, vec![10, 20, 30, 255])));

    mgr.destroy(s1, i1).unwrap();
    assert_eq!(mgr.destroy(s1, i1), Err(AbiError::InstanceNotFound));
    assert_eq!(mgr.session_instances(s1), 0);
    assert_eq!(mgr.active_instances(), 1);

    let i3 = mgr.spawn(s1, &bytes, 1, 1).unwrap();
    mgr.close_session(s1);
    mgr.close_session(s1);
    assert_eq!(mgr.session_instances(s1), 0);
    assert_eq!(
        mgr.step_frame(s1, i3, 16, 2, Vec::new()),
        Err(AbiError::InstanceNotFound)
    );
    assert_eq!(mgr.active_instances(), 1);
    assert!(mgr.step_frame(s2, i2, 16, 2, Vec::new()).is_ok());

    mgr.stop();
    assert_eq!(mgr.active_instances(), 0);
    assert_eq!(mgr.session_instances(s2), 0);
}

#[test]
fn abi_isolation() {
    use wasos_protocol::SessionId;

    let mut mgr = AbiManager::new();
    let s1 = SessionId(10);
    let s2 = SessionId(20);
    let healthy = minimal_app(false);
    let buggy = minimal_app(true);

    let i1 = mgr.spawn(s1, &healthy, 1, 1).unwrap();
    let i_bad = mgr.spawn(s2, &buggy, 1, 1).unwrap();

    assert_eq!(
        mgr.step_frame(s2, i1, 16, 1, Vec::new()),
        Err(AbiError::WrongOwner)
    );
    assert_eq!(mgr.destroy(s2, i1), Err(AbiError::WrongOwner));

    assert_eq!(
        mgr.step_frame(s2, i_bad, 16, 1, Vec::new()),
        Err(AbiError::ExecutionFailed)
    );
    let ok = mgr.step_frame(s1, i1, 16, 2, Vec::new()).unwrap();
    assert_eq!(ok.presented, Some((1, 1, vec![10, 20, 30, 255])));
}

#[test]
fn abi_nav_request_valid() {
    use wasos_protocol::{AbiNavRequest, NavMode, SessionId};

    let guest = compile(
        r#"(module
                (import "wasos_v1" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v1" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "/blog.wasm?post=2")
                (data (i32.const 256) "https://pay.example/checkout.wasm")
                (global $rc (mut i32) (i32.const 0))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (block $done
                        (loop $next
                            (br_if $done (i32.eqz (call $poll (i32.const 0))))
                            (if (i32.eq (i32.load (i32.const 0)) (i32.const 4))
                                (then
                                    (global.set $rc (call $nav (i32.const 128) (i32.const 17) (i32.const 0)))
                                    (i32.store (i32.const 64) (global.get $rc))
                                )
                            )
                            (if (i32.eq (i32.load (i32.const 0)) (i32.const 1))
                                (then
                                    (global.set $rc (call $nav (i32.const 256) (i32.const 33) (i32.const 1)))
                                    (i32.store (i32.const 64) (global.get $rc))
                                )
                            )
                            (br $next)
                        )
                    )
                )
            )"#,
    );

    let mut mgr = AbiManager::new();
    let sid = SessionId(1);
    let id = mgr.spawn(sid, &guest, 32, 32).unwrap();

    let rep1 = mgr
        .step_frame(
            sid,
            id,
            16,
            1,
            vec![AbiEvent {
                kind: AbiEventKind::MouseDown,
                a: 10,
                b: 10,
                c: 0,
            }],
        )
        .unwrap();
    assert_eq!(
        rep1.nav_request,
        Some(AbiNavRequest::parse("/blog.wasm?post=2", NavMode::Push).unwrap())
    );

    let rep2 = mgr
        .step_frame(
            sid,
            id,
            16,
            2,
            vec![AbiEvent {
                kind: AbiEventKind::KeyDown,
                a: 13,
                b: 0,
                c: 0,
            }],
        )
        .unwrap();
    assert_eq!(
        rep2.nav_request,
        Some(AbiNavRequest::parse("https://pay.example/checkout.wasm", NavMode::Replace).unwrap())
    );
}

#[test]
fn abi_nav_request_attack() {
    use wasos_protocol::SessionId;

    let silent_redirect = compile(
        r#"(module
                (import "wasos_v1" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "/evil.wasm")
                (func (export "wasos_init") (param i32 i32)
                    (drop (call $nav (i32.const 128) (i32.const 10) (i32.const 0)))
                )
                (func (export "wasos_frame") (param i32)
                    (drop (call $nav (i32.const 128) (i32.const 10) (i32.const 0)))
                )
            )"#,
    );

    let mut mgr = AbiManager::new();
    let sid = SessionId(2);
    let id = mgr.spawn(sid, &silent_redirect, 32, 32).unwrap();
    // Ni sin eventos, ni con MouseMove, ni con Wheel debe conceder navegación.
    for events in [
        Vec::new(),
        vec![AbiEvent {
            kind: AbiEventKind::MouseMove,
            a: 5,
            b: 5,
            c: 0,
        }],
        vec![AbiEvent {
            kind: AbiEventKind::Wheel,
            a: (-3i32) as u32,
            b: 0,
            c: 0,
        }],
    ] {
        let rep = mgr.step_frame(sid, id, 16, 1, events).unwrap();
        assert_eq!(rep.nav_request, None);
    }

    // Doble disparo con un solo clic, esquema http:// y puntero OOB.
    let bad_target = compile(
        r#"(module
                (import "wasos_v1" "input_poll" (func $poll (param i32) (result i32)))
                (import "wasos_v1" "nav_request" (func $nav (param i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 128) "http://evil.com/a.wasm")
                (data (i32.const 200) "/ok.wasm")
                (data (i32.const 240) "/second.wasm")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)
                    (if (i32.eq (call $poll (i32.const 0)) (i32.const 1))
                        (then
                            ;; OOB debe dar < 0 y no consumir navegación válida.
                            (if (i32.ge_s (call $nav (i32.const 999999) (i32.const 8) (i32.const 0)) (i32.const 0))
                                (then (unreachable))
                            )
                            ;; http:// prohibido debe dar < 0.
                            (if (i32.ge_s (call $nav (i32.const 128) (i32.const 22) (i32.const 0)) (i32.const 0))
                                (then (unreachable))
                            )
                            ;; Primera válida consume activación (devuelve 0 / AbiStatus::Ok).
                            (if (i32.ne (call $nav (i32.const 200) (i32.const 8) (i32.const 0)) (i32.const 0))
                                (then (unreachable))
                            )
                            ;; Segunda en el mismo clic debe rechazarse (< 0).
                            (if (i32.ge_s (call $nav (i32.const 240) (i32.const 12) (i32.const 0)) (i32.const 0))
                                (then (unreachable))
                            )
                        )
                    )
                )
            )"#,
    );
    let id2 = mgr.spawn(sid, &bad_target, 32, 32).unwrap();
    let rep = mgr
        .step_frame(
            sid,
            id2,
            16,
            2,
            vec![AbiEvent {
                kind: AbiEventKind::MouseDown,
                a: 1,
                b: 1,
                c: 0,
            }],
        )
        .unwrap();
    assert_eq!(
        rep.nav_request,
        Some(
            wasos_protocol::AbiNavRequest::parse("/ok.wasm", wasos_protocol::NavMode::Push)
                .unwrap()
        )
    );
}

struct FakeResourceBridge {
    info: wasos_protocol::AbiResourceInfo,
    polls_until_ready: usize,
    corrupt: bool,
    next_req: u64,
    cancelled: Vec<ReadRequestId>,
    active: Option<(ReadRequestId, usize)>,
}

impl FakeResourceBridge {
    fn new(size: u64, polls_until_ready: usize, corrupt: bool) -> Self {
        Self {
            info: wasos_protocol::AbiResourceInfo {
                id: ResourceId(7),
                size,
            },
            polls_until_ready,
            corrupt,
            next_req: 1,
            cancelled: Vec::new(),
            active: None,
        }
    }
}

impl ResourceBridge for FakeResourceBridge {
    fn resource_info(
        &self,
        _session: SessionId,
        index: usize,
    ) -> Result<Option<wasos_protocol::AbiResourceInfo>, BlockError> {
        Ok((index == 0).then_some(self.info))
    }

    fn start_read(
        &mut self,
        _session: SessionId,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError> {
        if resource != self.info.id || range.end >= self.info.size {
            return Err(BlockError::InvalidRange);
        }
        let req = ReadRequestId(self.next_req);
        self.next_req += 1;
        self.active = Some((req, range.len() as usize));
        Ok(req)
    }

    fn poll_read(
        &mut self,
        _session: SessionId,
        request: ReadRequestId,
        max_len: usize,
    ) -> Result<ReadPoll, BlockError> {
        let Some((active_req, len)) = self.active else {
            return Err(BlockError::NotFound);
        };
        if active_req != request {
            return Err(BlockError::NotFound);
        }
        if max_len < len {
            return Err(BlockError::SizeMismatch);
        }
        if self.polls_until_ready > 0 {
            self.polls_until_ready -= 1;
            return Ok(ReadPoll::Pending);
        }
        self.active = None;
        if self.corrupt {
            return Err(BlockError::HashMismatch);
        }
        Ok(ReadPoll::Ready(vec![0x5A; len]))
    }

    fn cancel_read(
        &mut self,
        _session: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError> {
        self.cancelled.push(request);
        if self.active.is_some_and(|(r, _)| r == request) {
            self.active = None;
            return Ok(true);
        }
        Ok(false)
    }
}

#[test]
fn abi_resource_valid() {
    let guest = compile(
        r#"(module
                (import "wasos_v1" "io_submit" (func $submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $poll (param i32 i32) (result i32)))
                (import "wasos_v1" "io_cancel" (func $cancel (param i64) (result i32)))
                (import "wasos_v1" "log" (func $log (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 256) "pend")
                (data (i32.const 264) "done")
                (data (i32.const 272) "gone")
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param $step i32)
                    (local $n i32)
                    (if (i32.eq (local.get $step) (i32.const 0))
                        (then
                            ;; SqEntry ResourceInfo (op=10, req_id=1, out_ptr=0, out_cap=16)
                            (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
                            (i64.store (i32.const 1024) (i64.const 1))
                            (i32.store16 (i32.const 1032) (i32.const 10))
                            (i32.store (i32.const 1080) (i32.const 0))
                            (i32.store (i32.const 1084) (i32.const 16))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const 0))
                                (then (unreachable)))
                            (if (i64.ne (i64.load (i32.const 1168)) (i64.const 1))
                                (then (unreachable)))
                            ;; SqEntry ResourceRead (op=11, req_id=2, handle=res_id, offset=0, arg0=8, out_ptr=64, out_cap=8)
                            (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
                            (i64.store (i32.const 1024) (i64.const 2))
                            (i32.store16 (i32.const 1032) (i32.const 11))
                            (i64.store (i32.const 1040) (i64.load (i32.const 0)))
                            (i64.store (i32.const 1056) (i64.const 8))
                            (i32.store (i32.const 1080) (i32.const 64))
                            (i32.store (i32.const 1084) (i32.const 8))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))))
                    (local.set $n (call $poll (i32.const 1152) (i32.const 1)))
                    (if (i32.eq (local.get $step) (i32.const 3))
                        (then
                            (if (i32.ne (local.get $n) (i32.const 0))
                                (then (unreachable)))
                            ;; Entrega única: la operación ya completada no está en vuelo (-3 NotFound).
                            (if (i32.ne (call $cancel (i64.const 2)) (i32.const -3))
                                (then (unreachable)))
                            (drop (call $log (i32.const 272) (i32.const 4)))
                            (return)))
                    (if (i32.eq (local.get $n) (i32.const 0))
                        (then (drop (call $log (i32.const 256) (i32.const 4)))))
                    (if (i32.eq (local.get $n) (i32.const 1))
                        (then
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const 0))
                                (then (unreachable)))
                            (if (i64.ne (i64.load (i32.const 1168)) (i64.const 8))
                                (then (unreachable)))
                            (if (i32.ne (i32.load8_u (i32.const 64)) (i32.const 0x5A))
                                (then (unreachable)))
                            (drop (call $log (i32.const 264) (i32.const 4))))))
            )"#,
    );

    let mut mgr = AbiManager::new();
    let sid = SessionId(1);
    let mut bridge = FakeResourceBridge::new(64, 2, false);
    let id = mgr
        .spawn_with_bridges(sid, &guest, 16, 16, None, Some(&mut bridge))
        .unwrap();

    assert_eq!(
        mgr.step_frame_with_bridges(sid, id, 0, 1, Vec::new(), None, Some(&mut bridge))
            .unwrap()
            .logs,
        vec!["pend"]
    );
    assert_eq!(
        mgr.step_frame_with_bridges(sid, id, 1, 2, Vec::new(), None, Some(&mut bridge))
            .unwrap()
            .logs,
        vec!["pend"]
    );
    assert_eq!(
        mgr.step_frame_with_bridges(sid, id, 2, 3, Vec::new(), None, Some(&mut bridge))
            .unwrap()
            .logs,
        vec!["done"]
    );
    // Entrega única: un cuarto poll devuelve 0 y io_cancel(2) devuelve NotFound (-3).
    assert_eq!(
        mgr.step_frame_with_bridges(sid, id, 3, 4, Vec::new(), None, Some(&mut bridge))
            .unwrap()
            .logs,
        vec!["gone"]
    );
    mgr.destroy_with_bridges(sid, id, None, Some(&mut bridge))
        .unwrap();
    assert!(bridge.cancelled.is_empty());
}

#[test]
fn abi_resource_attack() {
    let bad_sigs = [
        r#"(module (import "wasos_v1" "io_submit" (func (param i64 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v1" "io_poll" (func (param i32 i64) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v1" "io_cancel" (func (param i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
        r#"(module (import "wasos_v1" "handle_close" (func (param i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32)))"#,
    ];
    for src in bad_sigs {
        assert_eq!(
            ValidatedAbiModule::parse(&compile(src)).unwrap_err(),
            AbiError::ForbiddenImport
        );
    }

    // Ausencia de bridge -> -8 (Unavailable), OOB -> -10 (MemoryFault),
    // out_cap insuficiente en ResourceInfo -> -4 (QuotaExceeded), corrupción -> -1 (InvalidArg) sin tocar 0xA5.
    let guest = compile(
        r#"(module
                (import "wasos_v1" "io_submit" (func $submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $poll (param i32 i32) (result i32)))
                (import "wasos_v1" "io_cancel" (func $cancel (param i64) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 64) "\A5\A5\A5\A5\A5\A5\A5\A5")
                (func $prep_info (param $req i64) (param $out_ptr i32) (param $out_cap i32)
                    (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 1024) (local.get $req))
                    (i32.store16 (i32.const 1032) (i32.const 10))
                    (i32.store (i32.const 1080) (local.get $out_ptr))
                    (i32.store (i32.const 1084) (local.get $out_cap)))
                (func $prep_read (param $req i64) (param $h i64) (param $out_ptr i32) (param $out_cap i32)
                    (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 1024) (local.get $req))
                    (i32.store16 (i32.const 1032) (i32.const 11))
                    (i64.store (i32.const 1040) (local.get $h))
                    (i64.store (i32.const 1056) (i64.const 8))
                    (i32.store (i32.const 1080) (local.get $out_ptr))
                    (i32.store (i32.const 1084) (local.get $out_cap)))
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param $mode i32)
                    (if (i32.eq (local.get $mode) (i32.const 0))
                        (then
                            (call $prep_info (i64.const 1) (i32.const 0) (i32.const 16))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const -8))
                                (then (unreachable)))
                            (call $prep_read (i64.const 2) (i64.const 1) (i32.const 64) (i32.const 4))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const -8))
                                (then (unreachable)))
                            (if (i32.ne (call $cancel (i64.const 1)) (i32.const -3))
                                (then (unreachable)))))
                    (if (i32.eq (local.get $mode) (i32.const 1))
                        (then
                            (call $prep_info (i64.const 3) (i32.const 65530) (i32.const 16))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const -10))
                                (then (unreachable)))
                            (call $prep_info (i64.const 4) (i32.const 0) (i32.const 4))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const -4))
                                (then (unreachable)))
                            (call $prep_info (i64.const 5) (i32.const 0) (i32.const 16))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const 0))
                                (then (unreachable)))
                            ;; out_cap insuficiente -> -1 (InvalidArg)
                            (call $prep_read (i64.const 6) (i64.load (i32.const 0)) (i32.const 64) (i32.const 4))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const -1))
                                (then (unreachable)))
                            ;; Corrupción -> -1 (InvalidArg) sin tocar 0xA5
                            (call $prep_read (i64.const 7) (i64.load (i32.const 0)) (i32.const 64) (i32.const 8))
                            (if (i32.ne (call $submit (i32.const 1024) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (call $poll (i32.const 1152) (i32.const 1)) (i32.const 1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load (i32.const 1160)) (i32.const -1))
                                (then (unreachable)))
                            (if (i32.ne (i32.load8_u (i32.const 64)) (i32.const 0xA5))
                                (then (unreachable)))))
                    (if (i32.eq (local.get $mode) (i32.const 2))
                        (then
                            (call $prep_info (i64.const 8) (i32.const 0) (i32.const 16))
                            (drop (call $submit (i32.const 1024) (i32.const 1)))
                            (drop (call $poll (i32.const 1152) (i32.const 1)))
                            (call $prep_read (i64.const 9) (i64.load (i32.const 0)) (i32.const 64) (i32.const 8))
                            (drop (call $submit (i32.const 1024) (i32.const 1))))))
            )"#,
    );
    let mut mgr = AbiManager::new();
    let sid = SessionId(2);
    let id = mgr.spawn(sid, &guest, 16, 16).unwrap();
    mgr.step_frame(sid, id, 0, 1, Vec::new()).unwrap();

    let mut corrupt_bridge = FakeResourceBridge::new(64, 0, true);
    mgr.step_frame_with_bridges(sid, id, 1, 2, Vec::new(), None, Some(&mut corrupt_bridge))
        .unwrap();

    // destroy_with_bridges cancela lectura pendiente.
    let mut pending_bridge = FakeResourceBridge::new(64, 5, false);
    mgr.step_frame_with_bridges(sid, id, 2, 3, Vec::new(), None, Some(&mut pending_bridge))
        .unwrap();
    assert!(pending_bridge.cancelled.is_empty());
    mgr.destroy_with_bridges(sid, id, None, Some(&mut pending_bridge))
        .unwrap();
    assert_eq!(pending_bridge.cancelled, vec![ReadRequestId(1)]);

    // Trap en wasos_init cancela lectura recién iniciada.
    let init_trap = compile(
        r#"(module
                (import "wasos_v1" "io_submit" (func $submit (param i32 i32) (result i32)))
                (import "wasos_v1" "io_poll" (func $poll (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32)
                    (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 1024) (i64.const 1))
                    (i32.store16 (i32.const 1032) (i32.const 10))
                    (i32.store (i32.const 1080) (i32.const 0))
                    (i32.store (i32.const 1084) (i32.const 16))
                    (drop (call $submit (i32.const 1024) (i32.const 1)))
                    (drop (call $poll (i32.const 1152) (i32.const 1)))
                    (memory.fill (i32.const 1024) (i32.const 0) (i32.const 64))
                    (i64.store (i32.const 1024) (i64.const 2))
                    (i32.store16 (i32.const 1032) (i32.const 11))
                    (i64.store (i32.const 1040) (i64.load (i32.const 0)))
                    (i64.store (i32.const 1056) (i64.const 8))
                    (i32.store (i32.const 1080) (i32.const 64))
                    (i32.store (i32.const 1084) (i32.const 8))
                    (drop (call $submit (i32.const 1024) (i32.const 1)))
                    (unreachable))
                (func (export "wasos_frame") (param i32)))"#,
    );
    let mut trap_bridge = FakeResourceBridge::new(64, 5, false);
    assert_eq!(
        mgr.spawn_with_bridges(sid, &init_trap, 16, 16, None, Some(&mut trap_bridge)),
        Err(AbiError::ExecutionFailed)
    );
    assert_eq!(trap_bridge.cancelled, vec![ReadRequestId(1)]);
}

#[test]
fn abi_diagnose_reports_specific_errors() {
    let limits = AbiLimits::default();
    let valid = compile(
        r#"(module
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)))"#,
    );
    assert_eq!(crate::diagnose_abi_module(&valid, &limits), Ok(()));

    let bad_init = compile(
        r#"(module
            (memory (export "memory") 1)
            (func (export "wasos_init"))
            (func (export "wasos_frame") (param i32)))"#,
    );
    let err_init = crate::diagnose_abi_module(&bad_init, &limits).unwrap_err();
    assert!(err_init.contains("wasos_init"), "got: {err_init}");
    assert!(err_init.contains("(I32, I32)"), "got: {err_init}");

    let forbidden = compile(
        r#"(module
            (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)))"#,
    );
    let err_imp = crate::diagnose_abi_module(&forbidden, &limits).unwrap_err();
    assert!(
        err_imp.contains("wasi_snapshot_preview1.fd_write"),
        "got: {err_imp}"
    );
}

#[test]
fn gpu_batch_is_compute_only_distinguishes_compute_and_render() {
    use super::v1::gpu_media::batch_is_compute_only;
    use wasos_protocol::{GpuCommand, GpuHandle, encode_gpu_commands};

    let compute_only = encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(GpuHandle(1)),
        GpuCommand::SetBindGroup {
            group: 0,
            bind_group: GpuHandle(2),
        },
        GpuCommand::DispatchWorkgroups { x: 2, y: 1, z: 1 },
        GpuCommand::EndComputePass,
    ]);
    assert!(batch_is_compute_only(&compute_only));

    let mixed = encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(GpuHandle(1)),
        GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 },
        GpuCommand::EndComputePass,
        GpuCommand::Clear {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
    ]);
    assert!(!batch_is_compute_only(&mixed));

    let render_only = encode_gpu_commands(&[GpuCommand::Clear {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    }]);
    assert!(!batch_is_compute_only(&render_only));

    let unclosed = encode_gpu_commands(&[
        GpuCommand::BeginComputePass,
        GpuCommand::SetComputePipeline(GpuHandle(1)),
    ]);
    assert!(!batch_is_compute_only(&unclosed));

    let outside = encode_gpu_commands(&[GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 }]);
    assert!(!batch_is_compute_only(&outside));

    assert!(!batch_is_compute_only(&[]));
    assert!(!batch_is_compute_only(&[0x82, 0, 0]));
    // Truncated SetComputePipeline payload inside compute pass.
    assert!(!batch_is_compute_only(&[0x82, 3, 0, 13, 14, 1]));
}

#[test]
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn random_get_unavailable() {
    let mut manager = AbiManager::default();
    let bytes = compile(
        r#"(module
        (import "wasos_v1" "random_get" (func $rand (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param i32)
            (if (i32.ne (call $rand (i32.const 0) (i32.const 8)) (i32.const -8)) (then unreachable))))"#,
    );
    let id = manager.spawn(SessionId(1), &bytes, 1, 1).unwrap();
    manager.step_frame(SessionId(1), id, 16, 0, vec![]).unwrap();
    manager.destroy(SessionId(1), id).unwrap();
}
#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn random_get_fills_buffer_with_wasi_lite_disabled() {
    let mut manager = AbiManager::default();
    assert!(!manager.limits().wasi_lite_enabled());
    let bytes = compile(
        r#"(module
            (import "wasos_v1" "random_get" (func $rand (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (local $r1 i32)
                (local $r2 i32)
                (local $r0 i32)
                (local $i i32)
                (local $same i32)
                (local.set $r0 (call $rand (i32.const 0) (i32.const 0)))
                (if (i32.ne (local.get $r0) (i32.const 0)) (then (unreachable)))
                (local.set $r1 (call $rand (i32.const 0) (i32.const 32)))
                (if (i32.ne (local.get $r1) (i32.const 32)) (then (unreachable)))
                (local.set $r2 (call $rand (i32.const 64) (i32.const 32)))
                (if (i32.ne (local.get $r2) (i32.const 32)) (then (unreachable)))
                (local.set $same (i32.const 1))
                (loop $cmp
                    (if (i32.ne
                        (i32.load8_u (local.get $i))
                        (i32.load8_u (i32.add (local.get $i) (i32.const 64))))
                        (then (local.set $same (i32.const 0))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br_if $cmp (i32.lt_u (local.get $i) (i32.const 32))))
                (if (local.get $same) (then (unreachable)))))"#,
    );
    let id = manager.spawn(SessionId(1), &bytes, 1, 1).unwrap();
    let res = manager.step_frame(SessionId(1), id, 16, 0, vec![]);
    assert!(res.is_ok(), "random_get failed: {res:?}");
    manager.destroy(SessionId(1), id).unwrap();
}

#[test]
fn random_get_rejects_oversize_negative_and_oob() {
    let mut manager = AbiManager::default();
    let bytes = compile(
        r#"(module
            (import "wasos_v1" "random_get" (func $rand (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (if (i32.ne (call $rand (i32.const 0) (i32.const 65537)) (i32.const -4)) (then (unreachable)))
                (if (i32.ne (call $rand (i32.const 0) (i32.const -1)) (i32.const -1)) (then (unreachable)))
                (if (i32.ne (call $rand (i32.const -1) (i32.const 8)) (i32.const -10)) (then (unreachable)))
                (if (i32.ne (call $rand (i32.const 65530) (i32.const 16)) (i32.const -10)) (then (unreachable)))
                (if (i32.ne (call $rand (i32.const 2147483647) (i32.const 16)) (i32.const -10)) (then (unreachable)))))"#,
    );
    let id = manager.spawn(SessionId(1), &bytes, 1, 1).unwrap();
    let res = manager.step_frame(SessionId(1), id, 16, 0, vec![]);
    assert!(res.is_ok(), "random_get adversarial checks failed: {res:?}");
    manager.destroy(SessionId(1), id).unwrap();

    let bad_sig = compile(
        r#"(module
            (import "wasos_v1" "random_get" (func (param i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)))"#,
    );
    let err = crate::diagnose_abi_module(&bad_sig, &AbiLimits::default()).unwrap_err();
    assert!(err.contains("random_get"), "got: {err}");
}
