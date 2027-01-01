#[test]
fn audio_feature() {
    #[cfg(not(feature = "audio"))]
    {
        use wasos_protocol::AudioError;
        let host = wasos_app::boot().unwrap();
        assert!(!host.has_audio_backend());
        assert!(!host.provider_ids().contains(&18));
        assert_eq!(host.audio_stats(), Err(AudioError::Unavailable));
    }

    #[cfg(feature = "audio")]
    {
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "run",
                "--quiet",
                "--offline",
                "--locked",
                "--no-default-features",
                "--features",
                "audio",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "WasOS: 1 providers\nprovider 18\n"
        );

        let host = wasos_app::boot().unwrap();
        assert!(host.has_audio_backend());
        assert!(host.provider_ids().contains(&18));
        assert_eq!(host.audio_stats(), Ok(wasos_app::AudioStats::default()));
    }
}

#[cfg(all(feature = "audio", feature = "abi"))]
mod wasm_helpers {
    pub fn push_uleb(out: &mut Vec<u8>, mut val: usize) {
        loop {
            let mut byte = (val & 0x7f) as u8;
            val >>= 7;
            if val != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if val == 0 {
                break;
            }
        }
    }

    pub fn push_sleb_i32(out: &mut Vec<u8>, mut val: i32) {
        loop {
            let mut byte = (val & 0x7f) as u8;
            val >>= 7;
            let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
            if !done {
                byte |= 0x80;
            }
            out.push(byte);
            if done {
                break;
            }
        }
    }

    pub fn i32_const(out: &mut Vec<u8>, val: i32) {
        out.push(0x41);
        push_sleb_i32(out, val);
    }

    pub fn i64_const(out: &mut Vec<u8>, val: i64) {
        out.push(0x42);
        let mut v = val;
        loop {
            let mut byte = (v & 0x7f) as u8;
            v >>= 7;
            let done = (v == 0 && (byte & 0x40) == 0) || (v == -1 && (byte & 0x40) != 0);
            if !done {
                byte |= 0x80;
            }
            out.push(byte);
            if done {
                break;
            }
        }
    }

    pub fn push_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
        out.push(id);
        push_uleb(out, payload.len());
        out.extend_from_slice(payload);
    }

    pub fn push_str(out: &mut Vec<u8>, s: &str) {
        push_uleb(out, s.len());
        out.extend_from_slice(s.as_bytes());
    }

    pub fn push_type(out: &mut Vec<u8>, params: &[u8], results: &[u8]) {
        out.push(0x60);
        push_uleb(out, params.len());
        out.extend_from_slice(params);
        push_uleb(out, results.len());
        out.extend_from_slice(results);
    }

    pub fn build_module(
        types: &[(&[u8], &[u8])],
        imports: &[(&str, &str, u8)],
        local_funcs: &[(u8, &[u8], &[u8])],
        data_segments: &[(i32, &[u8])],
    ) -> Vec<u8> {
        let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

        // Type section (1)
        let mut sec = Vec::new();
        push_uleb(&mut sec, types.len());
        for (p, r) in types {
            push_type(&mut sec, p, r);
        }
        push_section(&mut wasm, 1, &sec);

        // Import section (2)
        if !imports.is_empty() {
            let mut sec = Vec::new();
            push_uleb(&mut sec, imports.len());
            for (module, name, type_idx) in imports {
                push_str(&mut sec, module);
                push_str(&mut sec, name);
                sec.push(0x00); // func
                push_uleb(&mut sec, *type_idx as usize);
            }
            push_section(&mut wasm, 2, &sec);
        }

        // Function section (3)
        let mut sec = Vec::new();
        push_uleb(&mut sec, local_funcs.len());
        for (type_idx, _, _) in local_funcs {
            push_uleb(&mut sec, *type_idx as usize);
        }
        push_section(&mut wasm, 3, &sec);

        // Memory section (5): 1 page (64 KiB)
        push_section(&mut wasm, 5, &[0x01, 0x00, 0x01]);

        // Export section (7): memory, wasos_init (first local), wasos_frame (second local)
        let init_idx = imports.len();
        let frame_idx = imports.len() + 1;
        let mut sec = Vec::new();
        push_uleb(&mut sec, 3);
        push_str(&mut sec, "memory");
        sec.push(0x02);
        push_uleb(&mut sec, 0);
        push_str(&mut sec, "wasos_init");
        sec.push(0x00);
        push_uleb(&mut sec, init_idx);
        push_str(&mut sec, "wasos_frame");
        sec.push(0x00);
        push_uleb(&mut sec, frame_idx);
        push_section(&mut wasm, 7, &sec);

        // Code section (10)
        let mut sec = Vec::new();
        push_uleb(&mut sec, local_funcs.len());
        for (_, locals, body) in local_funcs {
            let mut func = Vec::new();
            push_uleb(&mut func, locals.len());
            for ty in *locals {
                func.push(0x01);
                func.push(*ty);
            }
            func.extend_from_slice(body);
            func.push(0x0b); // end
            push_uleb(&mut sec, func.len());
            sec.extend_from_slice(&func);
        }
        push_section(&mut wasm, 10, &sec);

        // Data section (11)
        if !data_segments.is_empty() {
            let mut sec = Vec::new();
            push_uleb(&mut sec, data_segments.len());
            for (offset, bytes) in data_segments {
                sec.push(0x00); // active memory 0
                i32_const(&mut sec, *offset);
                sec.push(0x0b); // end
                push_uleb(&mut sec, bytes.len());
                sec.extend_from_slice(bytes);
            }
            push_section(&mut wasm, 11, &sec);
        }

        wasm
    }

    pub const I32: u8 = 0x7f;
    pub const I64: u8 = 0x7e;
}

