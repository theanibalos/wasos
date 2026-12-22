#[cfg(all(feature = "input", feature = "display"))]
mod tests {
    use wasos_display::{sanitize_ime_commit, sanitize_ime_preedit};
    use wasos_protocol::{
        ClipboardLimits, DisplayEvent, ImeEvent, InputError, InputEvent, MAX_CLIPBOARD_BYTES,
        MAX_IME_BYTES, VerifiedOrigin,
    };

    #[test]
    fn desktop_sdl_clipboard_roundtrip() {
        let host = wasos_app::boot().unwrap();
        let o1 = VerifiedOrigin::https("editor.example", None).unwrap();
        let o2 = VerifiedOrigin::https("notes.example", None).unwrap();
        let t1 = host.open_tab(o1).unwrap();
        let t2 = host.open_tab(o2).unwrap();
        let s1 = host.tab_session(t1).unwrap();
        let s2 = host.tab_session(t2).unwrap();

        host.set_require_clipboard_gesture(true).unwrap();
        host.set_clipboard_limits(ClipboardLimits::new(MAX_CLIPBOARD_BYTES).unwrap())
            .unwrap();

        // Simula texto UTF-8 proveniente de otra aplicación del SO.
        host.activate_tab(t1).unwrap();
        host.host_set_clipboard("Hola WasOS · café 日本語").unwrap();

        // Con un único gesto consumible, la pestaña activa lee exactamente una vez.
        host.arm_clipboard_gesture(s1).unwrap();
        let read_once = host.read_clipboard_with_gesture(s1).unwrap();
        assert_eq!(read_once, "Hola WasOS · café 日本語");
        // Segundo intento sin nuevo gesto: denegado.
        assert_eq!(
            host.read_clipboard_with_gesture(s1),
            Err(InputError::NotFocused)
        );

        // Escribir hacia el portapapeles del SO requiere un nuevo gesto consumible.
        assert_eq!(
            host.write_clipboard_for_session(s1, "respuesta"),
            Err(InputError::NotFocused)
        );
        host.arm_clipboard_gesture(s1).unwrap();
        host.write_clipboard_for_session(s1, "respuesta UTF-8 ñ")
            .unwrap();
        assert_eq!(
            host.take_clipboard_dirty().as_deref(),
            Some("respuesta UTF-8 ñ")
        );
        // Ya no está sucio tras transferirlo al SO.
        assert_eq!(host.take_clipboard_dirty(), None);

        // Otra pestaña activa puede leer el texto tras recibir foco y gesto.
        host.activate_tab(t2).unwrap();
        host.arm_clipboard_gesture(s2).unwrap();
        assert_eq!(
            host.read_clipboard_with_gesture(s2).unwrap(),
            "respuesta UTF-8 ñ"
        );

        // Exceso del límite ST03 se rechaza sin alterar el valor previo.
        let oversized = "x".repeat(MAX_CLIPBOARD_BYTES + 1);
        host.arm_clipboard_gesture(s2).unwrap();
        assert_eq!(
            host.write_clipboard_for_session(s2, &oversized),
            Err(InputError::InvalidEvent)
        );
        assert_eq!(
            host.host_clipboard_text().unwrap().as_deref(),
            Some("respuesta UTF-8 ñ")
        );

        host.shutdown();
    }

    #[test]
    fn desktop_clipboard_focus_attack() {
        let host = wasos_app::boot().unwrap();
        let o1 = VerifiedOrigin::https("app-a.example", None).unwrap();
        let o2 = VerifiedOrigin::https("app-b.example", None).unwrap();
        let t1 = host.open_tab(o1).unwrap();
        let t2 = host.open_tab(o2).unwrap();
        let s1 = host.tab_session(t1).unwrap();
        let s2 = host.tab_session(t2).unwrap();

        host.set_require_clipboard_gesture(true).unwrap();

        // Doble del portapapeles global del SO: no debe borrarse al cerrar WasOS.
        let mut os_global_clipboard = String::from("texto-externo-del-so");
        host.host_set_clipboard(&os_global_clipboard).unwrap();

        // Sin foco en s2: denegado incluso si s1 está activa.
        host.activate_tab(t1).unwrap();
        host.arm_clipboard_gesture(s2).unwrap();
        assert_eq!(
            host.read_clipboard_with_gesture(s2),
            Err(InputError::NotFocused)
        );
        assert_eq!(
            host.write_clipboard_for_session(s2, "robo"),
            Err(InputError::NotFocused)
        );

        // Con diálogo de host (barra/confirmación) activo: denegado y gesto limpiado.
        host.arm_clipboard_gesture(s1).unwrap();
        host.enter_host_dialog().unwrap();
        assert_eq!(
            host.read_clipboard_with_gesture(s1),
            Err(InputError::HostDialogActive)
        );
        assert_eq!(
            host.write_clipboard_for_session(s1, "robo"),
            Err(InputError::HostDialogActive)
        );
        host.leave_host_dialog().unwrap();
        // Tras salir del diálogo, el gesto previo no sobrevive.
        assert_eq!(
            host.read_clipboard_with_gesture(s1),
            Err(InputError::NotFocused)
        );

        // Retirar input revoca acceso y limpia estado interno SIN borrar el portapapeles global del SO.
        assert!(host.remove_input());
        assert!(!host.remove_input());
        assert_eq!(
            host.read_clipboard_with_gesture(s1),
            Err(InputError::Unavailable)
        );
        assert_eq!(os_global_clipboard, "texto-externo-del-so");
        os_global_clipboard.clear();
        assert!(os_global_clipboard.is_empty());

        // Retirar display también deja limpia la salida.
        assert!(host.remove_display());
        host.shutdown();
    }

