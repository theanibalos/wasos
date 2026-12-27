use super::*;
use wasos_protocol::SessionId;
use wasos_worker::ProcessAbiManager;

#[test]
fn child_namespace_isolation() {
    supervised("m32_lx02::child_namespace_isolation", || {
        assert!(live_children().is_empty());
        let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"]);
        let s = SessionId(72);
        let id = mgr.spawn(s, &interactive_wasm(), 4, 4).unwrap();
        let pid = mgr.child_pid(s, id).unwrap();

        for ns in ["user", "net", "mnt", "pid"] {
            let parent_ns = fs::read_link(format!("/proc/self/ns/{ns}")).unwrap();
            let child_ns = fs::read_link(format!("/proc/{pid}/ns/{ns}")).unwrap();
            assert_ne!(
                parent_ns, child_ns,
                "namespace {ns} no aislado: padre={parent_ns:?}, hijo={child_ns:?}"
            );
        }

        let rep = mgr.step_frame(s, id, 16, 100, vec![]).unwrap();
        let (w, h, rgba) = rep.presented.expect("debe renderizar dentro de namespaces");
        assert_eq!((w, h), (4, 4));
        assert_eq!(rgba.len(), 64);

        mgr.destroy(s, id).unwrap();
        assert!(live_children().is_empty());
    });
}

#[test]
fn child_namespace_denied_attack() {
    supervised("m32_lx02::child_namespace_denied_attack", || {
        assert!(live_children().is_empty());
        let mut mgr = ProcessAbiManager::new(env!("CARGO_BIN_EXE_wasos-app"), ["--abi-child"])
            .force_namespace_denied_for_test();
        assert_eq!(
            mgr.spawn(SessionId(73), &interactive_wasm(), 4, 4),
            Err(AbiError::Unavailable)
        );
        assert_eq!(mgr.active_instances(), 0);
        assert!(live_children().is_empty());
    });
}