#[cfg(all(feature = "audio", feature = "abi"))]
#[test]
fn audio_wasm_playback() {
    use wasm_helpers::*;
    use wasos_protocol::{AudioLimits, AudioStats};

    // Patrón PCM de 480 frames (1920 bytes = 10 ms a 48 kHz estéreo i16)
    let pcm: Vec<u8> = (0..1_920usize)
        .map(|i| 13u8.wrapping_add((i & 0xFF) as u8))
        .collect();

    // Imports:
    // 0: io_submit (i32,i32) -> i32            [type 0]
    // 1: io_poll (i32,i32) -> i32              [type 0]
    // 2: audio_write_pcm (i64,i32,i32) -> i32  [type 1]
    // 3: audio_clock_ms (i64) -> i64           [type 2]
    // 4: handle_close (i64) -> i32             [type 3]
    // Local funcs:
    // 5: wasos_init (i32,i32) -> ()            [type 4]
    // 6: wasos_frame (i32) -> ()               [type 5]
    let mut audio_cfg = Vec::with_capacity(16);
    audio_cfg.extend_from_slice(&48_000u32.to_le_bytes());
    audio_cfg.extend_from_slice(&2u32.to_le_bytes());
    audio_cfg.extend_from_slice(&1u32.to_le_bytes());
    audio_cfg.extend_from_slice(&4_800u32.to_le_bytes());
    let mut sq_open = [0u8; 64];
    sq_open[0..8].copy_from_slice(&1u64.to_le_bytes()); // req_id = 1
    sq_open[8..10].copy_from_slice(&30u16.to_le_bytes()); // IoOp::AudioOpen = 30
    sq_open[48..52].copy_from_slice(&4096u32.to_le_bytes()); // ptr = 4096
    sq_open[52..56].copy_from_slice(&16u32.to_le_bytes()); // len = 16

    let mut init_body = Vec::new();
    // io_submit(4112, 1) >= 0
    i32_const(&mut init_body, 4112);
    i32_const(&mut init_body, 1);
    init_body.extend_from_slice(&[0x10, 0x00]); // call io_submit
    i32_const(&mut init_body, 0);
    init_body.push(0x48); // i32.lt_s
    init_body.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
    // io_poll(4176, 1) == 1
    i32_const(&mut init_body, 4176);
    i32_const(&mut init_body, 1);
    init_body.extend_from_slice(&[0x10, 0x01]); // call io_poll
    i32_const(&mut init_body, 1);
    init_body.push(0x47); // i32.ne
    init_body.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
    // cq.status (mem[4184]) == 0
    i32_const(&mut init_body, 4184);
    init_body.extend_from_slice(&[0x28, 0x02, 0x00]); // i32.load
    i32_const(&mut init_body, 0);
    init_body.push(0x47); // i32.ne
    init_body.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
    // mem[0] (i64) = cq.value (mem[4192])
    i32_const(&mut init_body, 0);
    i32_const(&mut init_body, 4192);
    init_body.extend_from_slice(&[0x29, 0x03, 0x00]); // i64.load
    init_body.extend_from_slice(&[0x37, 0x03, 0x00]); // i64.store

    // frame_fn(dt):
    //   dt == 1: write 1920 bytes from mem[64], assert returns 480 frames
    //   dt == 2: assert audio_clock_ms(stream_id) == 5
    //   dt == 3: assert handle_close(stream_id) == 0
    let mut frame_body = Vec::new();
    // if dt == 1
    frame_body.extend_from_slice(&[0x20, 0x00]); // local.get 0 (dt)
    i32_const(&mut frame_body, 1);
    frame_body.push(0x46); // i32.eq
    frame_body.extend_from_slice(&[0x04, 0x40]); // if
    frame_body.extend_from_slice(&[0x41, 0x00, 0x29, 0x03, 0x00]); // i64.load mem[0] (stream_id)
    i32_const(&mut frame_body, 64);
    i32_const(&mut frame_body, 1_920);
    frame_body.extend_from_slice(&[0x10, 0x02]); // call audio_write_pcm
    i32_const(&mut frame_body, 480);
    frame_body.push(0x47); // i32.ne
    frame_body.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]); // if unreachable end
    frame_body.push(0x0b); // end if dt==1

    // if dt == 2
    frame_body.extend_from_slice(&[0x20, 0x00]);
    i32_const(&mut frame_body, 2);
    frame_body.push(0x46);
    frame_body.extend_from_slice(&[0x04, 0x40]);
    frame_body.extend_from_slice(&[0x41, 0x00, 0x29, 0x03, 0x00]); // stream_id (i64)
    frame_body.extend_from_slice(&[0x10, 0x03]); // call audio_clock_ms
    i64_const(&mut frame_body, 5);
    frame_body.push(0x52); // i64.ne
    frame_body.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
    frame_body.push(0x0b);

    // if dt == 3
    frame_body.extend_from_slice(&[0x20, 0x00]);
    i32_const(&mut frame_body, 3);
    frame_body.push(0x46);
    frame_body.extend_from_slice(&[0x04, 0x40]);
    frame_body.extend_from_slice(&[0x41, 0x00, 0x29, 0x03, 0x00]); // stream_id (i64)
    frame_body.extend_from_slice(&[0x10, 0x04]); // call handle_close
    i32_const(&mut frame_body, 0);
    frame_body.push(0x47);
    frame_body.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
    frame_body.push(0x0b);

    let wasm = build_module(
        &[
            (&[I32, I32], &[I32]),
            (&[I64, I32, I32], &[I32]),
            (&[I64], &[I64]),
            (&[I64], &[I32]),
            (&[I32, I32], &[]),
            (&[I32], &[]),
        ],
        &[
            ("wasos_v1", "io_submit", 0),
            ("wasos_v1", "io_poll", 0),
            ("wasos_v1", "audio_write_pcm", 1),
            ("wasos_v1", "audio_clock_ms", 2),
            ("wasos_v1", "handle_close", 3),
        ],
        &[(4, &[], &init_body), (5, &[], &frame_body)],
        &[(64, &pcm), (4096, &audio_cfg), (4112, &sq_open)],
    );

    let (sink, handle) = wasos_audio::RecordingAudioSink::new();
    let host = wasos_app::Host::default();
    host.install_abi().unwrap();
    host.install_audio_with_sink(AudioLimits::default(), Box::new(sink))
        .unwrap();

    let session = host.open_session().unwrap();
    let inst = host.spawn_abi_app(session.id(), &wasm, 64, 64).unwrap();
    assert_eq!(host.audio_stats().unwrap().active_streams, 1);

    // Frame 1: escribe 480 frames (1920 bytes).
    host.step_abi_app(session.id(), inst, 1, 16, Vec::new())
        .unwrap();
    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 1_920);

    // Host drena 240 frames (960 bytes = 5 ms).
    assert_eq!(host.audio_drain_all(240), Ok(240));
    assert_eq!(handle.pcm_for_session(session.id()), pcm[..960]);
    assert_eq!(host.audio_stats().unwrap().total_frames_played, 240);
    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 960);

    // Frame 2: guest verifica que audio_clock_ms == 5 ms.
    host.step_abi_app(session.id(), inst, 2, 21, Vec::new())
        .unwrap();

    // Frame 3: guest cierra el stream explícitamente.
    host.step_abi_app(session.id(), inst, 3, 26, Vec::new())
        .unwrap();
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);
    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 0);

    // Cierre de sesión y apagado dejan los contadores en 0.
    drop(session);
    host.shutdown();
    assert_eq!(
        host.audio_stats(),
        Ok(AudioStats {
            active_sessions: 0,
            active_streams: 0,
            buffered_bytes: 0,
            total_frames_written: 480,
            total_frames_played: 240,
            muted_sessions: 0,
            global_muted: false,
        })
    );
}

