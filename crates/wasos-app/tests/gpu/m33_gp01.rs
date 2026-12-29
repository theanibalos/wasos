use wasos_display::{
    ViewportRect, compose_cpu_frame, render_chrome_rgba, validate_content_rect,
    validate_content_scissor,
};
use wasos_protocol::{ChromeBarState, ChromeTabBarItem, DisplayError, Rect, VerifiedOrigin};

#[test]
fn desktop_cpu_composition() {
    let host = wasos_app::boot().unwrap();
    #[cfg(feature = "gpu")]
    {
        assert!(host.remove_gpu());
    }
    assert!(!host.has_gpu_backend());

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let session = host.tab_session(tab).unwrap();
    let win_w = 320u32;
    let win_h = 296u32;
    let chrome_h = 56u32;
    let content_w = 320u32;
    let content_h = 240u32;
    let surface = host
        .create_tab_surface(tab, Rect::new(0, chrome_h, content_w, content_h).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    // App Wasm mínima que pinta un cuadro RGBA sólido (0x11, 0xAA, 0xEE, 0xFF) vía surface_present.
    let solid_wasm = wat::parse_str(
        r#"(module
            (import "wasos_v0" "surface_present" (func $present (param i32 i32 i32) (result i32)))
            (memory (export "memory") 8)
            (global $w (mut i32) (i32.const 0))
            (global $h (mut i32) (i32.const 0))
            (func (export "wasos_init") (param $pw i32) (param $ph i32)
                (global.set $w (local.get $pw))
                (global.set $h (local.get $ph)))
            (func (export "wasos_frame") (param i32)
                (local $i i32)
                (local $end i32)
                (local.set $end (i32.mul (i32.mul (global.get $w) (global.get $h)) (i32.const 4)))
                (block $done
                    (loop $lp
                        (br_if $done (i32.ge_u (local.get $i) (local.get $end)))
                        (i32.store (local.get $i) (i32.const 0xFFEEAA11))
                        (local.set $i (i32.add (local.get $i) (i32.const 4)))
                        (br $lp)))
                (drop (call $present (i32.const 0) (global.get $w) (global.get $h)))))"#,
    )
    .unwrap();
    let inst = host
        .spawn_abi_app(session, &solid_wasm, content_w, content_h)
        .unwrap();
    let report = host
        .step_interactive_session(session, inst, surface, 16, 16)
        .unwrap();
    assert!(report.presented.is_some());

    let fb = host
        .surface_framebuffer(session, surface)
        .unwrap()
        .expect("framebuffer RGBA");
    let chrome_tabs = [ChromeTabBarItem {
        label: "Inicio".to_owned(),
        active: true,
    }];
    let bar = ChromeBarState {
        address_text: "http://localhost:8080/".to_owned(),
        address_editing: false,
        address_cursor: 0,
        host_dialog: true,
        egress_mode: wasos_protocol::EgressMode::Standard,
        background_pinned: false,
        badge: "HTTP·LOOP".to_owned(),
        alert: None,
        confirm_prompt: Some("Confirmar navegacion?".to_owned()),
    };
    let chrome = render_chrome_rgba(win_w, chrome_h, &chrome_tabs, &bar);
    let dst = ViewportRect {
        x: 0,
        y: chrome_h,
        w: content_w,
        h: content_h,
    };
    let frame = compose_cpu_frame(
        win_w, win_h, chrome_h, &chrome, content_w, content_h, &fb, dst,
    )
    .unwrap();

    assert_eq!(frame.len(), (win_w * win_h * 4) as usize);
    let chrome_bytes = (win_w * chrome_h * 4) as usize;
    assert_eq!(
        &frame[..chrome_bytes],
        chrome.as_slice(),
        "la barra confiable y confirmaciones deben conservarse intactas sin Vulkan"
    );
    let first_content = &frame[chrome_bytes..chrome_bytes + 4];
    assert_eq!(first_content, &[0x11, 0xAA, 0xEE, 0xFF]);

    host.close_tab(tab).unwrap();
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_content_bounds_attack() {
    use wasos_protocol::{
        GPU_MAX_TEXTURE_DIMENSION, GpuCommand, GpuError, GpuLimits, decode_gpu_commands,
        encode_gpu_commands,
    };

    let win_w = 320u32;
    let win_h = 296u32;
    let chrome_h = 56u32;
    let content_w = 320u32;
    let content_h = 240u32;

    // Rectángulos de contenido que invaden la barra o exceden la ventana.
    for bad in [
        ViewportRect {
            x: 0,
            y: 0,
            w: 320,
            h: 240,
        },
        ViewportRect {
            x: 0,
            y: chrome_h - 1,
            w: 320,
            h: 240,
        },
        ViewportRect {
            x: 0,
            y: chrome_h,
            w: 0,
            h: 240,
        },
        ViewportRect {
            x: 0,
            y: chrome_h,
            w: 320,
            h: 0,
        },
        ViewportRect {
            x: 1,
            y: chrome_h,
            w: 320,
            h: 240,
        },
        ViewportRect {
            x: 0,
            y: chrome_h + 1,
            w: 320,
            h: 240,
        },
        ViewportRect {
            x: u32::MAX,
            y: chrome_h,
            w: 16,
            h: 16,
        },
        ViewportRect {
            x: 0,
            y: u32::MAX,
            w: 16,
            h: 16,
        },
    ] {
        assert_eq!(
            validate_content_rect(win_w, win_h, chrome_h, bad),
            Err(DisplayError::RenderFailed),
            "debe rechazar rectángulo inválido: {bad:?}"
        );
    }

    // compose_cpu_frame rechaza invasión de barra antes de escribir píxeles.
    let chrome = vec![0xCCu8; (win_w * chrome_h * 4) as usize];
    let fb = vec![0x11u8; (content_w * content_h * 4) as usize];
    assert_eq!(
        compose_cpu_frame(
            win_w,
            win_h,
            chrome_h,
            &chrome,
            content_w,
            content_h,
            &fb,
            ViewportRect {
                x: 0,
                y: chrome_h - 4,
                w: content_w,
                h: content_h,
            }
        ),
        Err(DisplayError::RenderFailed)
    );

    // validate_content_scissor rechaza cero, exceso y overflow.
    for (x, y, w, h) in [
        (0, 0, 0, 10),
        (0, 0, 10, 0),
        (content_w, 0, 1, 10),
        (0, content_h, 10, 1),
        (u32::MAX - 2, 0, 8, 8),
        (0, u32::MAX - 2, 8, 8),
    ] {
        assert_eq!(
            validate_content_scissor(content_w, content_h, x, y, w, h),
            Err(DisplayError::RenderFailed)
        );
    }

    // Host::present_gpu_2d y Host::present_gpu_3d rechazan rects que invaden la barra.
    let host = wasos_app::boot().unwrap();
    let s = host.open_session().unwrap();
    for bad_rect in [
        (0, 0, 320, 240),
        (0, chrome_h - 1, 320, 240),
        (0, chrome_h, 0, 240),
        (10, chrome_h, 320, 240),
        (0, chrome_h + 10, 320, 240),
        (u32::MAX, chrome_h, 16, 16),
    ] {
        assert_eq!(
            host.present_gpu_2d(
                win_w, win_h, chrome_h, &chrome, content_w, content_h, &fb, bad_rect
            ),
            Err(GpuError::InvalidArgument)
        );
        assert_eq!(
            host.present_gpu_3d(
                s.id(),
                win_w,
                win_h,
                chrome_h,
                &chrome,
                Some(bad_rect),
                None
            ),
            Err(GpuError::InvalidArgument)
        );
        assert_eq!(
            host.present_gpu_3d(
                s.id(),
                win_w,
                win_h,
                chrome_h,
                &chrome,
                None,
                Some((content_w, content_h, &fb, bad_rect))
            ),
            Err(GpuError::InvalidArgument)
        );
    }

    // decode_gpu_commands rechaza SetScissorRect cero, overflow o > GPU_MAX_TEXTURE_DIMENSION.
    let limits = GpuLimits::default();
    for (x, y, width, height) in [
        (0, 0, 0, 16),
        (u32::MAX - 4, 0, 16, 16),
        (GPU_MAX_TEXTURE_DIMENSION, 0, 1, 16),
    ] {
        let bytes = encode_gpu_commands(&[GpuCommand::SetScissorRect {
            x,
            y,
            width,
            height,
        }]);
        assert_eq!(
            decode_gpu_commands(&bytes, &limits),
            Err(GpuError::MalformedCommandStream)
        );
    }
}