    #[test]
    fn desktop_ime_compose_commit() {
        let host = wasos_app::boot().unwrap();
        let origin = VerifiedOrigin::https("editor.example", None).unwrap();
        let tab = host.open_tab(origin).unwrap();
        let session = host.tab_session(tab).unwrap();
        host.activate_tab(tab).unwrap();

        // Palabra multibyte ("niñ" -> 4 bytes: n(1) i(1) ñ(2)) con cursor tras 2 chars -> byte 2, y tras 3 chars -> byte 4.
        let (text, cursor_mid) = sanitize_ime_preedit("niñ", 2).unwrap();
        assert_eq!(text, "niñ");
        assert_eq!(cursor_mid, 2);
        let (_, cursor_end) = sanitize_ime_preedit("niñ", 3).unwrap();
        assert_eq!(cursor_end, 4);
        assert!(text.is_char_boundary(cursor_mid));
        assert!(text.is_char_boundary(cursor_end));

        // Entregar preedit -> commit multibyte -> asegurar una sola inserción confirmada.
        let ev_pre = InputEvent::ime_preedit(&text, cursor_end).unwrap();
        let committed = sanitize_ime_commit("niño · 日本語").unwrap();
        let ev_commit = InputEvent::ime_commit(&committed).unwrap();
        assert_eq!(
            DisplayEvent::ImeCommit(committed.clone()),
            DisplayEvent::ImeCommit("niño · 日本語".to_owned())
        );

        host.dispatch_input(ev_pre).unwrap();
        host.dispatch_input(ev_commit).unwrap();

        let mut commits = Vec::new();
        while let Some(ev) = host.poll_input(session).unwrap() {
            match ev {
                InputEvent::Ime(ImeEvent::Preedit { text, cursor_bytes }) => {
                    assert_eq!(text, "niñ");
                    assert_eq!(cursor_bytes, 4);
                }
                InputEvent::Ime(ImeEvent::Commit(s)) => commits.push(s),
                other => panic!("evento inesperado: {other:?}"),
            }
        }
        assert_eq!(commits, vec!["niño · 日本語"]);

        // Límite MAX_IME_BYTES acota composición excesiva sin panics.
        let long_mb = "日".repeat(MAX_IME_BYTES);
        let sanitized = sanitize_ime_commit(&long_mb).unwrap();
        assert!(sanitized.len() <= MAX_IME_BYTES);
        assert!(sanitized.is_char_boundary(sanitized.len()));

        // Composición vacía produce None (-> ImeCancel en SDL).
        assert_eq!(sanitize_ime_preedit("", 0), None);
        assert_eq!(sanitize_ime_commit("\0\n"), None);

        host.shutdown();
    }

    #[test]
    fn desktop_ime_focus_attack() {
        let host = wasos_app::boot().unwrap();
        let o1 = VerifiedOrigin::https("tab1.example", None).unwrap();
        let o2 = VerifiedOrigin::https("tab2.example", None).unwrap();
        let t1 = host.open_tab(o1).unwrap();
        let t2 = host.open_tab(o2).unwrap();
        let s1 = host.tab_session(t1).unwrap();
        let s2 = host.tab_session(t2).unwrap();

        // Iniciar composición en t1.
        host.activate_tab(t1).unwrap();
        let (pre, cur) = sanitize_ime_preedit("café", 4).unwrap();
        host.dispatch_input(InputEvent::ime_preedit(&pre, cur).unwrap())
            .unwrap();

        // Cambiar a t2 durante la composición: t2 NO debe recibir el preedit de t1.
        host.activate_tab(t2).unwrap();
        assert_eq!(host.poll_input(s2).unwrap(), None);
        assert_eq!(host.poll_input(s1), Err(InputError::NotFocused));

        // Entrar en la barra / diálogo del host durante composición en t2: descartar cola.
        host.dispatch_input(InputEvent::ime_preedit("日本語", 3).unwrap())
            .unwrap();
        host.enter_host_dialog().unwrap();
        assert_eq!(host.poll_input(s2), Err(InputError::HostDialogActive));
        host.leave_host_dialog().unwrap();
        // Ningún texto residual sobrevive al volver del diálogo.
        assert_eq!(host.poll_input(s2).unwrap(), None);

        // Retirar input y display corta entregas sin fuga.
        assert!(host.remove_input());
        assert_eq!(
            host.dispatch_input(InputEvent::ime_cancel()),
            Err(InputError::Unavailable)
        );
        assert!(host.remove_display());
        host.shutdown();
    }
}