#[cfg(all(feature = "audio", feature = "abi"))]
#[test]
fn audio_wasm_sandbox_attack() {
    use wasm_helpers::*;
    use wasos_protocol::{AbiError, AudioLimits};

    let (sink, handle) = wasos_audio::RecordingAudioSink::new();
    let host = wasos_app::Host::default();
    host.install_abi().unwrap();
    host.install_audio_with_sink(AudioLimits::default(), Box::new(sink))
        .unwrap();

    let session_a = host.open_session().unwrap();
    let session_b = host.open_session().unwrap();

    // 1. Firmas inválidas rechazadas en spawn_abi_app con ForbiddenImport.
    let bad_sigs = [
        ("io_submit", (&[I32][..], &[I32][..])),
        ("io_poll", (&[I32][..], &[I32][..])),
        ("audio_write_pcm", (&[I32, I32][..], &[I32][..])),
        ("audio_clock_ms", (&[I32][..], &[I32][..])),
        ("handle_close", (&[I32][..], &[I64][..])),
    ];
    for (name, (params, results)) in bad_sigs {
        let bad = build_module(
            &[(params, results), (&[I32, I32], &[]), (&[I32], &[])],
            &[("wasos_v1", name, 0)],
            &[(1, &[], &[]), (2, &[], &[])],
            &[],
        );
        assert_eq!(
            host.spawn_abi_app(session_a.id(), &bad, 16, 16),
            Err(AbiError::ForbiddenImport),
            "firma inválida para {name} debió rechazarse"
        );
    }

    let mut audio_cfg = Vec::with_capacity(16);
    audio_cfg.extend_from_slice(&48_000u32.to_le_bytes());
    audio_cfg.extend_from_slice(&2u32.to_le_bytes());
    audio_cfg.extend_from_slice(&1u32.to_le_bytes());
    audio_cfg.extend_from_slice(&4_800u32.to_le_bytes());
    let mut sq_open = [0u8; 64];
    sq_open[0..8].copy_from_slice(&1u64.to_le_bytes());
    sq_open[8..10].copy_from_slice(&30u16.to_le_bytes()); // IoOp::AudioOpen
    sq_open[48..52].copy_from_slice(&4096u32.to_le_bytes());
    sq_open[52..56].copy_from_slice(&16u32.to_le_bytes());

    let make_open_init = || {
        let mut init = Vec::new();
        i32_const(&mut init, 4112);
        i32_const(&mut init, 1);
        init.extend_from_slice(&[0x10, 0x00]); // io_submit
        i32_const(&mut init, 0);
        init.push(0x48);
        init.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
        i32_const(&mut init, 4176);
        i32_const(&mut init, 1);
        init.extend_from_slice(&[0x10, 0x01]); // io_poll
        i32_const(&mut init, 1);
        init.push(0x47);
        init.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
        i32_const(&mut init, 4184);
        init.extend_from_slice(&[0x28, 0x02, 0x00]);
        i32_const(&mut init, 0);
        init.push(0x47);
        init.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
        i32_const(&mut init, 0);
        i32_const(&mut init, 4192);
        init.extend_from_slice(&[0x29, 0x03, 0x00]); // i64.load cq.value
        init.extend_from_slice(&[0x37, 0x03, 0x00]); // i64.store mem[0]
        init
    };

    // 2. Punteros OOB (-10 MemoryFault) y longitudes negativas (-1 InvalidArg) sin escribir bytes.
    let oob_init = make_open_init();

    let mut oob_frame = Vec::new();
    for (ptr, len, expected) in [(65_530, 16, -10), (-1, 16, -10), (0, -4, -1)] {
        oob_frame.extend_from_slice(&[0x41, 0x00, 0x29, 0x03, 0x00]); // stream_id (i64)
        i32_const(&mut oob_frame, ptr);
        i32_const(&mut oob_frame, len);
        oob_frame.extend_from_slice(&[0x10, 0x02]); // audio_write_pcm
        i32_const(&mut oob_frame, expected);
        oob_frame.push(0x47); // ne
        oob_frame.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]); // trap if != expected
    }

    let oob_wasm = build_module(
        &[
            (&[I32, I32], &[I32]),
            (&[I64, I32, I32], &[I32]),
            (&[I32, I32], &[]),
            (&[I32], &[]),
        ],
        &[
            ("wasos_v1", "io_submit", 0),
            ("wasos_v1", "io_poll", 0),
            ("wasos_v1", "audio_write_pcm", 1),
        ],
        &[(2, &[], &oob_init), (3, &[], &oob_frame)],
        &[(4096, &audio_cfg), (4112, &sq_open)],
    );
    let oob_inst = host
        .spawn_abi_app(session_a.id(), &oob_wasm, 16, 16)
        .unwrap();
    host.step_abi_app(session_a.id(), oob_inst, 16, 16, Vec::new())
        .unwrap();
    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 0);
    // Destruir oob_inst libera su stream.
    host.destroy_abi_app(session_a.id(), oob_inst).unwrap();
    assert_eq!(host.audio_stats().unwrap().active_streams, 0);

    // 3. Handles ajenos entre sesiones rechazados: write/clock -> -1 (InvalidArg), close -> -3 (NotFound).
    // Sesión A abre un nuevo stream (handle 4294967296 = 1 << 32) y escribe 16 bytes.
    let a_init = make_open_init();

    let mut a_frame = Vec::new();
    a_frame.extend_from_slice(&[0x41, 0x00, 0x29, 0x03, 0x00]); // i64.load mem[0]
    i32_const(&mut a_frame, 64);
    i32_const(&mut a_frame, 16);
    a_frame.extend_from_slice(&[0x10, 0x02]);
    i32_const(&mut a_frame, 4);
    a_frame.push(0x47);
    a_frame.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);

    let a_wasm = build_module(
        &[
            (&[I32, I32], &[I32]),
            (&[I64, I32, I32], &[I32]),
            (&[I32, I32], &[]),
            (&[I32], &[]),
        ],
        &[
            ("wasos_v1", "io_submit", 0),
            ("wasos_v1", "io_poll", 0),
            ("wasos_v1", "audio_write_pcm", 1),
        ],
        &[(2, &[], &a_init), (3, &[], &a_frame)],
        &[(64, &[0xAB; 16]), (4096, &audio_cfg), (4112, &sq_open)],
    );
    let a_inst = host.spawn_abi_app(session_a.id(), &a_wasm, 16, 16).unwrap();
    host.step_abi_app(session_a.id(), a_inst, 16, 16, Vec::new())
        .unwrap();
    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 16);

    // Sesión B intenta escribir, leer reloj y cerrar el handle de A (1i64 << 32 = 4294967296).
    let mut b_frame = Vec::new();
    // write_pcm(4294967296, 64, 16) == -1 (InvalidArg)
    i64_const(&mut b_frame, 1i64 << 32);
    i32_const(&mut b_frame, 64);
    i32_const(&mut b_frame, 16);
    b_frame.extend_from_slice(&[0x10, 0x00]);
    i32_const(&mut b_frame, -1);
    b_frame.push(0x47);
    b_frame.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
    // clock_ms(4294967296) == -1 (InvalidArg)
    i64_const(&mut b_frame, 1i64 << 32);
    b_frame.extend_from_slice(&[0x10, 0x01]);
    i64_const(&mut b_frame, -1);
    b_frame.push(0x52);
    b_frame.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);
    // handle_close(4294967296) == -3 (NotFound)
    i64_const(&mut b_frame, 1i64 << 32);
    b_frame.extend_from_slice(&[0x10, 0x02]);
    i32_const(&mut b_frame, -3);
    b_frame.push(0x47);
    b_frame.extend_from_slice(&[0x04, 0x40, 0x00, 0x0b]);

    let b_wasm = build_module(
        &[
            (&[I64, I32, I32], &[I32]),
            (&[I64], &[I64]),
            (&[I64], &[I32]),
            (&[I32, I32], &[]),
            (&[I32], &[]),
        ],
        &[
            ("wasos_v1", "audio_write_pcm", 0),
            ("wasos_v1", "audio_clock_ms", 1),
            ("wasos_v1", "handle_close", 2),
        ],
        &[(3, &[], &[]), (4, &[], &b_frame)],
        &[(64, &[0xCD; 16])],
    );
    let b_inst = host.spawn_abi_app(session_b.id(), &b_wasm, 16, 16).unwrap();
    host.step_abi_app(session_b.id(), b_inst, 2, 16, Vec::new())
        .unwrap();

    // El stream de A sigue vivo con sus 16 bytes originales intactos.
    assert_eq!(host.audio_stats().unwrap().buffered_bytes, 16);
    assert_eq!(host.audio_drain_all(16), Ok(4));
    assert_eq!(handle.pcm_for_session(session_a.id()), vec![0xAB; 16]);
    assert_eq!(handle.pcm_for_session(session_b.id()), Vec::<u8>::new());
}

