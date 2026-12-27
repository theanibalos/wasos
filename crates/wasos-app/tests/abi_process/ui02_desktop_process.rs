use super::*;

#[test]
fn desktop_process_default() {
    supervised("ui02_desktop_process::desktop_process_default", || {
        let host = wasos_app::boot_desktop().unwrap();
        assert!(
            host.provider_ids().contains(&20),
            "escritorio debe usar proveedor 20 por defecto: {:?}",
            host.provider_ids()
        );
        assert!(
            !host.provider_ids().contains(&15),
            "no debe cargar proveedor local 15 por defecto"
        );

        let origin = VerifiedOrigin::https("same.wasos.example", None).unwrap();
        let tab_a = host.open_tab(origin.clone()).unwrap();
        let s_a = host.tab_session(tab_a).unwrap();
        let surf_a = host
            .create_tab_surface(tab_a, Rect::new(0, 56, 160, 100).unwrap())
            .unwrap();
        let tab_b = host.open_tab(origin.clone()).unwrap();
        let s_b = host.tab_session(tab_b).unwrap();
        let surf_b = host
            .create_tab_surface(tab_b, Rect::new(0, 56, 160, 100).unwrap())
            .unwrap();

        let index_wasm = include_bytes!("../../../../www/index.wasm");
        let inst_a = host.spawn_abi_app(s_a, index_wasm, 160, 100).unwrap();
        let inst_b = host.spawn_abi_app(s_b, index_wasm, 160, 100).unwrap();
        let pid_a = host.abi_child_pid(s_a, inst_a).unwrap().unwrap();
        let pid_b = host.abi_child_pid(s_b, inst_b).unwrap().unwrap();
        assert_ne!(pid_a, std::process::id());
        assert_ne!(pid_b, std::process::id());
        assert_ne!(
            pid_a, pid_b,
            "dos pestañas con el mismo origen deben tener PIDs distintos"
        );

        // Presentar frame en ambas pestañas con www/index.wasm.
        let rep_a = host
            .step_interactive_session(s_a, inst_a, surf_a, 16, 100)
            .unwrap();
        assert!(rep_a.presented.is_some());
        let rep_b = host
            .step_interactive_session(s_b, inst_b, surf_b, 16, 116)
            .unwrap();
        assert!(rep_b.presented.is_some());

        // Cambiar de app en la misma pestaña produce un nuevo PID.
        host.destroy_abi_app(s_a, inst_a).unwrap();
        wait_no_pid(pid_a);
        let inst_a2 = host
            .spawn_abi_app(s_a, &interactive_wasm(), 160, 100)
            .unwrap();
        let pid_a2 = host.abi_child_pid(s_a, inst_a2).unwrap().unwrap();
        assert_ne!(pid_a2, pid_a);
        assert_ne!(pid_a2, pid_b);

        host.close_tab(tab_a).unwrap();
        host.close_tab(tab_b).unwrap();
        host.shutdown();
        assert!(live_children().is_empty());
    });
}

#[test]
fn desktop_child_failure_no_fallback() {
    supervised(
        "ui02_desktop_process::desktop_child_failure_no_fallback",
        || {
            let host = wasos_app::boot_desktop().unwrap();
            assert!(host.provider_ids().contains(&20));
            assert!(!host.provider_ids().contains(&15));

            let origin = VerifiedOrigin::https("fail.wasos.example", None).unwrap();
            let tab_a = host.open_tab(origin.clone()).unwrap();
            let s_a = host.tab_session(tab_a).unwrap();
            let surf_a = host
                .create_tab_surface(tab_a, Rect::new(0, 56, 160, 100).unwrap())
                .unwrap();
            let inst_a = host
                .spawn_abi_app(s_a, include_bytes!("../../../../www/index.wasm"), 160, 100)
                .unwrap();
            let pid_a = host.abi_child_pid(s_a, inst_a).unwrap().unwrap();

            let tab_b = host.open_tab(origin).unwrap();
            let s_b = host.tab_session(tab_b).unwrap();
            let surf_b = host
                .create_tab_surface(tab_b, Rect::new(0, 56, 160, 100).unwrap())
                .unwrap();
            let inst_b = host.spawn_abi_app(s_b, &interactive_wasm(), 4, 4).unwrap();

            // Crash abrupto en A -> error aislado, cero fallback a 15, B operativa.
            assert!(
                Command::new("kill")
                    .args(["-KILL", &pid_a.to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            let mut slot_a = Some(inst_a);
            assert_eq!(
                host.step_tab_frame_isolated(s_a, &mut slot_a, surf_a, 16, 100, &[]),
                Err(AbiError::ExecutionFailed)
            );
            assert!(slot_a.is_none());
            wait_no_pid(pid_a);

            assert!(host.provider_ids().contains(&20));
            assert!(!host.provider_ids().contains(&15));
            assert!(
                host.step_interactive_session(s_b, inst_b, surf_b, 16, 116)
                    .is_ok()
            );

            // Fallo de arranque de módulo inválido no hace fallback local.
            assert_eq!(
                host.spawn_abi_app(s_a, b"not-wasm", 4, 4),
                Err(AbiError::InvalidModule)
            );
            assert!(host.provider_ids().contains(&20));
            assert!(!host.provider_ids().contains(&15));

            host.shutdown();
            assert!(live_children().is_empty());
        },
    );
}