#[cfg(all(
    feature = "audio",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn desktop_audio_tab_lifecycle() {
    use wasos_protocol::{AudioLimits, AudioStats, Rect, VerifiedOrigin};

    let (sink, handle) = wasos_audio::RecordingAudioSink::new();
    let host = wasos_app::Host::default();
    host.install_shell().unwrap();
    host.install_surface().unwrap();
    host.install_input().unwrap();
    host.install_abi().unwrap();
    host.install_audio_with_sink(AudioLimits::default(), Box::new(sink))
        .unwrap();

    let origin = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let tab = host.open_tab(origin).unwrap();
    let session = host.tab_session(tab).unwrap();
    let surface = host
        .create_tab_surface(tab, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();

    let wasm = include_bytes!("../../../www/audio.wasm");
    let inst = host.spawn_abi_app(session, wasm, 160, 100).unwrap();
    assert_eq!(host.audio_stats().unwrap().active_streams, 1);

    // Ejecutar varios frames de la demo y drenar PCM proporcional a dt=16 ms.
    let mut now = 0u64;
    for _ in 0..5 {
        now += 16;
        let report = host
            .step_interactive_session(session, inst, surface, 16, now)
            .unwrap();
        assert!(report.presented.is_some());
        let drained = host.audio_drain_all(768).unwrap();
        assert!(drained > 0);
    }

    let stats_playing = host.audio_stats().unwrap();
    assert!(stats_playing.total_frames_played > 0);
    assert!(handle.pcm_for_session(session).len() > 0);

    // Alternar mute de la pestaña.
    assert!(host.toggle_audio_session_muted(session));
    assert!(host.is_audio_session_muted(session));
    let before_muted = handle.total_bytes();
    now += 16;
    host.step_interactive_session(session, inst, surface, 16, now)
        .unwrap();
    assert!(host.audio_drain_all(768).unwrap() > 0);
    assert_eq!(handle.total_bytes(), before_muted);

    // Desmutear vuelve a emitir audio.
    assert!(!host.toggle_audio_session_muted(session));
    assert!(!host.is_audio_session_muted(session));
    now += 16;
    host.step_interactive_session(session, inst, surface, 16, now)
        .unwrap();
    assert!(host.audio_drain_all(768).unwrap() > 0);
    assert!(handle.total_bytes() > before_muted);

    // Cerrar pestaña detiene la salida y libera el ring buffer y los contadores.
    assert_eq!(host.close_tab(tab), Ok(true));
    let after_close = host.audio_stats().unwrap();
    assert_eq!(after_close.active_sessions, 0);
    assert_eq!(after_close.active_streams, 0);
    assert_eq!(after_close.buffered_bytes, 0);
    assert_eq!(after_close.muted_sessions, 0);

    // Apagado del host es idempotente y mantiene todo en cero.
    host.shutdown();
    let after_shutdown = host.audio_stats().unwrap();
    assert_eq!(
        after_shutdown,
        AudioStats {
            active_sessions: 0,
            active_streams: 0,
            buffered_bytes: 0,
            total_frames_written: after_close.total_frames_written,
            total_frames_played: after_close.total_frames_played,
            muted_sessions: 0,
            global_muted: false,
        }
    );
}

#[cfg(all(
    feature = "audio",
    feature = "abi",
    feature = "shell",
    feature = "surface",
    feature = "input"
))]
#[test]
fn desktop_audio_mute_and_close_attack() {
    use wasos_protocol::{AbiEvent, AbiEventKind, AudioLimits, Rect, VerifiedOrigin};

    let (sink, handle) = wasos_audio::RecordingAudioSink::new();
    let host = wasos_app::Host::default();
    host.install_shell().unwrap();
    host.install_surface().unwrap();
    host.install_input().unwrap();
    host.install_abi().unwrap();
    host.install_audio_with_sink(AudioLimits::default(), Box::new(sink))
        .unwrap();

    let origin_a = VerifiedOrigin::http_loopback("localhost", Some(8080)).unwrap();
    let origin_b = VerifiedOrigin::http_loopback("127.0.0.1", Some(8080)).unwrap();
    let tab_a = host.open_tab(origin_a).unwrap();
    let tab_b = host.open_tab(origin_b).unwrap();
    let sess_a = host.tab_session(tab_a).unwrap();
    let sess_b = host.tab_session(tab_b).unwrap();
    host.activate_tab(tab_a).unwrap();
    let surf_a = host
        .create_tab_surface(tab_a, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();
    host.activate_tab(tab_b).unwrap();
    let surf_b = host
        .create_tab_surface(tab_b, Rect::new(0, 48, 160, 100).unwrap())
        .unwrap();

    let wasm = include_bytes!("../../../www/audio.wasm");
    let inst_a = host.spawn_abi_app(sess_a, wasm, 160, 100).unwrap();
    let inst_b = host.spawn_abi_app(sess_b, wasm, 160, 100).unwrap();
    assert_eq!(host.audio_stats().unwrap().active_streams, 2);

    // Mutear pestaña A no filtra muestras ni impide el progreso de pestaña B.
    assert!(host.toggle_audio_session_muted(sess_a));
    host.activate_tab(tab_a).unwrap();
    host.step_interactive_session_with_events(
        sess_a,
        inst_a,
        surf_a,
        16,
        16,
        &[AbiEvent {
            kind: AbiEventKind::KeyDown,
            a: 1,
            b: 0,
            c: 0,
        }],
    )
    .unwrap();
    host.activate_tab(tab_b).unwrap();
    host.step_interactive_session(sess_b, inst_b, surf_b, 16, 16)
        .unwrap();
    assert!(host.audio_drain_all(768).unwrap() > 0);
    assert!(handle.pcm_for_session(sess_a).is_empty());
    let b_after_first = handle.pcm_for_session(sess_b).len();
    assert!(b_after_first > 0);

    // Cerrar pestaña A libera sus streams y no filtra muestras ni detiene a B.
    assert_eq!(host.close_tab(tab_a), Ok(true));
    assert_eq!(host.audio_stats().unwrap().active_streams, 1);
    assert_eq!(host.audio_stats().unwrap().muted_sessions, 0);
    assert!(handle.pcm_for_session(sess_a).is_empty());

    host.step_interactive_session(sess_b, inst_b, surf_b, 16, 32)
        .unwrap();
    assert!(host.audio_drain_all(768).unwrap() > 0);
    assert!(handle.pcm_for_session(sess_b).len() > b_after_first);

    // Mute global silencia pestaña B sin cerrar su stream.
    assert!(host.toggle_audio_global_muted());
    assert!(host.is_audio_global_muted());
    let total_before_global = handle.total_bytes();
    host.step_interactive_session(sess_b, inst_b, surf_b, 16, 48)
        .unwrap();
    assert!(host.audio_drain_all(768).unwrap() > 0);
    assert_eq!(handle.total_bytes(), total_before_global);

    // Cerrar host detiene toda la salida y deja contadores en cero.
    host.shutdown();
    let final_stats = host.audio_stats().unwrap();
    assert_eq!(final_stats.active_sessions, 0);
    assert_eq!(final_stats.active_streams, 0);
    assert_eq!(final_stats.buffered_bytes, 0);
    assert_eq!(final_stats.muted_sessions, 0);
}
